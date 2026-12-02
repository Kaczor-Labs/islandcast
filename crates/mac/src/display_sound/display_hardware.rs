// Ported from Vorssaint Utils, Sources/Vorssaint/Services/Display/BrightnessService.swift,
// bf4836d, GPL-3.0-or-later.

use std::{
    collections::HashMap,
    ffi::{CStr, c_char, c_void},
    mem::transmute,
    ptr::{self, NonNull},
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

use islandcast_core::display_sound::{
    DDC_HOST, DDC_REPLY_LENGTH, Ddc, DisplayHardware, DisplayId, Gamma, ddc_chip,
};
use objc2_core_foundation::{CFRetained, CFString, CFType};
use objc2_core_graphics::{
    CGDisplayGammaTableCapacity, CGDisplayIsActive, CGDisplayIsAsleep, CGError,
    CGGetDisplayTransferByTable, CGSetDisplayTransferByTable,
};

use super::displays::{display_uuid, online_numbers};

type GetBrightness = unsafe extern "C" fn(u32, *mut f32) -> i32;
type SetBrightness = unsafe extern "C" fn(u32, f32) -> i32;
type CreateService = unsafe extern "C" fn(*const c_void, u32) -> Option<NonNull<CFType>>;
type Transfer = unsafe extern "C" fn(*const CFType, u32, u32, *mut u8, u32) -> i32;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IORegistryCreateIterator(
        port: u32,
        plane: *const c_char,
        options: u32,
        iter: *mut u32,
    ) -> i32;
    fn IOIteratorNext(iter: u32) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IORegistryEntryGetName(entry: u32, name: *mut c_char) -> i32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: &CFString,
        allocator: *const c_void,
        options: u32,
    ) -> Option<NonNull<CFType>>;
    fn IORegistryEntrySearchCFProperty(
        entry: u32,
        plane: *const c_char,
        key: &CFString,
        allocator: *const c_void,
        options: u32,
    ) -> Option<NonNull<CFType>>;
}

fn load_symbols<const N: usize>(path: &CStr, names: [&CStr; N]) -> Option<[*mut c_void; N]> {
    // SAFETY: Each C string is NUL-terminated. Successful handles intentionally live for the process.
    unsafe {
        let handle = NonNull::new(libc::dlopen(path.as_ptr(), libc::RTLD_LAZY))?;
        let symbols = names.map(|name| libc::dlsym(handle.as_ptr(), name.as_ptr()));
        if symbols.iter().any(|symbol| symbol.is_null()) {
            libc::dlclose(handle.as_ptr());
            return None;
        }
        Some(symbols)
    }
}

fn display_services() -> Option<(GetBrightness, SetBrightness)> {
    static SYMBOLS: OnceLock<Option<(GetBrightness, SetBrightness)>> = OnceLock::new();
    *SYMBOLS.get_or_init(|| {
        let [get, set] = load_symbols(
            c"/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices",
            [
                c"DisplayServicesGetBrightness",
                c"DisplayServicesSetBrightness",
            ],
        )?;
        // SAFETY: These names have the C signatures reported by the display bindings being ported.
        Some(unsafe {
            (
                transmute::<*mut c_void, GetBrightness>(get),
                transmute::<*mut c_void, SetBrightness>(set),
            )
        })
    })
}

struct IoAv {
    create: CreateService,
    write: Transfer,
    read: Transfer,
}

fn io_av() -> Option<&'static IoAv> {
    static SYMBOLS: OnceLock<Option<IoAv>> = OnceLock::new();
    SYMBOLS
        .get_or_init(|| {
            let [create, write, read] = load_symbols(
                c"/System/Library/Frameworks/IOKit.framework/IOKit",
                [
                    c"IOAVServiceCreateWithService",
                    c"IOAVServiceWriteI2C",
                    c"IOAVServiceReadI2C",
                ],
            )?;
            // SAFETY: The resolved symbols use the C ABI matching these function signatures.
            Some(unsafe {
                IoAv {
                    create: transmute::<*mut c_void, CreateService>(create),
                    write: transmute::<*mut c_void, Transfer>(write),
                    read: transmute::<*mut c_void, Transfer>(read),
                }
            })
        })
        .as_ref()
}

struct IoObject(u32);

impl Drop for IoObject {
    fn drop(&mut self) {
        // SAFETY: The iterator and entries own one IOKit reference each.
        unsafe {
            IOObjectRelease(self.0);
        }
    }
}

impl IoObject {
    fn next(&self) -> Option<Self> {
        // SAFETY: self owns a valid iterator handle.
        let id = unsafe { IOIteratorNext(self.0) };
        (id != 0).then(|| Self(id))
    }

    fn name(&self) -> Option<String> {
        let mut name = [0; 128];
        // SAFETY: IOKit writes to an io_name_t 128-byte buffer.
        if unsafe { IORegistryEntryGetName(self.0, name.as_mut_ptr()) } != 0 {
            return None;
        }
        CStr::from_bytes_until_nul(&name.map(|byte| byte as u8))
            .ok()?
            .to_str()
            .ok()
            .map(str::to_owned)
    }

    fn property(&self, key: &str, search_parents: bool) -> Option<String> {
        let key = CFString::from_str(key);
        // SAFETY: self is an owned entry and both Create and parent search return retained values.
        let value = unsafe {
            let raw = if search_parents {
                IORegistryEntrySearchCFProperty(self.0, c"IOService".as_ptr(), &key, ptr::null(), 3)
            } else {
                IORegistryEntryCreateCFProperty(self.0, &key, ptr::null(), 0)
            }?;
            CFRetained::from_raw(raw)
        };
        Some(value.downcast::<CFString>().ok()?.to_string())
    }
}

#[derive(Debug)]
struct Link {
    service: CFRetained<CFType>,
    chip: u32,
    last: Option<Instant>,
}

// SAFETY: This IOAV service handle is only used through an exclusive reference. The serial
// display worker never executes two transfers against the same connection concurrently.
unsafe impl Send for Link {}

impl Link {
    fn transfer<const N: usize>(&mut self, bytes: &mut [u8; N], call: Transfer) -> bool {
        const GAP: Duration = Duration::from_millis(50);
        if let Some(last) = self.last {
            thread::sleep(GAP.saturating_sub(last.elapsed()));
        }
        // SAFETY: This is an owned service and bytes holds N writable bytes for the transfer.
        let status = unsafe {
            call(
                &*self.service,
                self.chip,
                DDC_HOST,
                bytes.as_mut_ptr(),
                N as u32,
            )
        };
        self.last = Some(Instant::now());
        status == 0
    }
}

/// DisplayServices, IOAVService and Quartz operations for a serial worker.
#[derive(Debug, Default)]
pub struct MacDisplayHardware {
    links: HashMap<String, Link>,
    discovered: bool,
}

impl Ddc for MacDisplayHardware {
    fn invalidate(&mut self) {
        self.links.clear();
        self.discovered = false;
    }

    fn discover(&mut self) {
        if self.discovered {
            return;
        }
        self.discovered = true;
        let Some(calls) = io_av() else {
            return;
        };
        let mut iter = 0;
        // SAFETY: The options request recursive traversal, and iter is writable.
        if unsafe { IORegistryCreateIterator(0, c"IOService".as_ptr(), 1, &raw mut iter) } != 0
            || iter == 0
        {
            return;
        }
        let iter = IoObject(iter);
        let mut uuid = None;
        while let Some(entry) = iter.next() {
            match entry.name().as_deref() {
                Some("AppleCLCD2" | "IOMobileFramebufferShim") => {
                    uuid = entry.property("EDID UUID", false)
                }
                Some("DCPAVServiceProxy") => {
                    let Some(uuid) = uuid.take() else {
                        continue;
                    };
                    if entry.property("Location", false).as_deref() != Some("External") {
                        continue;
                    }
                    // SAFETY: entry is a live service proxy. Create yields one retained reference.
                    let Some(service) = (unsafe { (calls.create)(ptr::null(), entry.0) }) else {
                        continue;
                    };
                    // SAFETY: IOAVServiceCreateWithService returned a retained CF reference.
                    let service = unsafe { CFRetained::from_raw(service) };
                    let provider = entry.property("EPICProviderClass", true);
                    self.links.insert(
                        uuid.to_uppercase(),
                        Link {
                            service,
                            chip: ddc_chip(provider.as_deref()),
                            last: None,
                        },
                    );
                }
                _ => {}
            }
        }
    }

    fn has_link(&self, uuid: &str) -> bool {
        self.links.contains_key(uuid)
    }

    fn send(&mut self, uuid: &str, packet: &[u8]) -> bool {
        self.discover();
        let (Some(link), Some(calls)) = (self.links.get_mut(uuid), io_av()) else {
            return false;
        };
        match packet {
            [a, b, c, d] => link.transfer(&mut [*a, *b, *c, *d], calls.write),
            [a, b, c, d, e, f] => link.transfer(&mut [*a, *b, *c, *d, *e, *f], calls.write),
            _ => false,
        }
    }

    fn receive(&mut self, uuid: &str) -> Option<[u8; DDC_REPLY_LENGTH]> {
        let mut bytes = [0; DDC_REPLY_LENGTH];
        self.links
            .get_mut(uuid)?
            .transfer(&mut bytes, io_av()?.read)
            .then_some(bytes)
    }
}

fn same_display(id: &DisplayId) -> bool {
    display_uuid(id.number).as_deref() == Some(id.uuid.as_str())
}

impl DisplayHardware for MacDisplayHardware {
    fn online_displays(&self) -> Option<Vec<DisplayId>> {
        Some(
            online_numbers()?
                .into_iter()
                .filter_map(|number| {
                    Some(DisplayId {
                        number,
                        uuid: display_uuid(number)?,
                    })
                })
                .collect(),
        )
    }

    fn available(&self, id: &DisplayId) -> bool {
        CGDisplayIsActive(id.number) && !CGDisplayIsAsleep(id.number) && same_display(id)
    }

    fn read_system(&self, id: &DisplayId) -> Option<f64> {
        let (get, _) = display_services()?;
        let mut value = 0.0;
        // SAFETY: DisplayServices writes one float to value on success.
        let result = unsafe { get(id.number, &raw mut value) };
        (result == 0 && (0.0..=1.0).contains(&value)).then(|| f64::from(value))
    }

    fn write_system(&mut self, id: &DisplayId, level: f64) -> bool {
        let Some((_, set)) = display_services() else {
            return false;
        };
        // SAFETY: The setter takes the Quartz display number and a float by value.
        self.available(id) && unsafe { set(id.number, level as f32) == 0 }
    }

    fn read_gamma(&self, id: &DisplayId) -> Option<Gamma> {
        let capacity = CGDisplayGammaTableCapacity(id.number);
        if capacity == 0 || !same_display(id) {
            return None;
        }
        let mut red = vec![0.0; capacity as usize];
        let mut green = red.clone();
        let mut blue = red.clone();
        let mut count = 0;
        // SAFETY: All three ramps have capacity entries and count is writable.
        let result = unsafe {
            CGGetDisplayTransferByTable(
                id.number,
                capacity,
                red.as_mut_ptr(),
                green.as_mut_ptr(),
                blue.as_mut_ptr(),
                &raw mut count,
            )
        };
        if result != CGError::Success || count == 0 || count > capacity {
            return None;
        }
        for ramp in [&mut red, &mut green, &mut blue] {
            ramp.truncate(count as usize);
        }
        Some(Gamma { red, green, blue })
    }

    fn write_gamma(&mut self, id: &DisplayId, gamma: &Gamma) -> bool {
        let Ok(count) = u32::try_from(gamma.red.len()) else {
            return false;
        };
        if count == 0
            || gamma.red.len() != gamma.green.len()
            || gamma.red.len() != gamma.blue.len()
            || !same_display(id)
        {
            return false;
        }
        // SAFETY: All three ramps contain count readable floats.
        unsafe {
            CGSetDisplayTransferByTable(
                id.number,
                count,
                gamma.red.as_ptr(),
                gamma.green.as_ptr(),
                gamma.blue.as_ptr(),
            ) == CGError::Success
        }
    }
}

/// Serial worker for both brightness and monitor speaker transactions.
pub type MacDisplays = islandcast_core::display_sound::DisplayWorker<MacDisplayHardware>;

/// Returns the external display UUIDs, including sleeping displays still online.
pub fn online_external_displays() -> Option<std::collections::BTreeSet<String>> {
    use objc2_core_graphics::CGDisplayIsBuiltin;
    Some(
        online_numbers()?
            .into_iter()
            .filter(|&display| !CGDisplayIsBuiltin(display))
            .filter_map(display_uuid)
            .collect(),
    )
}

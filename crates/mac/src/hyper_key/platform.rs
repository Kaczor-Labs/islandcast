// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Platform/{Permissions,InputSourceSwitcher}.swift and
// Tinycast/Features/HotKeys/Service/{HyperKeyTap,SecureInputMonitor,HyperKeyConflictScanner}.swift.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::ptr::{self, NonNull};

use dispatch2::DispatchQueue;
use islandcast_core::hyper_key::{
    ConflictingApp, KNOWN_APPS, KeyboardIdentity, KeyboardTap, PhysicalKey, SECURE_INPUT_SUSPECTS,
    SLOW_TAP_MICROSECONDS, SecureInput, caps_lock_remaps, karabiner_remaps,
};
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFPreferencesCopyKeyList, CFPreferencesCopyValue, CFRetained,
    CFString, CFType, kCFPreferencesCurrentHost, kCFPreferencesCurrentUser,
};
use objc2_core_graphics::{
    CGError, CGEventTapInformation, CGEventTapLocation, CGEventTapOptions, CGEventType,
    CGGetEventTapList,
};
use objc2_foundation::{NSString, NSUserDefaults, ns_string};

use super::hid::{Library, mapping_entries, number};
use super::{SystemEvent, system_event};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: &CFDictionary) -> bool;
    static kAXTrustedCheckOptionPrompt: &'static CFString;
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C-unwind" {
    fn TISCopyCurrentKeyboardInputSource() -> Option<NonNull<CFType>>;
    fn TISCopyCurrentASCIICapableKeyboardInputSource() -> Option<NonNull<CFType>>;
    fn TISCreateInputSourceList(
        properties: *const CFDictionary,
        include_all: u8,
    ) -> Option<NonNull<CFArray<CFType>>>;
    fn TISGetInputSourceProperty(source: &CFType, key: &CFString) -> *const CFType;
    fn TISSelectInputSource(source: &CFType) -> i32;
    static kTISPropertyInputSourceIsASCIICapable: &'static CFString;
    static kTISPropertyInputSourceIsSelectCapable: &'static CFString;
    static kTISPropertyInputSourceCategory: &'static CFString;
    static kTISCategoryKeyboardInputSource: &'static CFString;
    static kTISPropertyInputSourceID: &'static CFString;
    static kTISPropertyInputModeID: &'static CFString;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDCheckAccess(request: u32) -> u32;
    fn IOServiceGetMatchingService(port: u32, matching: *mut c_void) -> u32;
    fn IOServiceMatching(name: *const libc::c_char) -> *mut c_void;
    fn IOServiceOpen(service: u32, task: u32, kind: u32, connect: &mut u32) -> i32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IOServiceClose(connect: u32) -> i32;
    fn IOHIDGetModifierLockState(connect: u32, selector: i32, state: &mut bool) -> i32;
    fn IOHIDSetModifierLockState(connect: u32, selector: i32, state: bool) -> i32;
    fn IORegistryEntryFromPath(port: u32, path: *const libc::c_char) -> u32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: &CFString,
        allocator: *const c_void,
        options: u32,
    ) -> Option<NonNull<CFType>>;
}

unsafe extern "C" {
    static mach_task_self_: u32;
}

pub(super) fn trusted() -> bool {
    // SAFETY: this is a read of the current process grant.
    unsafe { AXIsProcessTrusted() }
}

pub(super) fn ensure_accessibility() {
    // SAFETY: the exported option name is an immutable CFString for the life of the process.
    let key = unsafe { kAXTrustedCheckOptionPrompt };
    let options = CFDictionary::from_slices(&[key], &[CFBoolean::new(true)]);
    // SAFETY: AX reads this dictionary during the call.
    unsafe { AXIsProcessTrustedWithOptions(options.as_ref()) };
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
}

pub(super) fn secure_input() -> bool {
    // SAFETY: this Carbon query takes no pointers and runs on any thread.
    unsafe { IsSecureEventInputEnabled() != 0 }
}

pub(super) fn quartz_input_monitoring_granted() -> bool {
    objc2_core_graphics::CGPreflightListenEventAccess()
}

pub(super) fn input_monitoring_granted() -> bool {
    const LISTEN_EVENT: u32 = 1;
    const GRANTED: u32 = 0;
    // SAFETY: this reads the current grant and never asks for a new one.
    unsafe { IOHIDCheckAccess(LISTEN_EVENT) == GRANTED }
}

pub(super) fn forwarding() -> bool {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .and_then(|app| app.bundleIdentifier())
        .is_some_and(|id| &*id == ns_string!("com.apple.universalcontrol"))
}

pub(super) fn conflicts() -> Vec<ConflictingApp> {
    KNOWN_APPS
        .into_iter()
        .flat_map(|(id, severity)| {
            NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(id))
                .iter()
                .map(move |app| ConflictingApp {
                    name: app
                        .localizedName()
                        .map_or_else(|| id.into(), |name| name.to_string()),
                    severity,
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

pub(super) fn keyboard_taps() -> Vec<KeyboardTap> {
    let mut count = 0;
    // SAFETY: with zero capacity Core Graphics just sets the count.
    if unsafe { CGGetEventTapList(0, ptr::null_mut(), &mut count) } != CGError::Success
        || count == 0
    {
        return Vec::new();
    }
    let empty = CGEventTapInformation {
        eventTapID: 0,
        tapPoint: CGEventTapLocation::HIDEventTap,
        options: CGEventTapOptions::Default,
        eventsOfInterest: 0,
        tappingProcess: 0,
        processBeingTapped: 0,
        enabled: false,
        minUsecLatency: 0.0,
        avgUsecLatency: 0.0,
        maxUsecLatency: 0.0,
    };
    let mut taps = vec![empty; count as usize];
    // SAFETY: taps is writable for exactly count native entries.
    if unsafe { CGGetEventTapList(count, taps.as_mut_ptr(), &mut count) } != CGError::Success {
        return Vec::new();
    }
    let mask = (1 << CGEventType::KeyDown.0) | (1 << CGEventType::FlagsChanged.0);
    let mut latencies: BTreeMap<_, f32> = BTreeMap::new();
    for tap in taps.iter().take(count as usize) {
        if tap.options != CGEventTapOptions::Default
            || tap.eventsOfInterest & mask == 0
            || u32::try_from(tap.tappingProcess) == Ok(std::process::id())
        {
            continue;
        }
        let Some(name) = application(tap.tappingProcess).and_then(|app| app.localizedName()) else {
            continue;
        };
        latencies
            .entry(name.to_string())
            .and_modify(|latency| *latency = latency.max(tap.avgUsecLatency))
            .or_insert(tap.avgUsecLatency);
    }
    let mut taps: Vec<_> = latencies
        .into_iter()
        .map(|(app_name, latency)| KeyboardTap {
            app_name,
            is_slow: latency >= SLOW_TAP_MICROSECONDS,
        })
        .collect();
    taps.sort_by(|first, second| {
        NSString::from_str(&first.app_name)
            .localizedStandardCompare(&NSString::from_str(&second.app_name))
            .into()
    });
    taps
}

pub(super) fn application(pid: i32) -> Option<objc2::rc::Retained<NSRunningApplication>> {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
}

pub(super) fn karabiner_conflict(key: PhysicalKey) -> bool {
    key != PhysicalKey::None
        && std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .and_then(|home| std::fs::read(home.join(".config/karabiner/karabiner.json")).ok())
            .is_some_and(|json| karabiner_remaps(key, &json))
}

pub(super) fn caps_lock_preferences() -> Vec<KeyboardIdentity> {
    let domain = CFString::from_str(".GlobalPreferences");
    // SAFETY: these exported constants are immutable CFStrings.
    let (user, host) = unsafe { (kCFPreferencesCurrentUser, kCFPreferencesCurrentHost) };
    let Some(keys) = CFPreferencesCopyKeyList(&domain, user, host) else {
        return Vec::new();
    };
    // SAFETY: this API returns an array exclusively of CFString preference keys.
    let keys = unsafe { CFRetained::cast_unchecked::<CFArray<CFString>>(keys) };
    let mappings: Vec<_> = keys
        .iter()
        .filter_map(|key| {
            let name = key.to_string();
            if !name.starts_with("com.apple.keyboard.modifiermapping.") {
                return None;
            }
            let value = CFPreferencesCopyValue(&key, &domain, user, host)?;
            Some((name, mapping_entries(&value)))
        })
        .collect();
    caps_lock_remaps(
        mappings
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_slice())),
    )
}

pub(super) fn secure_report() -> Option<SecureInput> {
    if !secure_input() {
        return None;
    }
    let owner = owner_pid().and_then(application);
    let likely_owners: BTreeSet<_> = NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .filter_map(|app| {
            let id = app.bundleIdentifier()?.to_string();
            SECURE_INPUT_SUSPECTS
                .contains(&id.as_str())
                .then(|| app.localizedName().map_or(id, |name| name.to_string()))
        })
        .collect();
    Some(SecureInput {
        owner_is_login_window: owner
            .as_ref()
            .and_then(|app| app.bundleIdentifier())
            .is_some_and(|id| &*id == ns_string!("com.apple.loginwindow")),
        reported_owner: owner
            .and_then(|app| app.localizedName().or_else(|| app.bundleIdentifier()))
            .map(|name| name.to_string()),
        likely_owners: likely_owners.into_iter().collect(),
    })
}

fn owner_pid() -> Option<i32> {
    // SAFETY: IOResources is a terminated registry path; port zero is the default.
    let resources = unsafe { IORegistryEntryFromPath(0, c"IOService:/IOResources".as_ptr()) };
    if resources == 0 {
        return None;
    }
    let key = CFString::from_str("IOConsoleUsers");
    // SAFETY: the service is live, Create returns an owned property, and release consumes the service.
    let property = unsafe {
        let property = IORegistryEntryCreateCFProperty(resources, &key, ptr::null(), 0);
        IOObjectRelease(resources);
        CFRetained::from_raw(property?)
    };
    let sessions = property.downcast_ref::<CFArray>()?;
    // SAFETY: IOConsoleUsers is a CF property list and we verify each member below.
    let sessions: &CFArray<CFType> = unsafe { &*ptr::from_ref(sessions).cast() };
    let uid_key = CFString::from_str("kCGSSessionUserIDKey");
    let pid_key = CFString::from_str("kCGSSessionSecureInputPID");
    // SAFETY: querying the uid takes no arguments.
    let uid = i64::from(unsafe { libc::getuid() });
    sessions.iter().find_map(|session| {
        let session = session.downcast_ref::<CFDictionary>()?;
        // SAFETY: this CF property list holds string keys and CF values.
        let session: &CFDictionary<CFString, CFType> = unsafe { &*ptr::from_ref(session).cast() };
        if number(session.get(&uid_key)?.as_ref())? != uid {
            return None;
        }
        i32::try_from(number(session.get(&pid_key)?.as_ref())?).ok()
    })
}

#[derive(Default)]
pub(super) struct CapsLock(u32);

impl CapsLock {
    fn connect(&mut self) -> u32 {
        if self.0 != 0 {
            return self.0;
        }
        // SAFETY: IOServiceMatching returns the dictionary consumed by the service query.
        unsafe {
            let service =
                IOServiceGetMatchingService(0, IOServiceMatching(c"IOHIDSystem".as_ptr()));
            if service != 0 {
                let mut connection = 0;
                if IOServiceOpen(service, mach_task_self_, 1, &mut connection) == 0 {
                    self.0 = connection;
                }
                IOObjectRelease(service);
            }
        }
        self.0
    }

    pub(super) fn state(&mut self) -> bool {
        let connect = self.connect();
        let mut on = false;
        if connect != 0 {
            // SAFETY: the connection is live and receives the Caps Lock state in a bool.
            unsafe { IOHIDGetModifierLockState(connect, 1, &mut on) };
        }
        on
    }

    pub(super) fn set(&mut self, on: bool) {
        let connect = self.connect();
        if connect != 0 {
            // SAFETY: the connection and Caps Lock selector are valid.
            unsafe { IOHIDSetModifierLockState(connect, 1, on) };
        }
    }
}

impl Drop for CapsLock {
    fn drop(&mut self) {
        if self.0 != 0 {
            // SAFETY: this connection was opened once and is owned by self.
            unsafe { IOServiceClose(self.0) };
        }
    }
}

pub(super) fn switches_input_source() -> bool {
    NSUserDefaults::standardUserDefaults().boolForKey(ns_string!("TISRomanSwitchState"))
}

pub(super) fn switch_input_source() {
    // SAFETY: Copy returns an owned source for the live keyboard.
    let Some(current) =
        (unsafe { TISCopyCurrentKeyboardInputSource().map(|p| CFRetained::from_raw(p)) })
    else {
        return;
    };
    // SAFETY: the TIS property constants are stable CFStrings exported by Carbon.
    let ascii =
        unsafe { tis_bool(&current, kTISPropertyInputSourceIsASCIICapable) }.unwrap_or(false);
    let destination = if ascii {
        non_ascii_source()
    } else {
        // SAFETY: Copy returns an owned source for the current ASCII input source.
        unsafe { TISCopyCurrentASCIICapableKeyboardInputSource().map(|p| CFRetained::from_raw(p)) }
    };
    if let Some(destination) = destination {
        // SAFETY: the retained source can be selected on the main thread.
        unsafe { TISSelectInputSource(&destination) };
    }
}

fn non_ascii_source() -> Option<CFRetained<CFType>> {
    // SAFETY: null filters selects all enabled sources and Create returns the retained array.
    let sources = unsafe { CFRetained::from_raw(TISCreateInputSourceList(ptr::null(), 0)?) };
    let candidates: Vec<_> = sources
        .iter()
        .filter(|source| {
            // SAFETY: Carbon exports these property constants for the process lifetime.
            unsafe {
                tis_property(source, kTISPropertyInputSourceCategory)
                    .and_then(CFType::downcast_ref::<CFString>)
                    .is_some_and(|category| category == kTISCategoryKeyboardInputSource)
                    && tis_bool(source, kTISPropertyInputSourceIsSelectCapable) == Some(true)
                    && tis_bool(source, kTISPropertyInputSourceIsASCIICapable) == Some(false)
            }
        })
        .collect();
    let defaults = NSUserDefaults::standardUserDefaults();
    let history = defaults
        .persistentDomainForName(ns_string!("com.apple.HIToolbox"))
        .and_then(|domain| domain.objectForKey(ns_string!("AppleInputSourceHistory")))
        .and_then(|history| {
            history
                .downcast::<objc2_foundation::NSArray<AnyObject>>()
                .ok()
        });
    if let Some(history) = history {
        for entry in history.iter() {
            let Ok(entry) = entry.downcast::<objc2_foundation::NSDictionary>() else {
                continue;
            };
            let value = |key: &NSString| {
                entry
                    .objectForKey(key.as_ref())
                    .and_then(|v| v.downcast::<NSString>().ok())
                    .map(|s| s.to_string())
            };
            let mode = value(ns_string!("Input Mode"));
            let bundle = value(ns_string!("Bundle ID"));
            if let Some(candidate) = candidates.iter().find(|source| {
                // SAFETY: these TIS keys name string-valued properties.
                unsafe {
                    let Some(id) = tis_string(source, kTISPropertyInputSourceID) else {
                        return false;
                    };
                    mode.as_ref() == Some(&id)
                        || bundle.as_ref() == Some(&id)
                        || mode.as_ref().is_some_and(|mode| {
                            tis_string(source, kTISPropertyInputModeID).as_ref() == Some(mode)
                        })
                }
            }) {
                return Some(candidate.clone());
            }
        }
    }
    candidates.into_iter().next()
}

fn tis_property<'a>(source: &'a CFType, key: &CFString) -> Option<&'a CFType> {
    // SAFETY: the Get result is borrowed from the retained input source.
    unsafe { TISGetInputSourceProperty(source, key).as_ref() }
}

fn tis_string(source: &CFType, key: &CFString) -> Option<String> {
    Some(
        tis_property(source, key)?
            .downcast_ref::<CFString>()?
            .to_string(),
    )
}

fn tis_bool(source: &CFType, key: &CFString) -> Option<bool> {
    Some(
        tis_property(source, key)?
            .downcast_ref::<CFBoolean>()?
            .value(),
    )
}

type NotifyCallback = unsafe extern "C" fn(u32, *mut c_void, isize, *mut c_void);
type Register = unsafe extern "C" fn(NotifyCallback, u32, *mut c_void) -> i32;

pub(super) struct SecureObserver {
    _library: Library,
    remove: Register,
}

impl SecureObserver {
    pub(super) fn start() -> Option<Self> {
        let library =
            Library::open(c"/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight")?;
        let register = library.symbol(c"SLSRegisterNotifyProc")?;
        let remove = library.symbol(c"SLSRemoveNotifyProc")?;
        // SAFETY: the SPI functions both have the Register signature and the handle is retained.
        let (register, remove): (Register, Register) = unsafe {
            (
                std::mem::transmute::<NonNull<c_void>, Register>(register),
                std::mem::transmute::<NonNull<c_void>, Register>(remove),
            )
        };
        for kind in [752, 753] {
            // SAFETY: the callback borrows no context and queues its work on the main thread.
            unsafe { register(secure_changed, kind, ptr::null_mut()) };
        }
        Some(Self {
            _library: library,
            remove,
        })
    }
}

impl Drop for SecureObserver {
    fn drop(&mut self) {
        for kind in [752, 753] {
            // SAFETY: remove the callback before releasing the library handle.
            unsafe { (self.remove)(secure_changed, kind, ptr::null_mut()) };
        }
    }
}

unsafe extern "C" fn secure_changed(_: u32, _: *mut c_void, _: isize, _: *mut c_void) {
    DispatchQueue::main().exec_async(|| system_event(SystemEvent::SecureInputChanged));
}

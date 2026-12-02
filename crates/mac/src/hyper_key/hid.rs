// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Platform/HIDEventSystem.swift.

use std::ffi::{CStr, c_void};
use std::ptr::{self, NonNull};

use dispatch2::DispatchQueue;
use islandcast_core::hyper_key::{DESTINATION_KEY, Mapping, SOURCE_KEY};
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType};

type ServiceCallback = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut CFType);
type Create = unsafe extern "C" fn(*const c_void) -> Option<NonNull<CFType>>;
type Services = unsafe extern "C" fn(&CFType) -> Option<NonNull<CFArray<CFType>>>;
type Conforms = unsafe extern "C" fn(&CFType, u32, u32) -> u32;
type Property = unsafe extern "C" fn(&CFType, &CFString) -> Option<NonNull<CFType>>;
type RegistryId = unsafe extern "C" fn(&CFType) -> *const CFType;
type Set = unsafe extern "C" fn(&CFType, &CFString, &CFType) -> bool;
type Register = unsafe extern "C" fn(&CFType, ServiceCallback, *mut c_void, *mut c_void);
type Scheduling = unsafe extern "C" fn(&CFType, &DispatchQueue);

struct Functions {
    _library: Library,
    create: Create,
    services: Services,
    conforms: Conforms,
    property: Property,
    registry_id: RegistryId,
    set: Set,
    register: Register,
    schedule: Scheduling,
    unschedule: Scheduling,
}

pub(super) struct Library(NonNull<c_void>);

impl Library {
    pub(super) fn open(path: &CStr) -> Option<Self> {
        // SAFETY: the C string is terminated and the returned handle is owned here.
        NonNull::new(unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_LAZY) }).map(Self)
    }

    /// The caller must cast the address to the symbol's exact native function signature.
    pub(super) fn symbol(&self, name: &CStr) -> Option<NonNull<c_void>> {
        // SAFETY: the live handle and a terminated symbol name are valid for dlsym.
        NonNull::new(unsafe { libc::dlsym(self.0.as_ptr(), name.as_ptr()) })
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: this handle is closed once, after the client and registrations are gone.
        unsafe { libc::dlclose(self.0.as_ptr()) };
    }
}

impl Functions {
    fn load() -> Option<Self> {
        let library = Library::open(c"/System/Library/Frameworks/IOKit.framework/IOKit")?;
        macro_rules! function {
            ($name:literal, $signature:ty) => {{
                let address = library.symbol($name)?;
                // SAFETY: each destination uses the matching IOKit SPI signature.
                unsafe { std::mem::transmute::<NonNull<c_void>, $signature>(address) }
            }};
        }
        Some(Self {
            create: function!(c"IOHIDEventSystemClientCreateSimpleClient", Create),
            services: function!(c"IOHIDEventSystemClientCopyServices", Services),
            conforms: function!(c"IOHIDServiceClientConformsTo", Conforms),
            property: function!(c"IOHIDServiceClientCopyProperty", Property),
            registry_id: function!(c"IOHIDServiceClientGetRegistryID", RegistryId),
            set: function!(c"IOHIDServiceClientSetProperty", Set),
            register: function!(
                c"IOHIDEventSystemClientRegisterDeviceMatchingCallback",
                Register
            ),
            schedule: function!(
                c"IOHIDEventSystemClientScheduleWithDispatchQueue",
                Scheduling
            ),
            unschedule: function!(
                c"IOHIDEventSystemClientUnscheduleFromDispatchQueue",
                Scheduling
            ),
            _library: library,
        })
    }
}

#[derive(Clone, Debug)]
pub(super) struct Keyboard {
    pub(super) id: u64,
    pub(super) name: String,
    pub(super) vendor: i64,
    pub(super) product: i64,
}

pub(super) struct HidSystem {
    client: CFRetained<CFType>,
    functions: Box<Functions>,
    observing: bool,
    registered: bool,
}

impl HidSystem {
    pub(super) fn new() -> Option<Self> {
        let functions = Box::new(Functions::load()?);
        // SAFETY: null selects the default allocator; Create returns a retained object.
        let client = unsafe { CFRetained::from_raw((functions.create)(ptr::null())?) };
        Some(Self {
            client,
            functions,
            observing: false,
            registered: false,
        })
    }

    pub(super) fn set_observing(&mut self, observing: bool) {
        if self.observing == observing {
            return;
        }
        // SAFETY: the callback context stays live until unscheduling on the main queue.
        unsafe {
            if observing {
                if !self.registered {
                    (self.functions.register)(
                        &self.client,
                        keyboard_matched,
                        ptr::from_ref(&*self.functions).cast_mut().cast(),
                        ptr::null_mut(),
                    );
                    self.registered = true;
                }
                (self.functions.schedule)(&self.client, DispatchQueue::main());
            } else {
                (self.functions.unschedule)(&self.client, DispatchQueue::main());
            }
        }
        self.observing = observing;
    }

    #[cfg(test)]
    pub(super) fn is_observing(&self) -> bool {
        self.observing
    }

    fn services(&self) -> Option<CFRetained<CFArray<CFType>>> {
        // SAFETY: Copy returns a retained CFArray of service objects.
        unsafe { (self.functions.services)(&self.client).map(|p| CFRetained::from_raw(p)) }
    }

    fn id(&self, service: &CFType) -> Option<u64> {
        // SAFETY: the service is borrowed and keeps its Get result alive.
        let id = unsafe { (self.functions.registry_id)(service).as_ref()? };
        u64::try_from(number(id)?).ok()
    }

    pub(super) fn keyboards(&self) -> Vec<Keyboard> {
        let Some(services) = self.services() else {
            return Vec::new();
        };
        services
            .iter()
            .filter_map(|service| {
                // SAFETY: the service is live and these are the Generic Desktop keyboard usages.
                if unsafe { (self.functions.conforms)(&service, 1, 6) } == 0 {
                    return None;
                }
                Some(Keyboard {
                    id: self.id(&service)?,
                    name: self
                        .property(&service, "Product")
                        .and_then(|value| value.downcast_ref::<CFString>().map(ToString::to_string))
                        .unwrap_or_else(|| "Keyboard".into()),
                    vendor: self
                        .property(&service, "VendorID")
                        .and_then(|value| number(&value))
                        .unwrap_or_default(),
                    product: self
                        .property(&service, "ProductID")
                        .and_then(|value| number(&value))
                        .unwrap_or_default(),
                })
            })
            .collect()
    }

    fn service(&self, id: u64) -> Option<CFRetained<CFType>> {
        self.services()?
            .iter()
            .find(|service| self.id(service) == Some(id))
    }

    fn property(&self, service: &CFType, key: &str) -> Option<CFRetained<CFType>> {
        // SAFETY: Copy returns a retained property. Callers verify the property's type.
        unsafe {
            (self.functions.property)(service, &CFString::from_str(key))
                .map(|p| CFRetained::from_raw(p))
        }
    }

    pub(super) fn mappings(&self, keyboard: &Keyboard) -> Vec<Mapping> {
        self.service(keyboard.id)
            .and_then(|service| self.property(&service, "UserKeyMapping"))
            .map_or_else(Vec::new, |value| mapping_entries(&value))
    }

    pub(super) fn set_mappings(&self, keyboard: &Keyboard, mappings: &[Mapping]) -> bool {
        let Some(service) = self.service(keyboard.id) else {
            return false;
        };
        let source_key = CFString::from_str(SOURCE_KEY);
        let destination_key = CFString::from_str(DESTINATION_KEY);
        let entries: Vec<_> = mappings
            .iter()
            .filter_map(|map| {
                let source = CFNumber::new_i64(i64::try_from(map.source).ok()?);
                let destination = CFNumber::new_i64(i64::try_from(map.destination).ok()?);
                Some(CFDictionary::from_slices(
                    &[&*source_key, &*destination_key],
                    &[&*source, &*destination],
                ))
            })
            .collect();
        if entries.len() != mappings.len() {
            return false;
        }
        let entries: Vec<&CFType> = entries.iter().map(|entry| (**entry).as_ref()).collect();
        let value = CFArray::from_objects(&entries);
        // SAFETY: service and property values are live through the call, which retains as needed.
        unsafe {
            (self.functions.set)(
                &service,
                &CFString::from_str("UserKeyMapping"),
                value.as_ref(),
            )
        }
    }
}

impl Drop for HidSystem {
    fn drop(&mut self) {
        self.set_observing(false);
    }
}

unsafe extern "C" fn keyboard_matched(context: *mut c_void, _: *mut c_void, service: *mut CFType) {
    // SAFETY: IOKit delivers this callback on the main queue while the client and context
    // are live. The registry ID is borrowed from the matching service during this callback.
    let id = unsafe {
        let (Some(functions), Some(service)) =
            (context.cast::<Functions>().as_ref(), service.as_ref())
        else {
            return;
        };
        if (functions.conforms)(service, 1, 6) == 0 {
            return;
        }
        let Some(id) = (functions.registry_id)(service)
            .as_ref()
            .and_then(number)
            .and_then(|id| u64::try_from(id).ok())
        else {
            return;
        };
        id
    };
    // Defer until IOKit has published the service, and until any in-progress apply returned.
    DispatchQueue::main()
        .exec_async(move || super::system_event(super::SystemEvent::KeyboardConnected(id)));
}

pub(super) fn number(value: &CFType) -> Option<i64> {
    value.downcast_ref::<CFNumber>()?.as_i64()
}

pub(super) fn mapping_entries(value: &CFType) -> Vec<Mapping> {
    let Some(array) = value.downcast_ref::<CFArray>() else {
        return Vec::new();
    };
    let source_key = CFString::from_str(SOURCE_KEY);
    let destination_key = CFString::from_str(DESTINATION_KEY);
    // SAFETY: these are Core Foundation property-list containers. We downcast each entry.
    let array: &CFArray<CFType> = unsafe { &*ptr::from_ref(array).cast() };
    array
        .iter()
        .filter_map(|entry| {
            let dictionary = entry.downcast_ref::<CFDictionary>()?;
            // SAFETY: property-list dictionaries have CF string keys and CF object values.
            let dictionary: &CFDictionary<CFString, CFType> =
                unsafe { &*ptr::from_ref(dictionary).cast() };
            Some(Mapping {
                source: u64::try_from(number(dictionary.get(&source_key)?.as_ref())?).ok()?,
                destination: u64::try_from(number(dictionary.get(&destination_key)?.as_ref())?)
                    .ok()?,
            })
        })
        .collect()
}

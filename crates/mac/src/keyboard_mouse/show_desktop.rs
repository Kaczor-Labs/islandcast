//! Show Desktop with F3: the tap handler and the Dock call behind it.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use islandcast_core::keyboard_mouse::show_desktop as policy;
use islandcast_core::keyboard_mouse::{EventFlags, Feature, tap_policy};
use objc2_core_foundation::CFString;
use objc2_core_graphics::{CGEvent, CGEventField, CGEventType};
use objc2_foundation::{NSString, NSUserDefaults};

use super::context::Context;
use super::system::{self, Observation, Observe};
use super::tap::{Handler, Id, MainQueue, Tap, Verdict};

/// The system side of F3, injected so a test can fake it.
pub(super) struct ShowDesktopSystem {
    pub(super) standard_function_keys: Box<dyn Fn() -> bool + Send + Sync>,
    /// Where System Settings announces a flipped F-key mode.
    pub(super) observe_function_keys: Observe,
    /// The Dock toggles: a second call brings the windows back.
    pub(super) toggle_desktop: Box<dyn Fn() + Send + Sync>,
}

impl ShowDesktopSystem {
    pub(super) fn live() -> Self {
        Self {
            standard_function_keys: Box::new(|| {
                NSUserDefaults::standardUserDefaults().boolForKey(&NSString::from_str(
                    policy::STANDARD_FUNCTION_KEYS_DEFAULTS_KEY,
                ))
            }),
            observe_function_keys: Box::new(|callback| {
                system::observe_distributed(
                    &NSString::from_str(policy::STANDARD_FUNCTION_KEYS_CHANGED),
                    callback,
                )
            }),
            toggle_desktop: Box::new(|| {
                if let Some(send) = dock_notification() {
                    let name = CFString::from_static_str("com.apple.showdesktop.awake");
                    // SAFETY: the Dock's entry point takes a string it does not keep and a flag.
                    unsafe { send(&name, 0) };
                }
            }),
        }
    }
}

type DockNotification = unsafe extern "C" fn(&CFString, c_int) -> c_int;

const RTLD_LAZY: c_int = 1;
const APPLICATION_SERVICES: &CStr =
    c"/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices";

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

/// The Dock's own entry point, looked up at run time; `ApplicationServices` stays loaded with
/// `AppKit`, so the handle is never closed.
fn dock_notification() -> Option<DockNotification> {
    static SYMBOL: OnceLock<Option<DockNotification>> = OnceLock::new();
    *SYMBOL.get_or_init(|| {
        // SAFETY: both strings are NUL-terminated and the handle is checked before use.
        let symbol = unsafe {
            let handle = dlopen(APPLICATION_SERVICES.as_ptr(), RTLD_LAZY);
            if handle.is_null() {
                return None;
            }
            dlsym(handle, c"CoreDockSendNotification".as_ptr())
        };
        if symbol.is_null() {
            return None;
        }
        // SAFETY: the symbol is a C function taking a CFString and an int and returning an int.
        Some(unsafe { std::mem::transmute::<*mut c_void, DockNotification>(symbol) })
    })
}

/// Whether the Dock's Show Desktop entry point is there to call.
pub(super) fn is_available() -> bool {
    dock_notification().is_some()
}

struct Inner {
    system: ShowDesktopSystem,
    standard_function_keys: Arc<AtomicBool>,
    generation: AtomicU64,
    main: MainQueue,
}

impl Inner {
    fn refresh_standard_function_keys(&self) {
        self.standard_function_keys
            .store((self.system.standard_function_keys)(), Ordering::Relaxed);
    }

    fn toggle_desktop(&self, generation: u64) {
        if generation == self.generation.load(Ordering::Acquire) {
            (self.system.toggle_desktop)();
        }
    }
}

pub(super) struct ShowDesktop {
    inner: Arc<Inner>,
    context: Context,
    subscription: Option<Id>,
    observer: Option<Observation>,
}

impl ShowDesktop {
    pub(super) fn new(context: Context, system: ShowDesktopSystem, main: MainQueue) -> Self {
        Self {
            inner: Arc::new(Inner {
                system,
                standard_function_keys: Arc::default(),
                generation: AtomicU64::new(0),
                main,
            }),
            context,
            subscription: None,
            observer: None,
        }
    }

    pub(super) fn start(&mut self) {
        if self.subscription.is_some() {
            return;
        }
        let inner = &self.inner;
        inner.refresh_standard_function_keys();
        self.observer = Some((inner.system.observe_function_keys)({
            let weak = Arc::downgrade(inner);
            Arc::new(move || {
                if let Some(inner) = weak.upgrade() {
                    inner.refresh_standard_function_keys();
                }
            })
        }));
        let generation = inner.generation.load(Ordering::Acquire);
        let handler = {
            let standard_function_keys = inner.standard_function_keys.clone();
            let (weak, main) = (Arc::downgrade(inner), inner.main.clone());
            move |_: CGEventType, event: &CGEvent| {
                let field = |field| CGEvent::integer_value_field(Some(event), field);
                if !policy::acts(
                    field(CGEventField::KeyboardEventKeycode),
                    EventFlags(CGEvent::flags(Some(event)).0),
                    standard_function_keys.load(Ordering::Relaxed),
                ) {
                    return Verdict::Pass;
                }
                if field(CGEventField::KeyboardEventAutorepeat) != 0 {
                    return Verdict::Swallow;
                }
                let weak = weak.clone();
                main(Box::new(move || {
                    if let Some(inner) = weak.upgrade() {
                        inner.toggle_desktop(generation);
                    }
                }));
                Verdict::Swallow
            }
        };
        self.subscription = Some(self.context.subscribe(Tap {
            feature: Feature::ShowDesktop,
            mask: tap_policy::mask(CGEventType::KeyDown.0),
            skips_synthetic: true,
            handler: Handler::Synchronous(Arc::new(handler)),
            reset: None,
        }));
    }

    pub(super) fn stop(&mut self) {
        self.inner.generation.fetch_add(1, Ordering::AcqRel);
        self.observer = None;
        if let Some(subscription) = self.subscription.take() {
            self.context.unsubscribe(subscription);
        }
    }
}

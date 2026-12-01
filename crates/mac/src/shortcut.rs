//! Carbon's registered hot keys, delivered by the application's event loop.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::{c_ulong, c_void};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{NonNull, from_mut, null_mut};
use std::rc::Rc;

use block2::RcBlock;
use islandcast_core::chord::{Chord, Modifiers};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags};

const KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const HOT_KEY_PRESSED: u32 = 5;
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const HOT_KEY_ID_TYPE: u32 = u32::from_be_bytes(*b"hkid");
const NOT_HANDLED: i32 = -9874;
const LAUNCHER: HotKeyId = HotKeyId {
    signature: u32::from_be_bytes(*b"IsCt"),
    id: 1,
};

thread_local! {
    static FEATURE_CALLBACKS: RefCell<BTreeMap<u32, Rc<dyn Fn()>>> = const { RefCell::new(BTreeMap::new()) };
    static NEXT_FEATURE_ID: Cell<u32> = const { Cell::new(2) };
    static CALLBACK: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    static HANDLER_INSTALLED: Cell<bool> = const { Cell::new(false) };
    static REGISTERED: Cell<Option<NonNull<c_void>>> = const { Cell::new(None) };
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventType {
    class: u32,
    kind: u32,
}

type EventHandler = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        callback: EventHandler,
        count: c_ulong,
        events: *const EventType,
        data: *mut c_void,
        handler: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(hotkey: NonNull<c_void>) -> i32;
    fn RegisterEventHotKey(
        key: u32,
        modifiers: u32,
        id: HotKeyId,
        target: *mut c_void,
        options: u32,
        hot_key: *mut *mut c_void,
    ) -> i32;
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        desired_type: u32,
        actual_type: *mut u32,
        capacity: c_ulong,
        actual_size: *mut c_ulong,
        value: *mut c_void,
    ) -> i32;
}

/// A failed macOS shortcut registration, with its native status code.
#[derive(Debug)]
pub struct ShortcutError {
    operation: &'static str,
    status: i32,
}

impl fmt::Display for ShortcutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} failed with status {}", self.operation, self.status)
    }
}

impl std::error::Error for ShortcutError {}

/// Sets what the launcher's shortcut does and installs the handler that hears it, once, on the
/// main thread. No shortcut is registered until [`set_launcher_shortcut`] names one.
///
/// # Errors
/// Returns the native status if the handler cannot be installed.
///
/// # Panics
/// Panics if called off the main thread.
pub fn on_launcher_shortcut(callback: impl Fn() + 'static) -> Result<(), ShortcutError> {
    crate::main_thread();
    CALLBACK.with(|slot| slot.replace(Some(Rc::new(callback))));
    install_handler()
}

fn install_handler() -> Result<(), ShortcutError> {
    if HANDLER_INSTALLED.get() {
        return Ok(());
    }
    let event = EventType {
        class: KEYBOARD,
        kind: HOT_KEY_PRESSED,
    };
    let mut handler = null_mut();
    // SAFETY: Carbon is called on the main thread. It copies the event spec, and the output
    // slot lives through the call. The handler reads a thread-local callback.
    let status = unsafe {
        InstallEventHandler(
            GetApplicationEventTarget(),
            hot_key_pressed,
            1,
            &event,
            null_mut(),
            &mut handler,
        )
    };
    if status != 0 {
        return Err(ShortcutError {
            operation: "InstallEventHandler",
            status,
        });
    }
    HANDLER_INSTALLED.set(true);
    Ok(())
}

/// Makes `chord` the launcher's shortcut, in place of the one registered before; `None` leaves
/// the launcher without a shortcut. When the new chord cannot be registered, none is.
///
/// # Errors
/// Returns the native status if macOS refuses the chord, as it does for one another
/// application already holds.
///
/// # Panics
/// Panics if called off the main thread.
pub fn set_launcher_shortcut(chord: Option<Chord>) -> Result<(), ShortcutError> {
    crate::main_thread();
    if let Some(registered) = REGISTERED.take() {
        // SAFETY: the reference came from `RegisterEventHotKey` and is released exactly once.
        unsafe { UnregisterEventHotKey(registered) };
    }
    let Some(chord) = chord else { return Ok(()) };
    let mut hot_key = null_mut();
    // SAFETY: Carbon is called on the main thread and the output slot lives through the call.
    let status = unsafe {
        RegisterEventHotKey(
            u32::from(chord.key_code),
            chord.modifiers.carbon(),
            LAUNCHER,
            GetApplicationEventTarget(),
            0,
            &mut hot_key,
        )
    };
    if status != 0 {
        return Err(ShortcutError {
            operation: "RegisterEventHotKey",
            status,
        });
    }
    REGISTERED.set(NonNull::new(hot_key));
    Ok(())
}

/// A registered feature shortcut. Dropping it releases its chord on the main thread.
pub struct FeatureShortcut {
    id: u32,
    registration: NonNull<c_void>,
    _main_thread: std::marker::PhantomData<Rc<()>>,
}

impl FeatureShortcut {
    /// Registers one chord with the app's Carbon handler.
    ///
    /// # Errors
    /// Returns macOS's status if registration fails.
    pub fn register(chord: Chord, callback: impl Fn() + 'static) -> Result<Self, ShortcutError> {
        crate::main_thread();
        install_handler()?;
        let id = NEXT_FEATURE_ID.get();
        let Some(next) = id.checked_add(1) else {
            return Err(ShortcutError {
                operation: "Allocate hot key ID",
                status: NOT_HANDLED,
            });
        };
        let mut hot_key = null_mut();
        // SAFETY: Carbon runs on the main thread and hot_key is a valid output slot.
        let status = unsafe {
            RegisterEventHotKey(
                u32::from(chord.key_code),
                chord.modifiers.carbon(),
                HotKeyId {
                    signature: LAUNCHER.signature,
                    id,
                },
                GetApplicationEventTarget(),
                0,
                &mut hot_key,
            )
        };
        let Some(registration) = NonNull::new(hot_key).filter(|_| status == 0) else {
            return Err(ShortcutError {
                operation: "RegisterEventHotKey",
                status,
            });
        };
        NEXT_FEATURE_ID.set(next);
        FEATURE_CALLBACKS.with_borrow_mut(|callbacks| callbacks.insert(id, Rc::new(callback)));
        Ok(Self {
            id,
            registration,
            _main_thread: std::marker::PhantomData,
        })
    }
}

impl Drop for FeatureShortcut {
    fn drop(&mut self) {
        FEATURE_CALLBACKS.with_borrow_mut(|callbacks| callbacks.remove(&self.id));
        // SAFETY: this main-thread-only token owns one live Carbon registration.
        unsafe { UnregisterEventHotKey(self.registration) };
    }
}

/// Hears every key pressed in Islandcast's own windows while a shortcut is being recorded.
/// Dropping it stops the listening.
pub struct KeyCapture(Retained<AnyObject>);

impl KeyCapture {
    /// `on_key` is given each key-down as a chord and says whether it took the key; a key it
    /// took goes no further. `None` if macOS installs no monitor.
    ///
    /// The Globe key is not reported as a modifier: function keys carry the same flag, and
    /// telling the two apart needs the modifier events Islandcast does not watch.
    ///
    /// # Panics
    /// Panics if called off the main thread.
    pub fn start(on_key: impl Fn(Chord) -> bool + 'static) -> Option<Self> {
        crate::main_thread();
        let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: AppKit hands the monitor a live event for the length of the call.
            let (key_code, flags) = unsafe {
                let event = event.as_ref();
                (event.keyCode(), event.modifierFlags())
            };
            let chord = Chord {
                key_code,
                modifiers: Modifiers {
                    command: flags.contains(NSEventModifierFlags::Command),
                    option: flags.contains(NSEventModifierFlags::Option),
                    control: flags.contains(NSEventModifierFlags::Control),
                    shift: flags.contains(NSEventModifierFlags::Shift),
                    function: false,
                },
            };
            if on_key(chord) {
                null_mut()
            } else {
                event.as_ptr()
            }
        });
        // SAFETY: the block returns the event it was given or null, and AppKit calls it on the
        // main thread, where it was made.
        let monitor = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block)
        };
        monitor.map(Self)
    }
}

impl Drop for KeyCapture {
    fn drop(&mut self) {
        // SAFETY: the token came from NSEvent and is removed exactly once, on the main thread.
        unsafe { NSEvent::removeMonitor(&self.0) };
    }
}

unsafe extern "C" fn hot_key_pressed(_: *mut c_void, event: *mut c_void, _: *mut c_void) -> i32 {
    let mut id = HotKeyId {
        signature: 0,
        id: 0,
    };
    // SAFETY: Carbon supplies a live event and the writable slot matches the SDK's EventHotKeyID.
    let status = unsafe {
        GetEventParameter(
            event,
            DIRECT_OBJECT,
            HOT_KEY_ID_TYPE,
            null_mut(),
            size_of::<HotKeyId>() as c_ulong,
            null_mut(),
            from_mut(&mut id).cast(),
        )
    };
    if status != 0 || id.signature != LAUNCHER.signature {
        return NOT_HANDLED;
    }
    let callback = if id == LAUNCHER {
        CALLBACK.with_borrow(Clone::clone)
    } else {
        FEATURE_CALLBACKS.with_borrow(|callbacks| callbacks.get(&id.id).cloned())
    };
    let Some(callback) = callback else {
        return NOT_HANDLED;
    };
    if catch_unwind(AssertUnwindSafe(|| callback())).is_err() {
        return NOT_HANDLED;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" {
        fn CreateEvent(
            allocator: *mut c_void,
            class: u32,
            kind: u32,
            time: f64,
            attributes: u32,
            event: *mut *mut c_void,
        ) -> i32;
        fn SetEventParameter(
            event: *mut c_void,
            name: u32,
            ty: u32,
            size: usize,
            value: *const c_void,
        ) -> i32;
        fn ReleaseEvent(event: *mut c_void);
    }

    fn handle(id: HotKeyId) -> i32 {
        let mut event = null_mut();
        // SAFETY: Create and release a local Carbon event without posting it. Carbon copies the ID.
        unsafe {
            assert_eq!(
                CreateEvent(null_mut(), KEYBOARD, HOT_KEY_PRESSED, 0., 0, &mut event),
                0
            );
            let status = SetEventParameter(
                event,
                DIRECT_OBJECT,
                HOT_KEY_ID_TYPE,
                size_of::<HotKeyId>(),
                std::ptr::from_ref(&id).cast(),
            );
            let handled = hot_key_pressed(null_mut(), event, null_mut());
            ReleaseEvent(event);
            assert_eq!(status, 0, "set the registered shortcut's ID");
            handled
        }
    }

    #[test]
    fn only_the_registered_hot_key_dispatches_the_callback() {
        let calls = Rc::new(Cell::new(0));
        let record = calls.clone();
        CALLBACK.with(|slot| slot.replace(Some(Rc::new(move || record.set(record.get() + 1)))));
        assert_eq!(handle(HotKeyId { id: 2, ..LAUNCHER }), NOT_HANDLED);
        assert_eq!(calls.get(), 0);
        assert_eq!(handle(LAUNCHER), 0);
        assert_eq!(calls.get(), 1);
        CALLBACK.with(|slot| slot.take());
    }
}

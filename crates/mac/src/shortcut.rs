//! Carbon's registered hot keys, delivered by the application's event loop.

use std::cell::RefCell;
use std::ffi::{c_ulong, c_void};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{NonNull, from_mut, null_mut};
use std::rc::Rc;

const SPACE: u32 = 0x31; // kVK_Space
const HYPER: u32 = (1 << 8) | (1 << 9) | (1 << 11) | (1 << 12); // Cmd, Shift, Option, Control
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
    static CALLBACK: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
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
    fn RemoveEventHandler(handler: NonNull<c_void>) -> i32;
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

/// Registers Hyper-Space once on the main thread, for the process lifetime.
///
/// # Errors
/// Returns the native status if the handler or shortcut cannot be registered.
///
/// # Panics
/// Panics if called off the main thread.
pub fn register_launcher_shortcut(callback: impl Fn() + 'static) -> Result<(), ShortcutError> {
    crate::main_thread();
    let event = EventType {
        class: KEYBOARD,
        kind: HOT_KEY_PRESSED,
    };
    let mut handler = null_mut();
    let mut hot_key = null_mut();
    // SAFETY: All Carbon calls run on the main thread. Carbon copies the event spec, and the
    // output slots live through each call. The handler uses a thread-local callback.
    unsafe {
        let target = GetApplicationEventTarget();
        let status =
            InstallEventHandler(target, hot_key_pressed, 1, &event, null_mut(), &mut handler);
        if status != 0 {
            return Err(ShortcutError {
                operation: "InstallEventHandler",
                status,
            });
        }
        let status = RegisterEventHotKey(SPACE, HYPER, LAUNCHER, target, 0, &mut hot_key);
        if status != 0 {
            if let Some(handler) = NonNull::new(handler) {
                RemoveEventHandler(handler);
            }
            return Err(ShortcutError {
                operation: "RegisterEventHotKey",
                status,
            });
        }
    }
    CALLBACK.with(|slot| slot.replace(Some(Rc::new(callback))));
    Ok(())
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
    if status != 0 || id != LAUNCHER {
        return NOT_HANDLED;
    }
    let callback = CALLBACK.with(|slot| slot.borrow().clone());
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
    use std::cell::Cell;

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

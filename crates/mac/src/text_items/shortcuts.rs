// Ported from Tinycast, Tinycast/Features/HotKeys/Service/HotKeyCenter.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::ffi::{c_ulong, c_void};
use std::fmt;
use std::mem;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use islandcast_core::text_items::quicklinks::Shortcut;
use objc2::MainThreadMarker;

const SIGNATURE: u32 = u32::from_be_bytes(*b"ISQL");
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const HOTKEY_ID_TYPE: u32 = u32::from_be_bytes(*b"hkid");
const NOT_HANDLED: i32 = -9874;
static KEY_PRESSED: EventType = EventType {
    class: u32::from_be_bytes(*b"keyb"),
    kind: 5,
};

static NEXT_ID: AtomicU32 = AtomicU32::new(0);

#[repr(C)]
struct EventType {
    class: u32,
    kind: u32,
}

#[derive(Clone, Copy, Eq, PartialEq)]
#[repr(C)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

type EventHandler = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetEventDispatcherTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: EventHandler,
        count: c_ulong,
        types: *const EventType,
        context: *mut c_void,
        reference: *mut *mut c_void,
    ) -> i32;
    fn RemoveEventHandler(reference: NonNull<c_void>) -> i32;
    fn RegisterEventHotKey(
        key_code: u32,
        modifiers: u32,
        id: HotKeyId,
        target: *mut c_void,
        options: u32,
        reference: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(reference: NonNull<c_void>) -> i32;
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        kind: u32,
        actual_type: *mut u32,
        size: c_ulong,
        actual_size: *mut c_ulong,
        out: *mut c_void,
    ) -> i32;
}

struct Callback {
    id: HotKeyId,
    press: Option<Rc<dyn Fn()>>,
}

/// An OS registration that delivers presses on the main thread until dropped.
pub struct ShortcutRegistration {
    handler: NonNull<c_void>,
    binding: NonNull<c_void>,
    context: Option<Box<Callback>>,
    _main_thread: MainThreadMarker,
}

impl fmt::Debug for ShortcutRegistration {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ShortcutRegistration")
            .finish_non_exhaustive()
    }
}

/// Why a quicklink shortcut could not be registered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShortcutError {
    /// Registration requires the main thread and an available event dispatcher.
    Unavailable,
    /// Carbon returned a registration error, such as a reservation conflict.
    Registration(i32),
}

impl fmt::Display for ShortcutError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => {
                formatter.write_str("the keyboard shortcut dispatcher is unavailable")
            }
            Self::Registration(status) => write!(
                formatter,
                "could not register the keyboard shortcut ({status})"
            ),
        }
    }
}

impl std::error::Error for ShortcutError {}

impl ShortcutRegistration {
    /// Register one eligible shortcut using the system event dispatcher.
    pub fn register(shortcut: Shortcut, press: impl Fn() + 'static) -> Result<Self, ShortcutError> {
        let main_thread = MainThreadMarker::new().ok_or(ShortcutError::Unavailable)?;
        // SAFETY: the application event dispatcher is queried on the main thread.
        let target = NonNull::new(unsafe { GetEventDispatcherTarget() })
            .ok_or(ShortcutError::Unavailable)?;
        let id = NEXT_ID
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .map_err(|_| ShortcutError::Unavailable)?;
        let id = HotKeyId {
            signature: SIGNATURE,
            id,
        };
        let mut binding = ptr::null_mut();
        // SAFETY: target is the live dispatcher and binding is an initialized mutable output.
        let status = unsafe {
            RegisterEventHotKey(
                shortcut.key_code.into(),
                carbon_modifiers(shortcut),
                id,
                target.as_ptr(),
                0,
                &raw mut binding,
            )
        };
        let binding = registration(status, binding)?;
        let mut context = Box::new(Callback {
            id,
            press: Some(Rc::new(press)),
        });
        let mut handler = ptr::null_mut();
        // SAFETY: context remains boxed while the callback is installed on the main thread.
        let status = unsafe {
            InstallEventHandler(
                target.as_ptr(),
                on_press,
                1,
                &raw const KEY_PRESSED,
                ptr::from_mut(&mut *context).cast(),
                &raw mut handler,
            )
        };
        match registration(status, handler) {
            Ok(handler) => Ok(Self {
                handler,
                binding,
                context: Some(context),
                _main_thread: main_thread,
            }),
            Err(error) => {
                // SAFETY: binding is the live registration returned above.
                unsafe { UnregisterEventHotKey(binding) };
                Err(error)
            }
        }
    }
}

impl Drop for ShortcutRegistration {
    fn drop(&mut self) {
        let press = self
            .context
            .as_mut()
            .and_then(|context| context.press.take());
        // SAFETY: both handles came from Carbon and remain valid on this main thread.
        let removed = unsafe {
            UnregisterEventHotKey(self.binding);
            RemoveEventHandler(self.handler)
        };
        if removed != 0
            && let Some(context) = self.context.take()
        {
            // Carbon may still hold the pointer. The leaked context cannot invoke the handler.
            Box::leak(context);
        }
        drop(press);
    }
}

fn registration(status: i32, reference: *mut c_void) -> Result<NonNull<c_void>, ShortcutError> {
    if status != 0 {
        return Err(ShortcutError::Registration(status));
    }
    NonNull::new(reference).ok_or(ShortcutError::Unavailable)
}

fn carbon_modifiers(shortcut: Shortcut) -> u32 {
    (u32::from(shortcut.command) << 8)
        | (u32::from(shortcut.shift) << 9)
        | (u32::from(shortcut.option) << 11)
        | (u32::from(shortcut.control) << 12)
}

unsafe extern "C" fn on_press(_: *mut c_void, event: *mut c_void, context: *mut c_void) -> i32 {
    if event.is_null() || context.is_null() {
        return NOT_HANDLED;
    }
    let mut id = HotKeyId {
        signature: 0,
        id: 0,
    };
    // SAFETY: Carbon supplied a live event and id provides the requested output size and type.
    let status = unsafe {
        GetEventParameter(
            event,
            DIRECT_OBJECT,
            HOTKEY_ID_TYPE,
            ptr::null_mut(),
            mem::size_of::<HotKeyId>() as c_ulong,
            ptr::null_mut(),
            ptr::from_mut(&mut id).cast(),
        )
    };
    if status != 0 {
        return NOT_HANDLED;
    }
    // SAFETY: the callback pointer remains live until the main-thread handler is removed.
    let context = unsafe { &*context.cast::<Callback>() };
    if id != context.id {
        return NOT_HANDLED;
    }
    if let Some(press) = context.press.clone() {
        // Keep the callable alive if it drops its registration.
        let _ = catch_unwind(AssertUnwindSafe(|| press()));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_saved_modifiers_to_carbon_bits() {
        let shortcut = Shortcut {
            key_code: 3,
            command: true,
            shift: true,
            option: true,
            control: true,
        };
        assert_eq!(carbon_modifiers(shortcut), 0x1b00);
    }
}

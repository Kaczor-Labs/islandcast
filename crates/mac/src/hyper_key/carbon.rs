// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Features/HotKeys/Service/{HotKeyManager,HotKeyCenter}.swift (Secure Input).

use std::cell::Cell;
use std::ffi::{c_ulong, c_void};
use std::ptr::{self, NonNull};

use islandcast_core::chord::{Chord, Modifiers};
use islandcast_core::hyper_key::{F18_KEY, PhysicalKey, Preferences};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{CGEvent, CGEventFlags};

use super::{SystemEvent, system_event};

const SIGNATURE: u32 = u32::from_be_bytes(*b"IsHy");
const NOT_HANDLED: i32 = -9874;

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

unsafe extern "C" {
    fn GetEventDispatcherTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        callback: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32,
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
    fn UnregisterEventHotKey(hotkey: NonNull<c_void>) -> i32;
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        desired_type: u32,
        actual_type: *mut u32,
        capacity: c_ulong,
        actual_size: *mut c_ulong,
        value: *mut c_void,
    ) -> i32;
    fn CopyEventCGEvent(event: *mut c_void) -> Option<NonNull<CGEvent>>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Hint,
    Launcher,
}

impl Action {
    fn id(self) -> u32 {
        match self {
            Self::Hint => 1,
            Self::Launcher => 2,
        }
    }
}

#[derive(Default)]
pub(super) struct Carbon {
    handler: Option<NonNull<c_void>>,
    registered: Option<(NonNull<c_void>, Chord, Action)>,
}

thread_local! {
    static ACTIVE: Cell<Option<Action>> = const { Cell::new(None) };
}

impl Carbon {
    pub(super) fn set(
        &mut self,
        prefs: Preferences,
        launcher: Option<Chord>,
        inside_secure_input: bool,
    ) {
        let wanted = if !inside_secure_input || prefs.key != PhysicalKey::CapsLock {
            None
        } else if prefs.secure_compatible() {
            launcher
                .and_then(|chord| prefs.secure_equivalent(chord))
                .map(|chord| (chord, Action::Launcher))
        } else {
            Some((
                Chord {
                    key_code: F18_KEY,
                    modifiers: Modifiers::default(),
                },
                Action::Hint,
            ))
        };
        if self
            .registered
            .is_some_and(|(_, chord, action)| wanted == Some((chord, action)))
        {
            return;
        }
        self.clear();
        let Some((chord, action)) = wanted else {
            return;
        };
        // SAFETY: all Carbon registration occurs on the main thread.
        let target = unsafe { GetEventDispatcherTarget() };
        if self.handler.is_none() {
            let event_type = EventType {
                class: u32::from_be_bytes(*b"keyb"),
                kind: 5,
            };
            let mut handle = ptr::null_mut();
            // SAFETY: the target is Carbon's dispatcher, output is writable, and callback is static.
            if unsafe {
                InstallEventHandler(
                    target,
                    receive,
                    1,
                    &event_type,
                    ptr::null_mut(),
                    &mut handle,
                )
            } != 0
            {
                return;
            }
            self.handler = NonNull::new(handle);
        }
        let mut handle = ptr::null_mut();
        let id = HotKeyId {
            signature: SIGNATURE,
            id: action.id(),
        };
        // SAFETY: the dispatcher is live and the output slot matches EventHotKeyRef.
        let status = unsafe {
            RegisterEventHotKey(
                u32::from(chord.key_code),
                chord.modifiers.carbon(),
                id,
                target,
                0,
                &mut handle,
            )
        };
        if let Some(handle) = NonNull::new(handle).filter(|_| status == 0) {
            self.registered = Some((handle, chord, action));
            ACTIVE.set(Some(action));
        }
    }

    pub(super) fn clear(&mut self) {
        ACTIVE.set(None);
        if let Some((handle, _, _)) = self.registered.take() {
            // SAFETY: the registration is uniquely owned here and removed exactly once.
            unsafe { UnregisterEventHotKey(handle) };
        }
    }
}

impl Drop for Carbon {
    fn drop(&mut self) {
        self.clear();
        if let Some(handler) = self.handler.take() {
            // SAFETY: the handler is uniquely owned here and removed exactly once.
            unsafe { RemoveEventHandler(handler) };
        }
    }
}

unsafe extern "C" fn receive(_: *mut c_void, event: *mut c_void, _: *mut c_void) -> i32 {
    let Some(action) = ACTIVE.get() else {
        return NOT_HANDLED;
    };
    let mut id = HotKeyId {
        signature: 0,
        id: 0,
    };
    // SAFETY: Carbon supplied a live event and the output has its EventHotKeyID layout.
    let status = unsafe {
        GetEventParameter(
            event,
            u32::from_be_bytes(*b"----"),
            u32::from_be_bytes(*b"hkid"),
            ptr::null_mut(),
            size_of::<HotKeyId>() as c_ulong,
            ptr::null_mut(),
            ptr::from_mut(&mut id).cast(),
        )
    };
    if status != 0
        || id
            != (HotKeyId {
                signature: SIGNATURE,
                id: action.id(),
            })
    {
        return NOT_HANDLED;
    }
    if action == Action::Launcher {
        // SAFETY: Copy returns the retained CGEvent carrying the Carbon event's original device flags.
        let event = unsafe { CopyEventCGEvent(event).map(|p| CFRetained::from_raw(p)) };
        if CGEvent::flags(event.as_deref()).bits() & 0x2000 == 0 {
            return NOT_HANDLED;
        }
    }
    dispatch2::DispatchQueue::main().exec_async(move || {
        system_event(match action {
            Action::Hint => SystemEvent::SecureHint,
            Action::Launcher => SystemEvent::SecureLauncher,
        });
    });
    0
}

pub(super) fn modifiers(flags: CGEventFlags) -> Modifiers {
    Modifiers {
        command: flags.contains(CGEventFlags::MaskCommand),
        option: flags.contains(CGEventFlags::MaskAlternate),
        control: flags.contains(CGEventFlags::MaskControl),
        shift: flags.contains(CGEventFlags::MaskShift),
        function: false,
    }
}

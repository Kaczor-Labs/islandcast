// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/HotKeys/Service/HotKeyCenter.swift.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::{c_ulong, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::rc::Rc;

use islandcast_core::clipboard::{Command, Shortcut};
use objc2::MainThreadMarker;

const SIGNATURE: u32 = u32::from_be_bytes(*b"ISCB");
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const HOTKEY_ID_TYPE: u32 = u32::from_be_bytes(*b"hkid");
const NOT_HANDLED: i32 = -9874;
static KEY_PRESSED: EventType = EventType {
    class: u32::from_be_bytes(*b"keyb"),
    kind: 5,
};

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

/// What runs when a shortcut is pressed.
type Press = Rc<dyn Fn(Command)>;

thread_local! {
    static PRESS: RefCell<Option<Press>> = const { RefCell::new(None) };
    /// Carbon keeps the handler for the life of the thread, so it is installed once.
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
}

const COMMANDS: [Command; 5] = [
    Command::History,
    Command::PastePlainText,
    Command::CopyPath,
    Command::RenameInFinder,
    Command::PasteSequentially,
];

/// The global shortcuts of the clipboard commands, registered until dropped or replaced.
#[derive(Debug)]
pub struct CommandHotkeys {
    registered: BTreeMap<Command, NonNull<c_void>>,
    _main_thread: MainThreadMarker,
}

impl CommandHotkeys {
    /// Installs the handler that hears the shortcuts, with none registered yet. `press` runs on
    /// the main thread. `None` off the main thread or when the handler cannot be installed.
    pub fn install(press: impl Fn(Command) + 'static) -> Option<Self> {
        let main_thread = MainThreadMarker::new()?;
        PRESS.with(|slot| slot.replace(Some(Rc::new(press))));
        if !INSTALLED.get() {
            let mut handler = ptr::null_mut();
            // SAFETY: Carbon is called on the main thread, copies the event type and writes the
            // handler reference into a live slot. The handler reads a thread-local callback.
            let status = unsafe {
                InstallEventHandler(
                    GetEventDispatcherTarget(),
                    on_press,
                    1,
                    &raw const KEY_PRESSED,
                    ptr::null_mut(),
                    &raw mut handler,
                )
            };
            if status != 0 {
                PRESS.with(RefCell::take);
                return None;
            }
            INSTALLED.set(true);
        }
        Some(Self {
            registered: BTreeMap::new(),
            _main_thread: main_thread,
        })
    }

    /// Replaces a command's shortcut; `None` leaves the command without one. `modifiers` are
    /// Carbon's bits. Returns whether macOS took the shortcut.
    pub fn set(&mut self, command: Command, shortcut: Option<Shortcut>) -> bool {
        if let Some(registered) = self.registered.remove(&command) {
            // SAFETY: the reference came from `RegisterEventHotKey` and is released exactly once.
            unsafe { UnregisterEventHotKey(registered) };
        }
        let Some(shortcut) = shortcut else {
            return true;
        };
        let Some(id) = COMMANDS.iter().position(|known| *known == command) else {
            return false;
        };
        let mut binding = ptr::null_mut();
        // SAFETY: the dispatcher target is live on the main thread and the output slot outlives
        // the call.
        let status = unsafe {
            RegisterEventHotKey(
                shortcut.key_code.into(),
                shortcut.modifiers,
                HotKeyId {
                    signature: SIGNATURE,
                    id: id as u32,
                },
                GetEventDispatcherTarget(),
                0,
                &raw mut binding,
            )
        };
        match NonNull::new(binding).filter(|_| status == 0) {
            Some(binding) => {
                self.registered.insert(command, binding);
                true
            }
            None => false,
        }
    }
}

impl Drop for CommandHotkeys {
    fn drop(&mut self) {
        for (_, registered) in std::mem::take(&mut self.registered) {
            // SAFETY: each reference came from `RegisterEventHotKey` and is released once.
            unsafe { UnregisterEventHotKey(registered) };
        }
        PRESS.with(RefCell::take);
    }
}

fn dispatch(id: HotKeyId) -> i32 {
    let command = COMMANDS
        .get(id.id as usize)
        .filter(|_| id.signature == SIGNATURE);
    let press = PRESS.with(|slot| slot.borrow().clone());
    let (Some(command), Some(press)) = (command, press) else {
        return NOT_HANDLED;
    };
    if catch_unwind(AssertUnwindSafe(|| press(*command))).is_err() {
        return NOT_HANDLED;
    }
    0
}

unsafe extern "C" fn on_press(_: *mut c_void, event: *mut c_void, _: *mut c_void) -> i32 {
    if event.is_null() {
        return NOT_HANDLED;
    }
    let mut id = HotKeyId {
        signature: 0,
        id: 0,
    };
    // SAFETY: Carbon supplied a live event and `id` has the requested size and type.
    let status = unsafe {
        GetEventParameter(
            event,
            DIRECT_OBJECT,
            HOTKEY_ID_TYPE,
            ptr::null_mut(),
            size_of::<HotKeyId>() as c_ulong,
            ptr::null_mut(),
            ptr::from_mut(&mut id).cast(),
        )
    };
    if status != 0 {
        return NOT_HANDLED;
    }
    dispatch(id)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn only_a_clipboard_hot_key_reaches_its_command() {
        let pressed = Rc::new(Cell::new(None));
        let record = pressed.clone();
        PRESS.with(|slot| slot.replace(Some(Rc::new(move |command| record.set(Some(command))))));
        let foreign = HotKeyId {
            signature: u32::from_be_bytes(*b"IsCt"),
            id: 1,
        };
        assert_eq!(dispatch(foreign), NOT_HANDLED);
        let unknown = HotKeyId {
            signature: SIGNATURE,
            id: 9,
        };
        assert_eq!(dispatch(unknown), NOT_HANDLED);
        assert_eq!(pressed.get(), None);
        let copy_path = HotKeyId {
            signature: SIGNATURE,
            id: 2,
        };
        assert_eq!(dispatch(copy_path), 0);
        assert_eq!(pressed.get(), Some(Command::CopyPath));
        PRESS.with(|slot| slot.take());
    }

    #[test]
    fn every_clipboard_command_can_take_a_shortcut() {
        for command in Command::ALL {
            assert!(COMMANDS.contains(&command), "{command:?} has no hot key");
        }
    }
}

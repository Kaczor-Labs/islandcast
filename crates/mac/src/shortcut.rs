//! Carbon's registered hot keys, delivered by the application's event loop.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_ulong, c_void};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{NonNull, from_mut, null_mut};
use std::rc::Rc;

use block2::RcBlock;
use islandcast_core::chord::{Chord, Modifiers};
use islandcast_core::launcher::command::Command;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags};

const KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const HOT_KEY_PRESSED: u32 = 5;
const HOT_KEY_RELEASED: u32 = 6;
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const HOT_KEY_ID_TYPE: u32 = u32::from_be_bytes(*b"hkid");
const NOT_HANDLED: i32 = -9874;
const LAUNCHER: HotKeyId = HotKeyId {
    signature: u32::from_be_bytes(*b"IsCt"),
    id: 1,
};

type Callback = Rc<dyn Fn()>;
type KeyCallback = Rc<dyn Fn(ShortcutPhase)>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShortcutPhase {
    Pressed,
    Released,
}

/// What a launcher command's own shortcut runs, and the chord registered for it.
#[derive(Default)]
struct CommandBinding {
    callback: Option<Callback>,
    chord: Option<Chord>,
    registered: Option<ActionShortcut>,
}

thread_local! {
    static COMMANDS: RefCell<HashMap<Command, CommandBinding>> = RefCell::new(HashMap::new());
    static ACTION_CALLBACKS: RefCell<HashMap<u32, KeyCallback>> = RefCell::new(HashMap::new());
    static ACTION_ID: Cell<u32> = const { Cell::new(2) };
    static CALLBACK: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    static HANDLER_INSTALLED: Cell<bool> = const { Cell::new(false) };
    static REGISTERED: Cell<Option<(NonNull<c_void>, Chord)>> = const { Cell::new(None) };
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
    fn GetEventKind(event: *mut c_void) -> u32;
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
    let events = [HOT_KEY_PRESSED, HOT_KEY_RELEASED].map(|kind| EventType {
        class: KEYBOARD,
        kind,
    });
    let mut handler = null_mut();
    // SAFETY: Carbon is called on the main thread. It copies the event spec, and the output
    // slot lives through the call. The handler reads a thread-local callback.
    let status = unsafe {
        InstallEventHandler(
            GetApplicationEventTarget(),
            hot_key_pressed,
            events.len() as c_ulong,
            events.as_ptr(),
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
/// the launcher without a shortcut. When the new chord cannot be registered, the previous one
/// stays registered.
///
/// # Errors
/// Returns the native status if macOS refuses the chord, as it does for one another
/// application already holds.
///
/// # Panics
/// Panics if called off the main thread.
pub fn set_launcher_shortcut(chord: Option<Chord>) -> Result<(), ShortcutError> {
    crate::main_thread();
    let previous = REGISTERED.take().map(|(registered, previous)| {
        // SAFETY: the reference came from `RegisterEventHotKey` and is released exactly once.
        unsafe { UnregisterEventHotKey(registered) };
        previous
    });
    let Some(chord) = chord else { return Ok(()) };
    let error = match register(chord, LAUNCHER) {
        Ok(registered) => {
            REGISTERED.set(Some((registered, chord)));
            return Ok(());
        }
        Err(error) => error,
    };
    // Only the replacement was refused: keep the shortcut that worked.
    if let Some(previous) = previous
        && let Ok(registered) = register(previous, LAUNCHER)
    {
        REGISTERED.set(Some((registered, previous)));
    }
    Err(error)
}

fn register(chord: Chord, id: HotKeyId) -> Result<NonNull<c_void>, ShortcutError> {
    let mut hot_key = null_mut();
    // SAFETY: Carbon is called on the main thread and the output slot lives through the call.
    let status = unsafe {
        RegisterEventHotKey(
            u32::from(chord.key_code),
            chord.modifiers.carbon(),
            id,
            GetApplicationEventTarget(),
            0,
            &mut hot_key,
        )
    };
    NonNull::new(hot_key)
        .filter(|_| status == 0)
        .ok_or(ShortcutError {
            operation: "RegisterEventHotKey",
            status,
        })
}

/// A registered hot key other than the launcher's. Dropping it unregisters the chord.
#[derive(Debug)]
pub struct ActionShortcut {
    id: u32,
    reference: NonNull<c_void>,
}

impl ActionShortcut {
    /// Registers a chord on the main thread, returning the Carbon status on failure.
    pub fn register(chord: Chord, callback: impl Fn() + 'static) -> Result<Self, ShortcutError> {
        Self::register_phases(chord, move |phase| {
            if phase == ShortcutPhase::Pressed {
                callback();
            }
        })
    }

    /// Registers a chord that reports both press and release on the main thread.
    pub fn register_phases(
        chord: Chord,
        callback: impl Fn(ShortcutPhase) + 'static,
    ) -> Result<Self, ShortcutError> {
        crate::main_thread();
        install_handler()?;
        let id = ACTION_ID.get();
        ACTION_ID.set(id.checked_add(1).unwrap_or(2));
        let reference = register(chord, HotKeyId { id, ..LAUNCHER })?;
        ACTION_CALLBACKS.with(|callbacks| callbacks.borrow_mut().insert(id, Rc::new(callback)));
        Ok(Self { id, reference })
    }
}

impl Drop for ActionShortcut {
    fn drop(&mut self) {
        ACTION_CALLBACKS.with(|callbacks| callbacks.borrow_mut().remove(&self.id));
        // SAFETY: this reference came from RegisterEventHotKey and has one owner on the main thread.
        unsafe { UnregisterEventHotKey(self.reference) };
    }
}

/// Installs the action invoked by a configurable command shortcut.
///
/// # Errors
///
/// Returns the native status if the Carbon handler cannot be installed.
///
/// # Panics
///
/// Panics if called off the main thread.
pub fn on_command_shortcut(
    command: Command,
    callback: impl Fn() + 'static,
) -> Result<(), ShortcutError> {
    crate::main_thread();
    install_handler()?;
    COMMANDS.with_borrow_mut(|commands| {
        commands.entry(command).or_default().callback = Some(Rc::new(callback));
    });
    Ok(())
}

/// Replaces the command's registered global chord, or removes it when cleared. When macOS
/// refuses the replacement, the previous chord stays registered.
///
/// # Errors
///
/// Returns the native status if macOS refuses the replacement.
///
/// # Panics
///
/// Panics if called off the main thread.
pub fn set_command_shortcut(command: Command, chord: Option<Chord>) -> Result<(), ShortcutError> {
    crate::main_thread();
    let register = |chord| ActionShortcut::register(chord, move || run_command(command));
    COMMANDS.with_borrow_mut(|commands| {
        let binding = commands.entry(command).or_default();
        if binding.chord == chord {
            return Ok(());
        }
        let previous = binding.chord.take();
        // Released first: macOS refuses a chord this app still holds.
        binding.registered = None;
        let Some(chord) = chord else { return Ok(()) };
        match register(chord) {
            Ok(registered) => {
                binding.registered = Some(registered);
                binding.chord = Some(chord);
                Ok(())
            }
            Err(error) => {
                // Only the replacement was refused: keep the shortcut that worked.
                if let Some(previous) = previous
                    && let Ok(registered) = register(previous)
                {
                    binding.registered = Some(registered);
                    binding.chord = Some(previous);
                }
                Err(error)
            }
        }
    })
}

fn run_command(command: Command) {
    // Cloned out first, so the callback may set a shortcut itself.
    let callback = COMMANDS.with_borrow(|commands| commands.get(&command)?.callback.clone());
    if let Some(callback) = callback {
        callback();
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
    // SAFETY: Carbon supplies the event for the duration of this callback.
    let phase = match unsafe { GetEventKind(event) } {
        HOT_KEY_PRESSED => ShortcutPhase::Pressed,
        HOT_KEY_RELEASED => ShortcutPhase::Released,
        _ => return NOT_HANDLED,
    };
    let result = if id == LAUNCHER {
        if phase == ShortcutPhase::Released {
            return NOT_HANDLED;
        }
        let Some(callback) = CALLBACK.with(|slot| slot.borrow().clone()) else {
            return NOT_HANDLED;
        };
        catch_unwind(AssertUnwindSafe(|| callback()))
    } else {
        let Some(callback) =
            ACTION_CALLBACKS.with(|callbacks| callbacks.borrow().get(&id.id).cloned())
        else {
            return NOT_HANDLED;
        };
        catch_unwind(AssertUnwindSafe(|| callback(phase)))
    };
    if result.is_err() {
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

    fn handle_event(id: HotKeyId, kind: u32) -> i32 {
        let mut event = null_mut();
        // SAFETY: Create and release a local Carbon event without posting it. Carbon copies the ID.
        unsafe {
            assert_eq!(
                CreateEvent(null_mut(), KEYBOARD, kind, 0., 0, &mut event),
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

    fn handle(id: HotKeyId) -> i32 {
        handle_event(id, HOT_KEY_PRESSED)
    }

    #[test]
    fn only_the_registered_hot_key_dispatches_the_callback() {
        let calls = Rc::new(Cell::new(0));
        let record = calls.clone();
        CALLBACK.with(|slot| slot.replace(Some(Rc::new(move || record.set(record.get() + 1)))));
        assert_eq!(handle(HotKeyId { id: 2, ..LAUNCHER }), NOT_HANDLED);
        assert_eq!(calls.get(), 0);
        assert_eq!(handle(LAUNCHER), 0);
        assert_eq!(handle_event(LAUNCHER, HOT_KEY_RELEASED), NOT_HANDLED);
        assert_eq!(calls.get(), 1);
        CALLBACK.with(|slot| slot.take());
    }

    #[test]
    fn command_and_launcher_events_dispatch_to_distinct_callbacks() {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let log = calls.clone();
        CALLBACK.with_borrow_mut(|callback| {
            *callback = Some(Rc::new(move || log.borrow_mut().push("launcher")));
        });
        let log = calls.clone();
        COMMANDS.with_borrow_mut(|commands| {
            commands.entry(Command::SearchEmoji).or_default().callback =
                Some(Rc::new(move || log.borrow_mut().push("emoji")));
        });
        let emoji = HotKeyId { id: 7, ..LAUNCHER };
        ACTION_CALLBACKS.with_borrow_mut(|callbacks| {
            let log = calls.clone();
            callbacks.insert(
                emoji.id,
                Rc::new(move |phase| match phase {
                    ShortcutPhase::Pressed => run_command(Command::SearchEmoji),
                    ShortcutPhase::Released => log.borrow_mut().push("released"),
                }),
            );
        });
        assert_eq!(handle(emoji), 0);
        assert_eq!(handle(LAUNCHER), 0);
        assert_eq!(
            handle(HotKeyId {
                signature: 0,
                ..emoji
            }),
            NOT_HANDLED
        );
        assert_eq!(handle_event(emoji, HOT_KEY_RELEASED), 0);
        assert_eq!(*calls.borrow(), ["emoji", "launcher", "released"]);
        CALLBACK.with(|callback| callback.take());
        ACTION_CALLBACKS.with_borrow_mut(HashMap::clear);
        COMMANDS.with_borrow_mut(HashMap::clear);
    }
}

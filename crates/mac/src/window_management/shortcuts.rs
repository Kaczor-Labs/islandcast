// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/HotKeys/Service/HotKeyCenter.swift @ f74cd29fb8a51f46c687402ad8347a714e373efd
// Tinycast/Features/HotKeys/Service/KeyShortcut.swift @ f74cd29fb8a51f46c687402ad8347a714e373efd
// Tinycast/Features/HotKeys/Service/ModifierTapMonitor.swift @ 876b61dc64397444a8f1c45629530e5657552d3e
// Tinycast/Features/HotKeys/Model/ModifierKey.swift @ f74cd29fb8a51f46c687402ad8347a714e373efd

//! Main-thread registrations for ordinary chords and listen-only physical modifier events.

use std::cell::{Cell, RefCell};
use std::ffi::{c_ulong, c_void};
use std::fmt;
use std::panic::{self, AssertUnwindSafe};
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use islandcast_core::window_management::{Chord, HeldModifiers, ModifierKey, Modifiers, TapEvent};
use objc2::MainThreadMarker;
use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, kCFRunLoopCommonModes,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType,
};

const SIGNATURE: u32 = u32::from_be_bytes(*b"icwm");
const EVENT_NOT_HANDLED: i32 = -9874;
const EVENT_PARAMETER_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const EVENT_PARAMETER_HOTKEY_ID: u32 = u32::from_be_bytes(*b"hkid");
const KEYBOARD_HOTKEY_PRESSED: EventType = EventType {
    class: u32::from_be_bytes(*b"keyb"),
    kind: 5,
};
const GLOBE_COMPANION_KEY: i64 = 179;
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

#[repr(C)]
struct EventType {
    class: u32,
    kind: u32,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
#[repr(C)]
struct EventHotKeyId {
    signature: u32,
    id: u32,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetEventDispatcherTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32,
        type_count: c_ulong,
        event_types: *const EventType,
        context: *mut c_void,
        handler_out: *mut *mut c_void,
    ) -> i32;
    fn RemoveEventHandler(handler: NonNull<c_void>) -> i32;
    fn RegisterEventHotKey(
        key_code: u32,
        modifiers: u32,
        id: EventHotKeyId,
        target: *mut c_void,
        options: u32,
        hotkey_out: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(hotkey: NonNull<c_void>) -> i32;
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        desired_type: u32,
        actual_type: *mut u32,
        buffer_size: c_ulong,
        actual_size: *mut c_ulong,
        out_data: *mut c_void,
    ) -> i32;
}

/// A system-wide shortcut registration error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShortcutRegistrationError {
    WrongThread,
    InvalidChord,
    System(i32),
    Unavailable,
}

impl fmt::Display for ShortcutRegistrationError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongThread => out.write_str("shortcut registration requires the main thread"),
            Self::InvalidChord => {
                out.write_str("the shortcut has no commanding modifier or function key")
            }
            Self::System(status) => write!(out, "macOS rejected the chord (status {status})"),
            Self::Unavailable => out.write_str("macOS did not provide a shortcut registration"),
        }
    }
}

impl std::error::Error for ShortcutRegistrationError {}

struct ChordCallback {
    id: EventHotKeyId,
    active: Cell<bool>,
    action: Box<dyn Fn()>,
}

/// Keeps one ordinary global chord registered until dropped.
#[derive(Debug)]
#[must_use]
pub struct ChordRegistration {
    handler: NonNull<c_void>,
    hotkey: NonNull<c_void>,
    callback: NonNull<ChordCallback>,
    _main: MainThreadMarker,
}

impl ChordRegistration {
    /// Registers an ordinary chord without an Accessibility prompt.
    pub fn register(
        chord: Chord,
        action: impl Fn() + 'static,
    ) -> Result<Self, ShortcutRegistrationError> {
        let main = MainThreadMarker::new().ok_or(ShortcutRegistrationError::WrongThread)?;
        if !chord.is_valid() {
            return Err(ShortcutRegistrationError::InvalidChord);
        }
        let id = EventHotKeyId {
            signature: SIGNATURE,
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        };
        let callback = Rc::new(ChordCallback {
            id,
            active: Cell::new(true),
            action: Box::new(action),
        });
        let mut handler = ptr::null_mut();
        let data = Rc::as_ptr(&callback).cast_mut().cast();
        // SAFETY: Runs on the main thread. Carbon receives valid event type and output pointers.
        let (target, status) = unsafe {
            let target = GetEventDispatcherTarget();
            if target.is_null() {
                return Err(ShortcutRegistrationError::Unavailable);
            }
            let status = InstallEventHandler(
                target,
                chord_event,
                1,
                &KEYBOARD_HOTKEY_PRESSED,
                data,
                &mut handler,
            );
            (target, status)
        };
        let handler = registration(status, handler)?;

        let mut hotkey = ptr::null_mut();
        // SAFETY: The dispatcher target is live and hotkey points to writable output storage.
        let status = unsafe {
            RegisterEventHotKey(
                u32::from(chord.key_code),
                carbon_flags(chord.modifiers),
                id,
                target,
                0,
                &mut hotkey,
            )
        };
        match registration(status, hotkey) {
            Ok(hotkey) => {
                let context = NonNull::from(Rc::as_ref(&callback));
                let _ = Rc::into_raw(callback);
                Ok(Self {
                    handler,
                    hotkey,
                    callback: context,
                    _main: main,
                })
            }
            Err(error) => {
                remove_handler(handler, callback);
                Err(error)
            }
        }
    }
}

impl Drop for ChordRegistration {
    fn drop(&mut self) {
        // SAFETY: The active registration owns a Carbon hotkey and this Rc strong reference.
        let callback = unsafe {
            UnregisterEventHotKey(self.hotkey);
            Rc::from_raw(self.callback.as_ptr())
        };
        remove_handler(self.handler, callback);
    }
}

fn registration(
    status: i32,
    handle: *mut c_void,
) -> Result<NonNull<c_void>, ShortcutRegistrationError> {
    if status != 0 {
        return Err(ShortcutRegistrationError::System(status));
    }
    NonNull::new(handle).ok_or(ShortcutRegistrationError::Unavailable)
}

fn remove_handler(handler: NonNull<c_void>, callback: Rc<ChordCallback>) {
    callback.active.set(false);
    // SAFETY: The handler was returned by Carbon and its context is still retained here.
    if unsafe { RemoveEventHandler(handler) } != 0 {
        // The system may still reference its context even though dispatch is now disabled.
        let _ = Rc::into_raw(callback);
    }
}

fn carbon_flags(modifiers: Modifiers) -> u32 {
    (u32::from(modifiers.command) << 8)
        | (u32::from(modifiers.shift) << 9)
        | (u32::from(modifiers.option) << 11)
        | (u32::from(modifiers.control) << 12)
        | (u32::from(modifiers.function) << 17)
}

unsafe extern "C" fn chord_event(_: *mut c_void, event: *mut c_void, data: *mut c_void) -> i32 {
    if event.is_null() || data.is_null() || MainThreadMarker::new().is_none() {
        return EVENT_NOT_HANDLED;
    }
    let mut id = EventHotKeyId::default();
    // SAFETY: Carbon supplied a live event and id provides enough writable storage.
    let status = unsafe {
        GetEventParameter(
            event,
            EVENT_PARAMETER_DIRECT_OBJECT,
            EVENT_PARAMETER_HOTKEY_ID,
            ptr::null_mut(),
            size_of::<EventHotKeyId>() as c_ulong,
            ptr::null_mut(),
            NonNull::from(&mut id).as_ptr().cast(),
        )
    };
    if status != 0 {
        return EVENT_NOT_HANDLED;
    }
    // SAFETY: The registration holds an Rc until the handler is removed. Retain one across
    // user code, which is allowed to drop its registration during the callback.
    let callback = unsafe { retain_callback(data.cast::<ChordCallback>()) };
    if id != callback.id || !callback.active.get() {
        return EVENT_NOT_HANDLED;
    }
    let _ = panic::catch_unwind(AssertUnwindSafe(|| (callback.action)()));
    0
}

/// # Safety
/// The pointer must be the value of an Rc allocation with a live strong reference on this thread.
unsafe fn retain_callback<T>(data: *const T) -> Rc<T> {
    // SAFETY: The caller guarantees the system context points to a live Rc allocation.
    unsafe {
        Rc::increment_strong_count(data);
        Rc::from_raw(data)
    }
}

struct ModifierCallback {
    action: Box<dyn Fn(TapEvent)>,
    globe_down: Cell<bool>,
    port: RefCell<Option<CFRetained<CFMachPort>>>,
}

/// Listens for physical modifier transitions while one or more modifier shortcuts are active.
#[must_use]
pub struct ModifierMonitor {
    callback: Rc<ModifierCallback>,
    source: CFRetained<CFRunLoopSource>,
    _main: MainThreadMarker,
}

impl fmt::Debug for ModifierMonitor {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("ModifierMonitor").finish_non_exhaustive()
    }
}

impl ModifierMonitor {
    /// Installs a listen-only session tap, returning an error if macOS denies keyboard monitoring.
    pub fn start(action: impl Fn(TapEvent) + 'static) -> Result<Self, ShortcutRegistrationError> {
        let main = MainThreadMarker::new().ok_or(ShortcutRegistrationError::WrongThread)?;
        let run_loop = CFRunLoop::main().ok_or(ShortcutRegistrationError::Unavailable)?;
        let callback = Rc::new(ModifierCallback {
            action: Box::new(action),
            globe_down: Cell::new(false),
            port: RefCell::new(None),
        });
        let mask = [
            CGEventType::KeyDown,
            CGEventType::FlagsChanged,
            CGEventType::LeftMouseDown,
            CGEventType::RightMouseDown,
            CGEventType::OtherMouseDown,
        ]
        .into_iter()
        .fold(0, |mask, kind| mask | (1 << kind.0));
        // SAFETY: The callback passes through every event and its Rc outlives the session tap.
        let port = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::TailAppendEventTap,
                CGEventTapOptions::ListenOnly,
                mask,
                Some(modifier_event),
                Rc::as_ptr(&callback).cast_mut().cast(),
            )
        }
        .ok_or(ShortcutRegistrationError::Unavailable)?;
        let Some(source) = CFMachPort::new_run_loop_source(None, Some(&port), 0) else {
            port.invalidate();
            return Err(ShortcutRegistrationError::Unavailable);
        };
        *callback.port.borrow_mut() = Some(port);
        // SAFETY: Core Foundation's common-mode constant has process lifetime.
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        Ok(Self {
            callback,
            source,
            _main: main,
        })
    }
}

impl Drop for ModifierMonitor {
    fn drop(&mut self) {
        self.source.invalidate();
        if let Some(port) = self.callback.port.borrow_mut().take() {
            port.invalidate();
        }
    }
}

unsafe extern "C-unwind" fn modifier_event(
    _: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    data: *mut c_void,
) -> *mut CGEvent {
    if data.is_null() || MainThreadMarker::new().is_none() {
        return event.as_ptr();
    }
    // SAFETY: The main run loop owns the live tap source and registration retains the context.
    let callback = unsafe { retain_callback(data.cast::<ModifierCallback>()) };
    let _ = panic::catch_unwind(AssertUnwindSafe(|| {
        if matches!(
            kind,
            CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
        ) {
            callback.globe_down.set(false);
            if let Some(port) = callback.port.borrow().as_ref() {
                CGEvent::tap_enable(port, true);
            }
            (callback.action)(TapEvent::Reset);
            return;
        }
        // SAFETY: Core Graphics keeps the event alive for this call.
        let event = unsafe { event.as_ref() };
        let tap_event = if kind == CGEventType::FlagsChanged {
            let flags = CGEvent::flags(Some(event));
            let code =
                CGEvent::integer_value_field(Some(event), CGEventField::KeyboardEventKeycode);
            if code == 63 {
                callback
                    .globe_down
                    .set(flags.contains(CGEventFlags::MaskSecondaryFn));
            }
            TapEvent::Modifiers(physical_modifiers(flags.bits(), callback.globe_down.get()))
        } else {
            if kind == CGEventType::KeyDown
                && CGEvent::integer_value_field(Some(event), CGEventField::KeyboardEventKeycode)
                    == GLOBE_COMPANION_KEY
            {
                return;
            }
            TapEvent::Interrupt
        };
        (callback.action)(tap_event);
    }));
    event.as_ptr()
}

/// Converts macOS device flags and physical Globe state into a modifier snapshot.
pub fn physical_modifiers(flags: u64, globe_down: bool) -> HeldModifiers {
    ModifierKey::ALL
        .into_iter()
        .filter(|key| {
            let device = match key {
                ModifierKey::LeftControl => 0x0001,
                ModifierKey::RightControl => 0x2000,
                ModifierKey::LeftOption => 0x0020,
                ModifierKey::RightOption => 0x0040,
                ModifierKey::LeftShift => 0x0002,
                ModifierKey::RightShift => 0x0004,
                ModifierKey::LeftCommand => 0x0008,
                ModifierKey::RightCommand => 0x0010,
                ModifierKey::Function => return globe_down,
            };
            flags & device != 0
        })
        .collect()
}

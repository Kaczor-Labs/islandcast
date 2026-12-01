// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/Service/Paster.swift.

use std::cell::{Cell, RefCell};
use std::ffi::{c_ulong, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Duration;

use islandcast_core::clipboard::{
    CopyPathTarget, FinderKey, FinderKeyEvent, FinderRequest, FinderRoute, HistoryDelivery,
    HistoryTarget, NativePaste, PlainPasteHost,
};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication, NSWorkspace};
use objc2_core_foundation::{
    CFData, CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, CFString, CFType,
    kCFRunLoopCommonModes,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType,
};

use super::access::MatchStyle;
use super::{MacBoard, accessibility_granted, request_accessibility};

const TAG: i64 = crate::SYNTHETIC_EVENT_TAG;
const COMMAND: CGEventFlags = CGEventFlags::MaskCommand;
const MODIFIERS: CGEventFlags = CGEventFlags::MaskCommand
    .union(CGEventFlags::MaskShift)
    .union(CGEventFlags::MaskControl)
    .union(CGEventFlags::MaskAlternate);
const KEY_MODIFIERS: CGEventFlags = MODIFIERS.union(CGEventFlags::MaskSecondaryFn);

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C-unwind" {
    fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> Option<NonNull<CFType>>;
    fn TISGetInputSourceProperty(source: &CFType, key: &CFString) -> *const CFType;
    static kTISPropertyUnicodeKeyLayoutData: &'static CFString;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const u8,
        key: u16,
        action: u16,
        modifiers: u32,
        kind: u32,
        options: u32,
        dead_key: *mut u32,
        capacity: c_ulong,
        count: *mut c_ulong,
        output: *mut u16,
    ) -> i32;
}

/// One keyboard event delivered to the main-thread shortcut interceptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyInput {
    pub code: u16,
    pub down: bool,
    pub flags: u64,
    pub repeat: bool,
    pub generated: bool,
}

impl KeyInput {
    /// Resolves plain Command-X/C/V in the currently selected keyboard layout.
    pub fn finder_key(self) -> FinderKeyEvent {
        let flags = CGEventFlags::from_bits_retain(self.flags);
        let key = if self.code == 53 {
            FinderKey::Escape
        } else if flags.intersection(KEY_MODIFIERS) == COMMAND {
            match command_character(self.code).or_else(|| ansi_character(self.code)) {
                Some('c') => FinderKey::CommandC,
                Some('v') => FinderKey::CommandV,
                Some('x') => FinderKey::CommandX,
                _ => FinderKey::Other,
            }
        } else {
            FinderKey::Other
        };
        FinderKeyEvent {
            key,
            code: self.code,
            repeat: self.repeat,
            generated: self.generated,
        }
    }
}

/// A main-thread event tap with its run-loop source and callback lifetime.
pub struct KeyTap {
    port: CFRetained<CFMachPort>,
    source: CFRetained<CFRunLoopSource>,
    context: Rc<TapContext>,
}

struct TapContext {
    callback: RefCell<Box<dyn FnMut(KeyInput) -> bool>>,
    port: Cell<Option<NonNull<CFMachPort>>>,
}

impl std::fmt::Debug for KeyTap {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("KeyTap").finish_non_exhaustive()
    }
}

impl KeyTap {
    /// Installs a key tap when trusted; return true from the callback to swallow the key.
    pub fn install(callback: impl FnMut(KeyInput) -> bool + 'static) -> Option<Self> {
        MainThreadMarker::new()?;
        if !accessibility_granted() {
            return None;
        }
        let context = Rc::new(TapContext {
            callback: RefCell::new(Box::new(callback)),
            port: Cell::new(None),
        });
        let mask = (1_u64 << CGEventType::KeyDown.0) | (1_u64 << CGEventType::KeyUp.0);
        // SAFETY: the callback pointer remains valid until after its port is invalidated on this run loop.
        let port = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                mask,
                Some(on_key),
                Rc::as_ptr(&context).cast_mut().cast(),
            )
        }?;
        let source = CFMachPort::new_run_loop_source(None, Some(&port), 0)?;
        let run_loop = CFRunLoop::current()?;
        context.port.set(Some(NonNull::from(&*port)));
        // SAFETY: kCFRunLoopCommonModes is a process-lifetime Core Foundation constant.
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        CGEvent::tap_enable(&port, true);
        Some(Self {
            port,
            source,
            context,
        })
    }
}

impl Drop for KeyTap {
    fn drop(&mut self) {
        self.context.port.set(None);
        self.source.invalidate();
        self.port.invalidate();
    }
}

unsafe extern "C-unwind" fn on_key(
    _proxy: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    context: *mut c_void,
) -> *mut CGEvent {
    let ptr = context.cast::<TapContext>();
    // SAFETY: the main-run-loop tap owns one Rc; keep this reference even if the callback drops the tap.
    let context = unsafe {
        Rc::increment_strong_count(ptr);
        Rc::from_raw(ptr)
    };
    if matches!(
        kind,
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
    ) {
        if let Some(port) = context.port.get() {
            // SAFETY: the pointer belongs to the live tap and is cleared by Drop on this thread.
            CGEvent::tap_enable(unsafe { port.as_ref() }, true);
        }
        return event.as_ptr();
    }
    // SAFETY: Core Graphics keeps the event alive for the duration of this callback.
    let value = Some(unsafe { event.as_ref() });
    let Ok(code) = u16::try_from(CGEvent::integer_value_field(
        value,
        CGEventField::KeyboardEventKeycode,
    )) else {
        return event.as_ptr();
    };
    let input = KeyInput {
        code,
        down: kind == CGEventType::KeyDown,
        flags: CGEvent::flags(value).bits(),
        repeat: CGEvent::integer_value_field(value, CGEventField::KeyboardEventAutorepeat) != 0,
        generated: CGEvent::integer_value_field(value, CGEventField::EventSourceUserData) == TAG,
    };
    // A panic must never cross the C callback boundary. A reentrant key also passes through.
    let swallowed = catch_unwind(AssertUnwindSafe(|| {
        context
            .callback
            .try_borrow_mut()
            .is_ok_and(|mut callback| callback(input))
    }))
    .unwrap_or(false);
    if swallowed {
        std::ptr::null_mut()
    } else {
        event.as_ptr()
    }
}

fn current_layout() -> Option<(CFRetained<CFType>, NonNull<CFData>)> {
    // SAFETY: the Copy API returns a +1 CF object; the data property is owned by that layout.
    unsafe {
        let source = CFRetained::from_raw(TISCopyCurrentASCIICapableKeyboardLayoutInputSource()?);
        let data = TISGetInputSourceProperty(&source, kTISPropertyUnicodeKeyLayoutData);
        let data = NonNull::new(data.cast_mut().cast::<CFData>())?;
        Some((source, data))
    }
}

fn character(data: &CFData, code: u16) -> Option<char> {
    let mut output = [0_u16; 4];
    let mut count = 0;
    let mut dead_key = 0;
    if data.is_empty() {
        return None;
    }
    // SAFETY: Carbon supplied a UCKeyboardLayout in data, and the output buffer holds four UTF-16 units.
    let status = unsafe {
        UCKeyTranslate(
            data.byte_ptr(),
            code,
            3,
            1,
            u32::from(LMGetKbdType()),
            1,
            &mut dead_key,
            4,
            &mut count,
            output.as_mut_ptr(),
        )
    };
    if status != 0 || count == 0 {
        return None;
    }
    let text = String::from_utf16(output.get(..count as usize)?).ok()?;
    text.chars().next().map(|value| value.to_ascii_lowercase())
}

fn command_character(code: u16) -> Option<char> {
    let (_source, data) = current_layout()?;
    // SAFETY: data remains owned by the retained layout for this call.
    character(unsafe { data.as_ref() }, code)
}

fn code_for(wanted: char, fallback: u16) -> u16 {
    current_layout()
        .and_then(|(_source, data)| {
            // SAFETY: data remains owned by the retained layout through the scan.
            let data = unsafe { data.as_ref() };
            (0..128).find(|code| character(data, *code) == Some(wanted))
        })
        .unwrap_or(fallback)
}

fn ansi_character(code: u16) -> Option<char> {
    match code {
        7 => Some('x'),
        8 => Some('c'),
        9 => Some('v'),
        _ => None,
    }
}

pub(super) fn post_key(pid: Option<i32>, code: u16, flags: CGEventFlags) -> bool {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState);
    let Some(down) = CGEvent::new_keyboard_event(source.as_deref(), code, true) else {
        return false;
    };
    let Some(up) = CGEvent::new_keyboard_event(source.as_deref(), code, false) else {
        return false;
    };
    for event in [&*down, &*up] {
        CGEvent::set_flags(Some(event), flags);
        CGEvent::set_integer_value_field(Some(event), CGEventField::EventSourceUserData, TAG);
        if let Some(pid) = pid {
            CGEvent::post_to_pid(pid, Some(event));
        } else {
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(event));
        }
    }
    true
}

/// Returns the foreground application and its bundle identifier.
pub fn front_app() -> Option<CopyPathTarget> {
    let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    Some(CopyPathTarget {
        pid: app.processIdentifier(),
        bundle_id: app.bundleIdentifier().map(|id| id.to_string()),
    })
}

/// Returns the PID when Finder currently owns the foreground.
pub fn front_finder() -> Option<i32> {
    front_app()
        .filter(|app| app.bundle_id.as_deref() == Some("com.apple.finder"))
        .map(|app| app.pid)
}

/// Activates the previous app for normal History paste before its scheduled delay.
pub fn activate_history_target(delivery: HistoryDelivery) {
    if let HistoryDelivery::ActivateAndPaste {
        target: HistoryTarget::App(pid),
        ..
    } = delivery
        && let Some(target) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
    {
        target.activateWithOptions(NSApplicationActivationOptions::empty());
    }
}

/// Posts the configured History paste after the delay, prompting if Accessibility is missing.
pub fn deliver_history_paste(delivery: HistoryDelivery) -> bool {
    if !request_accessibility() {
        return false;
    }
    let pid = match delivery {
        HistoryDelivery::ActivateAndPaste { .. } => None,
        HistoryDelivery::PasteWithoutActivation { pid, .. } => Some(pid),
    };
    post_key(pid, 9, COMMAND)
}

/// Sends Finder's command or replays the original swallowed shortcut following a focus check.
pub fn deliver_finder_key(
    route: FinderRoute,
    request: FinderRequest,
    original: Option<KeyInput>,
) -> bool {
    if !accessibility_granted() {
        return false;
    }
    let finder = Some(request.pid);
    let current = front_finder();
    let route = if current != finder
        && matches!(
            route,
            FinderRoute::Copy | FinderRoute::Move | FinderRoute::Rename | FinderRoute::Replay
        ) {
        FinderRoute::Forward
    } else {
        route
    };
    match route {
        FinderRoute::Copy => post_key(finder, code_for('c', 8), COMMAND),
        FinderRoute::Move => post_key(
            finder,
            code_for('v', 9),
            COMMAND | CGEventFlags::MaskAlternate,
        ),
        FinderRoute::Rename => post_key(finder, 36, CGEventFlags::empty()),
        FinderRoute::Replay | FinderRoute::Forward => {
            let Some(original) = original else {
                return false;
            };
            let pid = if route == FinderRoute::Replay {
                finder
            } else {
                front_app().map(|app| app.pid)
            };
            post_key(
                pid,
                original.code,
                CGEventFlags::from_bits_retain(original.flags),
            )
        }
        _ => false,
    }
}

/// Replays an intercepted paste when image or Finder focus disappeared before handling it.
pub fn replay_key(original: KeyInput) -> bool {
    accessibility_granted()
        && post_key(
            front_app().map(|app| app.pid),
            original.code,
            CGEventFlags::from_bits_retain(original.flags),
        )
}

/// Reports the system idle duration for scheduling recognition.
pub fn idle_duration() -> Duration {
    let seconds = CGEventSource::seconds_since_last_event_type(
        CGEventSourceStateID::CombinedSessionState,
        // kCGAnyInputEventType: any key, pointer or scroll input. `Null` does not follow input.
        CGEventType(u32::MAX),
    );
    Duration::try_from_secs_f64(seconds).unwrap_or_default()
}

/// Events delivered to the owner of the shared clipboard-write hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardMutation {
    Prepare,
    Written(i64),
}

/// Native operations and a caller-supplied hook for one plain-text paste step.
pub struct MacPlainPaste<'a, F> {
    board: &'a mut MacBoard,
    match_style: &'a mut PlainPasteMenu,
    mutation: F,
}

/// Cache of apps without a matching native paste menu item.
#[derive(Debug, Default)]
pub struct PlainPasteMenu(MatchStyle);

impl<F> std::fmt::Debug for MacPlainPaste<'_, F> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MacPlainPaste")
            .finish_non_exhaustive()
    }
}

impl<'a, F: FnMut(&mut MacBoard, ClipboardMutation)> MacPlainPaste<'a, F> {
    /// Attaches one main-thread paste step to the caller's clipboard write hook.
    pub fn new(board: &'a mut MacBoard, match_style: &'a mut PlainPasteMenu, mutation: F) -> Self {
        Self {
            board,
            match_style,
            mutation,
        }
    }
}

impl<F: FnMut(&mut MacBoard, ClipboardMutation)> PlainPasteHost for MacPlainPaste<'_, F> {
    type Clipboard = MacBoard;

    fn board(&mut self) -> &mut Self::Clipboard {
        self.board
    }

    fn accessibility(&mut self) -> bool {
        accessibility_granted()
    }

    fn prepare_write(&mut self) {
        (self.mutation)(self.board, ClipboardMutation::Prepare);
    }

    fn did_write(&mut self, version: i64) {
        (self.mutation)(self.board, ClipboardMutation::Written(version));
    }

    fn native_paste(&mut self) -> NativePaste {
        front_app().map_or(NativePaste::Unavailable, |app| {
            self.match_style
                .0
                .press(app.pid, app.bundle_id.as_deref().unwrap_or_default())
        })
    }

    fn modifiers_held(&self) -> bool {
        CGEventSource::flags_state(CGEventSourceStateID::CombinedSessionState).intersects(MODIFIERS)
    }

    fn post_paste(&mut self) {
        if accessibility_granted() {
            post_key(None, 9, COMMAND);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_ends_with_the_latest_key_or_pointer_input() {
        let since = |kind| {
            Duration::from_secs_f64(CGEventSource::seconds_since_last_event_type(
                CGEventSourceStateID::CombinedSessionState,
                kind,
            ))
        };
        // Read the parts first: they only grow while the whole is read.
        let key = since(CGEventType::KeyDown);
        let pointer = since(CGEventType::MouseMoved);
        let idle = idle_duration();
        assert!(
            idle <= key.min(pointer) + Duration::from_secs(1),
            "idle {idle:?}, key {key:?}, pointer {pointer:?}"
        );
    }
}

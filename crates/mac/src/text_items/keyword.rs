// Ported from Tinycast, Tinycast/Features/Snippets/Service/SnippetKeywordListener.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use block2::RcBlock;
use islandcast_core::text_items::snippets::{
    DeliveryError, Input, KeywordBuffer, KeywordMatch, TapState,
};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSWorkspace, NSWorkspaceDidActivateApplicationNotification,
    NSWorkspaceSessionDidBecomeActiveNotification, NSWorkspaceSessionDidResignActiveNotification,
};
use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, CFString, CFType,
    kCFRunLoopCommonModes,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType, CGSessionCopyCurrentDictionary,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObjectProtocol, NSOperationQueue};

use super::accessibility::{TextTarget, accessibility_granted, frontmost_pid, secure_input};

/// Event source tag to use for Islandcast-generated keyboard events.
pub const SYNTHETIC_EVENT_TAG: i64 = crate::SYNTHETIC_EVENT_TAG;

/// One eligible text input or an event that clears the pending keyword.
#[derive(Clone, Debug)]
pub struct KeywordEvent {
    kind: EventKind,
    timestamp: Duration,
}

#[derive(Clone, Debug)]
enum EventKind {
    Text { text: String, pid: i32 },
    Backspace,
    Reset,
    TapDisabled,
}

impl KeywordEvent {
    /// Apply the event and capture the target with the triggering keystroke.
    pub fn apply(&self, buffer: &mut KeywordBuffer) -> Option<(KeywordMatch, TextTarget)> {
        let input = match &self.kind {
            EventKind::Text { text, .. } => Input::Text(text),
            EventKind::Backspace => Input::DeleteBackward,
            EventKind::Reset | EventKind::TapDisabled => Input::Reset,
        };
        let matched = buffer.input(input, self.timestamp)?;
        let EventKind::Text { pid, .. } = self.kind else {
            return None;
        };
        let target = TextTarget::for_process(pid).ok()?;
        Some((matched, target))
    }

    /// The caller can reconcile the tap when macOS disables it.
    pub fn tap_was_disabled(&self) -> bool {
        matches!(self.kind, EventKind::TapDisabled)
    }
}

/// A listen-only session tap whose subscription ends when it is dropped.
pub struct KeywordTap {
    port: CFRetained<CFMachPort>,
    run_loop: CFRetained<CFRunLoop>,
    source: CFRetained<CFRunLoopSource>,
    _context: Box<TapContext>,
    _main_thread: MainThreadMarker,
}

impl std::fmt::Debug for KeywordTap {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("KeywordTap")
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

struct TapContext {
    on_input: Rc<dyn Fn(KeywordEvent)>,
}

impl KeywordTap {
    /// Install after enablement on the main thread; queue UI and delivery work after the callback returns.
    pub fn start(on_input: impl Fn(KeywordEvent) + 'static) -> Result<Self, DeliveryError> {
        let main_thread = MainThreadMarker::new().ok_or(DeliveryError::MissingTarget)?;
        if !accessibility_granted() || !session_active() {
            return Err(DeliveryError::Accessibility);
        }
        let run_loop = CFRunLoop::current().ok_or(DeliveryError::MissingTarget)?;
        let context = Box::new(TapContext {
            on_input: Rc::new(on_input),
        });
        let mask = [
            CGEventType::KeyDown,
            CGEventType::FlagsChanged,
            CGEventType::LeftMouseDown,
            CGEventType::RightMouseDown,
            CGEventType::OtherMouseDown,
        ]
        .iter()
        .fold(0, |mask, event| mask | (1u64 << event.0));

        // SAFETY: context is retained until this main-thread source is removed and invalidated.
        let port = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::AnnotatedSessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::ListenOnly,
                mask,
                Some(on_event),
                std::ptr::from_ref(&*context).cast_mut().cast(),
            )
        }
        .ok_or(DeliveryError::Accessibility)?;
        let Some(source) = CFMachPort::new_run_loop_source(None, Some(&port), 0) else {
            port.invalidate();
            return Err(DeliveryError::Accessibility);
        };
        // SAFETY: this is Core Foundation's immutable common-mode identifier.
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        let tap = Self {
            port,
            run_loop,
            source,
            _context: context,
            _main_thread: main_thread,
        };
        tap.reenable()?;
        Ok(tap)
    }

    /// Read whether macOS is delivering events to this tap.
    pub fn state(&self) -> TapState {
        if CGEvent::tap_is_enabled(&self.port) {
            TapState::Active
        } else {
            TapState::Disabled
        }
    }

    /// Reenable a timed-out tap only while its permission and session remain valid.
    pub fn reenable(&self) -> Result<(), DeliveryError> {
        if !accessibility_granted() || !session_active() {
            return Err(DeliveryError::Accessibility);
        }
        CGEvent::tap_enable(&self.port, true);
        if self.state() == TapState::Active {
            Ok(())
        } else {
            Err(DeliveryError::Accessibility)
        }
    }
}

impl Drop for KeywordTap {
    fn drop(&mut self) {
        CGEvent::tap_enable(&self.port, false);
        // SAFETY: this is Core Foundation's immutable common-mode identifier.
        self.run_loop
            .remove_source(Some(&self.source), unsafe { kCFRunLoopCommonModes });
        self.port.invalidate();
    }
}

unsafe extern "C-unwind" fn on_event(
    _proxy: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    context: *mut c_void,
) -> *mut CGEvent {
    let context = context.cast::<TapContext>();
    // SAFETY: KeywordTap owns this context until its main-thread source is removed.
    // The local callback retain also allows its handler to drop the tap during delivery.
    let callback = unsafe { Rc::clone(&(*context).on_input) };
    // SAFETY: Core Graphics keeps this event alive for the duration of the callback.
    let input = unsafe { classify(kind, event.as_ref()) };
    if let Some(input) = input {
        // Keep user callbacks from unwinding through the platform's run loop.
        let _ = catch_unwind(AssertUnwindSafe(|| callback(input)));
    }
    event.as_ptr()
}

fn classify(kind: CGEventType, event: &CGEvent) -> Option<KeywordEvent> {
    let event = Some(event);
    if CGEvent::integer_value_field(event, CGEventField::EventSourceUserData) == SYNTHETIC_EVENT_TAG
    {
        return None;
    }
    let timestamp = Duration::from_nanos(CGEvent::timestamp(event));
    let flags = CGEvent::flags(event);
    let kind = if matches!(
        kind,
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
    ) {
        EventKind::TapDisabled
    } else if secure_input()
        || flags.intersects(CGEventFlags::MaskCommand | CGEventFlags::MaskControl)
        || matches!(
            kind,
            CGEventType::LeftMouseDown | CGEventType::RightMouseDown | CGEventType::OtherMouseDown
        )
    {
        EventKind::Reset
    } else if kind == CGEventType::KeyDown {
        match CGEvent::integer_value_field(event, CGEventField::KeyboardEventKeycode) {
            // Return, Tab, Escape, keypad Enter, Home/End, Page Up/Down, forward Delete and arrows.
            36 | 48 | 53 | 76 | 115..=119 | 121 | 123..=126 => EventKind::Reset,
            51 => EventKind::Backspace,
            _ => {
                let pid = frontmost_pid()?;
                if u32::try_from(pid).ok() == Some(std::process::id()) {
                    EventKind::Reset
                } else {
                    let mut unicode = [0u16; 64];
                    let mut written = 0;
                    // SAFETY: unicode can hold the advertised number of UTF-16 code units.
                    unsafe {
                        CGEvent::keyboard_get_unicode_string(
                            event,
                            unicode.len() as _,
                            &mut written,
                            unicode.as_mut_ptr(),
                        )
                    };
                    match usize::try_from(written)
                        .ok()
                        .and_then(|len| unicode.get(..len))
                        .and_then(|units| String::from_utf16(units).ok())
                    {
                        Some(text) if !text.is_empty() && !text.chars().any(char::is_control) => {
                            EventKind::Text { text, pid }
                        }
                        _ => EventKind::Reset,
                    }
                }
            }
        }
    } else {
        return None;
    };
    Some(KeywordEvent { kind, timestamp })
}

/// Check if the logged-in user is currently on the console.
pub fn session_active() -> bool {
    let Some(session) = CGSessionCopyCurrentDictionary() else {
        return false;
    };
    // SAFETY: the session dictionary holds CF objects keyed by CFStrings.
    let session = unsafe { CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(session) };
    ["kCGSSessionOnConsoleKey", "kCGSSessionLoginDoneKey"]
        .into_iter()
        .all(|key| {
            session
                .get(&CFString::from_str(key))
                .and_then(|value| value.downcast::<CFBoolean>().ok())
                .is_some_and(|value| value.as_bool())
        })
}

/// Workspace event that invalidates a keyword match or changes listener eligibility.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkspaceActivity {
    /// The frontmost app changed.
    AppChanged,
    /// The session regained the console.
    SessionActive,
    /// The session lost the console.
    SessionInactive,
}

/// Main-thread workspace observers removed when dropped.
#[derive(Debug)]
pub struct WorkspaceWatch {
    center: Retained<NSNotificationCenter>,
    observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    _main_thread: MainThreadMarker,
}

impl WorkspaceWatch {
    /// Listen for frontmost-app and login-session transitions.
    pub fn start(on_activity: impl Fn(WorkspaceActivity) + Send + Sync + 'static) -> Option<Self> {
        let main_thread = MainThreadMarker::new()?;
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        let callback = Arc::new(on_activity);
        // SAFETY: the notification names are immutable AppKit constants.
        let notifications = unsafe {
            [
                (
                    NSWorkspaceDidActivateApplicationNotification,
                    WorkspaceActivity::AppChanged,
                ),
                (
                    NSWorkspaceSessionDidBecomeActiveNotification,
                    WorkspaceActivity::SessionActive,
                ),
                (
                    NSWorkspaceSessionDidResignActiveNotification,
                    WorkspaceActivity::SessionInactive,
                ),
            ]
        };
        let observers = notifications
            .into_iter()
            .map(|(name, activity)| {
                let callback = Arc::clone(&callback);
                let block = RcBlock::new(move |_: NonNull<NSNotification>| callback(activity));
                // SAFETY: using the observer is delivered through the main operation queue.
                unsafe {
                    center.addObserverForName_object_queue_usingBlock(
                        Some(name),
                        None,
                        Some(&NSOperationQueue::mainQueue()),
                        &block,
                    )
                }
            })
            .collect();
        Some(Self {
            center,
            observers,
            _main_thread: main_thread,
        })
    }
}

impl Drop for WorkspaceWatch {
    fn drop(&mut self) {
        for observer in &self.observers {
            // SAFETY: each token was registered with this center and is removed on the main thread.
            unsafe { self.center.removeObserver((**observer).as_ref()) };
        }
    }
}

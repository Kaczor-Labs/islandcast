//! What a feature hands the shared event tap: one subscription and the event it may observe.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use islandcast_core::keyboard_mouse::Feature;
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{CGEvent, CGEventField, CGEventFlags, CGEventType};

/// Marks the events Islandcast posts itself, so its own handlers let them through. The other
/// features that post keys use the same value, as the source has one tag for the whole app.
pub(super) const EVENT_TAG: i64 = crate::SYNTHETIC_EVENT_TAG;

/// Names one subscriber, one activation or one generation; never reused within a run.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct Id(u64);

impl Id {
    pub(super) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Verdict {
    Pass,
    Swallow,
}

/// What an observing tap receives on the main queue, copied out of the event on the tap thread.
#[derive(Clone, Copy, Debug)]
#[allow(
    dead_code,
    reason = "the four Keyboard & Mouse taps decide synchronously; observers arrive with other features"
)]
pub(super) struct TapEvent {
    pub(super) kind: CGEventType,
    pub(super) location: CGPoint,
    pub(super) flags: CGEventFlags,
    pub(super) key_code: i64,
    pub(super) button: i64,
    pub(super) is_repeat: bool,
    pub(super) is_synthetic: bool,
    pub(super) timestamp: u64,
}

impl TapEvent {
    pub(super) fn new(kind: CGEventType, event: &CGEvent, synthetic_tag: i64) -> Self {
        let field = |field| CGEvent::integer_value_field(Some(event), field);
        Self {
            kind,
            location: CGEvent::location(Some(event)),
            flags: CGEvent::flags(Some(event)),
            key_code: field(CGEventField::KeyboardEventKeycode),
            button: field(CGEventField::MouseEventButtonNumber),
            is_repeat: field(CGEventField::KeyboardEventAutorepeat) != 0,
            is_synthetic: field(CGEventField::EventSourceUserData) == synthetic_tag,
            timestamp: CGEvent::timestamp(Some(event)),
        }
    }
}

/// Runs on the tap thread: never wait for the main queue, keep the event, or block.
pub(super) type Synchronous = Arc<dyn Fn(CGEventType, &CGEvent) -> Verdict + Send + Sync>;
/// Runs on the main queue with a copy of the event.
pub(super) type Observer = Arc<dyn Fn(&TapEvent) + Send + Sync>;
/// Runs on the main queue.
pub(super) type Callback = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
#[allow(
    dead_code,
    reason = "the four Keyboard & Mouse taps decide synchronously; observers arrive with other features"
)]
pub(super) enum Handler {
    Synchronous(Synchronous),
    Observe(Observer),
}

/// One subscription to the shared tap, owned by a switch: it lives only while that switch is on.
#[derive(Clone)]
pub(super) struct Tap {
    pub(super) feature: Feature,
    pub(super) mask: u64,
    pub(super) skips_synthetic: bool,
    pub(super) handler: Handler,
    /// Events were lost: macOS disabled the tap and it came back, or it ended.
    pub(super) reset: Option<Callback>,
}

impl fmt::Debug for Tap {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Tap")
            .field("feature", &self.feature)
            .field("mask", &self.mask)
            .finish_non_exhaustive()
    }
}

/// Runs work on the main queue, after the caller returns.
pub(super) type MainQueue = Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

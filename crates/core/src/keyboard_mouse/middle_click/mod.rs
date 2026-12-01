//! Trackpad middle click: three-finger taps and presses become middle clicks.

mod engine;
mod filter;
mod gesture;
mod relay;

pub use engine::{Engine, MiddleButton};
pub use filter::{ButtonEvent, ClickDecision, Filter, HeldPress, LOST_HOLD_TIMEOUT};
pub use gesture::{
    FINGER_FRESHNESS, KEYBOARD_IDLE, MAX_DURATION, MAX_TRAVEL, MINIMUM_SETTLE, REPEAT_GUARD,
    ThreeFingerGesture, ThreeFingerPads, ThreeFingerPress, TouchPoint, press, tap_allowed,
};
pub use relay::{FrameRelay, MAX_TOUCHES, RECORD_STRIDE, Sink, is_sane, read_points};

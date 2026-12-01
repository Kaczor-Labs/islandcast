//! The pure rules of the shared event tap: which bit an event type sets, and when macOS turned
//! the tap off.

/// The event type macOS sends in place of an event when a tap took too long to answer.
pub const TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
/// The event type macOS sends in place of an event when user input disabled the tap.
pub const TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;

/// Whether the tap may change events or only watches them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TapOptions {
    /// An active tap: its handlers may swallow or rewrite an event.
    Default,
    /// A passive tap: events are only observed.
    ListenOnly,
}

/// The mask bit of one event type; a type the mask cannot hold has none.
#[must_use]
pub fn mask(raw_type: u32) -> u64 {
    if raw_type < u64::BITS {
        1 << raw_type
    } else {
        0
    }
}

/// A tap modifies events as soon as one consumer decides synchronously.
#[must_use]
pub fn options(has_synchronous_consumers: bool) -> TapOptions {
    if has_synchronous_consumers {
        TapOptions::Default
    } else {
        TapOptions::ListenOnly
    }
}

/// Whether the event type is one of the two notices that macOS disabled the tap.
#[must_use]
pub fn is_disabled_notice(raw_type: u32) -> bool {
    raw_type == TAP_DISABLED_BY_TIMEOUT || raw_type == TAP_DISABLED_BY_USER_INPUT
}

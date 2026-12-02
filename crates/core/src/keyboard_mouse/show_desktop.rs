//! Which key presses toggle Show Desktop.

use super::{EventFlags, RuntimeSupport};

/// The Mission Control key's code on Apple keyboards; F3 sends it while F-keys are media keys.
pub const MISSION_CONTROL_KEY_CODE: i64 = 160;
/// Plain F3, which the same key sends once "Use F1, F2, etc. keys as standard function keys" is on.
pub const FUNCTION_KEY_CODE: i64 = 99;
/// The defaults key that holds the standard-function-keys setting.
pub const STANDARD_FUNCTION_KEYS_DEFAULTS_KEY: &str = "com.apple.keyboard.fnState";
/// The Keyboard pane posts this distributed notification when it flips the defaults key.
pub const STANDARD_FUNCTION_KEYS_CHANGED: &str = "com.apple.keyboard.fnstatedidchange";

const MODIFIERS: EventFlags = EventFlags::COMMAND
    .union(EventFlags::SHIFT)
    .union(EventFlags::ALTERNATE)
    .union(EventFlags::CONTROL);

/// Whether a key-down with these flags is the Show Desktop key. Fn alone is no modifier.
#[must_use]
pub fn acts(key_code: i64, flags: EventFlags, standard_function_keys: bool) -> bool {
    let is_f3 = key_code == MISSION_CONTROL_KEY_CODE
        || (standard_function_keys && key_code == FUNCTION_KEY_CODE);
    is_f3 && flags.is_disjoint(MODIFIERS)
}

/// Whether the down starts a new press or repeats an existing one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyPhase {
    Initial,
    Repeat,
}

/// How the host should handle a Show Desktop key-down.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyDecision {
    /// Deliver the key to macOS.
    Pass,
    /// Consume the key without changing the desktop.
    Consume,
    /// Consume the key and toggle the desktop once.
    Toggle,
}

/// Consumes a matching key even when the Dock entry point is missing.
#[must_use]
pub fn key_down(
    key_code: i64,
    flags: EventFlags,
    standard_function_keys: bool,
    phase: KeyPhase,
    support: RuntimeSupport,
) -> KeyDecision {
    if !acts(key_code, flags, standard_function_keys) {
        return KeyDecision::Pass;
    }
    match (phase, support) {
        (KeyPhase::Initial, RuntimeSupport::Available) => KeyDecision::Toggle,
        _ => KeyDecision::Consume,
    }
}

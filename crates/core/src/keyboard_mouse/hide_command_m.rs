//! When Command-M hides the front app instead of minimising its window.

use super::EventFlags;

/// The app Command-M would hide, as the tap thread last saw it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    /// The front app's process identifier.
    pub process_identifier: i32,
    /// The front app's bundle identifier, when it has one.
    pub bundle_identifier: Option<String>,
    /// Only a regular app has a Dock icon to come back from, so an accessory keeps its own
    /// Command-M.
    pub can_hide: bool,
}

/// What the tap does with a key-down.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    /// The key is not ours: deliver it.
    Pass,
    /// A repeat of a press that already hid the app: drop it.
    Swallow,
    /// Drop the key and hide the app with this process identifier.
    Hide(i32),
}

/// The key that carries Command-M when the layout names none.
pub const FALLBACK_KEY_CODE: u16 = 46;
/// Finder stays frontmost without windows, where hiding it would do nothing.
pub const FINDER_BUNDLE_IDENTIFIER: &str = "com.apple.finder";

const MODIFIERS: EventFlags = EventFlags::COMMAND
    .union(EventFlags::SHIFT)
    .union(EventFlags::ALTERNATE)
    .union(EventFlags::CONTROL)
    .union(EventFlags::SECONDARY_FN);

/// The key whose Command character is "m" in the current layout: on AZERTY 46 is Command-comma
/// (Settings).
#[must_use]
pub fn key_code(command_character: impl Fn(u16) -> Option<String>) -> u16 {
    (0..128)
        .find(|&code| command_character(code).as_deref() == Some("m"))
        .unwrap_or(FALLBACK_KEY_CODE)
}

/// Judges one key-down against the layout's Command-M key and the front app.
#[must_use]
pub fn action(
    key_code: i64,
    flags: EventFlags,
    is_repeat: bool,
    expected_key_code: u16,
    target: Option<&Target>,
    own_pid: i32,
) -> Action {
    let Some(target) = target else {
        return Action::Pass;
    };
    if key_code != i64::from(expected_key_code)
        || flags.intersection(MODIFIERS) != EventFlags::COMMAND
        || !target.can_hide
        || target.process_identifier <= 0
        || target.process_identifier == own_pid
    {
        return Action::Pass;
    }
    if is_repeat {
        Action::Swallow
    } else {
        Action::Hide(target.process_identifier)
    }
}

/// Whether to ask the app to hide; a Finder without windows gets its Command-M back instead.
#[must_use]
pub fn should_hide(pid: i32, own_pid: i32, is_finder: bool, has_windows: bool) -> bool {
    pid > 0 && pid != own_pid && (!is_finder || has_windows)
}

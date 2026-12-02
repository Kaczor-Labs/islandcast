// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Features/HotKeys/Model/{HyperKey,ModifierKey,HyperKeyDiagnostics}.swift and
// Tinycast/Features/Settings/{AppSettings,AppSettingsKey}.swift.

//! The physical Hyper key, its preferences, and the details shown in Settings.

mod engine;
mod mapping;
mod spelling;
#[cfg(test)]
mod tests;

pub use engine::{Decision, Effect, Engine, Event, EventKind, PhysicalPress};
pub use mapping::{
    DESTINATION_KEY, KeyboardIdentity, Mapping, Recovery, SOURCE_KEY, SavedMapping,
    caps_lock_remaps, is_karabiner_keyboard, karabiner_remaps,
};
pub use spelling::{Binding, ModifierName, Spelling};

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::chord::{Chord, Modifiers};

pub const PREFERENCES_FILE_NAME: &str = "hyper-key.json";
pub const COMMAND_KEY: u16 = 55;
pub const CAPS_LOCK_KEY: u16 = 57;
pub const RIGHT_CONTROL_KEY: u16 = 62;
pub const F18_KEY: u16 = 79;
pub const HYPER_GLYPH: &str = "✦";
pub const CAPS_LOCK_FLAG: u64 = 0x10000;
pub const SHIFT_FLAG: u64 = 0x20000;
pub const CONTROL_FLAG: u64 = 0x40000;
pub const OPTION_FLAG: u64 = 0x80000;
pub const COMMAND_FLAG: u64 = 0x100000;
pub const FN_FLAG: u64 = 0x800000;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PhysicalKey {
    CapsLock,
    LeftControl,
    LeftShift,
    LeftOption,
    LeftCommand,
    RightControl,
    RightShift,
    RightOption,
    RightCommand,
    #[default]
    #[serde(other)]
    None,
}

impl PhysicalKey {
    pub const ALL: [Self; 10] = [
        Self::None,
        Self::CapsLock,
        Self::LeftControl,
        Self::LeftShift,
        Self::LeftOption,
        Self::LeftCommand,
        Self::RightControl,
        Self::RightShift,
        Self::RightOption,
        Self::RightCommand,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::CapsLock => "Caps Lock (⇪)",
            Self::LeftControl => "Left Control (⌃)",
            Self::LeftShift => "Left Shift (⇧)",
            Self::LeftOption => "Left Option (⌥)",
            Self::LeftCommand => "Left Command (⌘)",
            Self::RightControl => "Right Control (⌃)",
            Self::RightShift => "Right Shift (⇧)",
            Self::RightOption => "Right Option (⌥)",
            Self::RightCommand => "Right Command (⌘)",
        }
    }

    pub(crate) fn karabiner_name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::CapsLock => "caps_lock",
            Self::LeftControl => "left_control",
            Self::LeftShift => "left_shift",
            Self::LeftOption => "left_option",
            Self::LeftCommand => "left_command",
            Self::RightControl => "right_control",
            Self::RightShift => "right_shift",
            Self::RightOption => "right_option",
            Self::RightCommand => "right_command",
        }
    }

    fn modifier(self) -> Option<Modifier> {
        let (key_code, flag, device, other) = match self {
            Self::None | Self::CapsLock => return None,
            Self::LeftControl => (59, CONTROL_FLAG, 0x1, 0x2000),
            Self::LeftShift => (56, SHIFT_FLAG, 0x2, 0x4),
            Self::LeftOption => (58, OPTION_FLAG, 0x20, 0x40),
            Self::LeftCommand => (COMMAND_KEY, COMMAND_FLAG, 0x8, 0x10),
            Self::RightControl => (RIGHT_CONTROL_KEY, CONTROL_FLAG, 0x2000, 0x1),
            Self::RightShift => (60, SHIFT_FLAG, 0x4, 0x2),
            Self::RightOption => (61, OPTION_FLAG, 0x40, 0x20),
            Self::RightCommand => (54, COMMAND_FLAG, 0x10, 0x8),
        };
        Some(Modifier {
            key_code,
            flag,
            device,
            other,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Route {
    pub key: PhysicalKey,
    pub key_code: u16,
    pub remap: Option<Mapping>,
    modifier: Option<Modifier>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Modifier {
    key_code: u16,
    flag: u64,
    device: u64,
    other: u64,
}

impl Route {
    /// Reads the side-specific device flag for modifier routes.
    pub fn modifier_held(self, flags: u64) -> Option<bool> {
        self.modifier.map(|modifier| flags & modifier.device != 0)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum QuickPress {
    OriginalKey,
    Escape,
    #[default]
    #[serde(other)]
    None,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuickAction {
    Escape,
    SetCapsLock(bool),
    SwitchInputSource,
}

impl QuickPress {
    pub const ALL: [Self; 3] = [Self::None, Self::OriginalKey, Self::Escape];

    pub fn title(self) -> &'static str {
        match self {
            Self::None => "Does Nothing",
            Self::OriginalKey => "Trigger Caps Lock (⇪)",
            Self::Escape => "Trigger Escape",
        }
    }

    pub fn action(
        self,
        seconds: f64,
        caps_on: bool,
        switches_input_source: bool,
    ) -> Option<QuickAction> {
        match self {
            Self::None => None,
            Self::Escape => Some(QuickAction::Escape),
            Self::OriginalKey if caps_on => Some(QuickAction::SetCapsLock(false)),
            Self::OriginalKey if seconds >= if switches_input_source { 0.15 } else { 0.075 } => {
                Some(QuickAction::SetCapsLock(true))
            }
            Self::OriginalKey if switches_input_source => Some(QuickAction::SwitchInputSource),
            Self::OriginalKey => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Preferences {
    #[serde(rename = "hyperKeyPhysicalKey")]
    pub key: PhysicalKey,
    #[serde(rename = "hyperKeyIncludesShift")]
    pub includes_shift: bool,
    #[serde(rename = "hyperKeyQuickPress")]
    pub quick_press: QuickPress,
    #[serde(rename = "hyperKeySecureInputCompatibility")]
    pub secure_input_compatibility: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            key: PhysicalKey::None,
            includes_shift: true,
            quick_press: QuickPress::None,
            secure_input_compatibility: false,
        }
    }
}

impl Preferences {
    /// Only a physical-key selection made in Settings resets Quick Press.
    pub fn select(&mut self, key: PhysicalKey) {
        if self.key != key {
            self.key = key;
            self.quick_press = QuickPress::None;
        }
    }

    pub fn secure_compatible(self) -> bool {
        self.key == PhysicalKey::CapsLock && self.secure_input_compatibility
    }

    pub fn route(self) -> Option<Route> {
        let (key_code, modifier, remap) = match self.key {
            PhysicalKey::None => return None,
            PhysicalKey::CapsLock if self.secure_compatible() => (
                RIGHT_CONTROL_KEY,
                PhysicalKey::RightControl.modifier(),
                Some(Mapping::CAPS_TO_RIGHT_CONTROL),
            ),
            PhysicalKey::CapsLock => (F18_KEY, None, Some(Mapping::CAPS_TO_F18)),
            key => {
                let modifier = key.modifier()?;
                (modifier.key_code, Some(modifier), None)
            }
        };
        Some(Route {
            key: self.key,
            key_code,
            modifier,
            remap,
        })
    }

    pub fn modifiers(self) -> Option<Modifiers> {
        (self.key != PhysicalKey::None).then_some(hyper_modifiers(self.includes_shift))
    }

    pub fn keycaps(self, chord: Chord) -> Vec<String> {
        let Some(hyper) = self.modifiers() else {
            return chord.keycaps();
        };
        let mods = chord.modifiers;
        if !(mods.control && mods.option && mods.command && (!hyper.shift || mods.shift)) {
            return chord.keycaps();
        }
        let mut caps = Chord {
            modifiers: Modifiers {
                shift: mods.shift && !hyper.shift,
                function: mods.function,
                ..Modifiers::default()
            },
            ..chord
        }
        .keycaps();
        caps.insert(0, HYPER_GLYPH.into());
        caps
    }

    /// Retargets a recorded Hyper combo to the chosen chord without disturbing other flags.
    pub fn retarget(self, chord: Chord) -> Chord {
        let Some(hyper) = self.modifiers() else {
            return chord;
        };
        let mods = chord.modifiers;
        if mods.control && mods.option && mods.command {
            Chord {
                modifiers: Modifiers {
                    shift: hyper.shift,
                    ..mods
                },
                ..chord
            }
        } else {
            chord
        }
    }

    pub fn secure_equivalent(self, chord: Chord) -> Option<Chord> {
        let hyper = self.modifiers()?;
        let mods = chord.modifiers;
        (self.secure_compatible()
            && mods.control
            && mods.option
            && mods.command
            && (!hyper.shift || mods.shift))
            .then_some(Chord {
                modifiers: Modifiers {
                    control: true,
                    shift: mods.shift && !hyper.shift,
                    function: mods.function,
                    ..Modifiers::default()
                },
                ..chord
            })
    }

    /// A value that cannot be read costs only its own setting.
    pub fn from_json(text: &str) -> Self {
        crate::settings::from_json_by_key(text)
    }

    pub fn to_json(self) -> String {
        serde_json::json!(self).to_string()
    }
}

pub fn hyper_modifiers(shift: bool) -> Modifiers {
    Modifiers {
        command: true,
        option: true,
        control: true,
        shift,
        function: false,
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum Status {
    #[default]
    Off,
    Active,
    NeedsAccessibility,
    /// Accessibility reads as granted, yet macOS refused the keyboard event tap.
    TapRefused,
    Blocked(String),
    RemapUnavailable,
    Paused,
}

/// A running-apps change can only matter while the key works or a known app blocks it.
pub fn needs_blocker_check(status: &Status) -> bool {
    matches!(status, Status::Active | Status::Blocked(_))
}

/// Seconds before the next health check. A blocked key waits for the running-apps change
/// instead of a timer. Other failures back off from 1 s to a 60 s cap.
pub fn retry_after(status: &Status, attempt: u32) -> Option<Duration> {
    const CAP: u64 = 60;
    match status {
        Status::NeedsAccessibility | Status::TapRefused | Status::RemapUnavailable => {
            Some(Duration::from_secs(
                1u64.checked_shl(attempt)
                    .map_or(CAP, |delay| delay.min(CAP)),
            ))
        }
        Status::Off | Status::Active | Status::Blocked(_) | Status::Paused => None,
    }
}

/// System observers run only while a Hyper Key route exists.
pub fn observes(route: Option<Route>) -> bool {
    route.is_some()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Severity {
    Blocking,
    Warning,
}

pub const KNOWN_APPS: [(&str, Severity); 4] = [
    ("com.hegenberg.BetterTouchTool", Severity::Warning),
    ("com.knollsoft.Hyperkey", Severity::Blocking),
    ("com.knollsoft.Superkey", Severity::Blocking),
    ("com.raycast.macos", Severity::Warning),
];
pub const SECURE_INPUT_SUSPECTS: &[&str] = &[
    "com.1password.1password",
    "com.agilebits.onepassword7",
    "com.agilebits.onepassword",
    "com.bitwarden.desktop",
    "org.keepassxc.keepassxc",
    "com.googlecode.iterm2",
    "com.mitchellh.ghostty",
    "dev.warp.Warp-Stable",
    "net.kovidgoyal.kitty",
    "com.github.wez.wezterm",
];
pub const SLOW_TAP_MICROSECONDS: f32 = 50_000.0;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConflictingApp {
    pub name: String,
    pub severity: Severity,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Takeover {
    pub keyboards: Vec<String>,
    pub likely_apps: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeyboardTap {
    pub app_name: String,
    pub is_slow: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SecureInput {
    pub reported_owner: Option<String>,
    pub owner_is_login_window: bool,
    pub likely_owners: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Diagnostics {
    pub active_key: Option<PhysicalKey>,
    pub event_tap_enabled: Option<bool>,
    pub run_loop_source_valid: Option<bool>,
    pub remapped_keyboards: Vec<String>,
    pub conflicting_apps: Vec<ConflictingApp>,
    pub karabiner_virtual_keyboards: Vec<String>,
    pub karabiner_conflict: bool,
    pub caps_lock_mapping_conflicts: Vec<String>,
    pub takeover: Option<Takeover>,
    pub keyboard_taps: Vec<KeyboardTap>,
    pub secure_input_compatibility_active: bool,
    pub secure_input: Option<SecureInput>,
}

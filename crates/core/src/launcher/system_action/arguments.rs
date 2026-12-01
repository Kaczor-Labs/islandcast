// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/SystemActions/Service/SystemActionRunner.swift. AGPL-3.0-or-later.

//! The executable, workspace launch and automation arguments for system actions.

pub const PMSET: &str = "/usr/bin/pmset";
pub const SLEEP: &[&str] = &["sleepnow"];
pub const SLEEP_DISPLAYS: &[&str] = &["displaysleepnow"];

pub const SCREEN_SAVER_ENGINE: &str = "/System/Library/CoreServices/ScreenSaverEngine.app";
pub const MISSION_CONTROL: &str = "/System/Applications/Mission Control.app";
pub const SHOW_DESKTOP: &[&str] = &["1"];

pub const LOG_OUT: &str = "tell application \"System Events\" to log out";
pub const TOGGLE_APPEARANCE: &str = r#"tell application "System Events" to tell appearance preferences
    set dark mode to not dark mode
    return dark mode
end tell"#;

pub const DEFAULTS: &str = "/usr/bin/defaults";
pub const KILLALL: &str = "/usr/bin/killall";
pub const RELAUNCH_FINDER: &[&str] = &["Finder"];

/// A Boolean macOS preference that a system action toggles.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Preference {
    HiddenFiles,
    StageManager,
}

impl Preference {
    pub fn domain_and_key(self) -> (&'static str, &'static str) {
        match self {
            Self::HiddenFiles => ("com.apple.finder", "AppleShowAllFiles"),
            Self::StageManager => ("com.apple.WindowManager", "GloballyEnabled"),
        }
    }

    /// The arguments to `defaults` that request the opposite of the current value.
    pub fn toggle_arguments(self, is_on: bool) -> [&'static str; 5] {
        let (domain, key) = self.domain_and_key();
        [
            "write",
            domain,
            key,
            "-bool",
            if is_on { "false" } else { "true" },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_use_boolean_writes_for_the_opposite_value() {
        for (preference, domain, key) in [
            (
                Preference::HiddenFiles,
                "com.apple.finder",
                "AppleShowAllFiles",
            ),
            (
                Preference::StageManager,
                "com.apple.WindowManager",
                "GloballyEnabled",
            ),
        ] {
            assert_eq!(
                preference.toggle_arguments(false),
                ["write", domain, key, "-bool", "true"]
            );
            assert_eq!(
                preference.toggle_arguments(true),
                ["write", domain, key, "-bool", "false"]
            );
        }
    }
}

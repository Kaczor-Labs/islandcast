use std::path::Path;

use core_rules::{
    chord::Chord,
    hyper_key::{self, PREFERENCES_FILE_NAME, PhysicalKey, Preferences, Status},
    keyboard_mouse::{Feature, QuitMode, Settings, Store, Switch},
};
use islandcast_mac::{
    hyper_key as hyper, keyboard_mouse as keyboard, notify_host, notify_host_message,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{error, save};

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(in crate::native) enum HyperInput {
    Snapshot,
    Select {
        key: PhysicalKey,
    },
    Configure {
        settings: Preferences,
    },
    LauncherShortcut {
        chord: Option<Chord>,
        recording: bool,
    },
    Restart,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(in crate::native) enum KeyboardInput {
    Snapshot,
    SetSwitch { id: String, enabled: bool },
    SetQuitMode { double_press: bool },
}

#[derive(Default)]
pub(super) struct Host {
    hyper: Option<hyper::Runtime>,
    hyper_settings: Preferences,
    keyboard: Option<keyboard::Runtime>,
    store: Option<Store>,
    keyboard_settings: Settings,
}

impl Host {
    pub(super) fn start(&mut self, data: &Path) {
        self.hyper_settings = std::fs::read_to_string(data.join(PREFERENCES_FILE_NAME))
            .map_or_else(
                |_| Preferences::default(),
                |text| Preferences::from_json(&text),
            );
        self.hyper = hyper::Runtime::start(
            data,
            self.hyper_settings,
            || notify_host("IslandcastHyperKeyChanged"),
            |message| notify_host_message("IslandcastHyperKeyProblem", message),
            || notify_host("IslandcastHyperKeySummon"),
        );
        if let Ok(store) = Store::open(data)
            && let Ok(settings) = store.load()
        {
            self.keyboard_settings = settings;
            self.store = Some(store);
            self.apply_keyboard();
        }
    }

    pub(super) fn stop(&mut self) {
        self.hyper.take().iter().for_each(hyper::Runtime::shutdown);
        self.keyboard = None;
        self.store = None;
    }

    pub(super) fn refresh_permissions(&self) {
        if let Some(runtime) = &self.keyboard {
            runtime.refresh_permissions();
        }
    }

    pub(super) fn hyper(&mut self, input: HyperInput, data: Option<&Path>) -> Value {
        let Some(runtime) = &self.hyper else {
            return error("Hyper Key is unavailable.");
        };
        let mut settings = self.hyper_settings;
        match input {
            HyperInput::Snapshot => {
                return json!({"settings":settings,"status":hyper_status(runtime.status()),
                "modifiers":settings.modifiers()});
            }
            HyperInput::Select { key } => settings.select(key),
            HyperInput::Configure { settings: proposed } => {
                settings = match validate_hyper_configuration(settings, proposed) {
                    Ok(settings) => settings,
                    Err(problem) => return error(problem),
                };
            }
            HyperInput::Restart => {
                runtime.restart();
                return json!(true);
            }
            HyperInput::LauncherShortcut { chord, recording } => {
                runtime.launcher_shortcut(chord, recording);
                return json!(true);
            }
        }
        let Some(data) = data else {
            return error("The settings directory is unavailable.");
        };
        if let Err(problem) = save(
            data,
            hyper_key::PREFERENCES_FILE_NAME,
            settings.to_json().as_bytes(),
        ) {
            return error(problem);
        }
        self.hyper_settings = settings;
        runtime.apply(settings);
        json!(true)
    }

    pub(super) fn keyboard(&mut self, input: KeyboardInput) -> Value {
        let Some(store) = &self.store else {
            return error("Keyboard and Mouse preferences are unavailable.");
        };
        match input {
            KeyboardInput::Snapshot => {
                let runtime = self.keyboard.as_ref().map(keyboard::Runtime::status);
                let features: Vec<_> = Feature::ALL.into_iter().map(|feature| {
                    json!({"id":feature_id(feature),"enabled":self.keyboard_settings.switch(feature) == Switch::On,
                        "needs_accessibility":runtime.is_some_and(|status| status.needs_accessibility(feature)),
                        "supported":runtime.map(|status| status.supported(feature))})
                }).collect();
                return json!({"features":features,"double_press":self.keyboard_settings.quit_mode() == QuitMode::DoublePress,
                "tap":match runtime.map(keyboard::Status::tap) {
                    Some(keyboard::TapStatus::Active) => "active",
                    Some(keyboard::TapStatus::Failed) => "failed",
                    _ => "inactive",
                }});
            }
            KeyboardInput::SetSwitch { id, enabled } => {
                let Some(feature) = Feature::ALL
                    .into_iter()
                    .find(|&feature| feature_id(feature) == id)
                else {
                    return error("Unknown keyboard and mouse setting.");
                };
                let value = if enabled { Switch::On } else { Switch::Off };
                if let Err(problem) = store.set_switch(feature, value) {
                    return error(problem);
                }
                self.keyboard_settings.set_switch(feature, value);
            }
            KeyboardInput::SetQuitMode { double_press } => {
                let mode = if double_press {
                    QuitMode::DoublePress
                } else {
                    QuitMode::Hold
                };
                if let Err(problem) = store.set_quit_mode(mode) {
                    return error(problem);
                }
                self.keyboard_settings.set_quit_mode(mode);
            }
        }
        self.apply_keyboard();
        json!(true)
    }

    fn apply_keyboard(&mut self) {
        let settings = self.keyboard_settings;
        if !any_enabled(settings) {
            self.keyboard = None;
        } else if let Some(runtime) = &self.keyboard {
            runtime.apply_settings(settings);
        } else {
            self.keyboard = keyboard::Runtime::start(settings).ok();
        }
    }
}

fn validate_hyper_configuration(
    current: Preferences,
    proposed: Preferences,
) -> Result<Preferences, &'static str> {
    if proposed.key != current.key {
        return Err("Select the physical Hyper Key separately.");
    }
    Ok(proposed)
}

fn any_enabled(settings: Settings) -> bool {
    Feature::ALL.into_iter().any(|feature| {
        if feature == Feature::QuitProtection {
            settings.protects_quit()
        } else {
            settings.switch(feature) == Switch::On
        }
    })
}

fn feature_id(feature: Feature) -> &'static str {
    match feature {
        Feature::HideCommandM => "hide_command_m",
        Feature::ShowDesktop => "show_desktop",
        Feature::QuitProtection => "quit_protection",
        Feature::TrackpadMiddleClick => "trackpad_middle_click",
    }
}

fn hyper_status(status: Status) -> Value {
    match status {
        Status::Off => json!({"kind":"off"}),
        Status::Active => json!({"kind":"active"}),
        Status::NeedsAccessibility => json!({"kind":"needs_accessibility"}),
        Status::TapRefused => json!({"kind":"tap_refused"}),
        Status::TapRefusedWithoutInputMonitoring => {
            json!({"kind":"tap_refused_without_input_monitoring"})
        }
        Status::TapInactive => json!({"kind":"tap_inactive"}),
        Status::SecureInput => json!({"kind":"secure_input"}),
        Status::Blocked(app) => json!({"kind":"blocked","app":app}),
        Status::RemapUnavailable => json!({"kind":"remap_unavailable"}),
        Status::Paused => json!({"kind":"paused"}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuring_hyper_key_cannot_select_a_different_physical_key() {
        let current = Preferences {
            key: PhysicalKey::CapsLock,
            ..Preferences::default()
        };
        let mut proposed = Preferences {
            includes_shift: !current.includes_shift,
            ..current
        };
        assert_eq!(
            validate_hyper_configuration(current, proposed),
            Ok(proposed)
        );

        proposed.key = PhysicalKey::None;
        assert!(validate_hyper_configuration(current, proposed).is_err());
    }

    #[test]
    fn keyboard_stays_idle_when_all_switches_are_off() {
        let mut settings = Settings::all_off();
        assert!(!any_enabled(settings));
        for feature in Feature::ALL {
            settings.set_switch(feature, Switch::On);
            assert!(any_enabled(settings), "{feature:?}");
            settings.set_switch(feature, Switch::Off);
        }
    }
}

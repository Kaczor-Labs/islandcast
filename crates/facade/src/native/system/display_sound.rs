use std::path::Path;

use core_rules::display_sound::{
    AudioAction, Direction, DisplayId, Fraction, Level, Preferences, Switch, Toggle,
};
use islandcast_mac::{display_sound as mac, notify_host, notify_host_message};
use serde::Deserialize;
use serde_json::{Value, json};

use super::error;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::native) enum Setting {
    Brightness,
    ExtraDimming,
    VolumeFeedback,
}

impl Setting {
    fn toggle(self) -> Toggle {
        match self {
            Self::Brightness => Toggle::DisplayBrightness,
            Self::ExtraDimming => Toggle::ExtraDimming,
            Self::VolumeFeedback => Toggle::VolumeInIsland,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(in crate::native) enum Input {
    Snapshot,
    Configure {
        setting: Setting,
        enabled: bool,
    },
    Brightness {
        number: u32,
        uuid: String,
        value: f64,
    },
    ReadAudio,
    SetVolume {
        volume: f32,
    },
    StepVolume {
        up: bool,
    },
    ToggleMute,
}

#[derive(Default)]
pub(super) struct Host {
    runtime: Option<mac::Runtime>,
    prefs: Option<Preferences>,
    options: mac::Options,
}

impl Host {
    pub(super) fn start(&mut self, data: &Path) {
        let Ok(prefs) = Preferences::open(data) else {
            return;
        };
        let Ok(options) = (|| {
            Ok::<_, core_rules::display_sound::PreferencesError>(mac::Options {
                brightness: prefs.read(Toggle::DisplayBrightness)?,
                extra_dimming: prefs.read(Toggle::ExtraDimming)?,
                volume_feedback: prefs.read(Toggle::VolumeInIsland)?,
            })
        })() else {
            return;
        };
        let speakers = prefs.speaker_levels().unwrap_or_default();
        let data = data.to_owned();
        self.runtime = Some(mac::Runtime::start(
            options,
            speakers,
            move |speaker| {
                if let Err(problem) =
                    Preferences::open(&data).and_then(|prefs| prefs.write_speaker(speaker))
                {
                    notify_host_message("IslandcastDisplaySoundProblem", problem.to_string());
                }
            },
            || notify_host("IslandcastDisplaySoundChanged"),
        ));
        self.options = options;
        self.prefs = Some(prefs);
    }

    pub(super) fn stop(&mut self) {
        self.runtime = None;
        self.prefs = None;
    }

    pub(super) fn refresh_permissions(&self) {
        if let Some(runtime) = &self.runtime {
            runtime.refresh_permissions();
        }
    }

    pub(super) fn update(&mut self, input: Input) -> Value {
        let Some(runtime) = &mut self.runtime else {
            return error("Display and sound are unavailable.");
        };
        match input {
            Input::Snapshot => {
                let snapshot = runtime.snapshot();
                let displays: Vec<_> = snapshot.displays.into_iter().map(|row| json!({
                    "number":row.screen.id.number,"uuid":row.screen.id.uuid,"name":row.screen.name,
                    "value":row.value,"minimum":row.minimum,"adjustable":row.adjustable,"caption":row.caption
                })).collect();
                json!({ "displays":displays,
                    "brightness":self.options.brightness.enabled(),"extra_dimming":self.options.extra_dimming.enabled(),
                    "volume_feedback":self.options.volume_feedback.enabled(),"revision":snapshot.revision,
                    "level":snapshot.level.map(level),
                    "audio":snapshot.audio.map(|reading| json!({"output":reading.output.0,
                        "volume":reading.volume.map(Fraction::get),"muted":reading.muted})),
                    "audio_command":snapshot.audio_command.map(|(id, result)| json!({
                        "id":id, "error":result.err().map(|problem| problem.to_string())
                    }))
                })
            }
            Input::Configure { setting, enabled } => {
                let Some(prefs) = &self.prefs else {
                    return error("Display and sound preferences are unavailable.");
                };
                let value = if enabled { Switch::On } else { Switch::Off };
                if let Err(problem) = prefs.write(setting.toggle(), value) {
                    return error(problem);
                }
                match setting {
                    Setting::Brightness => self.options.brightness = value,
                    Setting::ExtraDimming => self.options.extra_dimming = value,
                    Setting::VolumeFeedback => self.options.volume_feedback = value,
                }
                runtime.configure(self.options);
                json!(true)
            }
            Input::Brightness {
                number,
                uuid,
                value,
            } => {
                runtime.brightness(DisplayId { number, uuid }, value);
                json!(true)
            }
            Input::ReadAudio => {
                runtime.audio(None);
                json!(true)
            }
            Input::SetVolume { volume } => {
                let Some(volume) = Fraction::new(volume) else {
                    return error("Invalid volume.");
                };
                json!({"id":runtime.audio(Some(AudioAction::SetVolume(volume)))})
            }
            Input::StepVolume { up } => {
                json!({"id":runtime.audio(Some(AudioAction::StepVolume(if up { Direction::Up } else { Direction::Down })))})
            }
            Input::ToggleMute => {
                json!({"id":runtime.audio(Some(AudioAction::ToggleMute))})
            }
        }
    }
}

fn level(level: Level) -> Value {
    json!({ "label":level.label(), "percent":level.percent(),
        "muted":matches!(level, Level::Volume { muted:true, .. }) })
}

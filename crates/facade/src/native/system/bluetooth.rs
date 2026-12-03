use std::path::Path;

use core_rules::bluetooth::{NoiseControl, SETTINGS_FILE_NAME, Settings, Switch};
use islandcast_mac::{bluetooth as mac, notify_host};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{error, save};

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(in crate::native) enum Input {
    Snapshot,
    Refresh,
    Dismiss { id: String },
    Configure { settings: Settings },
    NoiseControl { mode: u32 },
}

#[derive(Default)]
pub(super) struct Host {
    runtime: Option<mac::Runtime>,
    settings: Settings,
}

impl Host {
    pub(super) fn start(&mut self, data: &Path) {
        self.settings = std::fs::read_to_string(data.join(SETTINGS_FILE_NAME))
            .map_or_else(|_| Settings::default(), |text| Settings::decode(&text));
        self.runtime = Some(mac::Runtime::start(self.settings.clone(), || {
            notify_host("IslandcastBluetoothChanged");
        }));
    }

    pub(super) fn stop(&mut self) {
        self.runtime = None;
    }

    pub(super) fn update(&mut self, input: Input, data: Option<&Path>) -> Value {
        let Some(runtime) = &self.runtime else {
            return error("Bluetooth monitoring is unavailable.");
        };
        match input {
            Input::Snapshot => {
                let (accessories, notice) = runtime.snapshot();
                let accessories: Vec<_> = accessories.into_iter().filter(|item| item.connected)
                    .map(|item| json!({"id":item.id,"name":item.name,"level":item.levels.lowest(),
                        "single":item.levels.single,"left":item.levels.left,"right":item.levels.right,
                        "case":item.levels.case})).collect();
                json!({"accessories":accessories,"settings":self.settings,
                    "notice":notice.map(|item| json!({"id":item.id,"name":item.name,"level":item.level}))})
            }
            Input::Refresh => {
                runtime.refresh();
                json!(true)
            }
            Input::Dismiss { id } => {
                runtime.dismiss(&id);
                json!(true)
            }
            Input::Configure { settings } => {
                let Some(data) = data else {
                    return error("The settings directory is unavailable.");
                };
                if let Err(problem) = save(data, SETTINGS_FILE_NAME, settings.encode().as_bytes()) {
                    return error(problem);
                }
                runtime.configure(settings.clone());
                self.settings = settings;
                json!(true)
            }
            Input::NoiseControl { mode } => {
                let Some(mode) = NoiseControl::from_code(mode) else {
                    return error("Unknown noise control mode.");
                };
                mac::set_noise_control(mode).map_or_else(
                    |problem| error(problem.message()),
                    |result| match result {
                        Switch::Set(mode) => {
                            json!({"mode":mode.code(),"title":mode.title(),"changed":true})
                        }
                        Switch::Already => {
                            json!({"mode":mode.code(),"title":mode.title(),"changed":false})
                        }
                    },
                )
            }
        }
    }
}

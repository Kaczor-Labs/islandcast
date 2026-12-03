use core_rules::system_notices::{Kind, Monitor, Power, Settings};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub(in crate::native) struct Input {
    now: u64,
    #[serde(flatten)]
    event: Event,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    None,
    Battery,
    External,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event {
    Read {
        power: Source,
        percent: u8,
        free_bytes: Option<u64>,
    },
    Settings {
        settings: Settings,
    },
    DismissBattery,
    DismissDisk,
}

impl Input {
    pub(in crate::native) fn apply(self, monitor: &mut Monitor) -> Value {
        match self.event {
            Event::Read {
                power,
                percent,
                free_bytes,
            } => {
                monitor.set_power(match power {
                    Source::None => Power::NoBattery,
                    Source::Battery => Power::Battery { percent },
                    Source::External => Power::External { percent },
                });
                if let Some(bytes) = free_bytes {
                    monitor.set_free_bytes(bytes);
                }
            }
            Event::Settings { settings } => monitor.set_settings(settings),
            Event::DismissBattery => monitor.dismiss(Kind::LowBattery, self.now),
            Event::DismissDisk => monitor.dismiss(Kind::LowDisk, self.now),
        }
        let notice = monitor.notice(self.now);
        json!({ "badge": notice.map(|notice| notice.text()), "symbol": notice.map(|notice| notice.symbol()),
            "battery": notice.is_some_and(|notice| notice.kind() == Kind::LowBattery) })
    }
}

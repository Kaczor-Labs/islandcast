use std::path::Path;

use chrono::{DateTime, Offset};
use core_rules::{
    alarm::{self, Alarms, Clock, Store},
    day::LocalClock,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub(in crate::native) struct Input {
    now: i64,
    time_zone: String,
    #[serde(flatten)]
    event: Event,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event {
    Tick,
    Add { text: String },
    AddQuery { text: String },
    Enable { id: u64 },
    Disable { id: u64 },
    Delete { id: u64 },
    Snooze,
    Dismiss,
    Settings { enabled: bool, sound: bool },
}

struct WallClock {
    now: i64,
    local: LocalClock,
}

impl Clock for WallClock {
    fn now(&self) -> i64 {
        self.now
    }

    fn offset(&self, unix: i64) -> i32 {
        DateTime::from_timestamp(unix, 0).map_or(0, |time| {
            time.with_timezone(&self.local.time_zone)
                .offset()
                .fix()
                .local_minus_utc()
        })
    }
}

pub(in crate::native) struct Board {
    alarms: Alarms,
    enabled: bool,
    sound: bool,
    unsaved: bool,
}

impl Input {
    pub(in crate::native) fn apply(self, slot: &mut Option<Board>, data: Option<&Path>) -> Value {
        let clock = WallClock {
            now: self.now,
            local: LocalClock::new(&self.time_zone, false),
        };
        let path = data.map(|folder| folder.join(alarm::FILE_NAME));
        let board = slot.get_or_insert_with(|| {
            let store = path.as_deref().map(Store::load).unwrap_or_default();
            Board {
                alarms: Alarms::new(store.alarms, &clock),
                enabled: store.enabled,
                sound: store.sound,
                unsaved: false,
            }
        });
        let mut error = None;
        let mut changed = false;
        if let Event::Settings { enabled, sound } = self.event {
            changed = enabled != board.enabled || sound != board.sound;
            if board.enabled && !enabled {
                board.alarms.dismiss(&clock);
            } else if enabled && !board.enabled {
                board.alarms = Alarms::new(board.alarms.list().to_vec(), &clock);
            }
            board.enabled = enabled;
            board.sound = sound;
        }
        if board.enabled {
            changed |= match self.event {
                Event::Tick | Event::Settings { .. } => false,
                Event::Add { ref text } | Event::AddQuery { ref text } => {
                    match if matches!(self.event, Event::AddQuery { .. }) {
                        alarm::query(text)
                    } else {
                        Some(text.parse())
                    } {
                        Some(Ok(spec)) => match board.alarms.add(spec, &clock) {
                            Ok(_) => true,
                            Err(message) => {
                                error = Some(message.to_string());
                                false
                            }
                        },
                        Some(Err(message)) => {
                            error = Some(message.to_string());
                            false
                        }
                        None => false,
                    }
                }
                Event::Enable { id } => board.alarms.set_enabled(id, true, &clock),
                Event::Disable { id } => board.alarms.set_enabled(id, false, &clock),
                Event::Delete { id } => board.alarms.delete(id),
                Event::Snooze => board.alarms.snooze(&clock),
                Event::Dismiss => board.alarms.dismiss(&clock),
            };
        }
        let ring = board.enabled && board.alarms.advance(&clock);
        board.unsaved |= changed || ring;
        if let Some(path) = path.filter(|_| board.unsaved) {
            let store = Store {
                enabled: board.enabled,
                sound: board.sound,
                alarms: board.alarms.list().to_vec(),
            };
            match store.save(&path) {
                Ok(()) => board.unsaved = false,
                Err(_) => error = Some("Could not save alarms".to_owned()),
            }
        }
        let rows: Vec<_> = board
            .alarms
            .list()
            .iter()
            .map(|alarm| {
                json!({
                    "id": alarm.id(), "time": alarm.time().to_string(), "label": alarm.label(),
                    "repeat_days": alarm.repeat().to_string(), "enabled": alarm.is_enabled()
                })
            })
            .collect();
        let ringing = board.alarms.ringing();
        json!({
            "rows": rows, "enabled": board.enabled, "sound": board.sound, "full": rows.len() >= alarm::MAX_ALARMS,
            "badge": ringing.as_ref().map(|alarm| format!("Alarm {}", alarm.time())),
            "ringing_label": ringing.as_ref().and_then(alarm::Ringing::label),
            "deadline": board.enabled.then(|| board.alarms.next_deadline()).flatten(),
            "ring": ring && board.sound, "error": error
        })
    }
}

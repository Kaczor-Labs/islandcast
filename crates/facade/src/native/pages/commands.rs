use core_rules::{
    alarm, day,
    downloads_extras::commands::Builtin,
    launcher::{
        command::{self, Command},
        index::{Entry, Index, Kind},
    },
    music, timer,
};
use serde::Deserialize;

const TIMER_QUERY: &str = "timer:query";
const ALARM_QUERY: &str = "alarm:query";
const ALARMS: &str = "alarm:open";
const WAITING: &str = "push:waiting";

#[derive(Deserialize)]
#[serde(default)]
pub(in crate::native) struct Commands {
    timer: bool,
    timer_active: bool,
    alarm: bool,
    alarm_full: bool,
    day: bool,
    system_monitor: bool,
    music: bool,
}

impl Default for Commands {
    fn default() -> Self {
        Self {
            timer: true,
            timer_active: false,
            alarm: true,
            alarm_full: false,
            day: false,
            system_monitor: false,
            music: false,
        }
    }
}

impl Commands {
    pub(in crate::native) fn install(&self, index: &mut Index) {
        let mut rows: Vec<_> = command::entries()
            .into_iter()
            .filter(|row| {
                row.id == Command::AiUsage.id()
                    || self.system_monitor && row.id == Command::SystemMonitor.id()
            })
            .collect();
        rows.push(entry(WAITING, "Waiting", "bell"));
        if self.day {
            rows.push(entry(day::ENTRY_ID, day::TITLE, day::SYMBOL));
        }
        if self.alarm {
            rows.push(entry(ALARMS, "Alarms", "alarm"));
        }
        if self.music {
            rows.extend(music::Command::ALL.map(music::Command::entry));
        }
        if self.timer {
            rows.extend(
                Builtin::TIMER
                    .into_iter()
                    .filter(|command| {
                        self.timer_active
                            || !matches!(
                                command,
                                Builtin::PauseResumeTimer
                                    | Builtin::AddTimerMinute
                                    | Builtin::StopTimer
                            )
                    })
                    .map(|command| {
                        let (title, terms) = command.metadata();
                        let mut row = entry(command.entry_id(), title, command.symbol());
                        row.keywords = terms.iter().map(|term| (*term).to_owned()).collect();
                        row
                    }),
            );
        }
        index.replace_commands(
            |id| {
                matches!(id, ALARMS | WAITING | day::ENTRY_ID)
                    || matches!(
                        Command::for_entry_id(id),
                        Some(Command::AiUsage | Command::SystemMonitor)
                    )
                    || music::Command::from_id(id).is_some()
                    || Builtin::for_entry(id)
                        .is_some_and(|command| Builtin::TIMER.contains(&command))
            },
            rows,
        );
    }

    pub(in crate::native) fn update_query(&self, index: &mut Index, query: &str) {
        let timer = self
            .timer
            .then(|| timer::query(query))
            .flatten()
            .and_then(|parsed| {
                let title = match parsed {
                    Ok(timer::Spec {
                        duration,
                        label: None,
                    }) if Builtin::TIMER
                        .iter()
                        .any(|preset| preset.timer_preset() == Some(duration)) =>
                    {
                        return None;
                    }
                    Ok(timer::Spec { duration, label }) => {
                        let clock = timer::Clock::new(duration);
                        label.map_or_else(
                            || format!("Start {clock} Timer"),
                            |label| format!("Start {clock} Timer · {label}"),
                        )
                    }
                    Err(error) => format!("Timer: {error}"),
                };
                Some(query_entry(TIMER_QUERY, title, "timer", query))
            });
        let alarm = self
            .alarm
            .then(|| alarm::query(query))
            .flatten()
            .map(|parsed| {
                let title = match parsed {
                    Ok(_) if self.alarm_full => "Alarm list is full".to_owned(),
                    Ok(alarm::Spec { time, label, .. }) => label.map_or_else(
                        || format!("Set Alarm {time}"),
                        |label| format!("Set Alarm {time} · {label}"),
                    ),
                    Err(error) => format!("Alarm: {error}"),
                };
                query_entry(ALARM_QUERY, title, "alarm", query)
            });
        index.replace_commands(
            |id| matches!(id, TIMER_QUERY | ALARM_QUERY),
            timer.into_iter().chain(alarm),
        );
    }
}

fn entry(id: &str, title: impl Into<String>, symbol: &str) -> Entry {
    let mut row = Entry::new(id, title, Kind::Command);
    row.symbol = Some(symbol.to_owned());
    row
}

fn query_entry(id: &str, title: String, symbol: &str, query: &str) -> Entry {
    let mut row = entry(id, title, symbol);
    row.add_alternate_title(query.trim());
    row
}

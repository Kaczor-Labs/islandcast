use std::time::Duration;

use core_rules::clipboard::{
    Backlog, HISTORY_INTERVAL, HISTORY_TOLERANCE, HistoryPollAction, HistoryPollEvent,
    HistoryPolling, Session,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub(super) struct Input {
    event: Event,
    now_ms: u64,
    #[serde(default)]
    idle_ms: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Event {
    Enable,
    Disable,
    SessionWake,
    SessionResigned,
    Activity,
    ScreenWake,
    LauncherOpened,
    Tick,
    InputMonitorsUnavailable,
}

pub(super) struct Monitor(HistoryPolling);

impl Default for Monitor {
    fn default() -> Self {
        Self(HistoryPolling::new(Session::Inactive))
    }
}

impl Monitor {
    pub(super) fn update(&mut self, input: Input) -> Value {
        let event = match input.event {
            Event::Enable => HistoryPollEvent::Enable,
            Event::Disable => HistoryPollEvent::Disable,
            Event::SessionWake => HistoryPollEvent::SessionWake,
            Event::SessionResigned => HistoryPollEvent::SessionResigned,
            Event::Activity => HistoryPollEvent::Activity,
            Event::ScreenWake => HistoryPollEvent::ScreenWake,
            Event::LauncherOpened => HistoryPollEvent::LauncherOpened,
            Event::Tick => HistoryPollEvent::Tick {
                since_input: Duration::from_millis(input.idle_ms),
                backlog: Backlog::Clear,
            },
            Event::InputMonitorsUnavailable => HistoryPollEvent::InputMonitorsUnavailable,
        };
        let action = self
            .0
            .advance(event, Duration::from_millis(input.now_ms))
            .map(|action| match action {
                HistoryPollAction::Baseline => "baseline",
                HistoryPollAction::Stop => "stop",
                HistoryPollAction::Suspend => "suspend",
                HistoryPollAction::ResumeSession | HistoryPollAction::Wake => "wake",
                HistoryPollAction::Check => "check",
                HistoryPollAction::CheckAndRest => "rest",
            });
        json!({ "action": action, "interval_ms": HISTORY_INTERVAL.as_millis(),
            "tolerance_ms": HISTORY_TOLERANCE.as_millis() })
    }
}

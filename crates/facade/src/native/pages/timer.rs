use std::time::Duration;

use core_rules::timer::{State, Timer};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub(in crate::native) struct Input {
    now_ms: u64,
    shown: bool,
    #[serde(flatten)]
    event: Event,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event {
    Tick,
    Start { text: String },
    StartQuery { text: String },
    Toggle,
    AddMinute,
    Reset,
    Stop,
    Acknowledge,
}

impl Input {
    pub(in crate::native) fn apply(self, timer: &mut Timer) -> Value {
        let now = Duration::from_millis(self.now_ms);
        let ring = !matches!(
            self.event,
            Event::Start { .. } | Event::StartQuery { .. } | Event::Stop
        ) && timer.advance(now);
        let mut error = None;
        match self.event {
            Event::Tick => {}
            Event::Start { text } => match text.parse() {
                Ok(spec) => timer.start(spec, now),
                Err(message) => error = Some(message),
            },
            Event::StartQuery { text } => match core_rules::timer::query(&text) {
                Some(Ok(spec)) => timer.start(spec, now),
                Some(Err(message)) => error = Some(message),
                None => {}
            },
            Event::Toggle => timer.toggle(now),
            Event::AddMinute => timer.add_minute(now),
            Event::Reset => timer.reset(now),
            Event::Stop => timer.stop(),
            Event::Acknowledge if matches!(timer.state(), State::Finished { .. }) => timer.stop(),
            Event::Acknowledge => {}
        }
        let delay = if self.shown {
            timer.next_tick(now)
        } else {
            timer.next_expiry(now)
        };
        let face = timer.pill_text(now).map(|clock| clock.to_string());
        let (state, badge) = match timer.state() {
            State::Idle => ("idle", None),
            State::Running { .. } => ("running", face.clone()),
            State::Paused { .. } => ("paused", face.clone()),
            State::Finished { label } => (
                "finished",
                Some(label.as_ref().map_or_else(
                    || "Timer Done".to_owned(),
                    |label| format!("Done · {label}"),
                )),
            ),
        };
        json!({ "state": state, "badge": badge, "label": timer.label(), "ring": ring,
            "delay_ms": delay.map(|value| value.as_millis()), "error": error.map(|message| message.to_string()) })
    }
}

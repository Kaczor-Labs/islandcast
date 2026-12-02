//! The Timer page in the launcher and the countdown on the resting pill.

use std::time::Duration;

use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::{AnyElement, Context, EventEmitter, Window, div, prelude::*, px};
use islandcast_core::island::PILL_WIDTH;
use islandcast_core::timer::{Clock, State, Timer};

use crate::form::text;
use crate::images::Images;
use crate::launcher::{back_button, page_header};
use crate::theme::{self, font, spacing};

#[cfg(test)]
mod tests;

/// The quick lengths the page offers: label, element id and minutes.
const PRESETS: [(&str, &str, u64); 4] = [
    ("5m", "timer-preset-5m", 5),
    ("10m", "timer-preset-10m", 10),
    ("15m", "timer-preset-15m", 15),
    ("25m", "timer-preset-25m", 25),
];
/// The countdown on the page, read from across the room.
const CLOCK_FONT: f32 = 56.0;
const PILL_MAX_WIDTH: f64 = 460.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Running,
    Paused,
    Finished,
}

/// What the pill and the page show of a countdown that is not idle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Face {
    phase: Phase,
    clock: Clock,
    label: Option<String>,
}

impl Face {
    /// `None` while no countdown is set.
    pub fn new(timer: &Timer, now: Duration) -> Option<Self> {
        let phase = match timer.state() {
            State::Idle => return None,
            State::Running { .. } => Phase::Running,
            State::Paused { .. } => Phase::Paused,
            State::Finished { .. } => Phase::Finished,
        };
        Some(Self {
            phase,
            clock: Clock::new(timer.remaining(now).unwrap_or_default()),
            label: timer.label().map(str::to_owned),
        })
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The pill's line: the time left, or what finished.
    pub fn pill_text(&self) -> String {
        match (self.phase, &self.label) {
            (Phase::Finished, Some(label)) => format!("Done · {label}"),
            (Phase::Finished, None) => "Timer Done".to_owned(),
            _ => self.clock.to_string(),
        }
    }

    /// The resting pill's width while it shows this face, in points.
    pub fn pill_width(&self) -> f64 {
        (28.0 + 7.0 * self.pill_text().chars().count() as f64).clamp(PILL_WIDTH, PILL_MAX_WIDTH)
    }
}

pub(crate) fn pill_badge(face: &Face) -> gpui_kit::Div {
    let color = match face.phase {
        Phase::Paused => theme::text_tertiary(),
        Phase::Running | Phase::Finished => theme::text_primary(),
    };
    div()
        .flex()
        .items_center()
        .justify_center()
        .size_full()
        .overflow_hidden()
        .child(
            text(face.pill_text(), font::BAR, color)
                .px(px(spacing::MD))
                .overflow_hidden()
                .text_ellipsis(),
        )
}

/// What the user asked the page for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    Start(Duration),
    PauseResume,
    AddMinute,
    Reset,
    Stop,
    Close,
}

/// The launcher's Timer screen. The app hands it a fresh face each time the countdown shows a
/// new second; the page itself keeps no clock.
pub struct Page {
    face: Option<Face>,
    images: Images,
}

impl EventEmitter<Intent> for Page {}

impl Page {
    pub fn new(face: Option<Face>, images: Images) -> Self {
        Self { face, images }
    }

    pub fn set_face(&mut self, face: Option<Face>, cx: &mut Context<Self>) {
        if self.face != face {
            self.face = face;
            cx.notify();
        }
    }

    fn controls(&self, face: &Face, cx: &Context<Self>) -> AnyElement {
        let finished = face.phase == Phase::Finished;
        let button = |id: &'static str, label: &'static str, intent: Intent| {
            Button::new(id)
                .label(label)
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(intent)))
        };
        div()
            .flex()
            .gap(px(spacing::MD))
            .when(!finished, |row| {
                row.child(
                    button(
                        "timer-pause-resume",
                        if face.phase == Phase::Running {
                            "Pause"
                        } else {
                            "Resume"
                        },
                        Intent::PauseResume,
                    )
                    .primary(),
                )
            })
            .child(button("timer-add-minute", "+1m", Intent::AddMinute).outline())
            .child(
                button(
                    "timer-reset",
                    if finished { "Restart" } else { "Reset" },
                    Intent::Reset,
                )
                .outline(),
            )
            .child(
                button(
                    "timer-stop",
                    if finished { "Done" } else { "Stop" },
                    Intent::Stop,
                )
                .outline(),
            )
            .into_any_element()
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = page_header()
            .child(
                back_button(&mut self.images, "timer-back")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::Close))),
            )
            .child(text("Timer", font::ROW_TITLE, theme::text_primary()));
        let caption = match &self.face {
            None => "Pick a length, or type Timer 25m focus in the launcher".to_owned(),
            Some(face) => match (face.phase, &face.label) {
                (Phase::Finished, Some(label)) => format!("{label} is done"),
                (Phase::Finished, None) => "Time’s up".to_owned(),
                (Phase::Paused, Some(label)) => format!("{label} · Paused"),
                (Phase::Paused, None) => "Paused".to_owned(),
                (Phase::Running, label) => label.clone().unwrap_or_default(),
            },
        };
        let clock = self
            .face
            .as_ref()
            .map_or_else(|| "00:00".to_owned(), |face| face.clock.to_string());
        let presets = PRESETS.map(|(label, id, minutes)| {
            Button::new(id)
                .label(label)
                .small()
                .ghost()
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(Intent::Start(Duration::from_secs(minutes * 60)))
                }))
        });
        div().size_full().flex().flex_col().child(header).child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(spacing::XL))
                .child(text(clock, CLOCK_FONT, theme::text_primary()))
                .child(text(caption, font::ROW_TITLE, theme::text_secondary()))
                .children(self.face.as_ref().map(|face| self.controls(face, cx)))
                .child(div().flex().gap(px(spacing::XS)).children(presets)),
        )
    }
}

//! The Alarms page in the launcher and the ringing alarm on the resting pill.

use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::switch::Switch;
use gpui_kit::{AnyElement, Context, EventEmitter, Window, div, prelude::*, px};
use islandcast_core::alarm::{Alarm, Ringing};

use crate::form::text;
use crate::images::Images;
use crate::launcher::{back_button, page_header};
use crate::theme::{self, font, size, spacing};

#[cfg(test)]
mod tests;

/// An alarm's time in the list, larger than its label.
const TIME_FONT: f32 = 22.0;

/// The pill's line while an alarm rings.
pub fn pill_text(ringing: &Ringing) -> String {
    format!("Alarm {}", ringing.time())
}

/// The pill's width while an alarm rings: its line and the padding around it.
pub fn pill_width(ringing: &Ringing) -> f64 {
    (28.0 + 7.0 * pill_text(ringing).chars().count() as f64)
        .clamp(islandcast_core::island::PILL_WIDTH, 460.0)
}

pub(crate) fn pill_badge(ringing: &Ringing) -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .size_full()
        .overflow_hidden()
        .child(
            text(pill_text(ringing), font::BAR, theme::text_primary())
                .px(px(spacing::MD))
                .overflow_hidden()
                .text_ellipsis(),
        )
}

/// What the user asked the page for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    SetEnabled(u64, bool),
    Delete(u64),
    Snooze,
    Dismiss,
    Close,
}

/// The launcher's Alarms screen. The app hands it the list each time it changes; the page keeps
/// no clock.
pub struct Page {
    alarms: Vec<Alarm>,
    ringing: Option<Ringing>,
    images: Images,
}

impl EventEmitter<Intent> for Page {}

impl Page {
    pub fn new(alarms: Vec<Alarm>, ringing: Option<Ringing>, images: Images) -> Self {
        Self {
            alarms,
            ringing,
            images,
        }
    }

    pub fn set_alarms(
        &mut self,
        alarms: Vec<Alarm>,
        ringing: Option<Ringing>,
        cx: &mut Context<Self>,
    ) {
        if self.alarms != alarms || self.ringing != ringing {
            self.alarms = alarms;
            self.ringing = ringing;
            cx.notify();
        }
    }

    fn ringing(&self, ringing: &Ringing, cx: &Context<Self>) -> AnyElement {
        let caption = match ringing.label() {
            Some(label) => format!("{label} · {}", ringing.time()),
            None => format!("Alarm · {}", ringing.time()),
        };
        div()
            .flex()
            .items_center()
            .gap(px(spacing::MD))
            .px(px(size::HEADER_GUTTER))
            .py(px(spacing::MD))
            .child(
                text(caption, font::ROW_TITLE, theme::text_primary())
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis(),
            )
            .child(
                Button::new("alarm-snooze")
                    .primary()
                    .label("Snooze 5 min")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::Snooze))),
            )
            .child(
                Button::new("alarm-dismiss")
                    .outline()
                    .label("Dismiss")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::Dismiss))),
            )
            .into_any_element()
    }

    fn row(&self, alarm: &Alarm, cx: &Context<Self>) -> AnyElement {
        let id = alarm.id();
        let key = usize::try_from(id).unwrap_or(usize::MAX);
        let enabled = alarm.is_enabled();
        let title = alarm.label().unwrap_or("Alarm").to_owned();
        let time = alarm.time().to_string();
        div()
            .id(("alarm-row", key))
            .flex()
            .items_center()
            .gap(px(spacing::LG))
            .px(px(size::HEADER_GUTTER))
            .py(px(spacing::SM))
            .child(text(
                time.clone(),
                TIME_FONT,
                if enabled {
                    theme::text_primary()
                } else {
                    theme::text_tertiary()
                },
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        text(title.clone(), font::ROW_TITLE, theme::text_primary())
                            .overflow_hidden()
                            .text_ellipsis(),
                    )
                    .child(text(
                        alarm.repeat().to_string(),
                        font::ROW_TRAILING,
                        theme::text_secondary(),
                    )),
            )
            .child(
                Switch::new(("alarm-enabled", key))
                    .checked(enabled)
                    .accessibility_label(format!("{title} at {time}"))
                    .on_change(cx.listener(move |_, checked: &bool, _, cx| {
                        cx.emit(Intent::SetEnabled(id, *checked))
                    })),
            )
            .child(
                Button::new(("alarm-delete", key))
                    .ghost()
                    .small()
                    .label("Delete")
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Intent::Delete(id)))),
            )
            .into_any_element()
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = page_header()
            .child(
                back_button(&mut self.images, "alarm-back")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::Close))),
            )
            .child(text("Alarms", font::ROW_TITLE, theme::text_primary()));
        let ringing = self
            .ringing
            .as_ref()
            .map(|ringing| self.ringing(ringing, cx));
        let body = if self.alarms.is_empty() {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(spacing::SM))
                .child(text("No alarms", font::ROW_TITLE, theme::text_primary()))
                .child(text(
                    "Type Alarm 07:30 standup in the launcher",
                    font::ROW_TRAILING,
                    theme::text_secondary(),
                ))
                .into_any_element()
        } else {
            div()
                .id("alarm-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(self.alarms.iter().map(|alarm| self.row(alarm, cx)))
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .children(ringing)
            .child(body)
    }
}

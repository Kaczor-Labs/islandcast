// Ported from Tinycast fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b (AGPL-3.0-or-later).
// Taildrop/Settings/TaildropSettingsView.swift and Taildrop/Service/TaildropModule.swift.

//! Taildrop's device rows and its one cancellable notice.

use gpui_kit::component::Sizable;
use gpui_kit::component::progress::ProgressCircle;
use gpui_kit::{
    AnyElement, Context, EventEmitter, FontWeight, MouseButton, SharedString, Window, div,
    prelude::*, px,
};
use islandcast_core::taildrop::{Device, Message, SYMBOL};

use crate::images::{Images, Weight};
use crate::theme::{self, font, spacing};

pub const SIZE: (f32, f32) = (360.0, 32.0);

pub fn notice_height(message: &Message) -> f32 {
    match message {
        Message::Error(text) if text.chars().count() > 45 => 64.0,
        _ => SIZE.1,
    }
}

pub(crate) fn device_rows(enabled: bool, devices: &[Device]) -> Vec<(SharedString, String)> {
    if !enabled {
        return Vec::new();
    }
    devices
        .iter()
        .map(|device| (device.id().to_owned().into(), device.title()))
        .collect()
}

pub struct Notice {
    images: Images,
    message: Option<Message>,
}

pub struct Cancel;
impl EventEmitter<Cancel> for Notice {}

impl Notice {
    pub fn new(images: Images) -> Self {
        Self {
            images,
            message: None,
        }
    }

    pub fn set(&mut self, message: Option<Message>, cx: &mut Context<Self>) {
        if self.message != message {
            self.message = message;
            cx.notify();
        }
    }
}

impl Render for Notice {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let line = self.message.as_ref().map(|message| {
            let (text, symbol, color, progress) = match message {
                Message::Sending(progress) => (
                    progress.text.as_str(),
                    SYMBOL,
                    theme::text_secondary(),
                    Some(progress),
                ),
                Message::Success(text) => (*text, "checkmark", theme::text_secondary(), None),
                Message::Cancelled => ("Cancelled", SYMBOL, theme::text_secondary(), None),
                Message::Error(text) => (text.as_str(), SYMBOL, theme::destructive(), None),
            };
            let multiline = notice_height(message) > SIZE.1;
            let glyph = self
                .images
                .symbol(symbol, font::MENU_SYMBOL, Weight::Medium, color, 18.0);
            let meter: Option<AnyElement> = progress.map(|progress| {
                ProgressCircle::new("taildrop-progress")
                    .accessibility_label("Taildrop progress")
                    .loading(progress.fraction.is_none())
                    .value(progress.fraction.unwrap_or_default() * 100.0)
                    .small()
                    .into_any_element()
            });
            div()
                .flex()
                .items_center()
                .gap(px(spacing::SM))
                .min_w_0()
                .max_w_full()
                .child(glyph)
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .when(multiline, |this| this.whitespace_normal().line_clamp(3))
                        .when(!multiline, |this| this.whitespace_nowrap())
                        .text_size(px(font::BAR))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .child(SharedString::from(text.to_owned())),
                )
                .children(meter)
        });
        div()
            .id("taildrop-notice")
            .w(px(SIZE.0))
            .h(px(self.message.as_ref().map_or(SIZE.1, notice_height)))
            .flex()
            .items_center()
            .justify_center()
            .px(px(spacing::XL))
            .rounded_full()
            .bg(theme::panel_scrim())
            .when(matches!(self.message, Some(Message::Sending(_))), |this| {
                this.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.emit(Cancel)),
                )
            })
            .children(line)
    }
}

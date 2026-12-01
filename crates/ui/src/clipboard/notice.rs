// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/UI/ClipboardCoordinator.swift (the messages a finished action shows).
//
// Changed in the port: the message is a line in a panel of its own under the island, because a
// command run by its shortcut has no launcher open to show it in.

//! The line a finished clipboard command shows under the island.

use gpui_kit::{Context, FontWeight, SharedString, Window, div, prelude::*, px};

use crate::images::{Images, Weight};
use crate::theme::{self, font, spacing};

/// The notice panel's size in points.
pub const SIZE: (f32, f32) = (360.0, 32.0);

/// Whether a notice reports a result or a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Info,
    Danger,
}

/// One line with a glyph in front of it.
pub struct Notice {
    message: Option<(SharedString, Tone)>,
    images: Images,
}

impl Notice {
    pub fn new(images: Images) -> Self {
        Self {
            message: None,
            images,
        }
    }

    pub fn message(&self) -> Option<(&str, Tone)> {
        self.message
            .as_ref()
            .map(|(message, tone)| (message.as_ref(), *tone))
    }

    pub fn show(&mut self, message: impl Into<SharedString>, tone: Tone, cx: &mut Context<Self>) {
        self.message = Some((message.into(), tone));
        cx.notify();
    }
}

impl Render for Notice {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let line = self.message.clone().map(|(message, tone)| {
            let (symbol, color) = match tone {
                Tone::Info => ("checkmark.circle.fill", theme::text_secondary()),
                Tone::Danger => ("exclamationmark.triangle.fill", theme::destructive()),
            };
            let glyph = self
                .images
                .symbol(symbol, font::MENU_SYMBOL, Weight::Medium, color, 18.0);
            div()
                .flex()
                .items_center()
                .gap(px(spacing::SM))
                .min_w_0()
                .child(glyph)
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(px(font::BAR))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .child(message),
                )
        });
        div()
            .id("clipboard-notice")
            .w(px(SIZE.0))
            .h(px(SIZE.1))
            .flex()
            .items_center()
            .justify_center()
            .px(px(spacing::XL))
            .rounded_full()
            .bg(theme::panel_scrim())
            .children(line)
    }
}

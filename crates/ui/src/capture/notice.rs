// Ported from the Swift capture reference, Screenshots/Service/ScreenshotsModule.swift and
// ColorPicker/Service/ColorPickerModule.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// AGPL-3.0-or-later.

use std::path::PathBuf;

use gpui_kit::{Context, EventEmitter, Render, Window, div, prelude::*, px, rgb};
use islandcast_core::capture::Color;

use crate::images::{Images, Weight};
use crate::theme::{self, spacing};

#[derive(Clone, Debug)]
pub enum NoticeAction {
    Settings,
    Reveal(PathBuf),
}

#[derive(Debug)]
pub struct Feedback {
    pub text: String,
    pub symbol: &'static str,
    pub color: Option<Color>,
    pub progress: bool,
    pub failure: bool,
    pub action: Option<NoticeAction>,
}

impl Feedback {
    pub fn message(text: impl Into<String>, symbol: &'static str) -> Self {
        Self {
            text: text.into(),
            symbol,
            color: None,
            progress: false,
            failure: false,
            action: None,
        }
    }
}

impl Feedback {
    pub fn file(text: impl Into<String>, path: PathBuf) -> Self {
        Self {
            action: Some(NoticeAction::Reveal(path)),
            ..Self::message(text, "checkmark.circle")
        }
    }
}

pub struct NoticeView {
    feedback: Feedback,
    images: Images,
}

impl NoticeView {
    pub fn new(feedback: Feedback, images: Images) -> Self {
        Self { feedback, images }
    }
}

impl EventEmitter<NoticeAction> for NoticeView {}

impl Render for NoticeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color = if self.feedback.failure {
            theme::destructive()
        } else {
            theme::text_primary()
        };
        div()
            .id("capture-notice")
            .when_some(self.feedback.action.clone(), |row, action| {
                row.cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(action.clone())))
            })
            .size_full()
            .rounded_full()
            .bg(theme::control_surface())
            .border_1()
            .border_color(theme::white(0.14))
            .flex()
            .items_center()
            .gap(px(spacing::MD))
            .px(px(spacing::LG))
            .child(
                self.images
                    .symbol(self.feedback.symbol, 14., Weight::Medium, color, 18.),
            )
            .when_some(self.feedback.color, |row, swatch| {
                let [r, g, b] = swatch.rgb8();
                row.child(
                    div()
                        .flex_none()
                        .size(px(14.))
                        .rounded_full()
                        .bg(rgb(u32::from_be_bytes([0, r, g, b]))),
                )
            })
            .child(
                div()
                    .flex_1()
                    .text_size(px(13.))
                    .text_color(color)
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(self.feedback.text.clone()),
            )
            .when(self.feedback.progress, |row| {
                row.child(gpui_kit::component::spinner::Spinner::new())
            })
    }
}

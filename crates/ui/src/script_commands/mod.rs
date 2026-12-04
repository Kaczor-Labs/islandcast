//! Script commands' views: the card on the island, the full-output page in the launcher and
//! the folder row on the General page.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Sizable};
use gpui_kit::{
    App, ClipboardItem, Context, EventEmitter, FontWeight, Hsla, ScrollHandle, SharedString,
    Window, div, prelude::*, px, relative,
};
use islandcast_core::script_commands::{Card, Tone};

use crate::form::{self, Row, text};
use crate::images::{Images, Weight};
use crate::launcher::{back_button, page_header};
use crate::theme::{self, font, spacing};

fn tone(tone: Tone, cx: &App) -> (&'static str, Hsla) {
    match tone {
        Tone::Neutral => ("terminal", theme::text_primary()),
        Tone::Info => ("info.circle.fill", cx.theme().info),
        Tone::Success => ("checkmark.circle.fill", cx.theme().success),
        Tone::Warning => ("exclamationmark.triangle.fill", cx.theme().warning),
        Tone::Danger => ("xmark.octagon.fill", theme::destructive()),
    }
}

/// One line on the widened pill: the tone's symbol, title, subtitle and badge, over a progress
/// fill.
pub(crate) fn island_card(card: &Card, images: &mut Images, cx: &App) -> gpui_kit::Div {
    let (symbol, color) = tone(card.tone, cx);
    let icon = images.symbol(symbol, 12.0, Weight::Regular, color, 14.0);
    div()
        .relative()
        .size_full()
        .overflow_hidden()
        .rounded_full()
        .children(card.progress.map(|progress| {
            div()
                .absolute()
                .left_0()
                .top_0()
                .h_full()
                .w(relative(progress))
                .bg(theme::selection())
        }))
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .size_full()
                .min_w_0()
                .px(px(spacing::MD))
                .gap(px(spacing::SM))
                .child(icon)
                .child(
                    text(card.title.clone(), font::BAR, theme::text_primary())
                        .min_w_0()
                        .text_ellipsis(),
                )
                .children(card.subtitle.clone().map(|subtitle| {
                    text(subtitle, font::BAR, theme::text_secondary())
                        .min_w_0()
                        .text_ellipsis()
                }))
                .children(card.badge.clone().map(|badge| {
                    div()
                        .flex_none()
                        .px(px(spacing::XS))
                        .rounded_full()
                        .bg(theme::control_surface())
                        .child(text(badge, font::KEY_CAP, theme::text_secondary()))
                })),
        )
}

/// Asks the launcher to put the page away.
pub struct ClosePage;

/// A `fullOutput` script's output, scrollable, filled in when the run ends.
pub struct OutputPage {
    title: SharedString,
    text: Option<SharedString>,
    images: Images,
    scroll: ScrollHandle,
}

impl EventEmitter<ClosePage> for OutputPage {}

impl OutputPage {
    pub fn new(title: String, images: Images) -> Self {
        Self {
            title: title.into(),
            text: None,
            images,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn set_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.text = Some(text.into());
        cx.notify();
    }
}

impl Render for OutputPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = page_header()
            .gap(px(spacing::SM))
            .child(
                back_button(&mut self.images, "script-output-back")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ClosePage))),
            )
            .child(
                text(self.title.clone(), font::ROW_TITLE, theme::text_primary())
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis(),
            )
            .children(
                self.text
                    .clone()
                    .filter(|output| !output.is_empty())
                    .map(|output| {
                        Button::new("script-output-copy")
                            .label("Copy Output")
                            .small()
                            .ghost()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    output.to_string(),
                                ));
                            })
                    }),
            );
        let body = match &self.text {
            None => text("Running…", font::ROW_TITLE, theme::text_secondary()),
            Some(output) if output.is_empty() => {
                text("No output", font::ROW_TITLE, theme::text_secondary())
            }
            Some(output) => {
                text(output.clone(), font::ROW_TITLE, theme::text_primary()).whitespace_normal()
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(div().flex_1().min_h_0().child(form::page(
                "script-output",
                &self.scroll,
                vec![body.into_any_element()],
            )))
    }
}

/// What the folder row's buttons ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderIntent {
    Choose,
    Open,
    Reload,
}

/// The General page's row: where scripts are read from, how many were found, and its buttons.
pub struct FolderRow {
    path: SharedString,
    summary: SharedString,
}

impl EventEmitter<FolderIntent> for FolderRow {}

impl FolderRow {
    pub fn new(path: String, summary: String) -> Self {
        Self {
            path: path.into(),
            summary: summary.into(),
        }
    }

    pub fn set_state(&mut self, path: String, summary: String, cx: &mut Context<Self>) {
        self.path = path.into();
        self.summary = summary.into();
        cx.notify();
    }
}

impl Render for FolderRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let button = |id: &'static str, label: &'static str, intent: FolderIntent| {
            Button::new(id)
                .label(label)
                .small()
                .outline()
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(intent)))
        };
        Row::new("Commands folder")
            .subtitle(format!("{} · {}", self.path, self.summary))
            .trailing(button(
                "script-folder-choose",
                "Choose…",
                FolderIntent::Choose,
            ))
            .trailing(button("script-folder-open", "Open", FolderIntent::Open))
            .trailing(button(
                "script-folder-reload",
                "Reload",
                FolderIntent::Reload,
            ))
            .build()
    }
}

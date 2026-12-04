//! Pushes from local tools: the Waiting page in the launcher and the closed island's badge.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Sizable};
use gpui_kit::{
    AnyElement, App, Context, EventEmitter, Hsla, ScrollHandle, SharedString, Window, div,
    prelude::*, px,
};
use islandcast_core::ipc::{Badge, Entry, Item, Tone, openable_url};

use crate::form::text;
use crate::images::Images;
use crate::launcher::{back_button, page_header};
use crate::theme::{self, font, radius, size, spacing};

/// What the Waiting page asks the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Open a web link an alert carries; only `http` and `https` reach this.
    Open(String),
    Dismiss(String),
    DismissAll,
    Close,
}

/// The pushed entries, newest first, each with a way to open its link or dismiss it.
pub struct Waiting {
    entries: Vec<Entry>,
    scroll: ScrollHandle,
    images: Images,
}

impl EventEmitter<Request> for Waiting {}

impl Waiting {
    pub fn new(images: Images) -> Self {
        Self {
            entries: Vec::new(),
            scroll: ScrollHandle::new(),
            images,
        }
    }

    pub fn set_entries(&mut self, entries: Vec<Entry>, cx: &mut Context<Self>) {
        if self.entries != entries {
            self.entries = entries;
            cx.notify();
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    fn header(&mut self, cx: &Context<Self>) -> AnyElement {
        page_header()
            .child(
                back_button(&mut self.images, "waiting-back")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Request::Close))),
            )
            .child(
                text("Waiting", font::ROW_TITLE, theme::text_primary())
                    .flex_1()
                    .min_w_0(),
            )
            .children((!self.entries.is_empty()).then(|| {
                Button::new("waiting-dismiss-all")
                    .label("Dismiss All")
                    .small()
                    .ghost()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Request::DismissAll)))
            }))
            .into_any_element()
    }

    fn row(entry: &Entry, cx: &Context<Self>) -> AnyElement {
        let (tag, title, detail, url, tone) = match &entry.item {
            Item::Alert {
                source,
                title,
                detail,
                target_url,
                tone,
            } => (
                source.clone(),
                title,
                detail,
                target_url.as_deref().and_then(openable_url),
                *tone,
            ),
            Item::Progress {
                title,
                fraction,
                detail,
            } => (
                format!("{:.0}%", fraction * 100.0),
                title,
                detail,
                None,
                Tone::Neutral,
            ),
            Item::Notice {
                title,
                detail,
                tone,
            } => ("Notice".to_owned(), title, detail, None, *tone),
        };
        let id = &entry.id;
        let open = url.map(|url| {
            let url = url.to_owned();
            Button::new(SharedString::from(format!("waiting-open-{id}")))
                .label("Open")
                .small()
                .outline()
                .tooltip(SharedString::from(url.clone()))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::Open(url.clone()))))
        });
        let dismissed = id.clone();
        div()
            .id(SharedString::from(format!("waiting-{id}")))
            .flex()
            .items_center()
            .gap(px(spacing::MD))
            .px(px(spacing::MD))
            .py(px(spacing::SM))
            .rounded(px(radius::ROW))
            .hover(|row| row.bg(theme::row_hover()))
            .child(
                div()
                    .flex_none()
                    .size(px(spacing::SM))
                    .rounded_full()
                    .bg(tone_color(tone, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(spacing::XXS))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(spacing::SM))
                            .min_w_0()
                            .child(
                                text(tag, font::BAR, theme::text_secondary())
                                    .flex_none()
                                    .px(px(spacing::SM))
                                    .rounded(px(radius::KEY_CAP))
                                    .bg(theme::control_surface()),
                            )
                            .child(
                                text(title.clone(), font::ROW_TITLE, theme::text_primary())
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis(),
                            ),
                    )
                    .children(detail.clone().map(|detail| {
                        text(detail, font::BAR, theme::text_secondary())
                            .overflow_hidden()
                            .text_ellipsis()
                    })),
            )
            .children(open)
            .child(
                Button::new(SharedString::from(format!("waiting-dismiss-{id}")))
                    .label("Dismiss")
                    .small()
                    .ghost()
                    .on_click(
                        cx.listener(move |_, _, _, cx| {
                            cx.emit(Request::Dismiss(dismissed.clone()))
                        }),
                    ),
            )
            .into_any_element()
    }
}

fn tone_color(tone: Tone, cx: &App) -> Hsla {
    match tone {
        Tone::Neutral => theme::text_tertiary(),
        Tone::Success => cx.theme().success,
        Tone::Warning => cx.theme().warning,
        Tone::Danger => cx.theme().danger,
    }
}

impl Render for Waiting {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.entries.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(text(
                    "Nothing is waiting",
                    font::ROW_TITLE,
                    theme::text_secondary(),
                ))
                .into_any_element()
        } else {
            div()
                .id("waiting-list")
                .flex_1()
                .min_h_0()
                .px(px(spacing::MD))
                .py(px(spacing::XS))
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .children(self.entries.iter().map(|entry| Self::row(entry, cx)))
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.header(cx))
            .child(body)
    }
}

/// The closed island's line for `badge`: a count of alerts, progress with its bar, or a notice.
pub(crate) fn island_badge(badge: &Badge) -> gpui_kit::Div {
    let fraction = match badge {
        Badge::Progress { fraction, .. } => Some(*fraction),
        _ => None,
    };
    div()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .size_full()
        .overflow_hidden()
        .rounded_full()
        .children(fraction.map(|fraction| {
            div()
                .absolute()
                .left_0()
                .top_0()
                .h_full()
                .w(gpui_kit::relative(fraction.clamp(0.0, 1.0) as f32))
                .bg(theme::selection())
        }))
        .child(
            text(badge.label(), font::BAR, theme::text_primary())
                .relative()
                .px(px(spacing::MD))
                .overflow_hidden()
                .text_ellipsis(),
        )
}

/// How wide the closed island grows for `badge`, at least `pill` points.
pub fn badge_width(badge: Option<&Badge>, pill: f64) -> f64 {
    badge.map_or(pill, |badge| {
        (2.0 * f64::from(spacing::MD) + 7.0 * badge.label().chars().count() as f64)
            .clamp(pill, f64::from(size::BADGE_MAX_WIDTH))
    })
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
        time::Duration,
    };

    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{TestAppContext, WindowOptions};
    use islandcast_core::ipc::{Board, PushEvent};

    use super::*;

    #[gpui_kit::test]
    fn stock_waiting_header_and_entry_actions(cx: &mut TestAppContext) {
        let mut board = Board::default();
        let alert = |id: &str, url: &str| PushEvent::Alert {
            id: id.into(),
            source: "ci".into(),
            title: format!("Review {id}"),
            detail: None,
            target_url: Some(url.into()),
            tone: Tone::Warning,
            ttl_secs: None,
        };
        board.apply(alert("web", "https://example.com/web"), Duration::ZERO);
        board.apply(alert("file", "file:///etc/hosts"), Duration::ZERO);
        let entries: Vec<_> = board.entries().cloned().collect();
        cx.update(gpui_kit::init);
        let chevron = Rc::new(Cell::new(false));
        let (window, page) = cx
            .update(|cx| {
                let chevron = chevron.clone();
                let images = Images::new(move |request| {
                    if matches!(request, crate::images::Request::Symbol { name, .. } if name == "chevron.left") {
                        chevron.set(true);
                    }
                    None
                });
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                    cx.new(|cx| {
                        let mut page = Waiting::new(images);
                        page.set_entries(entries, cx);
                        page
                    })
                })
            })
            .expect("the page's window opens");
        let requests = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            let seen = requests.clone();
            cx.subscribe(&page, move |_, request: &Request, _| {
                seen.borrow_mut().push(request.clone());
            })
            .detach();
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(chevron.get());
            let back = window.find("waiting-back");
            assert_eq!(back.label(), Some("Back"));
            assert_eq!(
                back.bounds().size,
                gpui_kit::size(px(size::HEADER_ICON_SLOT), px(size::HEADER_HEIGHT))
            );
            assert_eq!(back.bounds().origin.x, px(size::HEADER_GUTTER));
            assert_eq!(back.bounds().origin.y, px(size::HEADER_PADDING));
            window.click("waiting-back", cx);
            window.click("waiting-dismiss-all", cx);
            assert!(window.try_find("waiting-open-file").is_none());
            window.click("waiting-open-web", cx);
            window.click("waiting-dismiss-file", cx);
        })
        .expect("the window is open");
        assert_eq!(
            *requests.borrow(),
            [
                Request::Close,
                Request::DismissAll,
                Request::Open("https://example.com/web".into()),
                Request::Dismiss("file".into())
            ]
        );
    }
}

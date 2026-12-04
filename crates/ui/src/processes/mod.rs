//! Kill Process: the launcher page that lists running processes and ends the chosen one.
//!
//! The page only shows what it is given and says what the user asked for; the app reads the
//! processes and sends the signal.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::{
    Context, Entity, EventEmitter, KeyUpEvent, KeystrokeEvent, ScrollHandle, Subscription, Window,
    div, prelude::*, px,
};
use islandcast_core::IconTint;
use islandcast_core::chord::Modifiers;
use islandcast_core::processes::{self, Identity, Process, Signal};

use crate::form::{self, Row};
use crate::images::Images;
use crate::launcher::{back_button, frosted, key_caps, page_header, page_search};
use crate::theme::{self, font, size, spacing};

const PROMPT: &str = "Search processes…";

#[cfg(test)]
mod tests;

/// What the user asked the page for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    Back,
    /// Read the processes again.
    Refresh,
    Kill {
        pid: i32,
        signal: Signal,
        identity: Option<Identity>,
    },
}

/// The Kill Process page, shown in place of the launcher's own list.
pub struct Processes {
    rows: Vec<Process>,
    query: Entity<InputState>,
    selected: usize,
    scroll: ScrollHandle,
    images: Images,
    error: Option<String>,
    /// Return was let go since it last ended a process; a held key's repeats end nothing.
    return_released: bool,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<Intent> for Processes {}

impl Processes {
    /// `rows` come in `processes::list` order: applications first.
    pub fn new(
        rows: Vec<Process>,
        images: Images,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(PROMPT));
        query.update(cx, |input, cx| input.focus(window, cx));
        let typed = cx.subscribe(&query, |view, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                view.selected = 0;
                view.scroll.set_offset(Default::default());
                cx.notify();
            }
        });
        let this = cx.weak_entity();
        let handle = window.window_handle();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if handle == window.window_handle() {
                this.update(cx, |view, cx| view.key(event, window, cx)).ok();
            }
        });
        // Return let go in another window never reaches this page.
        let blurred = cx.observe_window_activation(window, |view, window, _| {
            if !window.is_window_active() {
                view.return_released = true;
            }
        });
        Self {
            rows,
            query,
            selected: 0,
            scroll: ScrollHandle::new(),
            images,
            error: None,
            return_released: true,
            _subscriptions: [typed, keys, blurred],
        }
    }

    /// Shows a fresh snapshot; the highlight keeps its place, so it lands on the next row after
    /// the one just ended.
    pub fn set_rows(&mut self, rows: Vec<Process>, cx: &mut Context<Self>) {
        self.rows = rows;
        self.error = None;
        let count = processes::filter(&self.rows, &self.query.read(cx).value()).len();
        self.selected = self.selected.min(count.saturating_sub(1));
        cx.notify();
    }

    pub fn set_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }

    fn selected_row(&self, cx: &Context<Self>) -> Option<(i32, Option<Identity>)> {
        processes::filter(&self.rows, &self.query.read(cx).value())
            .get(self.selected)
            .map(|row| (row.pid, row.identity))
    }

    fn kill(&self, signal: Signal, cx: &mut Context<Self>) {
        if let Some((pid, identity)) = self.selected_row(cx) {
            cx.emit(Intent::Kill {
                pid,
                signal,
                identity,
            });
        }
    }

    fn key(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if self.query.read(cx).is_composing() {
            return;
        }
        let modifiers = Modifiers {
            command: stroke.modifiers.platform,
            option: stroke.modifiers.alt,
            control: stroke.modifiers.control,
            shift: stroke.modifiers.shift,
            function: false,
        };
        match stroke.key.as_str() {
            "escape" => {
                if self.query.read(cx).value().is_empty() {
                    cx.emit(Intent::Back);
                } else {
                    self.query
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
            }
            "up" | "down" => {
                let count = processes::filter(&self.rows, &self.query.read(cx).value()).len();
                self.selected = if stroke.key == "up" {
                    self.selected.saturating_sub(1)
                } else {
                    (self.selected + 1).min(count.saturating_sub(1))
                };
                self.scroll.scroll_to_item(self.selected);
                cx.notify();
            }
            "enter" => {
                if std::mem::replace(&mut self.return_released, false) {
                    self.kill(Signal::for_return(modifiers), cx);
                }
            }
            "r" if modifiers.command => cx.emit(Intent::Refresh),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for Processes {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.query.read(cx).value();
        let visible = processes::filter(&self.rows, &query);
        let selected = visible.get(self.selected).map(|row| row.pid);
        let mut previous_group = None;
        let rows: Vec<_> = visible
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let heading = (previous_group != Some(row.is_app)).then(|| {
                    let title = if row.is_app {
                        "Applications"
                    } else {
                        "Background Processes"
                    };
                    form::text(title, font::SECTION_HEADER, theme::text_secondary())
                        .px(px(spacing::MD))
                        .mt(px(if index == 0 {
                            spacing::XS
                        } else {
                            spacing::SECTION_SPACING
                        }))
                        .mb(px(spacing::SECTION_HEADER_BOTTOM))
                });
                previous_group = Some(row.is_app);
                let icon = match (&row.path, row.is_app) {
                    (Some(path), true) => self.images.file_icon(path, size::RESULT_ROW_ICON),
                    _ => self.images.row_tile(
                        "gearshape.fill",
                        IconTint::Gray,
                        size::RESULT_ROW_ICON,
                    ),
                };
                let detail = match row.memory {
                    Some(bytes) => format!("{}   PID {}", processes::memory_label(bytes), row.pid),
                    None => format!("PID {}", row.pid),
                };
                let mut label = Row::new(row.name.clone())
                    .icon(icon)
                    .height(form::metrics::ROW_MIN_HEIGHT)
                    .trailing(form::text(detail, font::KEY_CAP, theme::text_tertiary()));
                if let Some(id) = row.bundle_id.as_ref().or(row.path.as_ref()) {
                    label = label.subtitle(id.clone());
                }
                let (pid, identity) = (row.pid, row.identity);
                let item = div()
                    .id(("process", pid.unsigned_abs()))
                    .rounded(px(theme::radius::ROW))
                    .when(index == self.selected, |item| item.bg(theme::selection()))
                    .hover(|item| item.bg(theme::row_hover()))
                    .on_click(
                        cx.listener(move |view, event: &gpui_kit::ClickEvent, _, cx| {
                            view.selected = index;
                            if event.click_count() > 1 {
                                cx.emit(Intent::Kill {
                                    pid,
                                    signal: Signal::Terminate,
                                    identity,
                                });
                            }
                            cx.notify();
                        }),
                    )
                    .child(label.build());
                div().flex().flex_col().children(heading).child(item)
            })
            .collect();
        let header = page_header()
            .child(
                back_button(&mut self.images, "back-processes")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::Back))),
            )
            .child(page_search(&self.query, "processes-search", PROMPT));
        let body = if rows.is_empty() {
            let message = if self.rows.is_empty() {
                "No processes"
            } else {
                "No matching processes"
            };
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(form::text(
                    message,
                    font::ROW_TITLE,
                    theme::text_secondary(),
                ))
        } else {
            div().flex_1().min_h_0().child(
                div()
                    .id("process-rows")
                    .size_full()
                    .px(px(spacing::MD))
                    .pt(px(spacing::XS))
                    .pb(px(spacing::MD))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
            )
        };
        let bar = frosted(div().flex().items_center())
            .p(px(spacing::XS))
            .rounded_full()
            .child(
                Button::new("refresh-processes")
                    .label("Refresh")
                    .small()
                    .ghost()
                    .child(key_caps("⌘R"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::Refresh))),
            )
            .child(
                Button::new("force-kill-process")
                    .label(Signal::Kill.title())
                    .small()
                    .ghost()
                    .child(key_caps("⌘↵"))
                    .disabled(selected.is_none())
                    .on_click(cx.listener(|view, _, _, cx| view.kill(Signal::Kill, cx))),
            )
            .child(
                Button::new("kill-process")
                    .label(Signal::Terminate.title())
                    .small()
                    .ghost()
                    .child(key_caps("↵"))
                    .disabled(selected.is_none())
                    .on_click(cx.listener(|view, _, _, cx| view.kill(Signal::Terminate, cx))),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .capture_key_up(cx.listener(|view, event: &KeyUpEvent, _, _| {
                if event.keystroke.key == "enter" {
                    view.return_released = true;
                }
            }))
            .child(header)
            .child(body)
            .children(self.error.as_ref().map(|error| {
                div()
                    .px(px(size::HEADER_GUTTER))
                    .text_color(theme::destructive())
                    .text_size(px(font::ROW_TITLE))
                    .child(error.clone())
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .items_center()
                    .h(px(size::BOTTOM_BAR_HEIGHT))
                    .px(px(spacing::MD))
                    .child(bar),
            )
    }
}

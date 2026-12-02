//! The Day page in the launcher: the weather where the user is, market quotes and the rest of
//! today's events.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Disableable};
use gpui_kit::{
    AnyElement, AnyWindowHandle, Context, EventEmitter, Hsla, ScrollHandle, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use islandcast_core::day::agenda;
use islandcast_core::day::board::DayBoard;
use islandcast_core::day::weather::{self, Hour};
use islandcast_core::day::{LocalClock, TITLE};

use crate::form::text;
use crate::images::{Images, Weight};
use crate::launcher::{back_button, page_header};
use crate::theme::{self, font, radius, size, spacing};

#[cfg(test)]
mod tests;

const MARKETS_WIDTH: f32 = 250.0;
const COUNTDOWN_WIDTH: f32 = 72.0;
const ROW_HEIGHT: f32 = 24.0;

/// What the user asked of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DayIntent {
    Refresh,
    Close,
}

impl EventEmitter<DayIntent> for DayPage {}

/// Everything the page draws, handed over whole by the app.
#[derive(Clone, Debug, PartialEq)]
pub struct DaySnapshot {
    pub board: DayBoard,
    pub now: i64,
    pub clock: LocalClock,
    pub fahrenheit: bool,
}

pub struct DayPage {
    snapshot: DaySnapshot,
    images: Images,
    scroll: ScrollHandle,
    _keys: Subscription,
}

impl DayPage {
    pub fn new(images: Images, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let this = cx.weak_entity();
        let own: AnyWindowHandle = window.window_handle();
        // ⌘R refreshes while the page is on screen; the launcher leaves the keyboard to it.
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let stroke = &event.keystroke;
            let command_only = stroke.modifiers.platform
                && !stroke.modifiers.shift
                && !stroke.modifiers.alt
                && !stroke.modifiers.control;
            if window.window_handle() != own || !command_only || stroke.key != "r" {
                return;
            }
            this.update(cx, |page, cx| {
                if page.snapshot.board.is_visible() {
                    cx.stop_propagation();
                    cx.emit(DayIntent::Refresh);
                }
            })
            .ok();
        });
        Self {
            snapshot: DaySnapshot {
                board: DayBoard::default(),
                now: 0,
                clock: LocalClock::new("UTC", false),
                fahrenheit: false,
            },
            images,
            scroll: ScrollHandle::new(),
            _keys: keys,
        }
    }

    pub fn show(&mut self, snapshot: DaySnapshot, cx: &mut Context<Self>) {
        if self.snapshot != snapshot {
            self.snapshot = snapshot;
            cx.notify();
        }
    }

    fn header(&mut self, cx: &Context<Self>) -> AnyElement {
        let refresh = self.images.symbol(
            "arrow.clockwise",
            font::HEADER_ICON,
            Weight::Medium,
            theme::text_secondary(),
            size::HEADER_ICON_SLOT,
        );
        page_header()
            .child(
                back_button(&mut self.images, "day-back")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DayIntent::Close))),
            )
            .child(text(TITLE, font::SEARCH_FIELD, theme::text_primary()).flex_1())
            .child(
                Button::new("day-refresh")
                    .ghost()
                    .small()
                    .tooltip("Refresh (⌘R)")
                    .accessibility_label("Refresh")
                    .disabled(self.snapshot.board.is_loading())
                    .child(refresh)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DayIntent::Refresh))),
            )
            .into_any_element()
    }

    fn weather(&mut self) -> AnyElement {
        let DaySnapshot {
            board,
            now,
            clock,
            fahrenheit,
        } = &self.snapshot;
        let Some(place) = board.place() else {
            return hint("day-weather-hint", "Set a city in Settings › Island › Day.");
        };
        let Some(forecast) = board.weather() else {
            return if board.weather_failed() {
                hint("day-weather-error", "Weather is unavailable right now.")
            } else {
                hint("day-weather-loading", "Loading the weather…")
            };
        };
        let degrees = |hour: &Hour| weather::degrees_str(hour.celsius, *fahrenheit);
        let current = forecast.current;
        let stale = board.weather_is_stale(*now);
        let summary = div()
            .flex()
            .items_center()
            .gap(px(spacing::MD))
            .child(self.images.symbol(
                current.condition.symbol(current.is_day),
                28.0,
                Weight::Regular,
                theme::text_primary(),
                36.0,
            ))
            .child(text(
                degrees(&current),
                font::CALC_RESULT,
                theme::text_primary(),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        text(
                            place.name().to_owned(),
                            font::ROW_TITLE,
                            theme::text_primary(),
                        )
                        .overflow_hidden()
                        .text_ellipsis(),
                    )
                    .child(text(
                        current.condition.label(),
                        font::ROW_TRAILING,
                        theme::text_secondary(),
                    )),
            )
            .when(stale, |row| row.child(badge("day-weather-stale")));
        let hours: Vec<AnyElement> = forecast
            .next
            .iter()
            .map(|hour| {
                div()
                    .id(SharedString::from(format!("day-hour-{}", hour.unix)))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .gap(px(spacing::XXS))
                    .child(text(
                        clock.hour(hour.unix),
                        font::KEY_CAP,
                        theme::text_secondary(),
                    ))
                    .child(self.images.symbol(
                        hour.condition.symbol(hour.is_day),
                        15.0,
                        Weight::Regular,
                        theme::text_primary(),
                        20.0,
                    ))
                    .child(text(
                        degrees(hour),
                        font::ROW_TRAILING,
                        theme::text_primary(),
                    ))
                    .test_support()
                    .into_any_element()
            })
            .collect();
        div()
            .id("day-weather")
            .flex()
            .flex_col()
            .gap(px(spacing::XL))
            .child(summary)
            .child(div().flex().children(hours))
            .test_support()
            .into_any_element()
    }

    fn markets(&self, up: Hsla, down: Hsla) -> AnyElement {
        let board = &self.snapshot.board;
        if board.symbols().is_empty() {
            return hint(
                "day-markets-hint",
                "Add symbols in Settings › Island › Day.",
            );
        }
        let rows = board.symbols().iter().map(|symbol| {
            let quote = board.quote(symbol);
            let change = quote.and_then(|quote| quote.change_percent);
            let color = match change.map(|percent| (percent * 100.0).round()) {
                Some(value) if value > 0.0 => up,
                Some(value) if value < 0.0 => down,
                _ => theme::text_secondary(),
            };
            div()
                .id(SharedString::from(format!("day-quote-{symbol}")))
                .flex()
                .items_center()
                .h(px(ROW_HEIGHT))
                .gap(px(spacing::MD))
                .child(
                    text(symbol.clone(), font::ROW_TITLE, theme::text_primary())
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis(),
                )
                .child(text(
                    quote.map_or_else(|| "–".to_owned(), |quote| quote.price_str()),
                    font::ROW_TITLE,
                    theme::text_primary(),
                ))
                .child(
                    text(
                        quote.map_or_else(|| "–".to_owned(), |quote| quote.change_str()),
                        font::ROW_TRAILING,
                        color,
                    )
                    .w(px(64.0))
                    .flex()
                    .justify_end(),
                )
                .test_support()
        });
        div()
            .flex()
            .flex_col()
            .children(rows)
            .when(board.quotes_are_stale(self.snapshot.now), |list| {
                list.child(div().pt(px(spacing::XS)).child(badge("day-quotes-stale")))
            })
            .into_any_element()
    }

    fn events(&self) -> AnyElement {
        let DaySnapshot {
            board, now, clock, ..
        } = &self.snapshot;
        if !board.calendar().authorized {
            return hint(
                "day-events-hint",
                "Grant Calendar access in Settings › Island › Day.",
            );
        }
        if board.events().is_empty() {
            return hint("day-events-empty", "Nothing else today.");
        }
        let (shown, more) = agenda::shown(board.events());
        let rows = shown.iter().map(|event| {
            div()
                .id(SharedString::from(format!("day-event-{}", event.id)))
                .flex()
                .items_center()
                .h(px(ROW_HEIGHT))
                .gap(px(spacing::MD))
                .child(
                    text(
                        agenda::countdown(event, *now, clock),
                        font::ROW_TRAILING,
                        theme::text_secondary(),
                    )
                    .w(px(COUNTDOWN_WIDTH))
                    .flex_none(),
                )
                .child(
                    text(event.title.clone(), font::ROW_TITLE, theme::text_primary())
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis(),
                )
                .test_support()
        });
        div()
            .flex()
            .flex_col()
            .children(rows)
            .when(more > 0, |list| {
                list.child(
                    div()
                        .id("day-events-more")
                        .child(text(
                            format!("+{more} more"),
                            font::ROW_TRAILING,
                            theme::text_secondary(),
                        ))
                        .test_support(),
                )
            })
            .into_any_element()
    }
}

/// A titled card.
fn card(title: &'static str, body: AnyElement) -> gpui_kit::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(spacing::SECTION_HEADER_BOTTOM))
        .child(text(title, font::SECTION_HEADER, theme::text_secondary()))
        .child(
            div()
                .p(px(spacing::XL))
                .rounded(px(radius::CARD))
                .bg(theme::card_fill())
                .child(body),
        )
}

fn hint(id: &'static str, message: &'static str) -> AnyElement {
    div()
        .id(id)
        .child(text(message, font::ROW_TRAILING, theme::text_secondary()).whitespace_normal())
        .test_support()
        .into_any_element()
}

/// Shown while what is on screen is older than it should be or could not be refreshed.
fn badge(id: &'static str) -> AnyElement {
    div()
        .id(id)
        .flex_none()
        .px(px(spacing::SM))
        .rounded(px(radius::KEY_CAP))
        .bg(theme::control_surface())
        .child(text("Not current", font::KEY_CAP, theme::text_secondary()))
        .test_support()
        .into_any_element()
}

impl Render for DayPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (up, down) = (cx.theme().success, cx.theme().danger);
        let header = self.header(cx);
        let weather = self.weather();
        let markets = self.markets(up, down);
        let events = self.events();
        div().size_full().flex().flex_col().child(header).child(
            div()
                .id("day-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .px(px(size::HEADER_GUTTER))
                .py(px(spacing::XL))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(spacing::SECTION_SPACING))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(spacing::SECTION_SPACING))
                                .child(card("Weather", weather))
                                .child(card("Today", events)),
                        )
                        .child(card("Markets", markets).w(px(MARKETS_WIDTH)).flex_none()),
                ),
        )
    }
}

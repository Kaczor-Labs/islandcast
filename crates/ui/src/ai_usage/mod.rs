//! The island's Agents page: one card per AI account with what is left of its quota.
//!
//! The page never wakes itself. It draws the cached reports at once, and the app re-reads the
//! accounts only when the page opens or Refresh is pressed.

pub mod settings;

use std::collections::HashSet;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable};
use gpui_kit::{
    AnyElement, App, Context, ElementId, EventEmitter, FontWeight, ScrollHandle, Window, div,
    prelude::*, px,
};
use islandcast_core::ai_usage::{
    Account, Cache, Entry, Error, Pace, Report, Uuid, Window as Quota, countdown, ordered, pace,
};

use crate::form::text;
use crate::theme::{self, radius, spacing};

/// What the page asks the app for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// Re-read every account now.
    Refresh,
    /// Open the AI Usage page in Settings.
    OpenSettings,
}

pub struct Page {
    accounts: Vec<Account>,
    cache: Cache,
    checking: HashSet<Uuid>,
    clock: Box<dyn Fn() -> f64>,
    scroll: ScrollHandle,
}

impl EventEmitter<Request> for Page {}

impl Page {
    /// `clock` gives the seconds since the Unix epoch; countdowns are read from it at each draw.
    pub fn new(accounts: Vec<Account>, cache: Cache, clock: impl Fn() -> f64 + 'static) -> Self {
        Self {
            accounts,
            cache,
            checking: HashSet::new(),
            clock: Box::new(clock),
            scroll: ScrollHandle::new(),
        }
    }

    pub fn accounts(&self) -> &[Account] {
        &self.accounts
    }

    pub fn cache(&self) -> &Cache {
        &self.cache
    }

    pub fn set_accounts(&mut self, accounts: Vec<Account>, cx: &mut Context<Self>) {
        self.cache.retain(&accounts);
        self.checking
            .retain(|id| accounts.iter().any(|account| account.id == *id));
        self.accounts = accounts;
        cx.notify();
    }

    /// Marks accounts as being read and returns the ones that were not already.
    pub fn start_checking(&mut self, ids: Vec<Uuid>, cx: &mut Context<Self>) -> Vec<Uuid> {
        let started: Vec<Uuid> = ids
            .into_iter()
            .filter(|id| self.checking.insert(*id))
            .collect();
        if !started.is_empty() {
            cx.notify();
        }
        started
    }

    /// Stores one account's result; a failure keeps its last report.
    pub fn record(
        &mut self,
        id: Uuid,
        result: Result<Report, Error>,
        now: i64,
        cx: &mut Context<Self>,
    ) {
        self.checking.remove(&id);
        if self.accounts.iter().any(|account| account.id == id) {
            self.cache.record(id, result, now);
        }
        cx.notify();
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = (self.clock)() as i64;
        let this = cx.weak_entity();
        let refresh = Button::new("ai-usage-refresh")
            .label("Refresh")
            .small()
            .ghost()
            .disabled(self.accounts.is_empty() || !self.checking.is_empty())
            .on_click(move |_, _, cx| {
                this.update(cx, |_, cx| cx.emit(Request::Refresh)).ok();
            });
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .child(text("Agents", 15.0, theme::text_primary()).font_weight(FontWeight::SEMIBOLD))
            .child(refresh);
        let body = if self.accounts.is_empty() {
            let this = cx.weak_entity();
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(spacing::LG))
                .pt(px(spacing::XL * 4.0))
                .child(text("No AI accounts yet", 13.0, theme::text_secondary()))
                .child(
                    Button::new("ai-usage-settings")
                        .label("Add Account…")
                        .small()
                        .outline()
                        .on_click(move |_, _, cx| {
                            this.update(cx, |_, cx| cx.emit(Request::OpenSettings)).ok();
                        }),
                )
                .into_any_element()
        } else {
            let columns = if self.accounts.len() == 1 { 1 } else { 2 };
            let empty = Entry::default();
            div()
                .grid()
                .grid_cols(columns)
                .gap(px(spacing::LG))
                .children(ordered(&self.accounts).into_iter().map(|account| {
                    let entry = self.cache.entries.get(&account.id).unwrap_or(&empty);
                    card(account, entry, self.checking.contains(&account.id), now, cx)
                }))
                .into_any_element()
        };
        div()
            .id("ai-usage")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(px(spacing::XL + spacing::XS))
            .flex()
            .flex_col()
            .gap(px(spacing::XL))
            .child(header)
            .child(body)
    }
}

fn card(account: &Account, entry: &Entry, checking: bool, now: i64, cx: &App) -> AnyElement {
    let report = entry.report.as_ref();
    let subtitle = match report.and_then(|report| report.plan.as_deref()) {
        Some(plan) => format!("{} · {plan}", account.provider.title()),
        None => account.provider.title().to_owned(),
    };
    let status = if checking {
        Some(text("Checking…", 11.0, theme::text_tertiary()))
    } else {
        report
            .map(|report| format!("{} ago", countdown(now - report.observed_at)))
            .map(|ago| text(ago, 11.0, theme::text_tertiary()))
    };
    let header = div()
        .flex()
        .items_start()
        .justify_between()
        .gap(px(spacing::MD))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    text(account.label.clone(), 13.0, theme::text_primary())
                        .font_weight(FontWeight::SEMIBOLD)
                        .overflow_hidden()
                        .text_ellipsis(),
                )
                .child(text(subtitle, 11.0, theme::text_secondary())),
        )
        .children(status);
    let windows = report
        .into_iter()
        .flat_map(|report| report.windows.iter())
        .map(|window| quota(account.id, window, now, cx));
    let note = match (report, &entry.error) {
        (_, Some(error)) => Some((
            if report.is_some() {
                format!("Last check failed: {error}")
            } else {
                error.clone()
            },
            cx.theme().warning,
        )),
        (None, None) if !checking => Some(("Not checked yet".to_owned(), theme::text_tertiary())),
        _ => None,
    };
    div()
        .id(ElementId::Name(
            format!("ai-usage-card-{}", account.id).into(),
        ))
        .flex()
        .flex_col()
        .gap(px(spacing::MD))
        .p(px(spacing::XL))
        .rounded(px(radius::CARD))
        .bg(theme::card_fill())
        .border_1()
        .border_color(theme::border())
        .child(header)
        .children(windows)
        .children(note.map(|(note, color)| {
            div()
                .text_size(px(11.0))
                .text_color(color)
                .line_clamp(2)
                .child(note)
        }))
        .into_any_element()
}

fn quota(id: Uuid, window: &Quota, now: i64, cx: &App) -> AnyElement {
    let remaining = window.remaining_percent;
    let resets = window
        .resets_at
        .map(|reset| format!("Resets in {}", countdown(reset - now)));
    let (tag, color) = match pace(window, now) {
        Pace::Exhausted => (Some(Tag::danger().child("Used up")), cx.theme().danger),
        Pace::Ahead { runs_out_at } => (
            Some(Tag::warning().child(format!("Out in {}", countdown(runs_out_at - now)))),
            cx.theme().warning,
        ),
        Pace::Steady => (Some(Tag::success().child("On pace")), cx.theme().success),
        Pace::Unknown => (None, cx.theme().primary),
    };
    div()
        .flex()
        .flex_col()
        .gap(px(spacing::XS))
        .child(
            div()
                .flex()
                .justify_between()
                .gap(px(spacing::MD))
                .child(
                    text(window.label.clone(), 12.0, theme::text_secondary())
                        .overflow_hidden()
                        .text_ellipsis(),
                )
                .child(text(
                    format!("{remaining:.0}% left"),
                    12.0,
                    theme::text_primary(),
                )),
        )
        .child(
            Progress::new(ElementId::Name(
                format!("ai-usage-quota-{id}-{}", window.period_type).into(),
            ))
            .value(remaining as f32)
            .color(color)
            .xsmall()
            .accessibility_label(format!("{} remaining", window.label)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .min_h(px(18.0))
                .children(resets.map(|resets| text(resets, 11.0, theme::text_tertiary())))
                .children(tag.map(|tag| tag.xsmall())),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests;

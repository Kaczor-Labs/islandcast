//! The System page inside the open island, and the closed pill's warning.
//!
//! The page reads the system only while it is sampling: a baseline when it starts, a second
//! read [`FOLLOW_UP`] later, then one every [`SAMPLE_INTERVAL`]. The reads run in one task the
//! page owns, so [`SystemPage::stop`] or dropping the page cancels them at once.

use gpui_kit::base::Disableable;
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::button::Button;
use gpui_kit::{
    AnyElement, Context, EventEmitter, ScrollHandle, SharedString, Task, Window, div, prelude::*,
    px,
};
use islandcast_core::system_monitor::{
    EjectOutcome, EjectState, FOLLOW_UP, Hot, Monitor, SAMPLE_INTERVAL, Sample, Snapshot,
    disk_size, memory_size, percent, rate,
};

use crate::form::text;
use crate::images::{Images, Weight};
use crate::launcher::{back_button, page_header};
use crate::theme::{self, font, radius, spacing};

/// Reads the system once. Runs off the main thread.
pub type Read = fn() -> Sample;
/// Ejects the volume at a mount path and waits for the answer. Runs off the main thread.
pub type Eject = fn(&str) -> EjectOutcome;

/// What the page asks of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    /// Back was pressed.
    Close,
    /// The closed pill's warning changed.
    Badge(Option<Hot>),
}

const CARD_HEIGHT: f32 = 84.0;
const WARNING_GLYPH: f32 = 14.0;
const PROCESS_CPU_WIDTH: f32 = 64.0;
const PROCESS_MEMORY_WIDTH: f32 = 84.0;

pub struct SystemPage {
    read: Read,
    eject: Eject,
    images: Images,
    monitor: Monitor,
    snapshot: Option<Snapshot>,
    /// The warning last sent to the pill; `None` until the first read sends one, so a fresh
    /// page also clears a warning the pill kept from an earlier page.
    sent_badge: Option<Option<Hot>>,
    sampling: Option<Task<()>>,
    scroll: ScrollHandle,
}

impl EventEmitter<Intent> for SystemPage {}

impl SystemPage {
    pub fn new(read: Read, eject: Eject, images: Images) -> Self {
        Self {
            read,
            eject,
            images,
            monitor: Monitor::default(),
            snapshot: None,
            sent_badge: None,
            sampling: None,
            scroll: ScrollHandle::new(),
        }
    }

    /// Starts reading, unless the page already is.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        if self.sampling.is_some() {
            return;
        }
        let read = self.read;
        self.sampling = Some(cx.spawn(async move |page, cx| {
            let mut wait = FOLLOW_UP;
            // A page released since the last read must not cost another one.
            while page.upgrade().is_some() {
                let sample = cx.background_spawn(async move { read() }).await;
                if page.update(cx, |page, cx| page.record(sample, cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(wait).await;
                wait = SAMPLE_INTERVAL;
            }
        }));
    }

    /// Stops reading at once. A read under way is dropped, as is any eject still awaited; the
    /// next start begins from a fresh baseline.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.sampling.take().is_some() {
            // The last values stay on screen while the island shrinks away.
            self.monitor.stop();
            cx.notify();
        }
    }

    pub fn is_sampling(&self) -> bool {
        self.sampling.is_some()
    }

    /// The warning the closed pill shows, from the last read.
    pub fn badge(&self) -> Option<Hot> {
        self.sent_badge.flatten()
    }

    fn record(&mut self, sample: Sample, cx: &mut Context<Self>) {
        self.snapshot = Some(self.monitor.record(sample));
        let badge = self.monitor.badge();
        if self.sent_badge != Some(badge) {
            self.sent_badge = Some(badge);
            cx.emit(Intent::Badge(badge));
        }
        cx.notify();
    }

    fn eject(&mut self, path: SharedString, cx: &mut Context<Self>) {
        if !self.monitor.ejections_mut().begin(&path) {
            return;
        }
        cx.notify();
        let eject = self.eject;
        let work = path.clone();
        let outcome = cx.background_spawn(async move { eject(&work) });
        cx.spawn(async move |page, cx| {
            let outcome = outcome.await;
            page.update(cx, |page, cx| {
                page.monitor.ejections_mut().finish(&path, outcome);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn header(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let line = self
            .snapshot
            .as_ref()
            .map_or_else(|| "Reading…".to_owned(), Snapshot::home_line);
        page_header()
            .child(
                back_button(&mut self.images, "system-back").on_click(cx.listener(
                    |page, _, _, cx| {
                        page.stop(cx);
                        cx.emit(Intent::Close);
                    },
                )),
            )
            .child(text("System", font::ROW_TITLE, theme::text_primary()))
            .child(
                div()
                    .id("system-home-line")
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(text(line, font::ROW_TRAILING, theme::text_secondary())),
            )
            .into_any_element()
    }

    fn warning(&mut self, hot: Hot, cx: &Context<Self>) -> AnyElement {
        let ink = cx.theme().warning;
        div()
            .flex()
            .items_center()
            .gap(px(spacing::XS))
            .child(self.images.symbol(
                "exclamationmark.triangle.fill",
                font::ROW_TRAILING,
                Weight::Medium,
                ink,
                WARNING_GLYPH,
            ))
            .child(text(hot.label(), font::ROW_TRAILING, ink))
            .into_any_element()
    }

    fn card(
        &mut self,
        id: &'static str,
        title: &'static str,
        value: String,
        detail: String,
        hot: Option<Hot>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let warning = hot.map(|hot| self.warning(hot, cx));
        div()
            .id(id)
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h(px(CARD_HEIGHT))
            .gap(px(spacing::XXS))
            .p(px(spacing::LG))
            .rounded(px(radius::CARD))
            .bg(theme::card_fill())
            .child(text(title, font::SECTION_HEADER, theme::text_secondary()))
            .child(text(value, font::CALC_ARROW, theme::text_primary()))
            .child(text(detail, font::ROW_TRAILING, theme::text_tertiary()))
            .children(warning)
            .into_any_element()
    }

    fn resources(&mut self, snapshot: &Snapshot, cx: &Context<Self>) -> AnyElement {
        let dash = || "—".to_owned();
        let hot = snapshot.hot;
        let cpu = self.card(
            "system-cpu",
            "CPU",
            snapshot.cpu.map_or_else(dash, percent),
            "All cores".to_owned(),
            hot.cpu.then_some(Hot::Cpu),
            cx,
        );
        let memory = self.card(
            "system-memory",
            "Memory",
            memory_size(snapshot.memory.used),
            format!("of {}", memory_size(snapshot.memory.total)),
            hot.memory.then_some(Hot::Memory),
            cx,
        );
        let disk = self.card(
            "system-disk",
            "Disk",
            snapshot
                .disk
                .map_or_else(dash, |disk| format!("{} free", disk_size(disk.free))),
            snapshot.disk.map_or_else(dash, |disk| {
                format!(
                    "{} used of {}",
                    disk_size(disk.used()),
                    disk_size(disk.total)
                )
            }),
            hot.disk.then_some(Hot::Disk),
            cx,
        );
        let network = self.card(
            "system-network",
            "Network",
            snapshot
                .network
                .map_or_else(dash, |network| format!("↓ {}", rate(network.down))),
            snapshot
                .network
                .map_or_else(dash, |network| format!("↑ {}", rate(network.up))),
            None,
            cx,
        );
        section(
            "Resources",
            div()
                .flex()
                .gap(px(spacing::MD))
                .child(cpu)
                .child(memory)
                .child(disk)
                .child(network)
                .into_any_element(),
        )
    }

    fn disks(&mut self, snapshot: &Snapshot, cx: &mut Context<Self>) -> Option<AnyElement> {
        if snapshot.volumes.is_empty() {
            return None;
        }
        let rows: Vec<AnyElement> = snapshot
            .volumes
            .iter()
            .map(|volume| {
                let path = SharedString::from(volume.path.clone());
                let state = self.monitor.ejections().state(&volume.path);
                let busy = matches!(state, EjectState::Ejecting | EjectState::Ejected);
                let label = state.label();
                let warn = matches!(state, EjectState::Busy(_));
                let ink = if warn {
                    cx.theme().warning
                } else {
                    theme::text_secondary()
                };
                row(SharedString::from(format!("system-disk-{}", volume.path)))
                    .child(div().flex_1().min_w_0().overflow_hidden().child(text(
                        volume.name.clone(),
                        font::ROW_TITLE,
                        theme::text_primary(),
                    )))
                    .children(label.map(|label| text(label, font::ROW_TRAILING, ink)))
                    .child(
                        Button::new(SharedString::from(format!("system-eject-{}", volume.path)))
                            .label("Eject")
                            .outline()
                            .disabled(busy)
                            .accessibility_label(format!("Eject {}", volume.name))
                            .on_click(cx.listener(move |page, _, _, cx| {
                                page.eject(path.clone(), cx);
                            })),
                    )
                    .into_any_element()
            })
            .collect();
        Some(section(
            "Ejectable Disks",
            div().flex().flex_col().children(rows).into_any_element(),
        ))
    }

    fn processes(snapshot: &Snapshot) -> AnyElement {
        let rows: Vec<AnyElement> = snapshot
            .top
            .iter()
            .map(|process| {
                row(SharedString::from(format!(
                    "system-process-{}",
                    process.pid
                )))
                .child(div().flex_1().min_w_0().overflow_hidden().child(text(
                    process.name.clone(),
                    font::ROW_TITLE,
                    theme::text_primary(),
                )))
                .child(trailing(percent(process.cpu), PROCESS_CPU_WIDTH))
                .child(trailing(
                    memory_size(process.footprint),
                    PROCESS_MEMORY_WIDTH,
                ))
                .into_any_element()
            })
            .collect();
        section(
            "Top Processes",
            div().flex().flex_col().children(rows).into_any_element(),
        )
    }
}

fn section(title: &'static str, body: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(spacing::SECTION_HEADER_BOTTOM))
        .child(text(title, font::SECTION_HEADER, theme::text_secondary()))
        .child(body)
        .into_any_element()
}

fn row(id: SharedString) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(spacing::MD))
        .py(px(spacing::XS))
        .px(px(spacing::SM))
        .rounded(px(radius::ROW))
}

fn trailing(value: String, width: f32) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .justify_end()
        .w(px(width))
        .child(text(value, font::ROW_TRAILING, theme::text_secondary()))
        .into_any_element()
}

impl Render for SystemPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = self.header(cx);
        let body = self.snapshot.clone().map(|snapshot| {
            let resources = self.resources(&snapshot, cx);
            let disks = self.disks(&snapshot, cx);
            div()
                .flex()
                .flex_col()
                .gap(px(spacing::SECTION_SPACING))
                .child(resources)
                .children(disks)
                .child(Self::processes(&snapshot))
        });
        div()
            .id("system-page")
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .id("system-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p(px(spacing::XL))
                    .children(body),
            )
    }
}

/// The closed pill's warning: the resource's glyph and one word, in warning ink.
pub fn badge(hot: Hot, images: &mut Images, cx: &gpui_kit::App) -> AnyElement {
    let ink = cx.theme().warning;
    div()
        .id("system-badge")
        .role(gpui_kit::accesskit::Role::Status)
        .aria_label(hot.label())
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(spacing::XS))
        .child(images.symbol(
            hot.symbol(),
            font::ROW_TRAILING,
            Weight::Medium,
            ink,
            WARNING_GLYPH,
        ))
        .child(text(hot.word(), font::ROW_TRAILING, ink))
        .into_any_element()
}

#[cfg(test)]
mod tests;

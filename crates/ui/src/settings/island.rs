//! The island's capture-sharing preference and the notices it shows.

use gpui_kit::component::IndexPath;
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::{
    Context, Entity, EventEmitter, ScrollHandle, SharedString, Subscription, Window, prelude::*,
};
use islandcast_core::bluetooth::{self, THRESHOLDS};

use crate::form::{self, Row, metrics};

/// Whether the app's windows should be shared with capture tools.
pub struct ShowInCaptures(pub bool);

/// The Bluetooth battery notice settings the page asks for.
pub struct BluetoothNotice(pub bluetooth::Settings);

/// Shows the island's preferences and reports the requested values.
pub struct Island {
    shows: bool,
    bluetooth: bluetooth::Settings,
    threshold: Entity<SelectState<Vec<SharedString>>>,
    scroll: ScrollHandle,
    _threshold_picked: Subscription,
}

impl EventEmitter<ShowInCaptures> for Island {}
impl EventEmitter<BluetoothNotice> for Island {}

fn threshold_title(threshold: u8) -> SharedString {
    format!("{threshold}%").into()
}

fn threshold_index(settings: &bluetooth::Settings) -> IndexPath {
    let threshold = settings.threshold();
    IndexPath::new(
        THRESHOLDS
            .iter()
            .position(|&offered| offered >= threshold)
            .unwrap_or(THRESHOLDS.len() - 1),
    )
}

impl Island {
    pub fn new(
        shows: bool,
        bluetooth: bluetooth::Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let titles = THRESHOLDS
            .iter()
            .map(|&level| threshold_title(level))
            .collect();
        let threshold =
            cx.new(|cx| SelectState::new(titles, Some(threshold_index(&bluetooth)), window, cx));
        let picked = cx.subscribe(
            &threshold,
            |page, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                let SelectEvent::Confirm(Some(title)) = event else {
                    return;
                };
                let Some(&level) = THRESHOLDS
                    .iter()
                    .find(|&&level| threshold_title(level) == *title)
                else {
                    return;
                };
                let mut settings = page.bluetooth.clone();
                settings.bluetooth_battery_notice_threshold = level;
                cx.emit(BluetoothNotice(settings));
            },
        );
        Self {
            shows,
            bluetooth,
            threshold,
            scroll: ScrollHandle::new(),
            _threshold_picked: picked,
        }
    }

    pub fn set_bluetooth(
        &mut self,
        settings: bluetooth::Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = threshold_index(&settings);
        self.threshold.update(cx, |select, cx| {
            select.set_selected_index(Some(index), window, cx)
        });
        self.bluetooth = settings;
        cx.notify();
    }

    pub fn set_shows(&mut self, shows: bool, cx: &mut Context<Self>) {
        self.shows = shows;
        cx.notify();
    }
}

impl Render for Island {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let label = "Show in screenshots and videos";
        let sharing = Row::new(label)
            .subtitle("When off, Islandcast asks macOS to exclude its windows from captures.")
            .trailing(form::switch(
                "show-in-captures",
                label,
                self.shows,
                move |shows, _, cx| {
                    this.update(cx, |_, cx| cx.emit(ShowInCaptures(shows))).ok();
                },
            ));
        let notices = self.bluetooth.bluetooth_battery_notice_enabled;
        let label = "Low Bluetooth battery";
        let battery = Row::new(label)
            .subtitle("Shows when a connected accessory runs low. Click the notice to hide it for 4 hours.")
            .trailing(form::switch("bluetooth-battery-notice", label, notices, {
                let (this, settings) = (cx.weak_entity(), self.bluetooth.clone());
                move |enabled, _, cx| {
                    let mut settings = settings.clone();
                    settings.bluetooth_battery_notice_enabled = enabled;
                    this.update(cx, |_, cx| cx.emit(BluetoothNotice(settings))).ok();
                }
            }));
        let threshold = Row::new("Notify at").trailing(form::popup(
            &self.threshold,
            "bluetooth-battery-threshold",
            "Notify at",
            metrics::FIELD_WIDTH,
            notices,
        ));
        form::page(
            "settings-island",
            &self.scroll,
            vec![
                form::section(Some("Island"), vec![sharing.build()]),
                form::section(
                    Some("Island Notices"),
                    vec![battery.build(), threshold.build()],
                ),
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{TestAppContext, WindowOptions};

    use super::*;

    #[gpui_kit::test]
    fn the_switch_reports_an_intent_and_reflects_the_saved_value(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, page) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| Island::new(true, Default::default(), window, cx))
                })
            })
            .expect("the window opens");
        let requested = Rc::new(Cell::new(None));
        cx.update(|cx| {
            let requested = requested.clone();
            cx.subscribe(&page, move |_, change: &ShowInCaptures, _| {
                requested.set(Some(change.0));
            })
            .detach();
        });
        cx.update_window(window, |_, window, cx| {
            window.click("show-in-captures", cx);
        })
        .expect("the window is open");
        assert_eq!(requested.take(), Some(false));

        cx.update(|cx| page.update(cx, |page, cx| page.set_shows(false, cx)));
        cx.update_window(window, |_, window, cx| {
            window.click("show-in-captures", cx);
        })
        .expect("the window is open");
        assert_eq!(requested.take(), Some(true));
    }
}

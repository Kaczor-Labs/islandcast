//! Low disk space and low battery: the island's alert row and the Island page's settings.

use gpui_kit::component::IndexPath;
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, SharedString, Subscription, Window, div, prelude::*,
    px,
};
use islandcast_core::system_notices::{BATTERY_THRESHOLDS, DISK_FLOORS_GB, Notice, Settings};

use crate::form::{self, Row, metrics, text};
use crate::theme;

/// The pill's row for `notice`: a symbol and one line, in the pill's dark tint.
pub(crate) fn activity(notice: Notice, images: &mut crate::images::Images) -> gpui_kit::Div {
    let tint = match notice {
        Notice::LowBattery { .. } => theme::destructive(),
        Notice::LowDisk { .. } => theme::text_primary(),
    };
    let icon = images.symbol(
        notice.symbol(),
        12.0,
        crate::images::Weight::Regular,
        tint,
        14.0,
    );
    div()
        .flex()
        .items_center()
        .size_full()
        .overflow_hidden()
        .px(px(theme::spacing::MD))
        .gap(px(theme::spacing::SM))
        .child(icon)
        .child(
            text(notice.text(), theme::font::BAR, theme::text_primary())
                .min_w_0()
                .text_ellipsis(),
        )
}

/// The user changed one of the notice settings; carries all of them.
pub struct Changed(pub Settings);

type Choices = Entity<SelectState<Vec<SharedString>>>;

/// The Island page's Notices section. It holds the settings it shows and reports each change.
pub struct SettingsSection {
    settings: Settings,
    floor: Choices,
    battery: Choices,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<Changed> for SettingsSection {}

impl SettingsSection {
    pub fn new(settings: Settings, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = settings.clamped();
        let mut choices = |titles: Vec<SharedString>, selected: usize, cx: &mut Context<Self>| {
            cx.new(|cx| SelectState::new(titles, Some(IndexPath::new(selected)), window, cx))
        };
        let floor = choices(
            DISK_FLOORS_GB.map(floor_title).to_vec(),
            nearest(&DISK_FLOORS_GB, settings.disk_floor_gb),
            cx,
        );
        let battery = choices(
            BATTERY_THRESHOLDS.map(percent_title).to_vec(),
            nearest(&BATTERY_THRESHOLDS, settings.battery_percent),
            cx,
        );
        let subscriptions = [
            cx.subscribe(
                &floor,
                |section, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                    let SelectEvent::Confirm(Some(title)) = event else {
                        return;
                    };
                    if let Some(gb) = DISK_FLOORS_GB
                        .into_iter()
                        .find(|gb| floor_title(*gb) == *title)
                    {
                        section.change(
                            Settings {
                                disk_floor_gb: gb,
                                ..section.settings
                            },
                            cx,
                        );
                    }
                },
            ),
            cx.subscribe(
                &battery,
                |section, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                    let SelectEvent::Confirm(Some(title)) = event else {
                        return;
                    };
                    if let Some(percent) = BATTERY_THRESHOLDS
                        .into_iter()
                        .find(|percent| percent_title(*percent) == *title)
                    {
                        section.change(
                            Settings {
                                battery_percent: percent,
                                ..section.settings
                            },
                            cx,
                        );
                    }
                },
            ),
        ];
        Self {
            settings,
            floor,
            battery,
            _subscriptions: subscriptions,
        }
    }

    fn change(&mut self, settings: Settings, cx: &mut Context<Self>) {
        if self.settings != settings {
            self.settings = settings;
            cx.emit(Changed(settings));
            cx.notify();
        }
    }

    fn switch(
        &self,
        id: &'static str,
        label: &'static str,
        checked: bool,
        apply: fn(Settings, bool) -> Settings,
        cx: &Context<Self>,
    ) -> form::Toggle {
        let this = cx.weak_entity();
        form::switch(id, label, checked, move |value, _, cx| {
            this.update(cx, |section, cx| {
                section.change(apply(section.settings, value), cx);
            })
            .ok();
        })
    }
}

fn floor_title(gb: u32) -> SharedString {
    format!("{gb} GB").into()
}

fn percent_title(percent: u8) -> SharedString {
    format!("{percent}%").into()
}

fn nearest<T: Copy + Into<i64>>(options: &[T], value: T) -> usize {
    let value = value.into();
    (0..options.len())
        .min_by_key(|index| (options[*index].into() - value).abs())
        .unwrap_or_default()
}

impl Render for SettingsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.settings;
        let disk = Row::new("Low disk space")
            .subtitle("Shows in the island when the startup disk runs low.")
            .trailing(self.switch(
                "system-notices-disk",
                "Low disk space",
                settings.disk_enabled,
                |settings, disk_enabled| Settings {
                    disk_enabled,
                    ..settings
                },
                cx,
            ));
        let floor = Row::new("Free space below").trailing(form::popup(
            &self.floor,
            "system-notices-disk-floor",
            "Free space below",
            metrics::FIELD_WIDTH,
            settings.disk_enabled,
        ));
        let battery = Row::new("Low battery")
            .subtitle("Shows in the island while running on battery.")
            .trailing(self.switch(
                "system-notices-battery",
                "Low battery",
                settings.battery_enabled,
                |settings, battery_enabled| Settings {
                    battery_enabled,
                    ..settings
                },
                cx,
            ));
        let threshold = Row::new("Battery at or below").trailing(form::popup(
            &self.battery,
            "system-notices-battery-threshold",
            "Battery at or below",
            metrics::FIELD_WIDTH,
            settings.battery_enabled,
        ));
        let rows: Vec<AnyElement> = vec![
            disk.build(),
            floor.build(),
            battery.build(),
            threshold.build(),
        ];
        form::section(Some("Notices"), rows)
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
    fn a_switch_reports_all_settings_with_its_change(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, section) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| SettingsSection::new(Settings::default(), window, cx))
                })
            })
            .expect("the window opens");
        let reported = Rc::new(Cell::new(None));
        cx.update(|cx| {
            let reported = reported.clone();
            cx.subscribe(&section, move |_, change: &Changed, _| {
                reported.set(Some(change.0));
            })
            .detach();
        });
        cx.update_window(window, |_, window, cx| {
            window.click("system-notices-battery", cx);
        })
        .expect("the window is open");
        assert_eq!(
            reported.take(),
            Some(Settings {
                battery_enabled: false,
                ..Settings::default()
            })
        );
    }
}

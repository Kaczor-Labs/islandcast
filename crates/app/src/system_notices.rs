//! Low disk space and low battery notices: macOS readings in, the pill's row out. Readings
//! arrive on power source changes, on wake and when the launcher opens; nothing polls.

use std::rc::{Rc, Weak};

use gpui_kit::{App, AppContext, AsyncApp};
use islandcast::{images, now};
use islandcast_core::island::PILL_WIDTH;
use islandcast_core::system_notices::Settings;
use islandcast_mac::system_notices::{free_disk_bytes, on_power_changed, on_wake, power};
use islandcast_ui::system_notices::{Changed, SettingsSection};

use crate::Island;

pub(super) fn setup(island: &Rc<Island>, cx: &mut App) {
    let settings = island.view.read(cx).palette().preferences.system_notices;
    island.system_notices.borrow_mut().set_settings(settings);
    let section = island.settings.window.update(cx, |_, window, cx| {
        cx.new(|cx| SettingsSection::new(settings, window, cx))
    });
    if let Ok(section) = section {
        island.settings.island.update(cx, |page, cx| {
            page.attach_notices(section.clone().into());
            cx.notify();
        });
        cx.subscribe(&section, {
            let island = Rc::downgrade(island);
            move |_, change: &Changed, cx| {
                let (island, settings) = (island.clone(), change.0);
                cx.spawn(async move |cx| {
                    if let Some(island) = island.upgrade() {
                        island.set_notice_settings(settings, cx);
                    }
                })
                .detach();
            }
        })
        .detach();
    }
    on_power_changed(probe_later(island, cx));
    on_wake(probe_later(island, cx));
    island.probe_system(cx);
}

/// A callback for macOS events that probes once gpui has let go of the app state.
fn probe_later(island: &Rc<Island>, cx: &App) -> impl Fn() + 'static {
    let executor = cx.foreground_executor().clone();
    let app = cx.to_async();
    let island = Rc::downgrade(island);
    move || {
        let (island, app) = (island.clone(), app.clone());
        executor
            .spawn(async move {
                if let Some(island) = island.upgrade() {
                    app.update(|cx| island.probe_system(cx));
                }
            })
            .detach();
    }
}

fn unix_now() -> u64 {
    now() as u64
}

impl Island {
    /// Reads the battery and the startup disk, then redraws the pill's notice.
    pub(super) fn probe_system(self: &Rc<Self>, cx: &mut App) {
        {
            let mut monitor = self.system_notices.borrow_mut();
            monitor.set_power(power());
            if let Some(free) = free_disk_bytes() {
                monitor.set_free_bytes(free);
            }
        }
        self.show_system_notice(cx);
    }

    fn set_notice_settings(self: &Rc<Self>, settings: Settings, cx: &mut AsyncApp) {
        self.edit_palette(cx, |palette| {
            palette.preferences.system_notices = settings;
        });
        self.system_notices.borrow_mut().set_settings(settings);
        cx.update(|cx| self.show_system_notice(cx));
    }

    fn show_system_notice(self: &Rc<Self>, cx: &mut App) {
        let notice = self.system_notices.borrow().notice(unix_now());
        let width = notice.map_or(PILL_WIDTH, |notice| {
            (50.0 + 7.0 * notice.text().chars().count() as f64).clamp(PILL_WIDTH, 460.0)
        });
        let weak = Rc::downgrade(self);
        let dismiss = Rc::new(move |cx: &mut App| {
            let weak: Weak<Island> = weak.clone();
            // The pill calls this from its own listener, so it redraws after that returns.
            cx.defer(move |cx| {
                let Some(island) = weak.upgrade() else {
                    return;
                };
                let shown = island.system_notices.borrow().notice(unix_now());
                if let Some(shown) = shown {
                    island
                        .system_notices
                        .borrow_mut()
                        .dismiss(shown.kind(), unix_now());
                }
                island.show_system_notice(cx);
            });
        });
        self.pill_view.update(cx, |pill, cx| {
            pill.set_system_notice(notice, dismiss, images(), cx);
        });
        if self.system_pill_width.replace(width) != width {
            let island = self.clone();
            cx.spawn(async move |cx| {
                if island.pill.is_visible() {
                    island.place_now(cx);
                }
            })
            .detach();
        }
    }
}

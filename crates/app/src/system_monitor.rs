//! Wires the System Monitor: its launcher command, its page and the closed pill's warning.
//! The launcher owns the page; this holds it weakly, so putting the page away ends its reads.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{App, AppContext, AsyncApp, EntityId, WeakEntity};
use islandcast_core::launcher::command::{self, Command};
use islandcast_mac::system_monitor::{eject, sample};
use islandcast_ui::system_monitor::{Intent, SystemPage};

use super::Island;

#[derive(Default)]
pub(super) struct SystemMonitor {
    page: RefCell<Option<WeakEntity<SystemPage>>>,
}

impl SystemMonitor {
    fn page(&self) -> Option<gpui_kit::Entity<SystemPage>> {
        self.page.borrow().as_ref().and_then(WeakEntity::upgrade)
    }
}

/// Lists the launcher's System Monitor command while the feature is on.
pub(super) fn publish(island: &Island, enabled: bool, cx: &mut App) {
    let id = Command::SystemMonitor.id();
    island.view.update(cx, |view, cx| {
        let entries = command::entries()
            .into_iter()
            .filter(|entry| enabled && entry.id == id);
        view.palette_mut()
            .index
            .replace_commands(|entry| entry == id, entries);
        cx.notify();
    });
}

/// Opens the System page in the island and starts reading.
pub(super) fn show(island: &Rc<Island>, cx: &mut AsyncApp) {
    if !island.launcher.is_visible() {
        island.show(cx);
    }
    let _ = island.window.update(cx, |_, _, cx| {
        let page = cx.new(|_| SystemPage::new(sample, eject, islandcast::images()));
        cx.subscribe(&page, {
            let island = island.clone();
            move |_, intent: &Intent, cx| match *intent {
                Intent::Close => {
                    let island = island.clone();
                    cx.spawn(async move |cx| put_away(&island, cx)).detach();
                }
                Intent::Badge(badge) => island.pill_view.update(cx, |pill, cx| {
                    pill.set_system_badge(badge, islandcast::images(), cx);
                }),
            }
        })
        .detach();
        page.update(cx, |page, cx| page.start(cx));
        island.system_monitor.page.replace(Some(page.downgrade()));
        island.view.update(cx, |view, cx| {
            view.show_page_closed_by_escape(page.into(), cx)
        });
    });
}

/// Stops reading at once; called as the island starts to close.
pub(super) fn stop(island: &Island, cx: &mut AsyncApp) {
    if let Some(page) = island.system_monitor.page() {
        page.update(cx, |page, cx| page.stop(cx));
    }
}

/// Takes the System page out of the launcher, which releases it and its reads.
pub(super) fn put_away(island: &Island, cx: &mut AsyncApp) {
    let Some(page) = island
        .system_monitor
        .page
        .take()
        .and_then(|page| page.upgrade())
    else {
        return;
    };
    let id: EntityId = page.entity_id();
    drop(page);
    let _ = island.window.update(cx, |_, window, cx| {
        island.view.update(cx, |view, cx| {
            if view.shows_page(id) {
                view.close_page(window, cx);
            }
        });
    });
}

/// Applies the Island page's System Monitor switch and stores it.
pub(super) fn set_enabled(island: &Rc<Island>, enabled: bool, cx: &mut AsyncApp) {
    island.edit_palette(cx, |palette| {
        palette.preferences.system_monitor_enabled = enabled;
    });
    island
        .settings
        .island
        .update(cx, |page, cx| page.set_system_monitor(enabled, cx));
    cx.update(|cx| publish(island, enabled, cx));
    if !enabled {
        stop(island, cx);
        put_away(island, cx);
        island.pill_view.update(cx, |pill, cx| {
            pill.set_system_badge(None, islandcast::images(), cx);
        });
    }
}

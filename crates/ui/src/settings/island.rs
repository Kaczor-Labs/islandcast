//! The island's capture-sharing preference.

use gpui_kit::{Context, EventEmitter, ScrollHandle, Window, prelude::*};

use crate::form::{self, Row};

/// Whether the app's windows should be shared with capture tools.
pub struct ShowInCaptures(pub bool);

/// Whether the System Monitor page and its pill warning are on.
pub struct SystemMonitorEnabled(pub bool);

/// Shows the application's capture preference and reports the requested value.
pub struct Island {
    shows: bool,
    system_monitor: bool,
    scroll: ScrollHandle,
}

impl EventEmitter<ShowInCaptures> for Island {}
impl EventEmitter<SystemMonitorEnabled> for Island {}

impl Island {
    pub fn new(shows: bool) -> Self {
        Self {
            shows,
            system_monitor: false,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn with_system_monitor(mut self, enabled: bool) -> Self {
        self.system_monitor = enabled;
        self
    }

    pub fn set_system_monitor(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.system_monitor = enabled;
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
        let this = cx.weak_entity();
        let label = "System Monitor";
        let monitor = Row::new(label)
            .subtitle(
                "Adds a System page to the launcher and a warning to the island when CPU, \
                 memory or the startup disk runs hot. Reads only while the page is open.",
            )
            .trailing(form::switch(
                "system-monitor",
                label,
                self.system_monitor,
                move |enabled, _, cx| {
                    this.update(cx, |_, cx| cx.emit(SystemMonitorEnabled(enabled)))
                        .ok();
                },
            ));
        form::page(
            "settings-island",
            &self.scroll,
            vec![form::section(
                Some("Island"),
                vec![sharing.build(), monitor.build()],
            )],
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
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                    cx.new(|_| Island::new(true))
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

    #[gpui_kit::test]
    fn the_system_monitor_switch_starts_off_and_reports_an_intent(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, page) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                    cx.new(|_| Island::new(true))
                })
            })
            .expect("the window opens");
        let requested = Rc::new(Cell::new(None));
        cx.update(|cx| {
            let requested = requested.clone();
            cx.subscribe(&page, move |_, change: &SystemMonitorEnabled, _| {
                requested.set(Some(change.0));
            })
            .detach();
        });
        cx.update_window(window, |_, window, cx| {
            window.click("system-monitor", cx);
        })
        .expect("the window is open");
        assert_eq!(requested.take(), Some(true));
    }
}

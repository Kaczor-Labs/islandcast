//! The Mac Tools page: six Finder switches with Undo All, and Touch ID for sudo.
//!
//! The page reads nothing itself. It asks the app for a reading when it is first drawn and
//! when its window comes forward, so nothing runs while it is out of sight.

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::{
    Context, EventEmitter, ScrollHandle, SharedString, Subscription, Window, prelude::*,
};
use islandcast_core::mac_tools::{TouchIdStatus, Tweak, TweakState};

use crate::form::{self, Row};

/// The page's message after a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Done(SharedString),
    Problem(SharedString),
}

/// What the app last read, and whether it is working.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct Values {
    /// Empty until the first reading.
    pub tweaks: Vec<TweakState>,
    pub corrupt_journal: bool,
    /// `None` until read, or when `sudo_local` can't be read.
    pub touch_id: Option<TouchIdStatus>,
    pub busy: bool,
    pub notice: Option<Notice>,
}

/// A request for the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Read the switches and Touch ID again.
    Refresh,
    Switch(Tweak, bool),
    UndoAll,
    TouchId(bool),
}

pub struct MacTools {
    values: Values,
    /// The first drawing asked for a reading.
    requested: bool,
    pending: Option<Change>,
    scroll: ScrollHandle,
    _activation: Subscription,
}

impl EventEmitter<Change> for MacTools {}

impl MacTools {
    pub fn new(values: Values, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let activation = cx.observe_window_activation(window, |page, window, cx| {
            if window.is_window_active() && page.requested && !page.values.busy {
                page.request(Change::Refresh, cx);
            }
        });
        Self {
            values,
            requested: false,
            pending: None,
            scroll: ScrollHandle::new(),
            _activation: activation,
        }
    }

    pub fn set_values(&mut self, values: Values, cx: &mut Context<Self>) {
        let changed = values != self.values;
        self.values = values;
        if let (false, Some(next)) = (self.values.busy, self.pending) {
            self.pending = None;
            self.request(next, cx);
            return;
        }
        if changed {
            cx.notify();
        }
    }

    /// Sends `change` unless one is already running; the page shows it as working.
    pub fn request(&mut self, change: Change, cx: &mut Context<Self>) {
        self.requested = true;
        if self.values.busy {
            if change == Change::UndoAll {
                self.pending = Some(change);
            }
            return;
        }
        self.values.busy = true;
        self.values.notice = None;
        cx.emit(change);
        cx.notify();
    }

    fn finder_rows(&self, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        let locked = self.values.busy || self.values.corrupt_journal;
        let mut rows: Vec<_> = Tweak::ALL
            .into_iter()
            .map(|tweak| {
                let state = self.values.tweaks.iter().find(|state| state.tweak == tweak);
                let on = state.and_then(|state| state.on);
                let managed = state.is_some_and(|state| state.managed);
                let page = cx.weak_entity();
                let mut row = Row::new(tweak.title()).trailing(
                    form::switch(
                        tweak.id(),
                        tweak.title(),
                        on == Some(true),
                        move |on, _, cx| {
                            page.update(cx, |page, cx| page.request(Change::Switch(tweak, on), cx))
                                .ok();
                        },
                    )
                    .disabled(locked || managed || on.is_none()),
                );
                if managed {
                    row = row.subtitle("Managed by a configuration profile.");
                } else if state.is_some() && on.is_none() {
                    row = row.subtitle("Couldn’t read the current value.");
                }
                row.build()
            })
            .collect();
        let changed = self.values.tweaks.iter().any(|state| state.changed);
        rows.push(
            Row::new("Undo All Finder Tweaks")
                .subtitle("Puts back every Finder value Islandcast changed.")
                .trailing(
                    Button::new("mac-tools-undo-all")
                        .small()
                        .label("Undo All")
                        .disabled(locked || !changed)
                        .on_click(cx.listener(|page, _, _, cx| page.request(Change::UndoAll, cx))),
                )
                .build(),
        );
        rows
    }

    fn touch_id_row(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let status = match self.values.touch_id {
            Some(TouchIdStatus::Enabled) => "Enabled",
            Some(TouchIdStatus::NotEnabled) => "Not enabled",
            None if self.values.busy => "Checking…",
            None => "Couldn’t read /etc/pam.d/sudo_local.",
        };
        let enabled = self.values.touch_id == Some(TouchIdStatus::Enabled);
        Row::new("Touch ID for sudo")
            .subtitle(status)
            .trailing(
                Button::new("mac-tools-touch-id")
                    .small()
                    .label(if enabled { "Disable…" } else { "Enable…" })
                    .disabled(self.values.busy || self.values.touch_id.is_none())
                    .on_click(cx.listener(move |page, _, _, cx| {
                        page.request(Change::TouchId(!enabled), cx);
                    })),
            )
            .build()
    }
}

impl Render for MacTools {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.requested {
            self.requested = true;
            self.values.busy = true;
            cx.defer_in(window, |_, _, cx| cx.emit(Change::Refresh));
        }
        let mut sections = vec![
            form::section(Some("Finder"), self.finder_rows(cx)),
            form::section(Some("Security"), vec![self.touch_id_row(cx)]),
        ];
        let notice = if self.values.corrupt_journal {
            Some(Alert::warning(
                "mac-tools-notice",
                "The Mac Tools journal is damaged, so Finder changes are blocked. Nothing was overwritten.",
            ))
        } else {
            self.values.notice.as_ref().map(|notice| match notice {
                Notice::Done(message) => Alert::success("mac-tools-notice", message.clone()),
                Notice::Problem(message) => Alert::warning("mac-tools-notice", message.clone()),
            })
        };
        if let Some(notice) = notice {
            sections.push(notice.into_any_element());
        }
        form::page("settings-mac-tools", &self.scroll, sections)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext, TestAppContext, VisualTestContext, WindowOptions};

    use super::*;

    #[gpui_kit::test]
    fn the_page_asks_for_a_reading_once_and_sends_a_switch(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        let (handle, page) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    let page = cx.new(|cx| MacTools::new(Values::default(), window, cx));
                    window
                        .subscribe(&page, cx, move |_, change, _, _| {
                            seen.borrow_mut().push(*change);
                        })
                        .detach();
                    page
                })
            })
            .expect("the test page opens");
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .expect("the test page is open");
        cx.run_until_parked();
        assert_eq!(*asked.borrow(), [Change::Refresh]);
        let tweaks = Tweak::ALL
            .into_iter()
            .map(|tweak| TweakState {
                tweak,
                on: Some(false),
                managed: false,
                changed: false,
            })
            .collect();
        cx.update(|cx| {
            page.update(cx, |page, cx| {
                page.set_values(
                    Values {
                        tweaks,
                        touch_id: Some(TouchIdStatus::NotEnabled),
                        ..Values::default()
                    },
                    cx,
                );
            });
        });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click(Tweak::PathBar.id(), cx);
        })
        .expect("the test page is open");
        assert_eq!(
            *asked.borrow(),
            [Change::Refresh, Change::Switch(Tweak::PathBar, true)]
        );
        cx.update(|cx| assert!(page.read(cx).values.busy));
    }

    #[gpui_kit::test]
    fn undo_all_before_first_render_skips_duplicate_refresh(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        let (handle, _) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    let page = cx.new(|cx| MacTools::new(Values::default(), window, cx));
                    window
                        .subscribe(&page, cx, move |_, change, _, _| {
                            seen.borrow_mut().push(*change);
                        })
                        .detach();
                    page.update(cx, |page, cx| page.request(Change::UndoAll, cx));
                    page
                })
            })
            .expect("the test page opens");
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .expect("the test page is open");
        cx.run_until_parked();
        assert_eq!(*asked.borrow(), [Change::UndoAll]);
    }

    #[gpui_kit::test]
    fn undo_all_while_initial_refresh_is_busy_runs_after_refresh(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        let (handle, page) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    let page = cx.new(|cx| MacTools::new(Values::default(), window, cx));
                    window
                        .subscribe(&page, cx, move |_, change, _, _| {
                            seen.borrow_mut().push(*change);
                        })
                        .detach();
                    page
                })
            })
            .expect("the test page opens");
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .expect("the test page is open");
        cx.run_until_parked();
        assert_eq!(*asked.borrow(), [Change::Refresh]);
        cx.update(|cx| assert!(page.read(cx).values.busy));
        cx.update(|cx| {
            page.update(cx, |page, cx| page.request(Change::UndoAll, cx));
            page.update(cx, |page, cx| page.set_values(Values::default(), cx));
        });
        assert_eq!(*asked.borrow(), [Change::Refresh, Change::UndoAll]);
        cx.update(|cx| assert!(page.read(cx).values.busy));
    }

    #[gpui_kit::test]
    fn undo_all_right_after_activation_waits_for_its_refresh(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        let (handle, page) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    let page = cx.new(|cx| MacTools::new(Values::default(), window, cx));
                    window
                        .subscribe(&page, cx, move |_, change, _, _| {
                            seen.borrow_mut().push(*change);
                        })
                        .detach();
                    page
                })
            })
            .expect("the test page opens");
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .expect("the test page is open");
        cx.run_until_parked();
        cx.update(|cx| page.update(cx, |page, cx| page.set_values(Values::default(), cx)));
        VisualTestContext::from_window(handle, cx).deactivate_window();
        cx.update_window(handle, |_, window, _| window.activate_window())
            .expect("the test page is open");
        cx.run_until_parked();
        assert_eq!(*asked.borrow(), [Change::Refresh, Change::Refresh]);
        cx.update(|cx| page.update(cx, |page, cx| page.request(Change::UndoAll, cx)));
        assert_eq!(*asked.borrow(), [Change::Refresh, Change::Refresh]);
        cx.update(|cx| page.update(cx, |page, cx| page.set_values(Values::default(), cx)));
        assert_eq!(
            *asked.borrow(),
            [Change::Refresh, Change::Refresh, Change::UndoAll]
        );
    }
}

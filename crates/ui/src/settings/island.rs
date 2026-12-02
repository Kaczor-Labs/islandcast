//! The island's capture-sharing preference and the Alarms switches.

use gpui_kit::{Context, EventEmitter, ScrollHandle, Window, prelude::*};

use crate::form::{self, Row};

/// Whether the app's windows should be shared with capture tools.
pub struct ShowInCaptures(pub bool);

/// A change asked for on the Alarms switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlarmsChange {
    Enabled(bool),
    Sound(bool),
}

/// Shows the application's capture preference and the Alarms switches, and reports the requested
/// values.
pub struct Island {
    shows: bool,
    alarms: bool,
    alarm_sound: bool,
    scroll: ScrollHandle,
}

impl EventEmitter<ShowInCaptures> for Island {}
impl EventEmitter<AlarmsChange> for Island {}

impl Island {
    pub fn new(shows: bool) -> Self {
        Self {
            shows,
            alarms: true,
            alarm_sound: true,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn set_shows(&mut self, shows: bool, cx: &mut Context<Self>) {
        self.shows = shows;
        cx.notify();
    }

    pub fn set_alarms(&mut self, enabled: bool, sound: bool, cx: &mut Context<Self>) {
        self.alarms = enabled;
        self.alarm_sound = sound;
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
        let label = "Island Alarms";
        let alarms = Row::new(label)
            .subtitle("Alarms you set from the launcher ring on the island.")
            .feature()
            .trailing(form::switch(
                "alarms-enabled",
                label,
                self.alarms,
                move |on, _, cx| {
                    this.update(cx, |_, cx| cx.emit(AlarmsChange::Enabled(on)))
                        .ok();
                },
            ));
        let this = cx.weak_entity();
        let label = "Play a sound";
        let sound = Row::new(label)
            .subtitle("Plays the system's Glass sound once when an alarm rings.")
            .trailing(
                form::switch("alarm-sound", label, self.alarm_sound, move |on, _, cx| {
                    this.update(cx, |_, cx| cx.emit(AlarmsChange::Sound(on)))
                        .ok();
                })
                .disabled(!self.alarms),
            );
        form::page(
            "settings-island",
            &self.scroll,
            vec![
                form::section(Some("Island"), vec![sharing.build()]),
                form::section(
                    Some("Alarms"),
                    vec![alarms.build(), form::gated(self.alarms, sound.build())],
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
    fn the_alarm_switches_report_intents(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, page) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                    cx.new(|_| Island::new(true))
                })
            })
            .expect("the window opens");
        let requested = Rc::new(std::cell::RefCell::new(Vec::new()));
        cx.update(|cx| {
            let requested = requested.clone();
            cx.subscribe(&page, move |_, change: &AlarmsChange, _| {
                requested.borrow_mut().push(*change);
            })
            .detach();
        });
        cx.update_window(window, |_, window, cx| {
            window.click("alarm-sound", cx);
            window.click("alarms-enabled", cx);
        })
        .expect("the window is open");
        assert_eq!(
            *requested.borrow(),
            [AlarmsChange::Sound(false), AlarmsChange::Enabled(false)]
        );
    }
}

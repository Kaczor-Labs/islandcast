//! The island's settings: capture sharing and the Day page.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::Sizable;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, EventEmitter, ScrollHandle, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use islandcast_core::day::DaySettings;
use islandcast_core::day::agenda::CalendarAccess;

use crate::form::{self, Row, metrics, text};
use crate::theme::{self, spacing};

const FIELD_WIDTH: f32 = 200.0;

/// Whether the app's windows should be shared with capture tools.
pub struct ShowInCaptures(pub bool);

/// What the Day section shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DayValues {
    pub settings: DaySettings,
    pub calendar: CalendarAccess,
}

/// A change the user asked for in the Day section. A city is looked up before it is saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DayChange {
    Enabled(bool),
    City(String),
    Symbols(String),
    GrantCalendarAccess,
}

/// Shows the application's capture preference and the Day page's settings, and reports the
/// requested values.
pub struct Island {
    shows: bool,
    day: DayValues,
    city_error: Option<SharedString>,
    city: Entity<InputState>,
    symbols: Entity<InputState>,
    scroll: ScrollHandle,
    _fields: [Subscription; 2],
}

impl EventEmitter<ShowInCaptures> for Island {}
impl EventEmitter<DayChange> for Island {}

impl Island {
    pub fn new(shows: bool, day: DayValues, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |value: String,
                     placeholder: &'static str,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder);
                state.set_value(value, window, cx);
                state
            })
        };
        let city = field(
            day.settings
                .place
                .as_ref()
                .map(|place| place.name().to_owned())
                .unwrap_or_default(),
            "Berlin",
            window,
            cx,
        );
        let symbols = field(
            day.settings.symbols.clone(),
            "AAPL, MSFT, ^GSPC",
            window,
            cx,
        );
        let on_return = |field: &Entity<InputState>,
                         change: fn(String) -> DayChange,
                         cx: &mut Context<Self>| {
            cx.subscribe(field, move |_, field, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    cx.emit(change(field.read(cx).value().to_string()));
                }
            })
        };
        let fields = [
            on_return(&city, DayChange::City, cx),
            on_return(&symbols, DayChange::Symbols, cx),
        ];
        Self {
            shows,
            day,
            city_error: None,
            city,
            symbols,
            scroll: ScrollHandle::new(),
            _fields: fields,
        }
    }

    pub fn set_shows(&mut self, shows: bool, cx: &mut Context<Self>) {
        self.shows = shows;
        cx.notify();
    }

    /// The saved Day settings; a saved city clears the last lookup's error.
    pub fn set_day(&mut self, day: DayValues, cx: &mut Context<Self>) {
        if self.day.settings.place != day.settings.place {
            self.city_error = None;
        }
        self.day = day;
        cx.notify();
    }

    /// Why the typed city was not saved, shown under its field.
    pub fn set_city_error(&mut self, error: Option<SharedString>, cx: &mut Context<Self>) {
        self.city_error = error;
        cx.notify();
    }

    fn day_rows(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let this = cx.weak_entity();
        let DayValues { settings, calendar } = &self.day;
        let label = "Day in the Island";
        let enabled = Row::new(label)
            .subtitle(
                "A launcher page with the weather, market quotes and the rest of today's events.",
            )
            .trailing(form::switch(
                "day-enabled",
                label,
                settings.enabled,
                move |on, _, cx| {
                    this.update(cx, |_, cx| cx.emit(DayChange::Enabled(on)))
                        .ok();
                },
            ));
        let field = |state: &Entity<InputState>, id: &'static str| {
            Input::new(state).id(id).small().w(px(FIELD_WIDTH))
        };
        let city = Row::new("City")
            .subtitle(settings.place.as_ref().map_or_else(
                || SharedString::from("Press Return to look it up."),
                |place| format!("Weather for {}.", place.name()).into(),
            ))
            .trailing(field(&self.city, "day-city"));
        let error = self.city_error.clone().map(|error| {
            div()
                .id("day-city-error")
                .px(px(metrics::ROW_PADDING))
                .pb(px(spacing::SM))
                .child(text(error, theme::font::ROW_TRAILING, cx.theme().danger))
                .test_support()
                .into_any_element()
        });
        let symbols = Row::new("Symbols")
            .subtitle("Up to eight, separated by commas. Press Return to save.")
            .trailing(field(&self.symbols, "day-symbols"));
        let mut access = Row::new("Calendar Access").subtitle(if calendar.authorized {
            "Today's events show on the Day page."
        } else {
            "Lets the Day page list today's events."
        });
        if !calendar.authorized {
            access = access.trailing(
                Button::new("day-calendar-access")
                    .label("Grant Access…")
                    .small()
                    .outline()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DayChange::GrantCalendarAccess))),
            );
        }
        let on = settings.enabled;
        let mut rows = vec![enabled.build(), form::gated(on, city.build())];
        rows.extend(error);
        rows.push(form::gated(on, symbols.build()));
        rows.push(form::gated(on, access.build()));
        rows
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
        form::page(
            "settings-island",
            &self.scroll,
            vec![
                form::section(Some("Island"), vec![sharing.build()]),
                form::section(Some("Day"), self.day_rows(cx)),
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
                    cx.new(|cx| Island::new(true, DayValues::default(), window, cx))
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
    fn the_day_controls_report_their_changes(cx: &mut TestAppContext) {
        use islandcast_core::day::DaySettings;
        use islandcast_core::day::agenda::CalendarAccess;

        cx.update(gpui_kit::init);
        let asking = CalendarAccess {
            needs_access: true,
            authorized: false,
        };
        let (window, page) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    let values = DayValues {
                        settings: DaySettings::default(),
                        calendar: asking,
                    };
                    cx.new(|cx| Island::new(true, values, window, cx))
                })
            })
            .expect("the window opens");
        let changes = Rc::new(std::cell::RefCell::new(Vec::new()));
        cx.update(|cx| {
            let changes = changes.clone();
            cx.subscribe(&page, move |_, change: &DayChange, _| {
                changes.borrow_mut().push(change.clone());
            })
            .detach();
        });
        let act = |cx: &mut TestAppContext,
                   step: &dyn Fn(&mut gpui_kit::Window, &mut gpui_kit::App)| {
            cx.update_window(window, |_, window, cx| {
                step(window, cx);
                window.render_frame(cx);
            })
            .expect("the window is open");
        };
        act(cx, &|window, cx| window.click("day-enabled", cx));
        assert_eq!(changes.borrow().last(), Some(&DayChange::Enabled(true)));

        let on = DayValues {
            settings: DaySettings {
                enabled: true,
                ..DaySettings::default()
            },
            calendar: asking,
        };
        cx.update(|cx| page.update(cx, |page, cx| page.set_day(on.clone(), cx)));
        act(cx, &|window, cx| window.click("day-city", cx));
        act(cx, &|window, cx| window.input("Oslo", cx));
        act(cx, &|window, cx| window.press("enter", cx));
        assert_eq!(
            changes.borrow().last(),
            Some(&DayChange::City("Oslo".into()))
        );
        act(cx, &|window, cx| window.click("day-symbols", cx));
        act(cx, &|window, cx| window.input("aapl msft", cx));
        act(cx, &|window, cx| window.press("enter", cx));
        assert_eq!(
            changes.borrow().last(),
            Some(&DayChange::Symbols("aapl msft".into()))
        );
        act(cx, &|window, cx| window.click("day-calendar-access", cx));
        assert_eq!(
            changes.borrow().last(),
            Some(&DayChange::GrantCalendarAccess)
        );

        cx.update(|cx| {
            page.update(cx, |page, cx| {
                page.set_city_error(Some("No city named Atlantis".into()), cx)
            })
        });
        act(cx, &|window, _| {
            assert!(window.try_find("day-city-error").is_some())
        });
        let granted = DayValues {
            calendar: CalendarAccess {
                needs_access: false,
                authorized: true,
            },
            settings: DaySettings {
                enabled: true,
                place: islandcast_core::day::DayPlace::new("Oslo", 59.9, 10.7),
                ..DaySettings::default()
            },
        };
        cx.update(|cx| page.update(cx, |page, cx| page.set_day(granted, cx)));
        act(cx, &|window, _| {
            assert!(window.try_find("day-calendar-access").is_none());
            assert!(window.try_find("day-city-error").is_none());
        });
    }
}

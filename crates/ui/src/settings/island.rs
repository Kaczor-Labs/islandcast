//! The island's settings: capture sharing, appearance, the music player, the notices it shows,
//! the Day page and the Alarms switches.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::Disableable;
use gpui_kit::component::IndexPath;
use gpui_kit::component::Sizable;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, EventEmitter, ScrollHandle, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use islandcast_core::bluetooth::{self, THRESHOLDS};
use islandcast_core::day::DaySettings;
use islandcast_core::day::agenda::CalendarAccess;
use islandcast_core::island::{Appearance, DisplayPolicy, PillOpacity, PillSize};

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

/// The resting pill's requested look and placement.
pub struct SetAppearance(pub Appearance);

/// The Bluetooth battery notice settings the page asks for.
pub struct BluetoothNotice(pub bluetooth::Settings);

/// Whether the System Monitor page and its pill warning are on.
pub struct SystemMonitorEnabled(pub bool);

/// Whether the closed island shows the playing track and the Now Playing page is offered.
pub struct MusicPlayerInIsland(pub bool);

/// A change asked for on the Alarms switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlarmsChange {
    Enabled(bool),
    Sound(bool),
}

type Picker = Entity<SelectState<Vec<SharedString>>>;

/// Shows the island's preferences and reports the requested values.
pub struct Island {
    shows: bool,
    system_monitor: bool,
    music_player: bool,
    alarms: bool,
    alarm_sound: bool,
    appearance: Appearance,
    displays: Picker,
    size: Picker,
    opacity: Picker,
    bluetooth: bluetooth::Settings,
    threshold: Picker,
    scroll: ScrollHandle,
    notices: Option<gpui_kit::AnyView>,
    day: DayValues,
    city_error: Option<SharedString>,
    city: Entity<InputState>,
    symbols: Entity<InputState>,
    _threshold_picked: Subscription,
    _fields: [Subscription; 2],
}

impl EventEmitter<ShowInCaptures> for Island {}
impl EventEmitter<SetAppearance> for Island {}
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
impl EventEmitter<SystemMonitorEnabled> for Island {}
impl EventEmitter<MusicPlayerInIsland> for Island {}
impl EventEmitter<DayChange> for Island {}
impl EventEmitter<AlarmsChange> for Island {}

impl Island {
    pub fn new(
        shows: bool,
        appearance: Appearance,
        bluetooth: bluetooth::Settings,
        day: DayValues,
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
            cx.subscribe(field, move |page, field, event: &InputEvent, cx| {
                if page.day.settings.enabled && matches!(event, InputEvent::PressEnter { .. }) {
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
            system_monitor: false,
            music_player: false,
            alarms: true,
            alarm_sound: true,
            appearance,
            displays: picker(
                DisplayPolicy::ALL,
                DisplayPolicy::title,
                appearance.displays,
                |appearance, displays| appearance.displays = displays,
                window,
                cx,
            ),
            size: picker(
                PillSize::ALL,
                PillSize::title,
                appearance.size,
                |appearance, size| appearance.size = size,
                window,
                cx,
            ),
            opacity: picker(
                PillOpacity::ALL,
                PillOpacity::title,
                appearance.opacity,
                |appearance, opacity| appearance.opacity = opacity,
                window,
                cx,
            ),
            bluetooth,
            threshold,
            scroll: ScrollHandle::new(),
            notices: None,
            day,
            city_error: None,
            city,
            symbols,
            _threshold_picked: picked,
            _fields: fields,
        }
    }

    /// Shows the low disk and low battery rows first in the Notices section.
    pub fn attach_notices(&mut self, view: gpui_kit::AnyView) {
        self.notices = Some(view);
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

    pub fn with_system_monitor(mut self, enabled: bool) -> Self {
        self.system_monitor = enabled;
        self
    }

    pub fn with_music_player(mut self, enabled: bool) -> Self {
        self.music_player = enabled;
        self
    }

    pub fn set_music_player(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.music_player = enabled;
        cx.notify();
    }

    pub fn set_system_monitor(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.system_monitor = enabled;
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
        let on = settings.enabled;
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
            Input::new(state)
                .id(id)
                .small()
                .w(px(FIELD_WIDTH))
                .disabled(!on)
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
                    .disabled(!on)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DayChange::GrantCalendarAccess))),
            );
        }
        let mut rows = vec![enabled.build(), form::gated(on, city.build())];
        rows.extend(error);
        rows.push(form::gated(on, symbols.build()));
        rows.push(form::gated(on, access.build()));
        rows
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

    /// Shows the appearance the app now holds.
    pub fn set_appearance(
        &mut self,
        appearance: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        select(
            &self.displays,
            &DisplayPolicy::ALL,
            appearance.displays,
            window,
            cx,
        );
        select(&self.size, &PillSize::ALL, appearance.size, window, cx);
        select(
            &self.opacity,
            &PillOpacity::ALL,
            appearance.opacity,
            window,
            cx,
        );
        if self.appearance != appearance {
            self.appearance = appearance;
            cx.notify();
        }
    }
}

/// A pop-up of `all`, which reports the page's appearance with the picked value `set` in it.
fn picker<T: Copy + PartialEq + 'static, const N: usize>(
    all: [T; N],
    title: fn(T) -> &'static str,
    selected: T,
    set: fn(&mut Appearance, T),
    window: &mut Window,
    cx: &mut Context<Island>,
) -> Picker {
    let labels = all.map(|value| SharedString::from(title(value))).to_vec();
    let index = all.iter().position(|value| *value == selected);
    let state = cx.new(|cx| SelectState::new(labels, index.map(IndexPath::new), window, cx));
    cx.subscribe(
        &state,
        move |page, _, event: &SelectEvent<Vec<SharedString>>, cx| {
            if let SelectEvent::Confirm(Some(label)) = event
                && let Some(value) = all
                    .into_iter()
                    .find(|value| title(*value) == label.as_ref())
            {
                let mut next = page.appearance;
                set(&mut next, value);
                if next != page.appearance {
                    page.appearance = next;
                    cx.emit(SetAppearance(next));
                    cx.notify();
                }
            }
        },
    )
    .detach();
    state
}

fn select<T: PartialEq>(
    picker: &Picker,
    all: &[T],
    value: T,
    window: &mut Window,
    cx: &mut Context<Island>,
) {
    let index = all.iter().position(|candidate| *candidate == value);
    picker.update(cx, |picker, cx| {
        picker.set_selected_index(index.map(IndexPath::new), window, cx);
    });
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
        let this = cx.weak_entity();
        let label = "Music Player in Island";
        let music = Row::new(label)
            .subtitle("Shows the track Music or Spotify is playing, with playback controls.")
            .trailing(form::switch(
                "music-player-in-island",
                label,
                self.music_player,
                move |enabled, _, cx| {
                    this.update(cx, |_, cx| cx.emit(MusicPlayerInIsland(enabled)))
                        .ok();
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
        let popup = |picker: &Picker, id: &'static str, title: &'static str| {
            form::popup(picker, id, title, metrics::FIELD_WIDTH * 2.0, true)
        };
        let displays = Row::new("Display placement")
            .subtitle("Which display shows the resting pill.")
            .trailing(popup(
                &self.displays,
                "island-display-placement",
                "Display placement",
            ));
        let size = Row::new("Resting pill size").trailing(popup(
            &self.size,
            "island-pill-size",
            "Resting pill size",
        ));
        let opacity = Row::new("Resting pill opacity").trailing(popup(
            &self.opacity,
            "island-pill-opacity",
            "Resting pill opacity",
        ));
        let this = cx.weak_entity();
        let reset = form::button_row(
            "island-appearance-reset",
            "Reset to Defaults",
            self.appearance != Appearance::default(),
            move |window, cx| {
                this.update(cx, |page, cx| {
                    page.set_appearance(Appearance::default(), window, cx);
                    cx.emit(SetAppearance(Appearance::default()));
                })
                .ok();
            },
        );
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
        let mut sections = vec![
            form::section(
                Some("Island"),
                vec![sharing.build(), monitor.build(), music.build()],
            ),
            form::section(
                Some("Appearance"),
                vec![displays.build(), size.build(), opacity.build(), reset],
            ),
        ];
        let notices = self.notices.clone().map(IntoElement::into_any_element);
        sections.push(form::section(
            Some("Notices"),
            notices
                .into_iter()
                .chain([battery.build(), threshold.build()])
                .collect(),
        ));
        sections.push(form::section(Some("Day"), self.day_rows(cx)));
        sections.push(form::section(
            Some("Alarms"),
            vec![alarms.build(), form::gated(self.alarms, sound.build())],
        ));
        form::page("settings-island", &self.scroll, sections)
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
    fn the_appearance_pickers_and_reset_report_the_whole_appearance(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let requested = Rc::new(Cell::new(None));
        let (window, page) = cx
            .update(|cx| {
                let requested = requested.clone();
                gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                    let page = cx.new(|cx| {
                        Island::new(
                            true,
                            Appearance::default(),
                            Default::default(),
                            Default::default(),
                            window,
                            cx,
                        )
                    });
                    // The app saves each change and shows it back, as it does in main.
                    window
                        .subscribe(
                            &page,
                            cx,
                            move |page, change: &SetAppearance, window, cx| {
                                requested.set(Some(change.0));
                                page.update(cx, |page, cx| {
                                    page.set_appearance(change.0, window, cx)
                                });
                            },
                        )
                        .detach();
                    page
                })
            })
            .expect("the window opens");
        let pick = |id: &'static str, cx: &mut TestAppContext| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
                window.press("down", cx);
                window.press("enter", cx);
            })
            .expect("the window is open");
        };

        pick("island-pill-size", cx);
        let sized = Appearance {
            size: PillSize::Standard,
            ..Appearance::default()
        };
        assert_eq!(requested.take(), Some(sized));
        pick("island-pill-opacity", cx);
        let tinted = Appearance {
            opacity: PillOpacity::Solid,
            ..sized
        };
        assert_eq!(requested.take(), Some(tinted));
        pick("island-display-placement", cx);
        assert_eq!(
            requested.take(),
            Some(Appearance {
                displays: DisplayPolicy::ExternalElseBuiltIn,
                ..tinted
            })
        );

        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("island-appearance-reset", cx);
        })
        .expect("the window is open");
        assert_eq!(requested.take(), Some(Appearance::default()));
        cx.update(|cx| {
            let page = page.read(cx);
            assert_eq!(page.appearance, Appearance::default());
            assert_eq!(
                page.size.read(cx).selected_value().map(AsRef::as_ref),
                Some(PillSize::Compact.title())
            );
        });

        // A change saved elsewhere shows on the page without being reported again.
        let wide = Appearance {
            size: PillSize::Wide,
            ..Appearance::default()
        };
        cx.update_window(window, |_, window, cx| {
            page.update(cx, |page, cx| page.set_appearance(wide, window, cx));
        })
        .expect("the window is open");
        cx.update(|cx| {
            assert_eq!(
                page.read(cx)
                    .size
                    .read(cx)
                    .selected_value()
                    .map(AsRef::as_ref),
                Some(PillSize::Wide.title())
            );
        });
        assert_eq!(requested.take(), None);
    }

    #[gpui_kit::test]
    fn the_switch_reports_an_intent_and_reflects_the_saved_value(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, page) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| {
                        Island::new(
                            true,
                            Appearance::default(),
                            Default::default(),
                            Default::default(),
                            window,
                            cx,
                        )
                    })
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
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| {
                        Island::new(
                            true,
                            Appearance::default(),
                            Default::default(),
                            Default::default(),
                            window,
                            cx,
                        )
                    })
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

    #[gpui_kit::test]
    fn the_music_switch_starts_off_and_reports_an_intent(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, page) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| {
                        Island::new(
                            true,
                            Appearance::default(),
                            Default::default(),
                            Default::default(),
                            window,
                            cx,
                        )
                    })
                })
            })
            .expect("the window opens");
        let requested = Rc::new(Cell::new(None));
        cx.update(|cx| {
            let requested = requested.clone();
            cx.subscribe(&page, move |_, change: &MusicPlayerInIsland, _| {
                requested.set(Some(change.0));
            })
            .detach();
        });
        cx.update_window(window, |_, window, cx| {
            window.click("music-player-in-island", cx);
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
                    cx.new(|cx| {
                        Island::new(
                            true,
                            Appearance::default(),
                            Default::default(),
                            values,
                            window,
                            cx,
                        )
                    })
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

    #[gpui_kit::test]
    fn the_alarm_switches_report_intents(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, page) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| {
                        Island::new(
                            true,
                            Appearance::default(),
                            Default::default(),
                            Default::default(),
                            window,
                            cx,
                        )
                    })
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

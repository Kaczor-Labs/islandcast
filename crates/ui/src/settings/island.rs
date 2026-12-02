//! The island's capture-sharing, appearance and music player preferences, and the notices it
//! shows.

use gpui_kit::component::IndexPath;
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::{
    Context, Entity, EventEmitter, ScrollHandle, SharedString, Subscription, Window, prelude::*,
};
use islandcast_core::bluetooth::{self, THRESHOLDS};
use islandcast_core::island::{Appearance, DisplayPolicy, PillOpacity, PillSize};

use crate::form::{self, Row, metrics};

/// Whether the app's windows should be shared with capture tools.
pub struct ShowInCaptures(pub bool);

/// The resting pill's requested look and placement.
pub struct SetAppearance(pub Appearance);

/// The Bluetooth battery notice settings the page asks for.
pub struct BluetoothNotice(pub bluetooth::Settings);

/// Whether the System Monitor page and its pill warning are on.
pub struct SystemMonitorEnabled(pub bool);

/// Whether the closed island shows the playing track and the Now Playing page is offered.
pub struct MusicPlayerInIsland(pub bool);

type Picker = Entity<SelectState<Vec<SharedString>>>;

/// Shows the island's preferences and reports the requested values.
pub struct Island {
    shows: bool,
    system_monitor: bool,
    music_player: bool,
    appearance: Appearance,
    displays: Picker,
    size: Picker,
    opacity: Picker,
    bluetooth: bluetooth::Settings,
    threshold: Picker,
    scroll: ScrollHandle,
    notices: Option<gpui_kit::AnyView>,
    _threshold_picked: Subscription,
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

impl Island {
    pub fn new(
        shows: bool,
        appearance: Appearance,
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
            system_monitor: false,
            music_player: false,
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
            _threshold_picked: picked,
        }
    }

    /// Shows the low disk and low battery settings under the Island section.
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

    pub fn set_shows(&mut self, shows: bool, cx: &mut Context<Self>) {
        self.shows = shows;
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
            form::section(Some("Island"), vec![sharing.build(), monitor.build(), music.build()]),
            form::section(
                Some("Appearance"),
                vec![displays.build(), size.build(), opacity.build(), reset],
            ),
        ];
        sections.extend(self.notices.clone().map(IntoElement::into_any_element));
        sections.push(form::section(
            Some("Island Notices"),
            vec![battery.build(), threshold.build()],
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
                        Island::new(true, Appearance::default(), Default::default(), window, cx)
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
                        Island::new(true, Appearance::default(), Default::default(), window, cx)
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
                        Island::new(true, Appearance::default(), Default::default(), window, cx)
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
                        Island::new(true, Appearance::default(), Default::default(), window, cx)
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
}

// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/App/{AppCore,AppDelegate}.swift (Hyper Key start, settings, and termination).

use std::cell::{Cell, OnceCell};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{
    AnyWindowHandle, App, AsyncApp, Context, Entity, Render, SharedString, Window, div, prelude::*,
    px,
};
use islandcast_core::chord::Chord;
use islandcast_core::hyper_key::{PREFERENCES_FILE_NAME, PhysicalKey, Preferences, Status};
use islandcast_mac::Panel;
use islandcast_mac::hyper_key::{KeyCapture, Runtime};
use islandcast_ui::images::Weight;
use islandcast_ui::settings::general::General;
use islandcast_ui::settings::hyper_key::{Change, Snapshot};
use islandcast_ui::theme::{self, font, size, spacing};

use crate::{Island, data_folder, images, panel_options, read, write};

pub(super) struct HyperKey {
    runtime: Option<Runtime>,
    preferences: Cell<Preferences>,
    diagnostics: Cell<bool>,
}

impl HyperKey {
    pub(super) fn start(island: &Rc<OnceCell<Rc<Island>>>, cx: &mut App) -> Self {
        let preferences = read(PREFERENCES_FILE_NAME)
            .map_or_else(Preferences::default, |text| Preferences::from_json(&text));
        let runtime = data_folder().and_then(|folder| {
            let changed_island = island.clone();
            let changed_app = cx.to_async();
            let changed_executor = cx.foreground_executor().clone();
            let changed = move || {
                let (island, mut app) = (changed_island.clone(), changed_app.clone());
                changed_executor
                    .spawn(async move {
                        if let Some(island) = island.get()
                            && island.settings.native.is_open()
                        {
                            island.hyper_key.refresh(
                                island.settings.window,
                                &island.settings.general,
                                &mut app,
                            );
                        }
                    })
                    .detach();
            };
            let summon_island = island.clone();
            let summon_app = cx.to_async();
            let summon_executor = cx.foreground_executor().clone();
            let summon = move || {
                let (island, mut app) = (summon_island.clone(), summon_app.clone());
                summon_executor
                    .spawn(async move {
                        if let Some(island) = island.get() {
                            Island::toggle(island, &mut app);
                        }
                    })
                    .detach();
            };
            let app = cx.to_async();
            let executor = cx.foreground_executor().clone();
            let hud = Rc::new(Cell::new(None));
            let problem = move |message| {
                let hud = hud.clone();
                let mut app = app.clone();
                executor
                    .spawn(async move {
                        if let Some(previous) = hud.take() {
                            close_hud(previous, &mut app);
                        }
                        let Some(window) = app.update(|cx| show_problem(message, cx)) else {
                            return;
                        };
                        hud.set(Some(window));
                        app.background_executor()
                            .timer(Duration::from_millis(2400))
                            .await;
                        if hud.get() == Some(window) {
                            hud.set(None);
                            close_hud(window, &mut app);
                        }
                    })
                    .detach();
            };
            Runtime::start(&folder, preferences, changed, problem, summon)
        });
        Self {
            runtime,
            preferences: Cell::new(preferences),
            diagnostics: Cell::new(false),
        }
    }

    pub(super) fn preferences(&self) -> Preferences {
        self.preferences.get()
    }

    pub(super) fn retarget(&self, shortcut: Option<Chord>) -> Option<Chord> {
        shortcut.map(|chord| self.preferences.get().retarget(chord))
    }

    pub(super) fn register_shortcut(&self, shortcut: Option<Chord>, recording: bool) {
        if let Some(runtime) = &self.runtime {
            runtime.launcher_shortcut(shortcut, recording);
        }
    }

    pub(super) fn capture(&self, on_key: impl Fn(Chord) -> bool + 'static) -> Option<KeyCapture> {
        let route = self.runtime.as_ref().and_then(Runtime::route);
        KeyCapture::start(self.preferences.get(), route, on_key)
    }

    fn snapshot(&self) -> Snapshot {
        let preferences = self.preferences.get();
        let Some(runtime) = &self.runtime else {
            let status = if preferences.key == PhysicalKey::None {
                Status::Off
            } else {
                Status::RemapUnavailable
            };
            return Snapshot {
                preferences,
                status,
                ..Snapshot::default()
            };
        };
        let diagnostics = (self.diagnostics.get() && preferences.key != PhysicalKey::None)
            .then(|| runtime.diagnostics());
        let takeover = diagnostics
            .as_ref()
            .map_or_else(|| runtime.takeover(), |snapshot| snapshot.takeover.clone());
        Snapshot {
            preferences,
            status: runtime.status(),
            takeover,
            diagnostics,
        }
    }

    pub(super) fn refresh(
        &self,
        window: AnyWindowHandle,
        general: &Entity<General>,
        cx: &mut AsyncApp,
    ) {
        let snapshot = self.snapshot();
        let _ = window.update(cx, |_, window, cx| {
            general.update(cx, |general, cx| {
                general.set_hyper_key(snapshot, window, cx)
            });
        });
    }

    /// Returns whether an Include Shift change should update the saved launcher combo.
    pub(super) fn apply(&self, change: Change) -> bool {
        let old = self.preferences.get();
        let mut prefs = old;
        match change {
            Change::SelectKey(key) => prefs.select(key),
            Change::QuickPress(mode) => prefs.quick_press = mode,
            Change::IncludeShift(shift) => prefs.includes_shift = shift,
            Change::SecureInputCompatibility(compatible) => {
                prefs.secure_input_compatibility = compatible
            }
            Change::Inspect(diagnostics) => self.diagnostics.set(diagnostics),
            Change::Restart => {
                if let Some(runtime) = &self.runtime {
                    runtime.restart();
                }
            }
            Change::GrantAccess => Runtime::open_accessibility_settings(),
            Change::OpenInputMonitoring => Runtime::open_input_monitoring_settings(),
            Change::OpenKeyboardSettings => Runtime::open_keyboard_settings(),
        }
        if prefs != old {
            self.preferences.set(prefs);
            write(PREFERENCES_FILE_NAME, &prefs.to_json());
            if let Some(runtime) = &self.runtime {
                runtime.apply(prefs);
            }
        }
        old.includes_shift != prefs.includes_shift && prefs.key != PhysicalKey::None
    }

    pub(super) fn shutdown(&self) {
        if let Some(runtime) = &self.runtime {
            runtime.shutdown();
        }
    }
}

struct Problem(SharedString);

impl Render for Problem {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(spacing::MD))
            .px(px(spacing::XL))
            .rounded_full()
            .bg(theme::panel_scrim())
            .text_size(px(font::BAR))
            .text_color(theme::text_primary())
            .child(images().symbol(
                "exclamationmark",
                font::MENU_SYMBOL,
                Weight::Regular,
                theme::destructive(),
                size::MENU_ICON,
            ))
            .child(
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(self.0.clone()),
            )
    }
}

fn show_problem(message: String, cx: &mut App) -> Option<AnyWindowHandle> {
    let pill = Island::resting_frame()?;
    let width = (message.chars().count() as f64 * 6.5 + 52.0).min(420.0);
    let height = f64::from(size::MENU_ICON + 2.0 * spacing::LG);
    let frame = pill.grown_from_top(width, height);
    let window = cx
        .open_window(panel_options(width, height), |_, cx| {
            cx.new(|_| Problem(message.into()))
        })
        .ok()?;
    let handle = window.into();
    if window
        .update(cx, |_, window, _| {
            let panel = Panel::adopt_pill(window)?;
            panel.place(Some(frame));
            Some(())
        })
        .ok()
        .flatten()
        .is_some()
    {
        Some(handle)
    } else {
        let _ = window.update(cx, |_, window, _| window.remove_window());
        None
    }
}

fn close_hud(window: AnyWindowHandle, cx: &mut AsyncApp) {
    let _ = window.update(cx, |_, window, _| window.remove_window());
}

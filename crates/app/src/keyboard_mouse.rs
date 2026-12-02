//! Starts the input runtime and connects the Settings controls to its preference store.

use std::path::Path;

use gpui_kit::{App, AppContext, Entity, Window};
use islandcast_core::keyboard_mouse::{Settings, Store, StoreError};
use islandcast_mac::keyboard_mouse::{Runtime, TapStatus};
use islandcast_ui::settings::keyboard_mouse::{Change, KeyboardMouse, Values};

/// Starts the saved behaviors at app launch, when the hidden Settings window is built.
pub(crate) fn start(
    folder: Option<&Path>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<KeyboardMouse> {
    let mut feature = KeyboardMouseRuntime::load(folder);
    let page = cx.new(|cx| KeyboardMouse::new(feature.values(), window, cx));
    window
        .subscribe(&page, cx, move |page, change, window, cx| {
            feature.apply(*change);
            page.update(cx, |page, cx| page.set_values(feature.values(), window, cx));
        })
        .detach();
    page
}

struct KeyboardMouseRuntime {
    store: Option<Store>,
    runtime: Option<Runtime>,
    settings: Settings,
    note: Option<&'static str>,
}

impl KeyboardMouseRuntime {
    fn load(folder: Option<&Path>) -> Self {
        let saved = folder.and_then(|folder| {
            Store::open(folder)
                .and_then(|store| Ok((store.load()?, store)))
                .map_err(|error| eprintln!("Islandcast could not load input preferences: {error}"))
                .ok()
        });
        let Some((settings, store)) = saved else {
            return Self {
                store: None,
                runtime: None,
                settings: Settings::all_off(),
                note: Some("Couldn’t load keyboard and mouse settings."),
            };
        };
        let runtime = Runtime::start(settings)
            .map_err(|error| eprintln!("Islandcast could not start Keyboard & Mouse: {error}"))
            .ok();
        let note = runtime
            .is_none()
            .then_some("Keyboard and mouse controls couldn’t start.");
        Self {
            store: Some(store),
            runtime,
            settings,
            note,
        }
    }

    fn values(&self) -> Values {
        let mut values = Values::new(self.settings);
        if let Some(runtime) = &self.runtime {
            let status = runtime.status();
            if !status.accessibility_trusted() {
                values = values.with_missing_accessibility();
            } else if status.tap() == TapStatus::Failed {
                values = values.with_note(
                    "macOS couldn’t start the keyboard and mouse event tap. Return to Settings to retry.",
                );
            }
        }
        if let Some(note) = self.note {
            values = values.with_note(note);
        }
        values
    }

    fn apply(&mut self, change: Change) {
        match change {
            Change::Switch(feature, value) => self.save(|store, settings| {
                store.set_switch(feature, value)?;
                settings.set_switch(feature, value);
                Ok(())
            }),
            Change::QuitMode(mode) => self.save(|store, settings| {
                store.set_quit_mode(mode)?;
                settings.set_quit_mode(mode);
                Ok(())
            }),
            Change::RefreshPermissions => {
                if let Some(runtime) = &self.runtime {
                    runtime.refresh_permissions();
                }
            }
            Change::OpenAccessibility => {
                if let Some(runtime) = &self.runtime {
                    self.note = (!runtime.open_accessibility_settings())
                        .then_some("Couldn’t open Accessibility settings.");
                }
            }
        }
    }

    fn save(&mut self, edit: impl FnOnce(&Store, &mut Settings) -> Result<(), StoreError>) {
        let (Some(store), Some(runtime)) = (&self.store, &self.runtime) else {
            return;
        };
        match edit(store, &mut self.settings) {
            Ok(()) => {
                runtime.apply_settings(self.settings);
                self.note = None;
            }
            Err(error) => {
                eprintln!("Islandcast could not save input preferences: {error}");
                self.note = Some("Couldn’t save keyboard and mouse settings.");
            }
        }
    }
}

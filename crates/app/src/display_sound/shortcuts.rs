// Ported from Tinycast, ShortcutCaptureSession.swift and LauncherItemsTable.swift,
// fa0347111, AGPL-3.0-or-later.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui_kit::{App, AsyncApp, Entity};
use islandcast_core::{
    chord::{self, Capture, Chord},
    display_sound::Preferences,
    launcher::{
        index::Kind,
        palette::Palette,
        system_action::{ALL, SystemAction},
    },
};
use islandcast_mac::{ActionShortcut, KeyCapture, ShortcutError, set_launcher_shortcut};
use islandcast_ui::display_sound::shortcuts::{Record, Shortcuts};

use crate::Island;

pub(super) struct Bindings {
    prefs: Option<Rc<Preferences>>,
    view: Entity<Shortcuts>,
    stored: RefCell<HashMap<SystemAction, Chord>>,
    registered: RefCell<HashMap<SystemAction, ActionShortcut>>,
    capture: RefCell<Option<(SystemAction, KeyCapture)>>,
}

impl Bindings {
    pub(super) fn new(prefs: Option<Rc<Preferences>>, cx: &mut App) -> Self {
        let stored: HashMap<_, _> = ALL
            .into_iter()
            .filter_map(|action| match prefs.as_ref()?.read_shortcut(action) {
                Ok(chord) => chord.map(|chord| (action, chord)),
                Err(error) => {
                    eprintln!("{error}");
                    None
                }
            })
            .collect();
        let view = Shortcuts::install(cx);
        view.update(cx, |view, cx| view.set_chords(stored.clone(), cx));
        Self {
            prefs,
            view,
            stored: RefCell::new(stored),
            registered: RefCell::default(),
            capture: RefCell::default(),
        }
    }

    pub(super) fn start(island: &Rc<Island>, cx: &mut App) {
        let weak = Rc::downgrade(island);
        cx.subscribe(
            &island.display_sound.bindings.view,
            move |_, record: &Record, cx| {
                let (weak, record) = (weak.clone(), *record);
                cx.spawn(async move |cx| {
                    let Some(island) = weak.upgrade() else { return };
                    match record {
                        Record::Begin(action) => {
                            island.display_sound.bindings.begin(action, &island, cx)
                        }
                        Record::Cancel => island.display_sound.bindings.cancel(&island, cx),
                    }
                })
                .detach();
            },
        )
        .detach();
        let weak = Rc::downgrade(island);
        let mut revision = island.view.read(cx).palette().visibility.revision();
        cx.observe(&island.view, move |view, cx| {
            let current = view.read(cx).palette().visibility.revision();
            if current == revision {
                return;
            }
            revision = current;
            let weak = weak.clone();
            cx.spawn(async move |cx| {
                if let Some(island) = weak.upgrade() {
                    island.display_sound.bindings.register_all(&island, cx);
                }
            })
            .detach();
        })
        .detach();
        island.view.update(cx, |view, cx| {
            island.display_sound.bindings.report(view.palette_mut());
            cx.notify();
        });
        let island = island.clone();
        cx.spawn(async move |cx| {
            island.display_sound.bindings.register_all(&island, cx);
        })
        .detach();
    }

    /// Tells the launcher which actions have a shortcut, so their rows spell it.
    fn report(&self, palette: &mut Palette) {
        palette.replace_hotkey_caps(
            |id| SystemAction::for_entry_id(id).is_some(),
            self.stored
                .borrow()
                .iter()
                .map(|(action, chord)| (action.entry_id(), chord.keycaps())),
        );
    }

    fn register(
        &self,
        action: SystemAction,
        chord: Chord,
        island: &Rc<Island>,
        cx: &AsyncApp,
    ) -> Result<(), ShortcutError> {
        if !cx.update(|cx| Self::is_enabled(island, cx)) {
            return Ok(());
        }
        let weak = Rc::downgrade(island);
        let executor = cx.foreground_executor().clone();
        let app = cx.clone();
        let registered = ActionShortcut::register(chord, move || {
            let (weak, app) = (weak.clone(), app.clone());
            executor
                .spawn(async move {
                    let Some(island) = weak.upgrade() else { return };
                    app.update(|cx| {
                        if Self::is_enabled(&island, cx) {
                            crate::request_system_action(&island, action, cx);
                        }
                    });
                })
                .detach();
        })?;
        self.registered.borrow_mut().insert(action, registered);
        Ok(())
    }

    /// Switching System Actions off takes every shortcut with it. An action hidden from the
    /// launcher keeps its shortcut.
    fn is_enabled(island: &Island, cx: &App) -> bool {
        let visibility = &island.view.read(cx).palette().visibility;
        visibility.is_kind_enabled(Kind::SystemAction)
    }

    fn register_all(&self, island: &Rc<Island>, cx: &AsyncApp) {
        if self.capture.borrow().is_some() {
            return;
        }
        if !cx.update(|cx| Self::is_enabled(island, cx)) {
            self.registered.borrow_mut().clear();
            return;
        }
        for action in ALL {
            if !self.registered.borrow().contains_key(&action)
                && let Some(chord) = self.stored.borrow().get(&action).copied()
                && let Err(error) = self.register(action, chord, island, cx)
            {
                eprintln!("Could not register {}: {error}", action.name());
            }
        }
    }

    fn begin(&self, action: SystemAction, island: &Rc<Island>, cx: &mut AsyncApp) {
        self.capture.take();
        self.registered.borrow_mut().clear();
        let _ = set_launcher_shortcut(None);
        let weak = Rc::downgrade(island);
        let executor = cx.foreground_executor().clone();
        let app = cx.clone();
        let capture = KeyCapture::start(move |chord| {
            let decision = chord::capture(chord);
            if decision != Capture::Ignore {
                let (weak, mut app) = (weak.clone(), app.clone());
                executor
                    .spawn(async move {
                        if let Some(island) = weak.upgrade() {
                            island
                                .display_sound
                                .bindings
                                .finish(action, decision, &island, &mut app);
                        }
                    })
                    .detach();
            }
            true
        });
        if let Some(capture) = capture {
            self.capture.replace(Some((action, capture)));
            self.view
                .update(cx, |view, cx| view.set_recording(Some(action), cx));
        } else {
            island.register_shortcut();
            self.register_all(island, cx);
            self.view.update(cx, |view, cx| view.refused(action, cx));
        }
    }

    pub(super) fn cancel(&self, island: &Rc<Island>, cx: &mut AsyncApp) {
        if self.capture.take().is_some() {
            self.view
                .update(cx, |view, cx| view.set_recording(None, cx));
            island.register_shortcut();
            self.register_all(island, cx);
        }
    }

    fn finish(
        &self,
        action: SystemAction,
        decision: Capture,
        island: &Rc<Island>,
        cx: &mut AsyncApp,
    ) {
        if self
            .capture
            .borrow()
            .as_ref()
            .is_none_or(|(current, _)| *current != action)
        {
            return;
        }
        let chord = match decision {
            Capture::Clear => None,
            Capture::Bind(chord) => Some(chord),
            Capture::Cancel | Capture::Ignore => {
                self.cancel(island, cx);
                return;
            }
        };
        let old_chord = self.stored.borrow_mut().remove(&action);
        self.cancel(island, cx);
        let result = chord.map_or(Ok(()), |chord| self.register(action, chord, island, cx));
        if let Err(error) = result {
            eprintln!("Could not register {}: {error}", action.name());
            if let Some(old) = old_chord {
                self.stored.borrow_mut().insert(action, old);
                let _ = self.register(action, old, island, cx);
            }
            self.view.update(cx, |view, cx| view.refused(action, cx));
            return;
        }
        if let Some(chord) = chord {
            self.stored.borrow_mut().insert(action, chord);
        }
        if let Some(prefs) = &self.prefs
            && let Err(error) = prefs.write_shortcut(action, chord)
        {
            eprintln!("{error}");
        }
        self.view.update(cx, |view, cx| {
            view.set_chords(self.stored.borrow().clone(), cx)
        });
        island.view.update(cx, |view, cx| {
            self.report(view.palette_mut());
            cx.notify();
        });
    }
}

pub(super) fn cancel(island: &Rc<Island>, cx: &mut AsyncApp) {
    island.display_sound.bindings.cancel(island, cx);
}

/// Include Shift changed what the Hyper Key sends, so each stored Hyper chord moves to the new
/// modifiers. A chord another shortcut holds stays where it was, as in
/// Tinycast/Features/HotKeys/Service/HotKeyManager.swift:386.
pub(super) fn retarget(island: &Rc<Island>, cx: &mut AsyncApp) {
    island.display_sound.bindings.retarget(island, cx);
}

impl Bindings {
    fn retarget(&self, island: &Rc<Island>, cx: &mut AsyncApp) {
        self.cancel(island, cx);
        let preferences = island.hyper_key.preferences();
        let stored: Vec<_> = self.stored.borrow().iter().map(|(a, c)| (*a, *c)).collect();
        let mut moved = false;
        for (action, chord) in stored {
            let target = preferences.retarget(chord);
            let held = island.shortcut.get() == Some(target)
                || self.stored.borrow().values().any(|other| *other == target)
                || crate::window_management::shortcut_owner(island, target).is_some()
                || cx.update(|cx| crate::app_hotkeys::shortcut_owner(island, target, cx).is_some());
            if target == chord || held {
                continue;
            }
            // Dropping the old registration frees its chord.
            self.registered.borrow_mut().remove(&action);
            if let Err(error) = self.register(action, target, island, cx) {
                eprintln!("Could not register {}: {error}", action.name());
                let _ = self.register(action, chord, island, cx);
                continue;
            }
            self.stored.borrow_mut().insert(action, target);
            if let Some(prefs) = &self.prefs
                && let Err(error) = prefs.write_shortcut(action, Some(target))
            {
                eprintln!("{error}");
            }
            moved = true;
        }
        if moved {
            self.view.update(cx, |view, cx| {
                view.set_chords(self.stored.borrow().clone(), cx)
            });
            island.view.update(cx, |view, cx| {
                self.report(view.palette_mut());
                cx.notify();
            });
        }
    }
}

use std::{
    cell::RefCell,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use core_rules::launcher::index::{Entry, Kind};
use core_rules::window_management::{
    ActionId, Invocation, ModifierTaps, RunOutcome, Settings, Shortcut, SizeDraft, StoreError,
    TapCount, TapEvent, TapMode, Wakeup, WindowRunner, WindowStore,
};
use islandcast_mac::window_management::{
    FocusSnapshot, MacWindowBackend, MainWake, SelectedWindow,
    shortcuts::{ChordRegistration, ModifierMonitor},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::error;

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(in crate::native) enum Input {
    Snapshot,
    CaptureFocus,
    Run {
        id: String,
        from_launcher: bool,
    },
    Configure {
        settings: Settings,
    },
    Bind {
        id: String,
        binding: Option<Shortcut>,
    },
    AddSize {
        draft: SizeDraft,
    },
    PauseShortcuts {
        paused: bool,
    },
}

pub(super) struct Host(Rc<RefCell<State>>);

struct State {
    store: WindowStore,
    focus: Option<FocusSnapshot>,
    runner: WindowRunner<SelectedWindow>,
    clock: Instant,
    continuations: Vec<(Wakeup, MainWake)>,
    chords: Vec<((ActionId, Shortcut), ChordRegistration)>,
    modifier_monitor: Option<ModifierMonitor>,
    modifier_bindings: Vec<(ActionId, Shortcut)>,
    taps: Option<ModifierTaps>,
    tap_wake: Option<(Duration, MainWake)>,
    paused: bool,
}

impl Host {
    pub(super) fn open(data: &Path) -> Result<Self, StoreError> {
        let state = Rc::new(RefCell::new(State {
            store: WindowStore::open(data)?,
            focus: None,
            runner: WindowRunner::default(),
            clock: Instant::now(),
            continuations: Vec::new(),
            chords: Vec::new(),
            modifier_monitor: None,
            modifier_bindings: Vec::new(),
            taps: None,
            tap_wake: None,
            paused: false,
        }));
        State::refresh_shortcuts(&state)?;
        Ok(Self(state))
    }

    pub(super) fn owns_chord(&self, chord: core_rules::chord::Chord) -> bool {
        self.0.borrow().store.actions().is_ok_and(|actions| {
            actions
                .into_iter()
                .any(|action| action.shortcut == Some(Shortcut::Chord(chord)))
        })
    }

    pub(super) fn entries(&self) -> Result<Vec<Entry>, StoreError> {
        let state = self.0.borrow();
        if !state.store.settings()?.enabled {
            return Ok(Vec::new());
        }
        Ok(state
            .store
            .actions()?
            .into_iter()
            .map(|action| {
                let mut entry =
                    Entry::new(action.id.to_string(), action.title, Kind::WindowCommand);
                if let Some(shortcut) = action.shortcut {
                    entry.shortcut_keycaps = shortcut.keycaps();
                }
                entry
            })
            .collect())
    }

    pub(super) fn update(&self, input: Input) -> Value {
        let owner = &self.0;
        match input {
            Input::Snapshot => {
                let state = owner.borrow();
                let result = (|| {
                    let settings = state.store.settings()?;
                    let actions: Vec<_> = state.store.actions()?.into_iter().map(|action| {
                        json!({"id":action.id.to_string(),"title":action.title,"binding":action.shortcut,
                            "registered": state.chords.iter().any(|(binding, _)| binding.0 == action.id)
                                || (state.modifier_monitor.is_some() && state.modifier_bindings
                                    .iter().any(|(id, _)| *id == action.id))})
                    }).collect();
                    Ok::<_, StoreError>(json!({"settings":settings,"actions":actions}))
                })();
                result.unwrap_or_else(error)
            }
            Input::CaptureFocus => {
                owner.borrow_mut().focus =
                    MacWindowBackend::new().map(|backend| backend.capture_focus());
                json!(true)
            }
            Input::Run { id, from_launcher } => {
                let Some(id) = ActionId::from_entry_id(&id) else {
                    return error("Unknown window action.");
                };
                State::run(owner, id, from_launcher).map_or_else(error, |outcome| {
                    json!({
                        "status":match outcome {
                            RunOutcome::Applied(_) => "applied",
                            RunOutcome::Invoked => "invoked",
                            RunOutcome::Pending(_) => "pending",
                            _ => "ignored",
                        }
                    })
                })
            }
            Input::Configure { settings } => {
                {
                    let mut state = owner.borrow_mut();
                    let State {
                        store,
                        runner,
                        continuations,
                        ..
                    } = &mut *state;
                    if let Err(problem) = configure(store, settings, runner, continuations) {
                        return error(problem);
                    }
                }
                State::refresh_shortcuts(owner).map_or_else(error, |()| json!(true))
            }
            Input::Bind { id, binding } => {
                let Some(id) = ActionId::from_entry_id(&id) else {
                    return error("Unknown window action.");
                };
                State::bind(owner, id, binding).map_or_else(error, |()| json!(true))
            }
            Input::AddSize { draft } => owner.borrow_mut().store.create_size(draft).map_or_else(
                error,
                |size| json!({"id":ActionId::Custom(size).to_string()}),
            ),
            Input::PauseShortcuts { paused } => {
                owner.borrow_mut().paused = paused;
                State::refresh_shortcuts(owner).map_or_else(error, |()| json!(true))
            }
        }
    }
}

impl State {
    fn run(
        owner: &Rc<RefCell<Self>>,
        id: ActionId,
        from_launcher: bool,
    ) -> Result<RunOutcome, StoreError> {
        let Some(mut backend) = MacWindowBackend::new() else {
            return Ok(RunOutcome::Ignored);
        };
        let Ok(mut state) = owner.try_borrow_mut() else {
            return Ok(RunOutcome::Ignored);
        };
        let focus = if from_launcher {
            state.focus.take()
        } else {
            None
        };
        let Self {
            store,
            runner,
            clock,
            continuations,
            ..
        } = &mut *state;
        let outcome = runner.run(
            store,
            &mut backend,
            focus.as_ref(),
            Invocation::Action(id),
            || clock.elapsed(),
        )?;
        runner.retain_pending(continuations);
        if let RunOutcome::Pending(wake) = outcome {
            continuations.push((wake, Self::continuation(owner, wake, clock.elapsed())));
        }
        Ok(outcome)
    }

    fn continuation(owner: &Rc<RefCell<Self>>, wake: Wakeup, now: Duration) -> MainWake {
        let owner = Rc::downgrade(owner);
        MainWake::after(wake.at.saturating_sub(now), move || {
            let Some(owner) = owner.upgrade() else { return };
            let Ok(mut state) = owner.try_borrow_mut() else {
                return;
            };
            let Self {
                runner,
                continuations,
                clock,
                ..
            } = &mut *state;
            continuations.retain(|(pending, _)| *pending != wake);
            if let Some(mut backend) = MacWindowBackend::new()
                && let RunOutcome::Pending(next) =
                    runner.resume(&mut backend, wake, || clock.elapsed())
            {
                continuations.push((next, Self::continuation(&owner, next, clock.elapsed())));
            }
        })
    }

    fn bind(
        owner: &Rc<RefCell<Self>>,
        id: ActionId,
        shortcut: Option<Shortcut>,
    ) -> Result<(), String> {
        {
            let mut state = owner.borrow_mut();
            let armed = state
                .store
                .settings()
                .map_err(|error| error.to_string())?
                .enabled;
            let special = state.modifier_monitor.is_none()
                && matches!(shortcut, Some(Shortcut::Modifier { .. }));
            let mut modifier = if armed && special {
                Some(Self::monitor(owner).map_err(|error| error.to_string())?)
            } else {
                None
            };
            let pending = commit_binding(&mut state.store, id, shortcut, |binding| {
                if armed && let Shortcut::Chord(chord) = binding {
                    Self::register(owner, id, chord)
                        .map(Some)
                        .map_err(|error| error.to_string())
                } else {
                    Ok(None)
                }
            })?;
            if let Some(chord) = pending {
                state.chords.retain(|(binding, _)| binding.0 != id);
                if let Some(shortcut) = shortcut {
                    state.chords.push(((id, shortcut), chord));
                }
            }
            if modifier.is_some() {
                state.modifier_monitor = modifier.take();
            }
        }
        Self::refresh_shortcuts(owner).map_err(|error| error.to_string())
    }

    fn refresh_shortcuts(owner: &Rc<RefCell<Self>>) -> Result<(), StoreError> {
        let mut state = owner.borrow_mut();
        let bindings = if state.paused {
            Vec::new()
        } else {
            state.store.active_shortcuts()?
        };
        state
            .chords
            .retain(|(binding, _)| bindings.contains(binding));
        for (id, binding) in bindings.iter().copied() {
            if let Shortcut::Chord(chord) = binding
                && !state
                    .chords
                    .iter()
                    .any(|(other, _)| *other == (id, binding))
                && let Ok(registration) = Self::register(owner, id, chord)
            {
                state.chords.push(((id, binding), registration));
            }
        }
        let modifiers: Vec<_> = bindings
            .into_iter()
            .filter(|(_, key)| matches!(key, Shortcut::Modifier { .. }))
            .collect();
        state.tap_wake = None;
        state.modifier_bindings = modifiers;
        if state.modifier_bindings.is_empty() {
            state.modifier_monitor = None;
            state.taps = None;
        } else {
            if state.modifier_monitor.is_none() {
                state.modifier_monitor = Self::monitor(owner).ok();
            }
            let bound = |count| {
                state
                    .modifier_bindings
                    .iter()
                    .filter_map(|(_, binding)| match *binding {
                        Shortcut::Modifier { key, taps } if taps == count => Some(key),
                        _ => None,
                    })
                    .collect()
            };
            state.taps = Some(ModifierTaps::new(
                TapMode::Dispatch,
                bound(TapCount::Single),
                bound(TapCount::Double),
            ));
        }
        Ok(())
    }

    fn register(
        owner: &Rc<RefCell<Self>>,
        id: ActionId,
        chord: core_rules::chord::Chord,
    ) -> Result<ChordRegistration, islandcast_mac::ShortcutRegistrationError> {
        let owner = Rc::downgrade(owner);
        ChordRegistration::register(chord, move || {
            if let Some(owner) = owner.upgrade() {
                let _ = Self::run(&owner, id, false);
            }
        })
    }

    fn monitor(
        owner: &Rc<RefCell<Self>>,
    ) -> Result<ModifierMonitor, islandcast_mac::ShortcutRegistrationError> {
        let weak = Rc::downgrade(owner);
        ModifierMonitor::start(move |event| {
            if let Some(owner) = weak.upgrade() {
                Self::modifier_event(&owner, Some(event));
            }
        })
    }

    fn modifier_event(owner: &Rc<RefCell<Self>>, event: Option<TapEvent>) {
        let action = {
            let Ok(mut state) = owner.try_borrow_mut() else {
                return;
            };
            let now = state.clock.elapsed();
            let Some(taps) = &mut state.taps else { return };
            let matched = match event {
                Some(event) => taps.event(event, now),
                None => taps.advance(now),
            };
            let deadline = taps.deadline();
            if event.is_none() || state.tap_wake.as_ref().map(|(at, _)| *at) != deadline {
                state.tap_wake = deadline.map(|at| {
                    let weak = Rc::downgrade(owner);
                    (
                        at,
                        MainWake::after(at.saturating_sub(now), move || {
                            if let Some(owner) = weak.upgrade() {
                                Self::modifier_event(&owner, None);
                            }
                        }),
                    )
                });
            }
            matched
                .and_then(|key| {
                    state
                        .modifier_bindings
                        .iter()
                        .find(|(_, binding)| *binding == key)
                })
                .map(|(id, _)| *id)
        };
        if let Some(action) = action {
            let _ = Self::run(owner, action, false);
        }
    }
}

fn configure<W: std::fmt::Debug + PartialEq, T>(
    store: &WindowStore,
    settings: Settings,
    runner: &mut WindowRunner<W>,
    continuations: &mut Vec<(Wakeup, T)>,
) -> Result<(), StoreError> {
    store.set_settings(settings)?;
    if !settings.enabled {
        runner.cancel_pending();
        continuations.clear();
    }
    Ok(())
}

fn commit_binding<T>(
    store: &mut WindowStore,
    id: ActionId,
    proposed: Option<Shortcut>,
    register: impl FnOnce(Shortcut) -> Result<Option<T>, String>,
) -> Result<Option<T>, String> {
    let actions = store.actions().map_err(|error| error.to_string())?;
    let Some(action) = actions.iter().find(|action| action.id == id) else {
        return Err(StoreError::UnknownAction.to_string());
    };
    if proposed == action.shortcut {
        return Ok(None);
    }
    let trial = if let Some(binding) = proposed {
        if let Some(conflict) = actions
            .iter()
            .find(|action| action.shortcut == Some(binding))
        {
            return Err(StoreError::ShortcutConflict {
                owner: conflict.title.clone(),
            }
            .to_string());
        }
        register(binding)?
    } else {
        None
    };
    store
        .set_shortcut(id, proposed, &[])
        .map_err(|error| error.to_string())?;
    Ok(trial)
}

#[cfg(test)]
mod tests {
    use core_rules::{
        chord::{Chord, Modifiers},
        window_management::BuiltIn,
    };

    use super::*;

    #[test]
    fn conflict_is_rejected_before_registration() {
        let mut store = WindowStore::in_memory().unwrap();
        let owner = ActionId::BuiltIn(BuiltIn::LeftHalf);
        let id = ActionId::BuiltIn(BuiltIn::RightHalf);
        let shortcut = Shortcut::Chord(Chord {
            key_code: 18,
            modifiers: Modifiers {
                command: true,
                ..Modifiers::default()
            },
        });
        store.set_shortcut(owner, Some(shortcut), &[]).unwrap();
        assert_eq!(
            commit_binding::<()>(&mut store, id, Some(shortcut), |_| panic!(
                "conflict reached the registrar"
            )),
            Err(StoreError::ShortcutConflict {
                owner: BuiltIn::LeftHalf.title().into()
            }
            .to_string()),
        );
    }

    #[test]
    fn disabling_windows_cancels_pending_movement() {
        use core_rules::Rect;
        use core_rules::window_management::{ExitFullscreen, Screen, WindowBackend, WindowState};

        struct FullscreenWindow;

        impl WindowBackend for FullscreenWindow {
            type Window = ();
            type Focus = ();
            type ResizeGuard = ();

            fn target(&mut self, _: Option<&()>) -> Option<()> {
                Some(())
            }
            fn screens(&mut self) -> Vec<Screen> {
                let frame = Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 1200.0,
                    height: 800.0,
                };
                vec![Screen {
                    frame,
                    visible: frame,
                }]
            }
            fn state(&mut self, _: &()) -> Option<WindowState> {
                Some(WindowState {
                    frame: self.frame(&())?,
                    can_move: true,
                    fullscreen: Some(true),
                })
            }
            fn can_resize(&mut self, _: &()) -> bool {
                true
            }
            fn frame(&mut self, _: &()) -> Option<Rect> {
                Some(Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 1200.0,
                    height: 800.0,
                })
            }
            fn fullscreen_during_transition(&mut self, _: &()) -> Option<bool> {
                Some(false)
            }
            fn exit_fullscreen(&mut self, _: &()) -> ExitFullscreen {
                ExitFullscreen::Accepted
            }
            fn prepare_resize(&mut self, _: &()) {}
            fn set_position(&mut self, _: &(), _: f64, _: f64) -> bool {
                panic!("no placement is due")
            }
            fn set_size(&mut self, _: &(), _: f64, _: f64) {
                panic!("no placement is due")
            }
        }

        let store = WindowStore::in_memory().unwrap();
        let mut settings = Settings {
            enabled: true,
            ..Settings::default()
        };
        store.set_settings(settings).unwrap();
        let mut runner = WindowRunner::default();
        let mut backend = FullscreenWindow;
        let action = Invocation::Action(ActionId::BuiltIn(BuiltIn::LeftHalf));
        let RunOutcome::Pending(wake) = runner
            .run(&store, &mut backend, None, action, || Duration::ZERO)
            .unwrap()
        else {
            panic!("fullscreen placement did not arm a continuation");
        };
        let mut scheduled = vec![(wake, ())];
        configure(&store, settings, &mut runner, &mut scheduled).unwrap();
        assert_eq!(scheduled, [(wake, ())]);
        settings.enabled = false;
        configure(&store, settings, &mut runner, &mut scheduled).unwrap();
        assert!(scheduled.is_empty());
        assert_eq!(
            runner.resume(&mut backend, wake, || wake.at),
            RunOutcome::Ignored
        );
        assert!(!store.settings().unwrap().enabled);
    }

    #[test]
    fn refused_registration_preserves_the_saved_chord() {
        let mut store = WindowStore::in_memory().unwrap();
        let id = ActionId::BuiltIn(BuiltIn::LeftHalf);
        let chord = |key_code| {
            Shortcut::Chord(Chord {
                key_code,
                modifiers: Modifiers {
                    command: true,
                    ..Modifiers::default()
                },
            })
        };
        store.set_shortcut(id, Some(chord(18)), &[]).unwrap();
        let result =
            commit_binding::<()>(&mut store, id, Some(chord(19)), |_| Err("refused".into()));
        assert_eq!(result, Err("refused".into()));
        let action = store
            .actions()
            .unwrap()
            .into_iter()
            .find(|action| action.id == id)
            .unwrap();
        assert_eq!(action.shortcut, Some(chord(18)));
    }
}

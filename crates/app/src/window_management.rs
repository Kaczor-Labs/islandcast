// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/UI/WindowCommandCoordinator.swift @ bd0cbf93927dc52bde9a635943323fe74991fd50
// Tinycast/Features/Launcher/Service/AppIndex.swift @ 876b61dc64397444a8f1c45629530e5657552d3e

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gpui_kit::component::WindowExt;
use gpui_kit::{App, AsyncApp, SharedString, Task, Window};
use islandcast_core::chord::Chord;
use islandcast_core::launcher::index::{Entry, Index, Kind, caseless_compare};
use islandcast_core::settings::tab::Tab;
use islandcast_core::window_management::{
    ActionId, CaptureKey, Invocation, ModifierTaps, RunOutcome, Shortcut, SpaceDirection,
    StoreError, TapCount, TapEvent, TapMode, Wakeup, WindowRunner, WindowStore, capture_key,
};
use islandcast_mac::ActionShortcut;
use islandcast_mac::window_management::{
    FocusSnapshot, MacWindowBackend, Recorder, RecorderEvent, SelectedWindow,
    shortcuts::ModifierMonitor,
};
use islandcast_ui::settings::window_management::{Change, Values};

use crate::{Island, SettingsWindow, app_hotkeys};

pub(super) struct WindowManagement {
    store: Option<RefCell<WindowStore>>,
    focus: Cell<Option<FocusSnapshot>>,
    runner: RefCell<WindowRunner<SelectedWindow>>,
    continuations: RefCell<Vec<(Wakeup, Task<()>)>>,
    clock: Instant,
    keys: RefCell<Keys>,
    launcher_conflict: RefCell<Option<SharedString>>,
}

impl WindowManagement {
    pub(super) fn new(folder: Option<PathBuf>, index: &mut Index) -> Self {
        let store = folder.and_then(|folder| match WindowStore::open(&folder) {
            Ok(store) => Some(RefCell::new(store)),
            Err(error) => {
                eprintln!("Islandcast could not open Window Management: {error}");
                None
            }
        });
        let feature = Self {
            store,
            focus: Cell::new(None),
            runner: RefCell::default(),
            continuations: RefCell::default(),
            clock: Instant::now(),
            keys: RefCell::default(),
            launcher_conflict: RefCell::default(),
        };
        feature.project(index);
        feature
    }

    pub(super) fn values(&self) -> Values {
        let values = self
            .store
            .as_ref()
            .map(|store| {
                let store = store.borrow();
                Ok::<_, StoreError>(Values::new(
                    store.settings()?,
                    store.custom_sizes()?,
                    store
                        .actions()?
                        .into_iter()
                        .filter_map(|row| row.shortcut.map(|key| (row.id, key)))
                        .collect(),
                ))
            })
            .transpose()
            .unwrap_or_else(|error| {
                eprintln!("Islandcast could not read Window Management: {error}");
                None
            })
            .unwrap_or_default();
        values
            .with_registration_notes(self.keys.borrow().notes.clone())
            .with_reference(|| {
                MacWindowBackend::new().and_then(|backend| backend.editor_reference_size())
            })
    }

    pub(super) fn project(&self, index: &mut Index) {
        let entries = self
            .store
            .as_ref()
            .map(|store| entries(&store.borrow()))
            .transpose()
            .unwrap_or_else(|error| {
                eprintln!("Islandcast could not list window commands: {error}");
                None
            })
            .unwrap_or_default();
        index.replace_kind(Kind::WindowCommand, entries);
    }
}

fn entries(
    store: &WindowStore,
) -> Result<Vec<Entry>, islandcast_core::window_management::StoreError> {
    if !store.settings()?.enabled {
        return Ok(Vec::new());
    }
    let mut entries = store
        .actions()?
        .into_iter()
        .map(|action| {
            let mut entry = Entry::new(action.id.to_string(), action.title, Kind::WindowCommand);
            if matches!(action.id, ActionId::BuiltIn(_)) {
                entry.alternate_titles.push(entry.name.clone());
            }
            if let Some(shortcut) = action.shortcut {
                entry.shortcut_keycaps = shortcut.keycaps();
            }
            (action.id, entry)
        })
        .collect::<Vec<_>>();
    // The source sorts the built-in slice independently of the custom library.
    let built_ins = entries.partition_point(|(id, _)| matches!(id, ActionId::BuiltIn(_)));
    entries[..built_ins]
        .sort_by(|(_, first), (_, second)| caseless_compare(&first.name, &second.name));
    Ok(entries.into_iter().map(|(_, entry)| entry).collect())
}

/// Take this snapshot before either overlay makes its own window key.
pub(super) fn remember_focus(island: &Island) {
    if !island.launcher.is_visible() {
        let focus = MacWindowBackend::new().map(|backend| backend.capture_focus());
        island.window_management.focus.set(focus);
    }
}

pub(super) fn launch(island: &Rc<Island>, entry_id: &str, cx: &mut App) {
    let Some(action) = ActionId::from_entry_id(entry_id) else {
        return;
    };
    let island = island.clone();
    cx.spawn(async move |cx| run(&island, action, cx)).detach();
}

fn run(island: &Rc<Island>, action: ActionId, cx: &mut AsyncApp) {
    let feature = &island.window_management;
    let (Some(store), Some(mut backend)) = (&feature.store, MacWindowBackend::new()) else {
        return;
    };
    if !store
        .borrow()
        .settings()
        .is_ok_and(|settings| settings.enabled)
    {
        return;
    }
    let switches_space = matches!(action, ActionId::BuiltIn(command) if SpaceDirection::for_command(command).is_some());
    let focus = if island.launcher.is_visible() {
        feature.focus.get()
    } else {
        None
    };
    if island.launcher.is_visible() {
        let _ = island.window.update(cx, |_, _, cx| {
            island.morph.update(cx, |morph, cx| morph.close_now(cx));
        });
        // The clean-up of an ordinary launcher close: File Search, previews and the kept search.
        island.file_search.close();
        island
            .view
            .update(cx, |view, cx| view.clear_file_images(cx));
        island.remember_launcher_search(cx);
        Island::finish_hide(island, cx);
        if let Some(focus) = focus.filter(|_| !switches_space) {
            backend.restore_focus(focus);
        }
    }
    let outcome = feature.runner.borrow_mut().run(
        &store.borrow(),
        &mut backend,
        focus.as_ref(),
        Invocation::Action(action),
        || feature.clock.elapsed(),
    );
    feature
        .runner
        .borrow()
        .retain_pending(&mut feature.continuations.borrow_mut());
    match outcome {
        Ok(RunOutcome::Pending(wakeup)) => {
            let island = Rc::downgrade(island);
            let task = cx.spawn(async move |cx| {
                let mut next = wakeup;
                loop {
                    let Some(owner) = island.upgrade() else { break };
                    let delay = next
                        .at
                        .saturating_sub(owner.window_management.clock.elapsed());
                    drop(owner);
                    cx.background_executor().timer(delay).await;
                    let Some(owner) = island.upgrade() else { break };
                    let feature = &owner.window_management;
                    let Some(mut backend) = MacWindowBackend::new() else {
                        break;
                    };
                    let outcome = feature
                        .runner
                        .borrow_mut()
                        .resume(&mut backend, next, || feature.clock.elapsed());
                    match outcome {
                        RunOutcome::Pending(wakeup) => next = wakeup,
                        _ => break,
                    }
                }
                if let Some(owner) = island.upgrade() {
                    let mut continuations = owner.window_management.continuations.borrow_mut();
                    if let Some(index) =
                        continuations.iter().position(|(start, _)| *start == wakeup)
                    {
                        continuations.swap_remove(index).1.detach();
                    }
                }
            });
            feature.continuations.borrow_mut().push((wakeup, task));
        }
        Ok(_) => {}
        Err(error) => eprintln!("Islandcast could not run a window command: {error}"),
    }
}

struct RegisteredChord<T> {
    binding: (ActionId, Chord),
    _lifetime: Rc<()>,
    _handle: T,
}

fn update_chords<T>(
    chords: &mut Vec<RegisteredChord<T>>,
    bindings: &[(ActionId, Chord)],
    mut register: impl FnMut(ActionId, Chord, Weak<()>) -> Option<T>,
) {
    chords.retain(|entry| bindings.contains(&entry.binding));
    for &(action, chord) in bindings {
        let binding = (action, chord);
        if chords.iter().any(|entry| entry.binding == binding) {
            continue;
        }
        let lifetime = Rc::new(());
        if let Some(handle) = register(action, chord, Rc::downgrade(&lifetime)) {
            chords.push(RegisteredChord {
                binding,
                _lifetime: lifetime,
                _handle: handle,
            });
        }
    }
}

#[derive(Default)]
struct Keys {
    generation: u64,
    chords: Vec<RegisteredChord<ActionShortcut>>,
    modifier_monitor: Option<ModifierMonitor>,
    recorder: Option<(ActionId, Recorder)>,
    modifier_bindings: Vec<(ActionId, Shortcut)>,
    taps: Option<ModifierTaps>,
    deadline: Option<Task<()>>,
    conflict: Option<Task<()>>,
    notes: Vec<(ActionId, SharedString)>,
}

impl Keys {
    fn reset(&mut self) {
        self.chords.clear();
        self.reset_modifier_and_recorder();
    }

    fn reset_modifier_and_recorder(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.modifier_monitor = None;
        self.recorder = None;
        self.modifier_bindings.clear();
        self.taps = None;
        self.deadline = None;
        self.conflict = None;
    }
}

pub(super) fn wire(island: &Rc<Island>, cx: &mut App) {
    let owner = Rc::downgrade(island);
    cx.subscribe(
        &island.settings.window_management,
        move |_, change: &Change, cx| {
            let (owner, change) = (owner.clone(), change.clone());
            cx.spawn(async move |cx| {
                if let Some(island) = owner.upgrade() {
                    apply_change(&island, change, cx);
                }
            })
            .detach();
        },
    )
    .detach();
    let owner = Rc::downgrade(island);
    cx.observe(&island.settings.view, move |settings, cx| {
        let Some(island) = owner.upgrade() else {
            return;
        };
        let tab = settings.read(cx).tab();
        if tab != Tab::WindowManagement {
            island
                .settings
                .window_management
                .update(cx, |page, cx| page.stop_recording(cx));
        }
        if tab != Tab::General {
            island
                .settings
                .general
                .update(cx, |page, cx| page.stop_recording(cx));
        }
    })
    .detach();
    let island = Rc::downgrade(island);
    cx.spawn(async move |cx| {
        if let Some(island) = island.upgrade() {
            register(&island, cx);
            refresh_page(&island, cx);
        }
    })
    .detach();
}

pub(super) fn leave_settings(settings: &SettingsWindow, window: &mut Window, cx: &mut App) {
    settings
        .window_management
        .update(cx, |page, cx| page.stop_recording(cx));
    window.close_dialog(cx);
}

pub(super) fn pause_for_launcher_recording(island: &Island) {
    island.window_management.keys.borrow_mut().reset();
}

pub(super) fn allows_launcher_shortcut(island: &Island, chord: Option<Chord>) -> bool {
    let feature = &island.window_management;
    let (Some(chord), Some(store)) = (chord, &feature.store) else {
        return true;
    };
    let actions = match store.borrow().actions() {
        Ok(actions) => actions,
        Err(error) => {
            eprintln!("Islandcast could not check for a window shortcut conflict: {error}");
            return false;
        }
    };
    let owner = actions
        .into_iter()
        .find(|action| action.shortcut == Some(Shortcut::Chord(chord)));
    if let Some(owner) = owner {
        let note = format!("This shortcut belongs to {}.", owner.title);
        island.shortcut_note.replace(Some(note.clone().into()));
        feature.launcher_conflict.replace(Some(note.into()));
        return false;
    }
    true
}

/// The window command that holds `chord`, for a recorder elsewhere to name.
pub(super) fn shortcut_owner(island: &Island, chord: Chord) -> Option<String> {
    let store = island.window_management.store.as_ref()?;
    let actions = store.borrow().actions().ok()?;
    actions
        .into_iter()
        .find(|action| action.shortcut == Some(Shortcut::Chord(chord)))
        .map(|action| action.title.to_string())
}

pub(super) fn take_launcher_conflict(island: &Island) -> Option<SharedString> {
    island.window_management.launcher_conflict.take()
}

pub(super) fn launcher_shortcut_changed(island: &Rc<Island>, cx: &mut AsyncApp) {
    if island.window_management.keys.borrow().recorder.is_none()
        && !island
            .settings
            .general
            .read_with(cx, |general, _| general.is_recording())
    {
        register(island, cx);
        refresh_page(island, cx);
    }
}

fn refresh_launcher(island: &Island, cx: &mut AsyncApp) {
    island.view.update(cx, |view, cx| {
        island
            .window_management
            .project(&mut view.palette_mut().index);
        cx.notify();
    });
}

fn refresh_page(island: &Island, cx: &mut AsyncApp) {
    let values = island.window_management.values();
    island
        .settings
        .window_management
        .update(cx, |page, cx| page.set_values(values, cx));
}

fn register(island: &Rc<Island>, cx: &mut AsyncApp) {
    let feature = &island.window_management;
    let mut keys = feature.keys.borrow_mut();
    keys.reset_modifier_and_recorder();
    keys.notes.clear();
    let Some(store) = &feature.store else {
        keys.chords.clear();
        return;
    };
    let bindings = match store.borrow().active_shortcuts() {
        Ok(bindings) => bindings,
        Err(error) => {
            eprintln!("Islandcast could not read window command shortcuts: {error}");
            keys.chords.clear();
            return;
        }
    };
    let generation = keys.generation;
    let executor = cx.foreground_executor().clone();
    let owner = Rc::downgrade(island);
    let mut wanted = Vec::new();
    for (action, shortcut) in bindings {
        match shortcut {
            Shortcut::Chord(chord) if island.shortcut.get() == Some(chord) => {
                keys.notes
                    .push((action, "This shortcut belongs to Show Launcher.".into()));
            }
            Shortcut::Chord(chord) => wanted.push((action, chord)),
            _ => keys.modifier_bindings.push((action, shortcut)),
        }
    }
    let Keys { chords, notes, .. } = &mut *keys;
    update_chords(chords, &wanted, |action, chord, lifetime| {
        let (owner, executor, app) = (owner.clone(), executor.clone(), cx.clone());
        // Through the shared Carbon handler, as the launcher's and the apps' chords are.
        match ActionShortcut::register(chord, move || {
            let (owner, mut app, lifetime) = (owner.clone(), app.clone(), lifetime.clone());
            executor
                .spawn(async move {
                    if let Some(island) = owner.upgrade().filter(|_| lifetime.strong_count() != 0) {
                        run(&island, action, &mut app);
                    }
                })
                .detach();
        }) {
            Ok(registration) => Some(registration),
            Err(error) => {
                eprintln!("Islandcast could not register {action}: {error}");
                notes.push((
                    action,
                    "macOS did not take this shortcut. Record another one.".into(),
                ));
                None
            }
        }
    });
    if keys.modifier_bindings.is_empty() {
        return;
    }
    let app = cx.clone();
    match ModifierMonitor::start(move |event| {
        let Some(island) = owner.upgrade() else {
            return;
        };
        let timestamp = island.window_management.clock.elapsed();
        // Fed in the tap's callback, so typing or a click that completes nothing and moves no
        // deadline queues no work. A re-entrant event falls back to the queue.
        let fed = match island.window_management.keys.try_borrow_mut() {
            Ok(mut keys) if keys.generation == generation => {
                Some(feed(&mut keys, event, timestamp))
            }
            Ok(_) => return,
            Err(_) => None,
        };
        if fed == Some(Fed::default()) {
            return;
        }
        let mut app = app.clone();
        executor
            .spawn(async move {
                if !current(&island, generation) {
                    return;
                }
                match fed {
                    Some(fed) => finish_modifier(&island, fed, &mut app),
                    None => modifier_event(&island, event, timestamp, &mut app),
                }
            })
            .detach();
    }) {
        Ok(monitor) => {
            let bound = |count| {
                keys.modifier_bindings
                    .iter()
                    .filter_map(|(_, shortcut)| match shortcut {
                        Shortcut::Modifier { key, taps } if *taps == count => Some(*key),
                        _ => None,
                    })
                    .collect()
            };
            let (single, double) = (bound(TapCount::Single), bound(TapCount::Double));
            keys.taps = Some(ModifierTaps::new(TapMode::Dispatch, single, double));
            keys.modifier_monitor = Some(monitor);
        }
        Err(error) => {
            eprintln!("Islandcast could not listen for modifier shortcuts: {error}");
            let notes: Vec<_> = keys
                .modifier_bindings
                .iter()
                .map(|(action, _)| {
                    (
                        *action,
                        "macOS did not allow modifier-only shortcuts.".into(),
                    )
                })
                .collect();
            keys.notes.extend(notes);
        }
    }
}

fn current(island: &Island, generation: u64) -> bool {
    island.window_management.keys.borrow().generation == generation
}

fn start_recording(island: &Rc<Island>, action: ActionId, cx: &mut AsyncApp) {
    // The same pause as the other recorders, so a chord in force reaches this one.
    let _ = islandcast_mac::set_launcher_shortcut(None);
    app_hotkeys::pause(island);
    island.hyper_key.register_shortcut(None, true);
    let mut keys = island.window_management.keys.borrow_mut();
    keys.reset();
    let generation = keys.generation;
    let owner = Rc::downgrade(island);
    let executor = cx.foreground_executor().clone();
    let app = cx.clone();
    let recorder = Recorder::start(move |event| {
        let Some(island) = owner.upgrade() else {
            return;
        };
        let timestamp = island.window_management.clock.elapsed();
        let mut app = app.clone();
        executor
            .spawn(async move {
                if !current(&island, generation)
                    || island
                        .settings
                        .window_management
                        .read_with(&app, |page, _| page.recording())
                        != Some(action)
                {
                    return;
                }
                match event {
                    RecorderEvent::Modifier(event) => {
                        modifier_event(&island, event, timestamp, &mut app)
                    }
                    RecorderEvent::Key(chord) => {
                        modifier_event(&island, TapEvent::Interrupt, timestamp, &mut app);
                        match capture_key(chord) {
                            CaptureKey::Ignore => {}
                            CaptureKey::Cancel => stop_recording(&island, &mut app),
                            CaptureKey::Clear => set_shortcut(&island, action, None, &mut app),
                            CaptureKey::Bind(binding) => {
                                set_shortcut(&island, action, Some(binding), &mut app)
                            }
                        }
                    }
                }
            })
            .detach();
    });
    if let Some(recorder) = recorder {
        keys.recorder = Some((action, recorder));
        keys.taps = Some(ModifierTaps::new(
            TapMode::Capture,
            Default::default(),
            Default::default(),
        ));
    } else {
        drop(keys);
        finish_recording(island, cx);
        island.settings.window_management.update(cx, |page, cx| {
            page.stop_recording(cx);
            page.set_error(Some("Could not start shortcut recording.".into()), cx);
        });
    }
}

fn finish_recording(island: &Rc<Island>, cx: &mut AsyncApp) {
    if !island
        .settings
        .general
        .read_with(cx, |general, _| general.is_recording())
    {
        island.register_shortcut();
    }
    register(island, cx);
    app_hotkeys::resume(island, cx);
    refresh_page(island, cx);
}

fn stop_recording(island: &Island, cx: &mut AsyncApp) {
    island
        .settings
        .window_management
        .update(cx, |page, cx| page.stop_recording(cx));
}

/// What one modifier event leaves for the UI thread.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Fed {
    binding: Option<Shortcut>,
    /// The new single-tap deadline, only when it moved.
    deadline: Option<Option<Duration>>,
}

fn feed(keys: &mut Keys, event: TapEvent, timestamp: Duration) -> Fed {
    let Some(taps) = &mut keys.taps else {
        return Fed::default();
    };
    let before = taps.deadline();
    let binding = taps.event(event, timestamp);
    let after = taps.deadline();
    Fed {
        binding,
        deadline: (after != before).then_some(after),
    }
}

fn modifier_event(island: &Rc<Island>, event: TapEvent, timestamp: Duration, cx: &mut AsyncApp) {
    let fed = feed(
        &mut island.window_management.keys.borrow_mut(),
        event,
        timestamp,
    );
    finish_modifier(island, fed, cx);
}

fn finish_modifier(island: &Rc<Island>, fed: Fed, cx: &mut AsyncApp) {
    let feature = &island.window_management;
    if let Some(at) = fed.deadline {
        let deadline = at.map(|at| schedule_single_tap(island, at, cx));
        feature.keys.borrow_mut().deadline = deadline;
    }
    if let Some(binding) = fed.binding {
        use_modifier(island, binding, cx);
    }
}

fn schedule_single_tap(island: &Rc<Island>, at: Duration, cx: &mut AsyncApp) -> Task<()> {
    let owner = Rc::downgrade(island);
    let delay = at.saturating_sub(island.window_management.clock.elapsed());
    cx.spawn(async move |cx| {
        cx.background_executor().timer(delay).await;
        let Some(island) = owner.upgrade() else {
            return;
        };
        let feature = &island.window_management;
        let binding = feature
            .keys
            .borrow_mut()
            .taps
            .as_mut()
            .and_then(|taps| taps.advance(feature.clock.elapsed()));
        if let Some(binding) = binding {
            use_modifier(&island, binding, cx);
        }
    })
}

fn use_modifier(island: &Rc<Island>, binding: Shortcut, cx: &mut AsyncApp) {
    let keys = island.window_management.keys.borrow();
    let recording = keys.recorder.as_ref().map(|(action, _)| *action);
    let action = keys
        .modifier_bindings
        .iter()
        .find_map(|(action, shortcut)| (*shortcut == binding).then_some(*action));
    drop(keys);
    if let Some(action) = recording {
        if island
            .settings
            .window_management
            .read_with(cx, |page, _| page.recording())
            == Some(action)
        {
            set_shortcut(island, action, Some(binding), cx);
        }
    } else if let Some(action) = action {
        run(island, action, cx);
    }
}

fn set_shortcut(
    island: &Rc<Island>,
    action: ActionId,
    binding: Option<Shortcut>,
    cx: &mut AsyncApp,
) {
    let feature = &island.window_management;
    let Some(store) = &feature.store else { return };
    let launcher = island
        .shortcut
        .get()
        .map(|chord| (Shortcut::Chord(chord), "Show Launcher"));
    // Everything the recorder pauses is named. A chord macOS still refuses is held by another
    // of Islandcast's own commands; a chord another app holds is not detected.
    let other = match binding {
        Some(Shortcut::Chord(chord)) => cx
            .update(|cx| app_hotkeys::shortcut_owner(island, chord, cx))
            .or_else(|| {
                ActionShortcut::register(chord, || {})
                    .is_err()
                    .then(|| "another shortcut".to_owned())
            })
            .map(|owner| (Shortcut::Chord(chord), owner)),
        _ => None,
    };
    let conflicts: Vec<_> = launcher
        .into_iter()
        .chain(other.iter().map(|(chord, owner)| (*chord, owner.as_str())))
        .collect();
    let result = store.borrow_mut().set_shortcut(action, binding, &conflicts);
    match result {
        Ok(()) => {
            refresh_launcher(island, cx);
            if feature.keys.borrow().recorder.is_some() {
                stop_recording(island, cx);
            } else {
                register(island, cx);
                refresh_page(island, cx);
            }
        }
        Err(StoreError::ShortcutConflict { owner }) => {
            let owner = ActionId::from_entry_id(&owner)
                .and_then(|action| match action {
                    ActionId::BuiltIn(command) => Some(command.title().to_owned()),
                    ActionId::Custom(id) => store
                        .borrow()
                        .custom_size(id)
                        .ok()
                        .flatten()
                        .map(|size| size.draft.name),
                })
                .unwrap_or(owner);
            let page = island.settings.window_management.downgrade();
            page.update(cx, |page, cx| {
                page.set_conflict(format!("Used by {owner}").into(), cx)
            })
            .ok();
            let task = cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(1500))
                    .await;
                page.update(cx, |page, cx| page.clear_conflict(cx)).ok();
            });
            feature.keys.borrow_mut().conflict = Some(task);
        }
        Err(error) => {
            stop_recording(island, cx);
            island.settings.window_management.update(cx, |page, cx| {
                page.set_error(Some(error.to_string().into()), cx);
            });
        }
    }
}

fn apply_change(island: &Rc<Island>, change: Change, cx: &mut AsyncApp) {
    let feature = &island.window_management;
    let Some(store) = &feature.store else {
        island.settings.window_management.update(cx, |page, cx| {
            page.set_error(
                Some("Could not open Window Management settings.".into()),
                cx,
            );
        });
        return;
    };
    let result = match change {
        Change::OpenAccessibilitySettings => {
            islandcast_mac::open_url(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
            );
            return;
        }
        Change::RefreshModifierShortcuts => {
            launcher_shortcut_changed(island, cx);
            return;
        }
        Change::Enabled(enabled) => {
            let store = store.borrow();
            store.settings().and_then(|mut settings| {
                settings.enabled = enabled;
                store.set_settings(settings)
            })
        }
        Change::Gap(gap) => {
            let store = store.borrow();
            store
                .settings()
                .and_then(|settings| store.set_settings(settings.with_gap(gap)))
        }
        Change::WrapsDisplays(wraps_displays) => {
            let store = store.borrow();
            store.settings().and_then(|mut settings| {
                settings.wraps_displays = wraps_displays;
                store.set_settings(settings)
            })
        }
        Change::KeepsProportions(keeps_proportions) => {
            let store = store.borrow();
            store.settings().and_then(|mut settings| {
                settings.keeps_proportions = keeps_proportions;
                store.set_settings(settings)
            })
        }
        Change::Recording(action) => {
            let page_action = island
                .settings
                .window_management
                .read_with(cx, |page, _| page.recording());
            if action != page_action {
                return;
            }
            if let Some(action) = action {
                start_recording(island, action, cx);
            } else {
                finish_recording(island, cx);
            }
            return;
        }
        Change::Shortcut(action, binding) => {
            set_shortcut(island, action, binding, cx);
            return;
        }
        Change::SaveSize(id, draft) => {
            let result = match id {
                Some(id) => store.borrow_mut().edit_size(id, draft),
                None => store.borrow_mut().create_size(draft).map(|_| ()),
            };
            let error = result.as_ref().err().map(|error| error.to_string().into());
            let _ = island.settings.window.update(cx, |_, window, cx| {
                island.settings.window_management.update(cx, |page, cx| {
                    page.size_saved(error, window, cx);
                });
            });
            if result.is_err() {
                return;
            }
            result
        }
        Change::DeleteSize(id) => store.borrow_mut().delete_size(id).map(|removed| {
            if let Some(action) = removed {
                let key = action.to_string();
                island.edit_palette(cx, |palette| {
                    palette.aliases.set_alias("", &key);
                    palette.visibility.set_item_visible(true, &key);
                    palette.ranking.reset(&key);
                    palette.favorites.remove(&HashSet::from([key]));
                });
            }
        }),
    };
    let error = result.as_ref().err().map(|error| error.to_string().into());
    island
        .settings
        .window_management
        .update(cx, |page, cx| page.set_error(error, cx));
    if result.is_ok() {
        if store
            .borrow()
            .settings()
            .is_ok_and(|settings| !settings.enabled)
        {
            feature.runner.borrow_mut().cancel_pending();
            feature.continuations.borrow_mut().clear();
        }
        register(island, cx);
        refresh_launcher(island, cx);
        refresh_page(island, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use islandcast_core::window_management::{BuiltIn, Settings, SizeDraft};

    #[test]
    fn updating_window_shortcuts_registers_only_changed_chords() {
        let left = ActionId::BuiltIn(BuiltIn::MoveLeft);
        let right = ActionId::BuiltIn(BuiltIn::MoveRight);
        let chord = |key_code| Chord {
            key_code,
            modifiers: islandcast_core::chord::Modifiers {
                command: true,
                ..Default::default()
            },
        };
        let mut chords = Vec::new();
        let mut originals = Vec::new();
        update_chords(
            &mut chords,
            &[(left, chord(0)), (right, chord(1))],
            |_, _, lifetime| {
                originals.push(lifetime);
                Some(())
            },
        );
        let mut registered = Vec::new();
        update_chords(
            &mut chords,
            &[(left, chord(0)), (right, chord(2))],
            |action, chord, _| {
                registered.push((action, chord));
                Some(())
            },
        );
        assert_eq!(registered, [(right, chord(2))]);
        assert!(originals[0].upgrade().is_some());
        assert!(originals[1].upgrade().is_none());
        assert_eq!(chords.len(), 2);
    }

    #[test]
    fn launcher_projection_tracks_enabled_sizes_and_their_saved_keycaps() {
        let mut store = WindowStore::in_memory().unwrap();
        let size = store
            .create_size(SizeDraft {
                name: "Wide Center".into(),
                ..SizeDraft::default()
            })
            .unwrap();
        let action = ActionId::Custom(size);
        let shortcut = Shortcut::Chord(islandcast_core::launcher::DEFAULT_SHORTCUT);
        store.set_shortcut(action, Some(shortcut), &[]).unwrap();
        assert!(entries(&store).unwrap().is_empty());
        store
            .set_settings(Settings {
                enabled: true,
                ..Settings::default()
            })
            .unwrap();
        let entries = entries(&store).unwrap();
        assert_eq!(entries.len(), BuiltIn::ALL.len() + 1);
        let custom = entries.last().unwrap();
        assert_eq!(custom.id, action.to_string());
        assert_eq!(custom.shortcut_keycaps, ["⌃", "⌥", "⇧", "⌘", "Space"]);
        assert_eq!(custom.kind_label(), "Window Command");
    }
}

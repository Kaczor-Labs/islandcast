// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tests/WindowCommandTests.swift @ 9d19a6e507efb49ab1796a47711ecf0f8acae6dc
// Tests/WindowLayoutTests.swift @ 876b61dc64397444a8f1c45629530e5657552d3e
// Tests/HotKeyTests.swift @ fd3c32fc6f64842dc9199a0879fe71f6cacc0475

#![cfg(feature = "storage")]

use std::time::Duration;

use islandcast_core::Rect;
use islandcast_core::window_management::{
    ActionId, BuiltIn, CaptureKey, Chord, Dimension, DimensionUnit, ExitFullscreen, HeldModifiers,
    Invocation, LinkConsent, LinkError, ModifierKey, ModifierTaps, Modifiers, Offset, RunOutcome,
    Screen, Settings, Shortcut, SizeDraft, SizeSpec, StoreError, TapCount, TapEvent, TapMode,
    WindowBackend, WindowLink, WindowRunner, WindowState, WindowStore, capture_key,
};
use serde_json::json;

fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn display(frame: Rect) -> Screen {
    Screen {
        frame,
        visible: frame,
    }
}

fn at(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn built_in(command: BuiltIn) -> Invocation {
    Invocation::Action(ActionId::BuiltIn(command))
}

fn chord(key_code: u16) -> Shortcut {
    Shortcut::Chord(Chord {
        key_code,
        modifiers: Modifiers {
            command: true,
            ..Modifiers::default()
        },
    })
}

fn draft(name: &str) -> SizeDraft {
    SizeDraft {
        name: name.into(),
        spec: SizeSpec::default(),
    }
}

#[test]
fn settings_list_and_search_use_stable_ids_without_preloaded_data() {
    let store = WindowStore::in_memory().unwrap();
    let rows = store.actions().unwrap();
    assert_eq!(rows.len(), BuiltIn::ALL.len());
    assert_eq!(rows[0].id.to_string(), "window-command:left-half");
    assert_eq!(
        rows.last().unwrap().id,
        ActionId::BuiltIn(BuiltIn::NextSpace)
    );
    assert!(rows.iter().all(|row| row.shortcut.is_none()));
    assert_eq!(store.search("  CENTER ").unwrap()[0].title, "Center");
    assert_eq!(store.search("restore").unwrap()[0].title, "Restore Window");
    assert_eq!(store.settings().unwrap(), Settings::default());
    store.set_settings(Settings::default().with_gap(7)).unwrap();
    assert_eq!(store.settings().unwrap().gap, 7);
}

#[test]
fn sizes_trim_sort_edit_delete_and_reopen_from_disk() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = WindowStore::open(dir.path()).unwrap();
    let original = store.create_size(draft("  Wide  ")).unwrap();
    let alpha = store.create_size(draft("alpha")).unwrap();
    assert_ne!(original, alpha);
    let id = ActionId::Custom(original);
    assert_eq!(ActionId::from_entry_id(&id.to_string()), Some(id));
    assert_eq!(
        store.custom_size(original).unwrap().unwrap().draft.name,
        "Wide"
    );
    assert!(matches!(
        store.create_size(draft("wide")),
        Err(StoreError::DuplicateName)
    ));
    assert!(matches!(
        store.create_size(draft(" ")),
        Err(StoreError::EmptyName)
    ));
    assert!(matches!(
        store.create_size(draft("Bad\0Name")),
        Err(StoreError::InvalidName)
    ));
    store.edit_size(original, draft("Narrow")).unwrap();
    let mut changed = draft("Narrow");
    changed.spec.offset = Offset { x: 20, y: -10 };
    store.edit_size(original, changed.clone()).unwrap();
    store.set_shortcut(id, Some(chord(18)), &[]).unwrap();
    store
        .set_settings(Settings {
            enabled: true,
            gap: 8,
            ..Default::default()
        })
        .unwrap();
    drop(store);

    let mut reopened = WindowStore::open(dir.path()).unwrap();
    let sizes = reopened.custom_sizes().unwrap();
    assert_eq!(
        sizes
            .iter()
            .map(|size| size.draft.name.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "Narrow"]
    );
    assert_eq!(sizes[1].draft, changed);
    assert_eq!(sizes[1].summary(), "60% × 60% · Center · Offset 20, -10 pt");
    assert_eq!(reopened.active_shortcuts().unwrap(), [(id, chord(18))]);
    assert_eq!(reopened.delete_size(original).unwrap(), Some(id));
    assert_eq!(reopened.delete_size(original).unwrap(), None);
    assert!(reopened.active_shortcuts().unwrap().is_empty());
    reopened.edit_size(original, changed).unwrap();
    assert!(reopened.custom_size(original).unwrap().is_some());
    assert!(reopened.active_shortcuts().unwrap().is_empty());
}

#[test]
fn backups_clean_invalid_and_duplicate_rows_and_read_missing_offsets() {
    let mut store = WindowStore::in_memory().unwrap();
    let id = "f0206e6a-28d0-4127-aa5c-19f602ea6835";
    let size = |id, name| {
        json!({
            "id": id, "name": name, "width": { "value": 0, "unit": "points" },
            "height": { "value": 400, "unit": "percent" }, "anchor": "bottom-left"
        })
    };
    let backup = json!({
        "settings": { "enabled": true, "gap": 8 },
        "sizes": [
            size(id, " Imported "),
            size(id, "Twin"),
            size("876c093b-512e-4e3e-a2e4-e35deb49b9c9", "imported"),
            size("687ef0c2-7c85-422b-9a28-f825fcabe924", " "),
            { "invalid": "record" }
        ],
        "shortcuts": [
            [format!("window-size:{id}"), chord(18)],
            ["window-command:left-half", chord(18)],
            ["window-command:restore", chord(19)],
            ["invalid-entry", chord(19)]
        ]
    });
    store.import_backup(&backup.to_string()).unwrap();
    let saved = store.custom_sizes().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].draft.name, "Imported");
    assert_eq!(saved[0].draft.spec.width.value, 1);
    assert_eq!(saved[0].draft.spec.height.value, 100);
    assert_eq!(saved[0].draft.spec.offset, Offset::default());
    assert_eq!(
        store.active_shortcuts().unwrap(),
        [
            (ActionId::BuiltIn(BuiltIn::Restore), chord(19)),
            (ActionId::Custom(saved[0].id), chord(18)),
        ]
    );

    let export = store.export_backup().unwrap();
    let mut restored = WindowStore::in_memory().unwrap();
    restored.import_backup(&export).unwrap();
    assert_eq!(restored.custom_sizes().unwrap(), saved);
    assert_eq!(restored.export_backup().unwrap(), export);
    assert!(restored.import_backup("{").is_err());
    assert_eq!(restored.export_backup().unwrap(), export);
    restored.import_backup(r#"{"sizes":"unreadable"}"#).unwrap();
    assert!(restored.custom_sizes().unwrap().is_empty());
}

#[test]
fn conflict_keeps_old_binding_and_disable_only_unregisters() {
    let mut store = WindowStore::in_memory().unwrap();
    let left = ActionId::BuiltIn(BuiltIn::LeftHalf);
    let right = ActionId::BuiltIn(BuiltIn::RightHalf);
    store.set_shortcut(left, Some(chord(123)), &[]).unwrap();
    store.set_shortcut(right, Some(chord(124)), &[]).unwrap();
    assert!(matches!(store.set_shortcut(right, Some(chord(123)), &[]),
        Err(StoreError::ShortcutConflict { owner }) if owner == left.to_string()));
    assert!(
        matches!(store.set_shortcut(right, Some(chord(12)), &[(chord(12), "another action")]),
        Err(StoreError::ShortcutConflict { owner }) if owner == "another action")
    );
    assert!(store.active_shortcuts().unwrap().is_empty());
    store
        .set_settings(Settings {
            enabled: true,
            gap: 0,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        store.active_shortcuts().unwrap(),
        [(left, chord(123)), (right, chord(124))]
    );
    store.set_shortcut(left, None, &[]).unwrap();
    assert_eq!(store.active_shortcuts().unwrap(), [(right, chord(124))]);
}

#[test]
fn editor_dimension_conversions_follow_reference_and_range() {
    use DimensionUnit::{Percent, Points};

    let dimension = |value, unit| Dimension::clamped(value, unit);
    assert_eq!(dimension(0, Percent).value, 1);
    assert_eq!(dimension(250, Percent).value, 100);
    assert_eq!(dimension(99_999, Points).value, 16_000);
    assert_eq!(dimension(-5, Points).value, 1);
    assert_eq!(
        dimension(50, Percent).converted(Points, Some(1440.0)),
        dimension(720, Points)
    );
    assert_eq!(
        dimension(720, Points).converted(Percent, Some(1440.0)),
        dimension(50, Percent)
    );
    assert_eq!(
        dimension(3000, Points).converted(Percent, Some(1440.0)),
        dimension(100, Percent)
    );
    assert_eq!(
        dimension(40, Percent).converted(Points, None),
        dimension(40, Points)
    );
    assert_eq!(
        dimension(40, Percent).commit(" 1000 "),
        dimension(100, Percent)
    );
    assert_eq!(
        dimension(40, Percent).commit("42.5"),
        dimension(40, Percent)
    );
    assert_eq!(Offset::commit_axis("-999999", 20), -4000);
    assert_eq!(Offset::commit_axis("bad", 20), 20);
}

fn keys(keys: impl IntoIterator<Item = ModifierKey>) -> TapEvent {
    TapEvent::Modifiers(keys.into_iter().collect())
}

#[test]
fn modifier_taps_advance_without_a_real_clock() {
    for key in ModifierKey::ALL {
        let single = Some(Shortcut::Modifier {
            key,
            taps: TapCount::Single,
        });
        let double = Some(Shortcut::Modifier {
            key,
            taps: TapCount::Double,
        });
        let mut capture = ModifierTaps::new(
            TapMode::Capture,
            HeldModifiers::default(),
            HeldModifiers::default(),
        );
        assert_eq!(capture.event(keys([key]), at(0)), None);
        assert_eq!(capture.event(keys([]), at(50)), None);
        assert_eq!(capture.deadline(), Some(at(620)));
        assert_eq!(capture.event(keys([key]), at(350)), None);
        assert_eq!(capture.event(keys([]), at(600)), double);
        assert_eq!(capture.advance(at(700)), None);
        assert_eq!(capture.event(keys([key]), at(1000)), None);
        assert_eq!(capture.event(keys([]), at(1300)), single);
        assert_eq!(capture.event(keys([key]), at(1500)), None);
        assert_eq!(capture.event(TapEvent::Interrupt, at(1550)), None);
        assert_eq!(capture.event(keys([]), at(1600)), None);
        assert_eq!(capture.event(keys([key]), at(1700)), None);
        assert_eq!(capture.event(keys([]), at(1750)), None);
        assert_eq!(capture.advance(at(2319)), None);
        assert_eq!(capture.advance(at(2320)), single);

        let mut dispatch = ModifierTaps::new(
            TapMode::Dispatch,
            HeldModifiers::default(),
            HeldModifiers::default(),
        );
        assert_eq!(dispatch.event(keys([key]), at(0)), None);
        assert_eq!(dispatch.event(keys([]), at(50)), single);
        assert_eq!(dispatch.event(keys([key]), at(1000)), None);
        assert_eq!(dispatch.event(keys([]), at(1251)), None);
    }
}

#[test]
fn recorder_cancels_or_clears_and_refuses_plain_keys() {
    let from_key = |key_code, modifiers| {
        capture_key(Chord {
            key_code,
            modifiers,
        })
    };
    assert_eq!(from_key(53, Modifiers::default()), CaptureKey::Cancel);
    assert_eq!(from_key(51, Modifiers::default()), CaptureKey::Clear);
    assert_eq!(from_key(117, Modifiers::default()), CaptureKey::Clear);
    assert_eq!(from_key(0, Modifiers::default()), CaptureKey::Ignore);
    assert_eq!(
        from_key(
            0,
            Modifiers {
                shift: true,
                ..Modifiers::default()
            }
        ),
        CaptureKey::Ignore
    );
    assert!(matches!(
        from_key(122, Modifiers::default()),
        CaptureKey::Bind(_)
    ));
    assert!(matches!(
        from_key(
            0,
            Modifiers {
                function: true,
                ..Modifiers::default()
            }
        ),
        CaptureKey::Bind(_)
    ));
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Call {
    Resolve(Option<u32>),
    Exit,
    Confirm,
    Size(f64, f64),
    Position(f64, f64),
}

struct Fake {
    screen: Screen,
    second: Option<Screen>,
    unreadable: bool,
    state: WindowState,
    can_resize: bool,
    resize_checks: usize,
    available: bool,
    exit: ExitFullscreen,
    min_width: f64,
    shift_after_resize: bool,
    fail_position: bool,
    readback: bool,
    calls: Vec<Call>,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            screen: display(rect(0.0, 0.0, 1440.0, 900.0)),
            second: None,
            unreadable: false,
            state: WindowState {
                frame: rect(100.0, 100.0, 600.0, 400.0),
                can_move: true,
                fullscreen: Some(false),
            },
            can_resize: true,
            resize_checks: 0,
            available: true,
            exit: ExitFullscreen::Accepted,
            min_width: 1.0,
            shift_after_resize: false,
            fail_position: false,
            readback: true,
            calls: Vec::new(),
        }
    }
}

impl WindowBackend for Fake {
    type Window = u32;
    type Focus = u32;
    type ResizeGuard = ();

    fn target(&mut self, focus: Option<&Self::Focus>) -> Option<Self::Window> {
        self.calls.push(Call::Resolve(focus.copied()));
        self.available.then(|| focus.copied().unwrap_or(1))
    }

    fn screens(&mut self) -> Vec<Screen> {
        [Some(self.screen), self.second]
            .into_iter()
            .flatten()
            .collect()
    }

    fn state(&mut self, _: &u32) -> Option<WindowState> {
        (!self.unreadable).then_some(self.state)
    }

    fn can_resize(&mut self, _: &u32) -> bool {
        self.resize_checks += 1;
        self.can_resize
    }

    fn frame(&mut self, _: &u32) -> Option<Rect> {
        self.readback.then_some(self.state.frame)
    }

    fn fullscreen_during_transition(&mut self, _: &u32) -> Option<bool> {
        self.calls.push(Call::Confirm);
        self.state.fullscreen
    }

    fn exit_fullscreen(&mut self, _: &u32) -> ExitFullscreen {
        self.calls.push(Call::Exit);
        self.exit
    }

    fn enter_fullscreen(&mut self, _: &u32) -> ExitFullscreen {
        self.state.fullscreen = Some(true);
        ExitFullscreen::Accepted
    }

    fn prepare_resize(&mut self, _: &u32) {}

    fn set_position(&mut self, _: &u32, x: f64, y: f64) -> bool {
        self.calls.push(Call::Position(x, y));
        if self.fail_position {
            return false;
        }
        (self.state.frame.x, self.state.frame.y) = (x, y);
        true
    }

    fn set_size(&mut self, _: &u32, width: f64, height: f64) {
        self.calls.push(Call::Size(width, height));
        self.state.frame.width = self.min_width.max(width);
        self.state.frame.height = height;
        if self.shift_after_resize {
            self.state.frame.x += 8.0;
        }
    }
}

fn enabled(gap: u8) -> WindowStore {
    let store = WindowStore::in_memory().unwrap();
    store
        .set_settings(Settings {
            enabled: true,
            gap,
            ..Default::default()
        })
        .unwrap();
    store
}

#[test]
fn nondivisible_thirds_and_halves_share_edges() {
    let store = enabled(0);
    let mut runner = WindowRunner::default();
    for width in [1441.0, 1000.0, 1367.0, 1366.0] {
        let frame = rect(0.0, 0.0, width, 901.0);
        let mut applied = |command| {
            let mut system = Fake {
                screen: display(frame),
                ..Fake::default()
            };
            let result = runner
                .run(&store, &mut system, None, built_in(command), || at(0))
                .unwrap();
            let RunOutcome::Applied(frame) = result else {
                panic!("expected placement of {command:?}")
            };
            frame
        };
        let first = applied(BuiltIn::FirstThird);
        let center = applied(BuiltIn::CenterThird);
        let last = applied(BuiltIn::LastThird);
        assert_eq!(first.x, 0.0);
        assert_eq!(
            first.x + first.width,
            center.x,
            "first join for width {width}"
        );
        assert_eq!(
            center.x + center.width,
            last.x,
            "second join for width {width}"
        );
        assert_eq!(last.x + last.width, width);
        let left = applied(BuiltIn::LeftHalf);
        let right = applied(BuiltIn::RightHalf);
        assert_eq!(left.x + left.width, right.x);
        assert_eq!(right.x + right.width, width);
        assert!((left.width - right.width).abs() <= 1.0);
    }
}

#[test]
fn readonly_position_and_unavailable_targets_leave_window_alone() {
    let store = enabled(8);
    let mut system = Fake::default();
    let mut runner = WindowRunner::default();
    let action = built_in(BuiltIn::Maximize);
    system.available = false;
    assert_eq!(
        runner
            .run(&store, &mut system, Some(&10), action, || at(0))
            .unwrap(),
        RunOutcome::Ignored
    );
    assert_eq!(system.calls, [Call::Resolve(Some(10))]);

    system.available = true;
    system.state.can_move = false;
    system.calls.clear();
    assert_eq!(
        runner
            .run(&store, &mut system, None, action, || at(0))
            .unwrap(),
        RunOutcome::Ignored
    );
    assert_eq!(system.calls, [Call::Resolve(None)]);
}

#[test]
fn constrained_windows_reseat_the_landed_size_and_rollback_failed_positions() {
    let store = enabled(10);
    let mut system = Fake {
        min_width: 820.0,
        shift_after_resize: true,
        ..Fake::default()
    };
    let mut runner = WindowRunner::default();
    let action = built_in(BuiltIn::RightHalf);
    assert_eq!(
        runner
            .run(&store, &mut system, None, action, || at(0))
            .unwrap(),
        RunOutcome::Applied(rect(610.0, 10.0, 820.0, 880.0))
    );
    assert_eq!(
        system.calls,
        [
            Call::Resolve(None),
            Call::Size(705.0, 880.0),
            Call::Position(725.0, 10.0),
            Call::Size(705.0, 880.0),
            Call::Position(725.0, 10.0),
            Call::Position(610.0, 10.0),
        ]
    );

    let mut system = Fake {
        fail_position: true,
        ..Fake::default()
    };
    assert_eq!(
        runner
            .run(&store, &mut system, None, action, || at(0))
            .unwrap(),
        RunOutcome::Ignored
    );
    assert_eq!(system.state.frame, Fake::default().state.frame);
    assert_eq!(system.calls.last(), Some(&Call::Size(600.0, 400.0)));

    let mut system = Fake {
        readback: false,
        ..Fake::default()
    };
    assert_eq!(
        runner
            .run(&store, &mut system, None, action, || at(0))
            .unwrap(),
        RunOutcome::Applied(rect(725.0, 10.0, 705.0, 880.0))
    );
    assert_eq!(
        system.calls.len(),
        4,
        "the source returns the requested frame when the first readback fails"
    );
}

#[test]
fn fixed_size_windows_only_move_and_repeated_halves_stay_put() {
    let store = enabled(10);
    let mut system = Fake {
        can_resize: false,
        ..Fake::default()
    };
    system.state.frame.width = 1800.0;
    let mut runner = WindowRunner::default();
    let action = built_in(BuiltIn::RightHalf);
    assert_eq!(
        runner
            .run(&store, &mut system, None, action, || at(0))
            .unwrap(),
        RunOutcome::Applied(rect(10.0, 10.0, 1800.0, 400.0))
    );
    assert_eq!(
        system.calls,
        [Call::Resolve(None), Call::Position(10.0, 10.0)]
    );
    assert_eq!(
        runner
            .run(&store, &mut system, None, action, || at(50))
            .unwrap(),
        RunOutcome::Ignored
    );
    assert_eq!(system.state.frame, rect(10.0, 10.0, 1800.0, 400.0));
}

#[test]
fn fullscreen_settles_against_fresh_displays_and_a_new_command_cancels_the_old_one() {
    let store = enabled(0);
    let mut system = Fake::default();
    system.state.fullscreen = Some(true);
    let mut runner = WindowRunner::default();
    let action = built_in(BuiltIn::FirstThird);
    let RunOutcome::Pending(old) = runner
        .run(&store, &mut system, None, action, || at(0))
        .unwrap()
    else {
        panic!("expected fullscreen continuation");
    };
    assert_eq!(old.at, at(750));
    let old_task = std::rc::Rc::new(());
    let cancelled = std::rc::Rc::downgrade(&old_task);
    let mut tasks = vec![(old, old_task)];
    assert_eq!(
        runner.resume(&mut system, old, || at(700)),
        RunOutcome::Pending(old)
    );
    let RunOutcome::Pending(next) = runner
        .run(&store, &mut system, None, action, || at(710))
        .unwrap()
    else {
        panic!("expected replacement fullscreen continuation");
    };
    tasks.push((next, std::rc::Rc::new(())));
    runner.retain_pending(&mut tasks);
    assert!(cancelled.upgrade().is_none());
    assert_eq!(tasks[0].0, next);
    assert_eq!(
        runner.resume(&mut system, old, || at(750)),
        RunOutcome::Ignored
    );
    system.state.fullscreen = Some(false);
    system.screen = display(rect(0.0, 0.0, 900.0, 1440.0));
    assert_eq!(
        runner.resume(&mut system, next, || at(1460)),
        RunOutcome::Applied(rect(0.0, 0.0, 900.0, 480.0))
    );
}

#[test]
fn fullscreen_failure_requires_confirmation_before_any_placement() {
    let store = enabled(0);
    let mut system = Fake {
        exit: ExitFullscreen::Unconfirmed,
        ..Fake::default()
    };
    system.state.fullscreen = Some(true);
    let mut runner = WindowRunner::default();
    let action = built_in(BuiltIn::LeftHalf);
    let RunOutcome::Pending(check) = runner
        .run(&store, &mut system, None, action, || at(0))
        .unwrap()
    else {
        panic!("expected confirmation");
    };
    system.state.fullscreen = None;
    let RunOutcome::Pending(check) = runner.resume(&mut system, check, || at(0)) else {
        panic!("missing fullscreen state cannot confirm exit");
    };
    assert_eq!(check.at, at(100));
    assert_eq!(
        runner.resume(&mut system, check, || at(2000)),
        RunOutcome::Ignored
    );
    assert_eq!(
        system.calls,
        [Call::Resolve(None), Call::Exit, Call::Confirm]
    );

    system.state.fullscreen = Some(true);
    let RunOutcome::Pending(check) = runner
        .run(&store, &mut system, None, action, || at(3000))
        .unwrap()
    else {
        panic!("expected confirmation");
    };
    system.state.fullscreen = Some(false);
    let RunOutcome::Pending(settle) = runner.resume(&mut system, check, || at(3000)) else {
        panic!("confirmed exit must settle");
    };
    assert_eq!(settle.at, at(3750));
    assert_eq!(
        runner.resume(&mut system, settle, || at(3750)),
        RunOutcome::Applied(rect(0.0, 0.0, 720.0, 900.0))
    );
}

#[test]
fn fullscreen_without_a_destination_or_native_exit_does_not_move() {
    let store = enabled(0);
    let mut system = Fake {
        exit: ExitFullscreen::Unavailable,
        ..Fake::default()
    };
    system.state.fullscreen = Some(true);
    let mut runner = WindowRunner::default();
    let action = built_in(BuiltIn::LeftHalf);
    assert_eq!(
        runner
            .run(&store, &mut system, None, action, || at(0))
            .unwrap(),
        RunOutcome::Ignored
    );
    assert_eq!(system.calls, [Call::Resolve(None), Call::Exit]);
    system.calls.clear();
    system.screen.visible.height = 0.0;
    assert_eq!(
        runner
            .run(&store, &mut system, None, action, || at(0))
            .unwrap(),
        RunOutcome::Ignored
    );
    assert_eq!(system.calls, [Call::Resolve(None)]);
}

#[test]
fn one_off_links_validate_and_share_geometry_without_creating_records() {
    let store = enabled(10);
    let mut runner = WindowRunner::default();
    let mut system = Fake::default();
    let link = WindowLink::one_off("50%", "50%", Some("bottom-right"), (None, None)).unwrap();
    let asked = Invocation::Link(link, LinkConsent::Ask);
    assert_eq!(
        runner
            .run(&store, &mut system, None, asked, || at(0))
            .unwrap(),
        RunOutcome::NeedsConsent {
            title: "Custom Size".into()
        }
    );
    let cancel = Invocation::Link(link, LinkConsent::Cancel);
    assert_eq!(
        runner
            .run(&store, &mut system, None, cancel, || at(0))
            .unwrap(),
        RunOutcome::Ignored
    );
    assert!(system.calls.is_empty());

    let allow = Invocation::Link(link, LinkConsent::Allow);
    assert_eq!(
        runner
            .run(&store, &mut system, None, allow, || at(0))
            .unwrap(),
        RunOutcome::Applied(rect(720.0, 450.0, 710.0, 440.0))
    );
    assert!(store.custom_sizes().unwrap().is_empty());
    assert!(WindowLink::one_off("0%", "1", None, (None, None)).is_none());
    assert!(WindowLink::one_off("60.5%", "1", None, (None, None)).is_none());
    assert!(WindowLink::one_off("1", "16001", None, (None, None)).is_none());
    assert!(WindowLink::one_off("1", "1", Some("x"), (None, None)).is_none());
    assert!(WindowLink::one_off("1", "1", None, (Some("4001"), None)).is_none());
}

#[test]
fn deleted_links_are_unknown_and_disabled_links_do_not_touch_macos() {
    let mut store = WindowStore::in_memory().unwrap();
    let mut runner = WindowRunner::default();
    let mut system = Fake::default();
    let id = store.create_size(draft("Personal Size")).unwrap();
    let link = WindowLink::Saved(ActionId::Custom(id));
    let invocation = Invocation::Link(link, LinkConsent::Allow);
    assert_eq!(
        runner
            .run(&store, &mut system, None, invocation, || at(0))
            .unwrap(),
        RunOutcome::LinkError(LinkError::Disabled {
            title: "Personal Size".into()
        })
    );
    store.delete_size(id).unwrap();
    assert_eq!(
        runner
            .run(&store, &mut system, None, invocation, || at(0))
            .unwrap(),
        RunOutcome::LinkError(LinkError::Unknown)
    );
    assert!(system.calls.is_empty());
}

#[test]
fn custom_size_offsets_are_applied_before_clamping() {
    let store = enabled(0);
    let mut runner = WindowRunner::default();
    let mut system = Fake::default();
    let mut run = |width, height, anchor, offset| {
        let link = WindowLink::one_off(width, height, anchor, offset).unwrap();
        runner
            .run(
                &store,
                &mut system,
                None,
                Invocation::Link(link, LinkConsent::Allow),
                || at(0),
            )
            .unwrap()
    };
    assert_eq!(
        run("1200", "800", None, (None, None)),
        RunOutcome::Applied(rect(120.0, 50.0, 1200.0, 800.0))
    );
    assert_eq!(
        run("1200", "800", None, (Some("30"), Some("-20"))),
        RunOutcome::Applied(rect(150.0, 30.0, 1200.0, 800.0))
    );
    assert_eq!(
        run("1200", "800", Some("top-left"), (Some("-50"), Some("4000"))),
        RunOutcome::Applied(rect(0.0, 100.0, 1200.0, 800.0))
    );
    assert_eq!(
        run("5000", "5000", None, (None, None)),
        RunOutcome::Applied(rect(0.0, 0.0, 1440.0, 900.0))
    );
}

#[test]
fn a_nudge_never_writes_size_and_restore_uses_the_pre_action_frame() {
    let store = enabled(0);
    let mut system = Fake::default();
    let mut runner = WindowRunner::default();
    let original = system.state.frame;
    let moved = rect(28.0, 100.0, 600.0, 400.0);
    assert_eq!(
        runner
            .run(
                &store,
                &mut system,
                None,
                built_in(BuiltIn::MoveLeft),
                || at(0)
            )
            .unwrap(),
        RunOutcome::Applied(moved),
    );
    assert_eq!(system.resize_checks, 0);
    assert_eq!(
        system.calls,
        [Call::Resolve(None), Call::Position(moved.x, moved.y)]
    );
    assert_eq!(
        runner
            .run(
                &store,
                &mut system,
                None,
                built_in(BuiltIn::Restore),
                || at(1)
            )
            .unwrap(),
        RunOutcome::Applied(original),
    );
    assert_eq!(system.state.frame, original);
}

#[test]
fn restore_keeps_its_original_frame_after_a_native_fullscreen_exit() {
    let store = enabled(0);
    let mut system = Fake::default();
    let mut runner = WindowRunner::default();
    let original = system.state.frame;
    let mut run = |system: &mut Fake, command| {
        runner
            .run(&store, system, None, built_in(command), || at(0))
            .unwrap()
    };

    assert!(matches!(
        run(&mut system, BuiltIn::LeftHalf),
        RunOutcome::Applied(_)
    ));
    assert_eq!(
        run(&mut system, BuiltIn::ToggleFullscreen),
        RunOutcome::Invoked
    );
    system.state.fullscreen = Some(false);
    assert_eq!(
        run(&mut system, BuiltIn::Restore),
        RunOutcome::Applied(original)
    );
}

#[test]
fn a_manual_move_replaces_the_restore_point_for_that_window() {
    let store = enabled(0);
    let mut system = Fake::default();
    let mut runner = WindowRunner::default();
    runner
        .run(
            &store,
            &mut system,
            None,
            built_in(BuiltIn::LeftHalf),
            || at(0),
        )
        .unwrap();
    let manual = rect(80.0, 75.0, 400.0, 300.0);
    system.state.frame = manual;
    runner
        .run(
            &store,
            &mut system,
            None,
            built_in(BuiltIn::BottomRightQuarter),
            || at(1),
        )
        .unwrap();
    assert_eq!(
        runner
            .run(
                &store,
                &mut system,
                None,
                built_in(BuiltIn::Restore),
                || at(2)
            )
            .unwrap(),
        RunOutcome::Applied(manual),
    );
}

#[test]
fn a_fullscreen_window_is_checked_for_a_writable_position_after_it_leaves_fullscreen() {
    let store = enabled(0);
    let mut system = Fake::default();
    system.state.fullscreen = Some(true);
    system.state.can_move = false;
    let mut runner = WindowRunner::default();
    let RunOutcome::Pending(settle) = runner
        .run(
            &store,
            &mut system,
            None,
            built_in(BuiltIn::LeftHalf),
            || at(0),
        )
        .unwrap()
    else {
        panic!("the source leaves fullscreen before it checks the position");
    };
    system.state.fullscreen = Some(false);
    system.state.can_move = true;
    assert_eq!(
        runner.resume(&mut system, settle, || at(750)),
        RunOutcome::Applied(rect(0.0, 0.0, 720.0, 900.0))
    );
}

#[test]
fn a_fullscreen_display_move_reenters_fullscreen_when_its_destination_is_gone() {
    let store = enabled(0);
    let mut system = Fake {
        second: Some(display(rect(1440.0, 0.0, 1440.0, 900.0))),
        ..Fake::default()
    };
    system.state.fullscreen = Some(true);
    let mut runner = WindowRunner::default();
    let RunOutcome::Pending(settle) = runner
        .run(
            &store,
            &mut system,
            None,
            built_in(BuiltIn::NextDisplay),
            || at(0),
        )
        .unwrap()
    else {
        panic!("expected fullscreen continuation");
    };
    system.state.fullscreen = Some(false);
    system.second = None;
    assert_eq!(
        runner.resume(&mut system, settle, || at(750)),
        RunOutcome::Ignored
    );
    assert_eq!(system.state.fullscreen, Some(true));
}

#[test]
fn toggle_fullscreen_does_not_need_the_window_geometry() {
    let store = enabled(0);
    let mut system = Fake {
        unreadable: true,
        ..Fake::default()
    };
    let mut runner = WindowRunner::default();
    assert_eq!(
        runner
            .run(
                &store,
                &mut system,
                None,
                built_in(BuiltIn::ToggleFullscreen),
                || at(0)
            )
            .unwrap(),
        RunOutcome::Invoked
    );
    assert_eq!(system.state.fullscreen, Some(true));
}

#[test]
fn a_double_tap_only_binding_arms_no_single_tap_timer() {
    let key = ModifierKey::ALL[0];
    let bound: HeldModifiers = [key].into_iter().collect();
    let double = Some(Shortcut::Modifier {
        key,
        taps: TapCount::Double,
    });
    let mut dispatch = ModifierTaps::new(TapMode::Dispatch, HeldModifiers::default(), bound);
    assert_eq!(dispatch.event(keys([key]), at(0)), None);
    assert_eq!(dispatch.event(keys([]), at(50)), None);
    assert_eq!(dispatch.deadline(), None);
    assert_eq!(dispatch.event(keys([key]), at(200)), None);
    assert_eq!(dispatch.event(keys([]), at(250)), double);

    // With the single tap bound too, the first tap waits to see whether a second follows.
    let mut both = ModifierTaps::new(TapMode::Dispatch, bound, bound);
    assert_eq!(both.event(keys([key]), at(0)), None);
    assert_eq!(both.event(keys([]), at(50)), None);
    assert_eq!(both.deadline(), Some(at(620)));
}

#[test]
fn canonically_equivalent_size_names_are_one_name() {
    // A composed é and an e followed by a combining acute accent.
    let mut store = WindowStore::in_memory().unwrap();
    store.create_size(draft("Caf\u{e9}")).unwrap();
    assert!(matches!(
        store.create_size(draft("CAFE\u{301}")),
        Err(StoreError::DuplicateName)
    ));

    let size = |id, name| {
        json!({
            "id": id, "name": name, "width": { "value": 50, "unit": "percent" },
            "height": { "value": 50, "unit": "percent" }, "anchor": "center"
        })
    };
    let backup = json!({
        "sizes": [
            size("f0206e6a-28d0-4127-aa5c-19f602ea6835", "Caf\u{e9}"),
            size("876c093b-512e-4e3e-a2e4-e35deb49b9c9", "cafe\u{301}"),
        ]
    });
    store.import_backup(&backup.to_string()).unwrap();
    assert_eq!(store.custom_sizes().unwrap().len(), 1);
}

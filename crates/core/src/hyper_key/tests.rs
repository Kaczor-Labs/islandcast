// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tests/{HyperKeyEngineTests,HyperKeyTests,HotKeyTests}.swift.

use super::*;
use serde_json::json;

fn engine(key: PhysicalKey, shift: bool, secure: bool) -> (Engine, Route) {
    let prefs = Preferences {
        key,
        includes_shift: shift,
        secure_input_compatibility: secure,
        quick_press: QuickPress::Escape,
    };
    let route = prefs.route().unwrap();
    let mut engine = Engine::default();
    engine.configure(prefs, Some(route));
    (engine, route)
}

fn event(kind: EventKind, key_code: u16, flags: u64, seconds: f64) -> Event {
    Event {
        kind,
        key_code,
        flags,
        seconds,
        repeat: false,
        secure_input: false,
        timestamp: 0,
    }
}

fn transition(flags: u64) -> Decision {
    Decision::Rewrite {
        flags,
        transition_key: Some(COMMAND_KEY),
    }
}

#[test]
fn every_route_rewrites_the_chord_with_left_device_bits() {
    for key in PhysicalKey::ALL.into_iter().skip(1) {
        for shift in [false, true] {
            for secure in [false, true] {
                let (mut engine, route) = engine(key, shift, secure);
                let held = route.modifier.map_or(0, |key| key.device);
                let (down, up, flags) = if held == 0 {
                    (EventKind::Down, EventKind::Up, FN_FLAG | CAPS_LOCK_FLAG)
                } else {
                    (EventKind::FlagsChanged, EventKind::FlagsChanged, held)
                };
                let expected = COMMAND_FLAG
                    | CONTROL_FLAG
                    | OPTION_FLAG
                    | 0x29
                    | if shift { SHIFT_FLAG | 0x2 } else { 0 };
                assert_eq!(
                    engine.handle(event(down, route.key_code, flags, 0.0)),
                    (transition(expected), None)
                );
                assert_eq!(
                    engine.handle(event(EventKind::Down, 5, held | FN_FLAG, 0.05)),
                    (
                        Decision::Rewrite {
                            flags: expected | FN_FLAG,
                            transition_key: None
                        },
                        None
                    )
                );
                assert_eq!(
                    engine.handle(event(up, route.key_code, 0, 0.1)),
                    (transition(0), None)
                );
                assert_eq!(
                    engine.handle(event(EventKind::Down, 5, 0, 0.2)),
                    (Decision::Pass, None)
                );
            }
        }
    }
}

#[test]
fn modifiers_read_the_device_bit_and_keep_the_other_side() {
    let (mut engine, route) = engine(PhysicalKey::RightCommand, true, false);
    let held = COMMAND_FLAG | 0x10;
    assert_ne!(
        engine.handle(event(EventKind::Down, 5, held, 0.0)).0,
        Decision::Pass
    );
    engine.handle(event(EventKind::FlagsChanged, route.key_code, held, 1.0));
    let (Decision::Rewrite { flags, .. }, _) =
        engine.handle(event(EventKind::FlagsChanged, COMMAND_KEY, held | 0x8, 1.1))
    else {
        panic!("expected rewrite")
    };
    assert_eq!(flags & 0x10, 0);
    assert_eq!(
        engine.handle(event(EventKind::Down, 5, 0, 2.0)).0,
        Decision::Pass
    );
    engine.handle(event(EventKind::FlagsChanged, route.key_code, held, 3.0));
    assert_eq!(
        engine
            .handle(event(
                EventKind::FlagsChanged,
                route.key_code,
                OPTION_FLAG | 0x20,
                3.1
            ))
            .0,
        transition(OPTION_FLAG | 0x20)
    );

    let (mut shift, route) = self::engine(PhysicalKey::LeftShift, false, false);
    shift.handle(event(
        EventKind::FlagsChanged,
        route.key_code,
        SHIFT_FLAG | 2,
        0.0,
    ));
    for (other, expected) in [(0, 0), (4, SHIFT_FLAG | 4)] {
        let (Decision::Rewrite { flags, .. }, _) =
            shift.handle(event(EventKind::Down, 5, SHIFT_FLAG | 2 | other, 0.1))
        else {
            panic!("expected rewrite")
        };
        assert_eq!(flags & (SHIFT_FLAG | 6), expected);
    }
}

#[test]
fn caps_lock_reports_unused_presses_and_ignores_repeat_or_secure_input() {
    let (mut engine, _) = engine(PhysicalKey::CapsLock, true, false);
    for duration in [0.01, 0.1, 0.8] {
        let down = event(EventKind::Down, F18_KEY, 0, 0.0);
        engine.handle(down);
        assert_eq!(
            engine
                .handle(Event {
                    repeat: true,
                    ..down
                })
                .0,
            Decision::Suppress
        );
        assert_eq!(
            engine.handle(event(EventKind::Up, F18_KEY, 0, duration)).1,
            Some(Effect::UnusedPress(duration))
        );
    }
    assert_eq!(
        engine.handle(event(
            EventKind::FlagsChanged,
            CAPS_LOCK_KEY,
            CAPS_LOCK_FLAG,
            2.0
        )),
        (Decision::Pass, Some(Effect::UnmappedCapsLock))
    );
    engine.handle(event(EventKind::Down, F18_KEY, 0, 3.0));
    assert!(engine.reset());
    assert!(!engine.reset());
    assert_eq!(
        engine.handle(event(EventKind::Up, F18_KEY, 0, 3.5)),
        (Decision::Suppress, None)
    );
    engine.handle(event(EventKind::Down, F18_KEY, 0, 4.0));
    assert_eq!(
        engine.handle(event(EventKind::Up, F18_KEY, 0, 4.25)).1,
        Some(Effect::UnusedPress(0.25))
    );

    let (mut secure, _) = self::engine(PhysicalKey::CapsLock, true, true);
    let down = event(EventKind::FlagsChanged, RIGHT_CONTROL_KEY, 0x2000, 0.0);
    let up = event(EventKind::FlagsChanged, RIGHT_CONTROL_KEY, 0, 0.25);
    secure.handle(down);
    assert_eq!(secure.handle(up).1, Some(Effect::UnusedPress(0.25)));
    secure.handle(Event {
        secure_input: true,
        ..down
    });
    assert_eq!(secure.handle(up).1, None);
    secure.handle(down);
    assert!(!secure.reset());
    assert_eq!(secure.handle(up), (transition(0), None));

    let (mut option, route) = self::engine(PhysicalKey::RightOption, true, false);
    option.handle(event(EventKind::FlagsChanged, route.key_code, 0x40, 0.0));
    assert_eq!(
        option
            .handle(event(EventKind::FlagsChanged, route.key_code, 0, 0.25))
            .1,
        None
    );
}

#[test]
fn original_quick_press_matches_the_system_thresholds() {
    use QuickAction::*;
    use QuickPress::*;
    for (duration, latched, switching, expected) in [
        (0.01, true, false, Some(SetCapsLock(false))),
        (0.01, true, true, Some(SetCapsLock(false))),
        (0.074, false, false, Option::None),
        (0.075, false, false, Some(SetCapsLock(true))),
        (0.149, false, true, Some(SwitchInputSource)),
        (0.15, false, true, Some(SetCapsLock(true))),
    ] {
        assert_eq!(OriginalKey.action(duration, latched, switching), expected);
        assert_eq!(
            QuickPress::Escape.action(duration, latched, switching),
            Some(QuickAction::Escape)
        );
        assert_eq!(
            QuickPress::None.action(duration, latched, switching),
            Option::None
        );
    }
}

#[test]
fn forwarded_presses_require_two_matching_releases_in_either_order() {
    for secure in [false, true] {
        let (mut engine, route) = engine(PhysicalKey::CapsLock, true, secure);
        let (down, up, flags) = if secure {
            (EventKind::FlagsChanged, EventKind::FlagsChanged, 0x2000)
        } else {
            (EventKind::Down, EventKind::Up, 0)
        };
        let press = event(down, route.key_code, flags, 1.0);
        let release = |timestamp| Event {
            timestamp,
            ..event(up, route.key_code, 0, 1.5)
        };
        engine.set_forwarding(true);
        engine.handle(press);
        assert_eq!(engine.handle(release(10)).1, None);
        assert_eq!(engine.physical_release(10, 0.25), Some(0.25));
        assert_eq!(engine.physical_release(10, 0.25), None);
        assert_eq!(engine.physical_release(90, 0.5), None);
        assert_eq!(engine.physical_release(80, 0.125), None);
        engine.handle(press);
        assert_eq!(
            engine.handle(release(80)).1,
            Some(Effect::UnusedPress(0.125))
        );
        engine.handle(press);
        assert_eq!(engine.handle(release(90)).1, Some(Effect::UnusedPress(0.5)));
        engine.handle(press);
        engine.handle(release(100));
        engine.reset();
        assert_eq!(engine.physical_release(100, 0.25), None);
        engine.handle(event(
            EventKind::FlagsChanged,
            CAPS_LOCK_KEY,
            CAPS_LOCK_FLAG,
            1.25,
        ));
        engine.handle(press);
        assert_eq!(engine.handle(release(100)).1, None);
        for stamp in [110, 120] {
            engine.handle(press);
            assert_eq!(engine.handle(release(stamp)).1, None);
        }
        assert_eq!(engine.physical_release(120, 0.125), Some(0.125));
        engine.handle(press);
        engine.set_forwarding(false);
        assert_eq!(engine.handle(release(130)).1, None);
        engine.handle(press);
        assert_eq!(
            engine.handle(release(140)).1,
            Some(Effect::UnusedPress(0.5))
        );
    }
}

#[test]
fn physical_keys_detect_forwarded_chords_and_disconnects() {
    for mapping in [Mapping::CAPS_TO_F18, Mapping::CAPS_TO_RIGHT_CONTROL] {
        let mut press = PhysicalPress::new(mapping);
        for usage in [mapping.source, mapping.destination] {
            assert_eq!(press.handle(1, usage, true, 1.0), None);
            assert_eq!(press.handle(1, usage, false, 1.25), Some(0.25));
            assert_eq!(press.handle(1, usage, false, 1.26), None);
            for (device, other, down) in [
                (1, 0x7_0000_000d, true),
                (2, 0x7_0000_00e1, true),
                (1, 0x7_0000_00e1, false),
                (1, PhysicalPress::FN_USAGES[0], false),
                (1, PhysicalPress::FN_USAGES[1], false),
            ] {
                press.handle(1, usage, true, 2.0);
                press.handle(device, other, down, 2.1);
                assert_eq!(press.handle(1, usage, false, 2.25), None);
            }
            press.handle(1, usage, true, 3.0);
            press.remove(1);
            assert_eq!(press.handle(1, usage, false, 4.0), None);
        }
    }
}

#[test]
fn mapping_merge_and_recovery_only_own_one_source() {
    let other = Mapping {
        source: 123,
        destination: 456,
    };
    let original = Mapping {
        source: Mapping::CAPS_LOCK,
        destination: 42,
    };
    let first = Mapping::CAPS_TO_F18;
    let second = Mapping::CAPS_TO_RIGHT_CONTROL;
    assert_eq!(first.replacing(&[other, original]), [other, first]);
    assert_eq!(
        first.restoring(&[original], &[other, first]),
        [other, original]
    );
    assert_eq!(
        first.restoring(&[original], &[other, second]),
        [other, second]
    );
    assert!(first.conflicts(&[other, original]));
    assert!(!first.conflicts(&[other, first]));
    let saved = SavedMapping {
        original: vec![original],
        installed: first,
        pending: Some(second),
    };
    assert_eq!(saved.owned(&[other, first]), Some(first));
    assert_eq!(saved.owned(&[other, second]), Some(second));
    assert_eq!(saved.owned(&[other, original]), None);
    assert_eq!(saved.owned(&[first, second]), None);
    let records = Recovery {
        boot_session_id: "boot".into(),
        keyboards: [(42, saved.clone())].into(),
    };
    assert_eq!(
        Recovery::decode(&records.encode(), "boot").get(&42),
        Some(&saved)
    );
    assert!(Recovery::decode(&records.encode(), "other-boot").is_empty());
    assert_eq!(
        Mapping::parse(&json!([
            {(SOURCE_KEY): first.source, (DESTINATION_KEY): first.destination},
            {(SOURCE_KEY): "invalid", (DESTINATION_KEY): first.destination},
            {(SOURCE_KEY): first.source},
        ])),
        [first]
    );
}

#[test]
fn restarting_between_journal_and_write_recovers_either_owned_route() {
    let first = Mapping::CAPS_TO_F18;
    let second = Mapping::CAPS_TO_RIGHT_CONTROL;
    let original = Mapping {
        destination: 42,
        ..first
    };
    let other = Mapping {
        source: 123,
        destination: 456,
    };
    let first_record = SavedMapping::before_write(first, &[other, original], None).unwrap();
    assert_eq!(first_record.restoration(&[other, original]), None);
    assert_eq!(
        first_record.restoration(&[other, first]),
        Some(vec![other, original])
    );
    assert_eq!(
        SavedMapping::before_write(first, &[other, first], None),
        None
    );

    let pending = SavedMapping::before_write(second, &[other, first], Some(&first_record)).unwrap();
    let journal = Recovery {
        boot_session_id: "boot".into(),
        keyboards: [(42, pending)].into(),
    }
    .encode();
    let restarted = Recovery::decode(&journal, "boot");
    let saved = &restarted[&42];
    for route in [first, second] {
        assert_eq!(
            saved.restoration(&[other, route]),
            Some(vec![other, original])
        );
    }
    assert_eq!(saved.restoration(&[other, original]), None);
    let takeover = Mapping {
        destination: 99,
        ..first
    };
    assert_eq!(saved.restoration(&[other, takeover]), None);
}

#[test]
fn conflict_rules_find_only_selected_profiles_and_caps_lock_overrides() {
    let entry = |key| json!({"from": {"key_code": key}});
    let map = |profiles| serde_json::to_vec(&json!({"profiles": profiles})).unwrap();
    assert!(karabiner_remaps(
        PhysicalKey::CapsLock,
        &map(json!([
            {"selected": true, "devices": [{"simple_modifications": [entry("caps_lock")]}]}
        ]))
    ));
    assert!(karabiner_remaps(
        PhysicalKey::RightCommand,
        &map(json!([
            {"complex_modifications": {"rules": [{"manipulators": [entry("right_command")]}]}}
        ]))
    ));
    assert!(!karabiner_remaps(
        PhysicalKey::CapsLock,
        &map(json!([
            {"selected": true, "simple_modifications": [entry("left_shift")]},
            {"selected": false, "simple_modifications": [entry("caps_lock")]}
        ]))
    ));
    assert!(!karabiner_remaps(PhysicalKey::CapsLock, b"broken json"));
    let moved = [Mapping::CAPS_TO_F18];
    let unchanged = [Mapping {
        source: Mapping::CAPS_LOCK,
        destination: Mapping::CAPS_LOCK,
    }];
    assert_eq!(
        caps_lock_remaps([
            (
                "com.apple.keyboard.modifiermapping.50-2-0",
                moved.as_slice()
            ),
            ("com.apple.keyboard.modifiermapping.0-0-0", moved.as_slice()),
            (
                "com.apple.keyboard.modifiermapping.1-1-0",
                unchanged.as_slice()
            ),
            (
                "com.apple.keyboard.modifiermapping.invalid",
                moved.as_slice()
            ),
            ("unrelated", moved.as_slice()),
        ]),
        [
            KeyboardIdentity {
                vendor: 0,
                product: 0
            },
            KeyboardIdentity {
                vendor: 50,
                product: 2
            }
        ]
    );
    assert!(is_karabiner_keyboard(
        "Karabiner DriverKit VirtualHIDKeyboard 1"
    ));
    assert!(!is_karabiner_keyboard("Magic Keyboard"));
    assert_eq!(
        KNOWN_APPS
            .iter()
            .filter(|(_, severity)| *severity == Severity::Blocking)
            .count(),
        2
    );
}

#[test]
fn preferences_keep_source_keys_and_retarget_shortcuts() {
    let mut prefs = Preferences::from_json(
        r#"{"hyperKeyPhysicalKey":"capsLock","hyperKeyQuickPress":"escape"}"#,
    );
    assert!(prefs.includes_shift);
    assert_eq!(prefs.quick_press, QuickPress::Escape);
    assert_eq!(prefs, Preferences::from_json(&prefs.to_json()));
    assert_eq!(
        Preferences::from_json(r#"{"hyperKeyPhysicalKey":"obsolete"}"#),
        Preferences::default()
    );
    prefs.select(PhysicalKey::CapsLock);
    assert_eq!(prefs.quick_press, QuickPress::Escape);
    let chord = Chord {
        key_code: 49,
        modifiers: hyper_modifiers(true),
    };
    assert_eq!(prefs.keycaps(chord), ["✦", "Space"]);
    prefs.includes_shift = false;
    assert_eq!(prefs.keycaps(chord), ["✦", "⇧", "Space"]);
    assert_eq!(prefs.retarget(chord).modifiers, hyper_modifiers(false));
    prefs.secure_input_compatibility = true;
    assert_eq!(
        prefs.secure_equivalent(chord).unwrap().keycaps(),
        ["⌃", "⇧", "Space"]
    );
    prefs.select(PhysicalKey::LeftControl);
    assert_eq!(prefs.quick_press, QuickPress::None);
    assert!(!prefs.secure_compatible());
}

#[test]
fn spelling_round_trips_hyper_aliases_and_named_keys() {
    let layout = || {
        [
            (40, "k".into()),
            (18, "1".into()),
            (44, "/".into()),
            (24, "+".into()),
        ]
        .into()
    };
    let plain = Spelling::new(layout(), None);
    for text in [
        "ctrl+option+left",
        "shift+cmd+k",
        "option+space",
        "f5",
        "cmd+/",
        "fn+ctrl+up",
        "cmd+keypad-1",
        "cmd+1",
        "ctrl+key-110",
        "double-tap cmd",
        "double-tap ctrl",
        "globe",
        "double-tap globe",
        "cmd++",
        "left ctrl",
        "double-tap right cmd",
    ] {
        assert_eq!(plain.text(plain.binding(text).unwrap()), text);
    }
    assert_eq!(
        plain.binding(" Command+Shift+K "),
        plain.binding("shift+cmd+k")
    );
    assert_eq!(plain.binding("alt+space"), plain.binding("option+space"));
    for invalid in [
        "hyper+k",
        "k",
        "shift+k",
        "cmd+",
        "cmd+nope",
        "cmd+key-999",
        "double-tap fn",
    ] {
        assert_eq!(plain.binding(invalid), None);
    }
    let hyper = Spelling::new(layout(), Some(hyper_modifiers(true)));
    let binding = hyper.binding("hyper+k").unwrap();
    assert_eq!(hyper.text(binding), "hyper+k");
    assert_eq!(plain.text(binding), "ctrl+option+shift+cmd+k");
}

#[test]
fn a_bad_preference_costs_only_its_own_setting() {
    let prefs = Preferences::from_json(
        r#"{"hyperKeyPhysicalKey":"capsLock","hyperKeyIncludesShift":"no","hyperKeyQuickPress":"escape"}"#,
    );
    assert_eq!(prefs.key, PhysicalKey::CapsLock);
    assert!(prefs.includes_shift);
    assert_eq!(prefs.quick_press, QuickPress::Escape);
}

#[test]
fn blocker_check_runs_only_when_active_or_blocked() {
    for status in [
        Status::Off,
        Status::NeedsAccessibility,
        Status::TapRefused,
        Status::RemapUnavailable,
        Status::Paused,
    ] {
        assert!(!needs_blocker_check(&status), "{status:?}");
    }
    assert!(needs_blocker_check(&Status::Active));
    assert!(needs_blocker_check(&Status::Blocked("x".into())));
    assert!(!observes(Preferences::default().route()));
    let mut prefs = Preferences::default();
    prefs.select(PhysicalKey::CapsLock);
    assert!(observes(prefs.route()));
}

#[test]
fn caps_lock_with_quick_press_off_only_rewrites_the_chord() {
    for compatible in [false, true] {
        let prefs = Preferences {
            key: PhysicalKey::CapsLock,
            secure_input_compatibility: compatible,
            ..Preferences::default()
        };
        let route = prefs.route().unwrap();
        let mut engine = Engine::default();
        engine.configure(prefs, Some(route));
        let (down, up, flags) = if compatible {
            (EventKind::FlagsChanged, EventKind::FlagsChanged, 0x2000)
        } else {
            (EventKind::Down, EventKind::Up, FN_FLAG)
        };
        engine.handle(event(down, route.key_code, flags, 0.0));
        assert_eq!(
            engine.handle(event(up, route.key_code, 0, 0.2)),
            (transition(0), None)
        );
    }
}

#[test]
fn reconfiguring_a_held_f18_requires_one_release() {
    let mut prefs = Preferences {
        key: PhysicalKey::CapsLock,
        ..Preferences::default()
    };
    let route = prefs.route().unwrap();
    let mut engine = Engine::default();
    assert!(!engine.configure(prefs, Some(route)));
    assert_ne!(
        engine
            .handle(event(EventKind::Down, route.key_code, 0, 0.0))
            .0,
        Decision::Pass
    );
    assert!(
        !engine.configure(prefs, Some(route)),
        "unchanged settings keep the hold"
    );
    prefs.includes_shift = !prefs.includes_shift;
    assert!(
        engine.configure(prefs, Some(route)),
        "the old F18 hold needs a release"
    );
    assert!(!engine.reset(), "the release is needed only once");
    assert_eq!(
        engine.handle(event(EventKind::Down, 5, 0, 0.1)),
        (Decision::Pass, None)
    );
}

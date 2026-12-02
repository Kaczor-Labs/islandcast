//! The pure key rules of Hide with Command-M and Show Desktop with F3.

use islandcast_core::keyboard_mouse::{
    EventFlags, RuntimeSupport, hide_command_m, show_desktop, tap_policy,
};

#[test]
fn show_desktop_accepts_the_mission_control_key_and_f3_in_standard_mode() {
    assert!(show_desktop::acts(160, EventFlags::default(), false), "160");
    assert!(
        show_desktop::acts(160, EventFlags::SECONDARY_FN, true),
        "fn alone is not a modifier"
    );
    assert!(
        !show_desktop::acts(99, EventFlags::default(), false),
        "99 needs fnState"
    );
    assert!(
        show_desktop::acts(99, EventFlags::default(), true),
        "99 with fnState"
    );
    for flags in [
        EventFlags::COMMAND,
        EventFlags::SHIFT,
        EventFlags::ALTERNATE,
        EventFlags::CONTROL,
    ] {
        assert!(
            !show_desktop::acts(160, flags, false),
            "modified F3 passes: {flags:?}"
        );
    }
}

#[test]
fn missing_runtime_symbols_keep_the_desktop_and_trackpad_unchanged() {
    use show_desktop::{KeyDecision, KeyPhase};

    let supported = RuntimeSupport::from_symbols([Some(())]);
    let unsupported = RuntimeSupport::from_symbols([None::<()>]);
    assert_eq!(supported, RuntimeSupport::Available);
    assert_eq!(unsupported, RuntimeSupport::Unsupported);
    let desktop = |code, phase, support| {
        show_desktop::key_down(code, EventFlags::default(), false, phase, support)
    };
    assert_eq!(
        desktop(160, KeyPhase::Initial, supported),
        KeyDecision::Toggle
    );
    assert_eq!(
        desktop(160, KeyPhase::Initial, unsupported),
        KeyDecision::Consume
    );
    assert_eq!(
        desktop(160, KeyPhase::Repeat, supported),
        KeyDecision::Consume
    );
    assert_eq!(
        desktop(99, KeyPhase::Initial, unsupported),
        KeyDecision::Pass
    );

    let trackpad = [Some(()); 5];
    assert_eq!(
        RuntimeSupport::from_symbols(trackpad),
        RuntimeSupport::Available
    );
    for missing in 0..trackpad.len() {
        let mut incomplete = trackpad;
        incomplete[missing] = None;
        assert_eq!(
            RuntimeSupport::from_symbols(incomplete),
            RuntimeSupport::Unsupported
        );
    }
}

#[test]
fn hide_uses_the_layouts_command_m_key() {
    assert_eq!(hide_command_m::key_code(|_| None), 46, "fallback keycode");
    assert_eq!(
        hide_command_m::key_code(|code| Some(if code == 41 { "m" } else { "x" }.to_owned())),
        41,
        "layout keycode"
    );
}

#[test]
fn hide_acts_only_on_plain_command_m_for_a_regular_other_app() {
    use hide_command_m::{Action, Target, action};
    let target = Target {
        process_identifier: 42,
        bundle_identifier: Some("com.example.app".into()),
        can_hide: true,
    };
    let judge =
        |code, flags, repeat, target: Option<&Target>| action(code, flags, repeat, 46, target, 999);
    assert_eq!(
        judge(46, EventFlags::COMMAND, false, Some(&target)),
        Action::Hide(42)
    );
    assert_eq!(
        judge(46, EventFlags::COMMAND, true, Some(&target)),
        Action::Swallow
    );
    for extra in [
        EventFlags::ALTERNATE,
        EventFlags::SHIFT,
        EventFlags::CONTROL,
        EventFlags::SECONDARY_FN,
    ] {
        let flags = EventFlags::COMMAND.union(extra);
        assert_eq!(
            judge(46, flags, false, Some(&target)),
            Action::Pass,
            "{flags:?}"
        );
    }
    assert_eq!(
        judge(46, EventFlags::default(), false, Some(&target)),
        Action::Pass
    );
    assert_eq!(
        judge(45, EventFlags::COMMAND, false, Some(&target)),
        Action::Pass
    );
    assert_eq!(judge(46, EventFlags::COMMAND, false, None), Action::Pass);
    let accessory = Target {
        can_hide: false,
        ..target.clone()
    };
    assert_eq!(
        judge(46, EventFlags::COMMAND, false, Some(&accessory)),
        Action::Pass
    );
    let own = Target {
        process_identifier: 999,
        ..target.clone()
    };
    assert_eq!(
        judge(46, EventFlags::COMMAND, false, Some(&own)),
        Action::Pass
    );
    // Caps Lock is outside the modifier mask.
    let caps = EventFlags(EventFlags::COMMAND.0 | 0x0001_0000);
    assert_eq!(judge(46, caps, false, Some(&target)), Action::Hide(42));

    assert!(hide_command_m::should_hide(5, 999, false, false));
    assert!(
        !hide_command_m::should_hide(5, 999, true, false),
        "windowless Finder is not hidden"
    );
    assert!(hide_command_m::should_hide(5, 999, true, true));
    assert!(!hide_command_m::should_hide(999, 999, false, true));
    assert!(!hide_command_m::should_hide(0, 999, false, true));
}

#[test]
fn tap_policy_maps_types_to_bits_and_spots_disable_notices() {
    assert_eq!(tap_policy::mask(10), 1 << 10);
    assert_eq!(tap_policy::mask(64), 0);
    assert_eq!(tap_policy::mask(tap_policy::TAP_DISABLED_BY_TIMEOUT), 0);
    assert_eq!(tap_policy::options(true), tap_policy::TapOptions::Default);
    assert_eq!(
        tap_policy::options(false),
        tap_policy::TapOptions::ListenOnly
    );
    assert!(tap_policy::is_disabled_notice(
        tap_policy::TAP_DISABLED_BY_TIMEOUT
    ));
    assert!(tap_policy::is_disabled_notice(
        tap_policy::TAP_DISABLED_BY_USER_INPUT
    ));
    assert!(!tap_policy::is_disabled_notice(10));
}

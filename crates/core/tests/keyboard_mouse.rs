use std::time::Duration;

use islandcast_core::keyboard_mouse::{
    Action, App, Decision, Feature, Input, Keyboard, Layout, Modifiers, QuitMode, Settings, Switch,
    System,
};

const COMMAND: Modifiers = Modifiers {
    command: true,
    shift: false,
    option: false,
    control: false,
    function: false,
};
const PLAIN: Modifiers = Modifiers {
    command: false,
    ..COMMAND
};

fn ms(milliseconds: u64) -> Duration {
    Duration::from_millis(milliseconds)
}

fn app(pid: i32) -> App {
    App {
        pid,
        bundle_id: Some("com.example.editor".into()),
        regular: true,
    }
}

fn keyboard(mode: QuitMode) -> Keyboard {
    let mut settings = Settings::default();
    settings.set_quit_mode(mode);
    let mut keyboard = Keyboard::new(settings, 42);
    keyboard.set_front_app(Some(app(100)));
    keyboard.set_desktop_available(Switch::On);
    keyboard
}

fn down(code: u16, modifiers: Modifiers) -> Input {
    Input::Down {
        code,
        modifiers,
        repeat: false,
    }
}

fn repeat(code: u16, modifiers: Modifiers) -> Input {
    Input::Down {
        code,
        modifiers,
        repeat: true,
    }
}

fn up(code: u16, modifiers: Modifiers) -> Input {
    Input::Up { code, modifiers }
}

fn perform(action: Action) -> Decision {
    Decision::Perform(vec![action])
}

fn quit(code: u16) -> Action {
    Action::Quit {
        target: app(100),
        code,
    }
}

#[test]
fn hide_matches_first_lowercase_command_m_without_other_modifiers() {
    let mut keyboard = keyboard(QuitMode::Hold);
    assert_eq!(
        keyboard.input(down(46, COMMAND), ms(0)),
        perform(Action::Hide {
            target: app(100),
            code: 46
        })
    );
    let mut characters = [None; 128];
    characters[1] = Some('M');
    characters[2] = Some('m');
    characters[3] = Some('m');
    keyboard.set_layout(Layout::new(characters));
    for code in [1, 3, 46] {
        assert_eq!(
            keyboard.input(down(code, COMMAND), ms(10)),
            Decision::Pass,
            "key {code}"
        );
    }
    for modifiers in [
        PLAIN,
        Modifiers {
            function: true,
            ..COMMAND
        },
        Modifiers {
            shift: true,
            ..COMMAND
        },
        Modifiers {
            option: true,
            ..COMMAND
        },
        Modifiers {
            control: true,
            ..COMMAND
        },
    ] {
        assert_eq!(
            keyboard.input(down(2, modifiers), ms(10)),
            Decision::Pass,
            "modifiers {modifiers:?}"
        );
    }
    assert_eq!(
        keyboard.input(down(2, COMMAND), ms(20)),
        perform(Action::Hide {
            target: app(100),
            code: 2
        })
    );
    assert_eq!(
        keyboard.input(repeat(2, COMMAND), ms(30)),
        Decision::Swallow
    );
    assert_eq!(keyboard.input(up(2, COMMAND), ms(40)), Decision::Pass);
}

#[test]
fn hide_passes_without_a_regular_external_target_or_when_off() {
    let mut keyboard = keyboard(QuitMode::Hold);
    for target in [
        None,
        Some(app(-1)),
        Some(app(42)),
        Some(App {
            regular: false,
            ..app(100)
        }),
    ] {
        keyboard.set_front_app(target);
        assert_eq!(keyboard.input(down(46, COMMAND), ms(0)), Decision::Pass);
    }
    keyboard.set_front_app(Some(app(100)));
    let mut settings = Settings::default();
    settings.set_switch(Feature::HideCommandM, Switch::Off);
    keyboard.set_settings(settings);
    assert_eq!(keyboard.input(down(46, COMMAND), ms(10)), Decision::Pass);
}

#[test]
fn desktop_uses_system_function_key_mode_and_consumes_only_matching_downs() {
    let mut keyboard = keyboard(QuitMode::Hold);
    assert_eq!(keyboard.input(down(99, PLAIN), ms(0)), Decision::Pass);
    for mode in [Switch::On, Switch::Off] {
        keyboard.set_standard_function_keys(mode);
        assert_eq!(
            keyboard.input(down(160, PLAIN), ms(1)),
            perform(Action::ShowDesktop)
        );
    }
    keyboard.set_standard_function_keys(Switch::On);
    let function = Modifiers {
        function: true,
        ..PLAIN
    };
    assert_eq!(
        keyboard.input(down(99, function), ms(2)),
        perform(Action::ShowDesktop)
    );
    assert_eq!(
        keyboard.input(repeat(99, function), ms(3)),
        Decision::Swallow
    );
    assert_eq!(keyboard.input(up(99, function), ms(4)), Decision::Pass);
    for modifiers in [
        COMMAND,
        Modifiers {
            shift: true,
            ..PLAIN
        },
        Modifiers {
            option: true,
            ..PLAIN
        },
        Modifiers {
            control: true,
            ..PLAIN
        },
    ] {
        assert_eq!(keyboard.input(down(160, modifiers), ms(5)), Decision::Pass);
    }
    keyboard.set_desktop_available(Switch::Off);
    assert_eq!(keyboard.input(down(160, PLAIN), ms(6)), Decision::Pass);
    keyboard.set_desktop_available(Switch::On);
    let mut settings = Settings::default();
    settings.set_switch(Feature::ShowDesktop, Switch::Off);
    keyboard.set_settings(settings);
    assert_eq!(keyboard.input(down(160, PLAIN), ms(7)), Decision::Pass);
}

#[test]
fn hold_confirms_on_deadline_or_observed_release_once() {
    let mut keyboard = keyboard(QuitMode::Hold);
    assert_eq!(keyboard.input(down(12, COMMAND), ms(0)), Decision::Swallow);
    assert_eq!(keyboard.hold_deadline(), Some((12, ms(800))));
    assert_eq!(keyboard.input(up(12, COMMAND), ms(799)), Decision::Swallow);
    assert_eq!(keyboard.hold_deadline(), None);

    assert_eq!(
        keyboard.input(down(12, COMMAND), ms(1000)),
        Decision::Swallow
    );
    assert_eq!(keyboard.confirm_hold(ms(1799)), None);
    assert_eq!(keyboard.confirm_hold(ms(1800)), Some(quit(12)));
    assert_eq!(
        keyboard.input(repeat(12, COMMAND), ms(1801)),
        Decision::Swallow
    );
    assert_eq!(keyboard.confirm_hold(ms(1802)), None);
    assert_eq!(keyboard.input(up(12, COMMAND), ms(1900)), Decision::Swallow);

    assert_eq!(
        keyboard.input(down(12, COMMAND), ms(2000)),
        Decision::Swallow
    );
    assert_eq!(keyboard.input(up(12, COMMAND), ms(2800)), perform(quit(12)));
    assert_eq!(keyboard.confirm_hold(ms(2800)), None);
}

#[test]
fn double_press_uses_first_down_and_requires_an_observed_release() {
    for release_command_first in [true, false] {
        let mut keyboard = keyboard(QuitMode::DoublePress);
        assert_eq!(keyboard.input(down(12, COMMAND), ms(0)), Decision::Swallow);
        assert_eq!(keyboard.hold_deadline(), None);
        assert_eq!(
            keyboard.input(repeat(12, COMMAND), ms(20)),
            Decision::Swallow
        );
        assert_eq!(keyboard.input(down(12, COMMAND), ms(30)), Decision::Swallow);
        if release_command_first {
            keyboard.input(Input::Modifiers(PLAIN), ms(40));
            assert_eq!(keyboard.input(up(12, PLAIN), ms(50)), Decision::Swallow);
        } else {
            assert_eq!(keyboard.input(up(12, COMMAND), ms(40)), Decision::Swallow);
            keyboard.input(Input::Modifiers(PLAIN), ms(50));
        }
        assert_eq!(
            keyboard.input(down(12, COMMAND), ms(1000)),
            perform(quit(12))
        );
    }
    let mut keyboard = keyboard(QuitMode::DoublePress);
    keyboard.input(down(12, COMMAND), ms(0));
    keyboard.input(up(12, COMMAND), ms(100));
    assert_eq!(
        keyboard.input(down(12, COMMAND), ms(1001)),
        Decision::Swallow
    );
    keyboard.input(up(12, COMMAND), ms(1100));
    assert_eq!(
        keyboard.input(down(12, COMMAND), ms(2001)),
        perform(quit(12))
    );
}

#[test]
fn double_press_uses_layout_and_same_physical_key() {
    let mut keyboard = keyboard(QuitMode::DoublePress);
    let mut characters = [None; 128];
    characters[12] = Some('x');
    characters[13] = Some('q');
    characters[14] = Some('Q');
    keyboard.set_layout(Layout::new(characters));
    assert_eq!(keyboard.input(down(12, COMMAND), ms(0)), Decision::Pass);
    let function = Modifiers {
        function: true,
        ..COMMAND
    };
    assert_eq!(
        keyboard.input(down(13, function), ms(10)),
        Decision::Swallow
    );
    keyboard.input(up(13, function), ms(20));
    assert_eq!(
        keyboard.input(down(14, function), ms(30)),
        Decision::Swallow
    );
    keyboard.input(up(14, function), ms(40));
    assert_eq!(
        keyboard.input(down(14, function), ms(50)),
        perform(quit(14))
    );
}

#[test]
fn quit_cancels_for_escape_other_keys_modifiers_front_changes_and_missing_input() {
    let mut keyboard = keyboard(QuitMode::Hold);
    for cancel in [
        down(53, COMMAND),
        down(13, COMMAND),
        Input::Modifiers(PLAIN),
        Input::Modifiers(Modifiers {
            shift: true,
            ..COMMAND
        }),
    ] {
        keyboard.reset();
        keyboard.input(down(12, COMMAND), ms(0));
        let decision = keyboard.input(cancel, ms(500));
        if cancel == down(53, COMMAND) {
            assert_eq!(decision, Decision::Swallow);
            assert_eq!(keyboard.input(up(53, PLAIN), ms(600)), Decision::Swallow);
        } else {
            assert_eq!(decision, Decision::Pass);
        }
        assert_eq!(keyboard.confirm_hold(ms(800)), None, "cancel {cancel:?}");
    }

    keyboard.reset();
    keyboard.input(down(12, COMMAND), ms(0));
    keyboard.set_front_app(Some(app(101)));
    keyboard.set_front_app(Some(app(100)));
    assert_eq!(keyboard.confirm_hold(ms(800)), None);
    keyboard.input(up(12, COMMAND), ms(801));
    keyboard.input(down(12, COMMAND), ms(900));
    keyboard.reset();
    assert_eq!(keyboard.input(up(12, COMMAND), ms(1700)), Decision::Pass);

    keyboard.input(down(12, COMMAND), ms(2000));
    assert_eq!(keyboard.confirm_hold(ms(1999)), None);
    assert_eq!(keyboard.confirm_hold(ms(2800)), None);
    keyboard.input(down(12, COMMAND), ms(3000));
    let mut settings = Settings::default();
    settings.set_quit_mode(QuitMode::DoublePress);
    keyboard.set_settings(settings);
    assert_eq!(keyboard.confirm_hold(ms(3800)), None);
    settings.set_switch(Feature::QuitProtection, Switch::Off);
    keyboard.set_settings(settings);
    assert_eq!(keyboard.input(down(12, COMMAND), ms(3801)), Decision::Pass);
}

#[test]
fn app_switcher_owns_command_q_until_command_is_released() {
    for shift in [false, true] {
        let mut keyboard = keyboard(QuitMode::DoublePress);
        keyboard.input(down(12, COMMAND), ms(0));
        keyboard.input(up(12, COMMAND), ms(1));
        assert_eq!(
            keyboard.input(down(48, Modifiers { shift, ..COMMAND }), ms(2)),
            Decision::Pass
        );
        assert_eq!(keyboard.input(down(12, COMMAND), ms(3)), Decision::Pass);
        assert_eq!(keyboard.input(up(12, COMMAND), ms(4)), Decision::Pass);
        assert_eq!(keyboard.input(down(13, PLAIN), ms(5)), Decision::Pass);
        assert_eq!(keyboard.input(down(12, COMMAND), ms(6)), Decision::Swallow);
    }
}

#[test]
fn quit_passes_for_an_unidentified_app_or_unrelated_shortcut() {
    let mut keyboard = keyboard(QuitMode::Hold);
    assert_eq!(keyboard.input(down(13, COMMAND), ms(0)), Decision::Pass);
    for target in [
        None,
        Some(App {
            bundle_id: None,
            ..app(100)
        }),
        Some(app(-1)),
    ] {
        keyboard.set_front_app(target);
        assert_eq!(keyboard.input(down(12, COMMAND), ms(1)), Decision::Pass);
    }
}

#[test]
fn shared_handlers_observe_the_same_input_and_run_in_order() {
    let mut keyboard = keyboard(QuitMode::DoublePress);
    let mut characters = [None; 128];
    characters[46] = Some('q');
    keyboard.set_layout(Layout::new(characters));
    let hide = Action::Hide {
        target: app(100),
        code: 46,
    };
    assert_eq!(
        keyboard.input(down(46, COMMAND), ms(0)),
        perform(hide.clone())
    );
    keyboard.input(up(46, COMMAND), ms(1));
    assert_eq!(
        keyboard.input(down(46, COMMAND), ms(2)),
        Decision::Perform(vec![hide, quit(46)])
    );
}

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Hide(i32),
    Quit(i32),
    Replay(i32, u16),
    ShowDesktop,
}

#[derive(Default)]
struct FakeSystem {
    front: Option<App>,
    finder_open: bool,
    accepted: bool,
    calls: Vec<Call>,
}

impl System for FakeSystem {
    fn front_app(&self) -> Option<App> {
        self.front.clone()
    }
    fn finder_has_window(&self, _: i32) -> bool {
        self.finder_open
    }
    fn hide(&mut self, pid: i32) -> bool {
        self.calls.push(Call::Hide(pid));
        self.accepted
    }
    fn terminate(&mut self, pid: i32) -> bool {
        self.calls.push(Call::Quit(pid));
        self.accepted
    }
    fn replay_command(&mut self, pid: i32, code: u16) {
        self.calls.push(Call::Replay(pid, code));
    }
    fn show_desktop(&mut self) {
        self.calls.push(Call::ShowDesktop);
    }
}

#[test]
fn actions_recheck_identity_and_replay_only_to_the_confirmed_process() {
    let finder = App {
        bundle_id: Some("com.apple.finder".into()),
        ..app(10)
    };
    let hide = Action::Hide {
        target: finder.clone(),
        code: 46,
    };
    let mut system = FakeSystem {
        front: Some(finder),
        ..FakeSystem::default()
    };
    hide.clone().run(&mut system);
    assert_eq!(system.calls, [Call::Replay(10, 46)]);
    system.calls.clear();
    system.finder_open = true;
    hide.clone().run(&mut system);
    assert_eq!(system.calls, [Call::Hide(10), Call::Replay(10, 46)]);
    system.calls.clear();
    system.accepted = true;
    hide.clone().run(&mut system);
    assert_eq!(system.calls, [Call::Hide(10)]);
    system.calls.clear();
    system.front = Some(app(10));
    hide.run(&mut system);
    quit(12).run(&mut system);
    assert_eq!(system.calls, []);

    system.front = Some(app(100));
    system.accepted = false;
    quit(12).run(&mut system);
    Action::ShowDesktop.run(&mut system);
    Action::ShowDesktop.run(&mut system);
    assert_eq!(
        system.calls,
        [
            Call::Quit(100),
            Call::Replay(100, 12),
            Call::ShowDesktop,
            Call::ShowDesktop
        ]
    );
}

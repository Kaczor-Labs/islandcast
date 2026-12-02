//! The Quit Protection engine: no event tap and no app is terminated.

use islandcast_core::keyboard_mouse::QuitMode;
use islandcast_core::keyboard_mouse::quit_protection::{
    Action, Configuration, Decision, Engine, Event, Key, Modifiers, QUIT_KEY_CODE, Target,
};

const COMMAND: Modifiers = Modifiers::COMMAND;
const NONE: Modifiers = Modifiers::NONE;

fn target() -> Target {
    Target {
        process_identifier: 42,
        bundle_identifier: "test.editor".into(),
    }
}

fn other() -> Target {
    Target {
        process_identifier: 43,
        bundle_identifier: "test.editor".into(),
    }
}

fn key(code: u16, character: Option<&str>) -> Key {
    Key {
        code,
        command_character: character.map(str::to_owned),
    }
}

fn q() -> Key {
    key(12, Some("q"))
}

fn w() -> Key {
    key(13, Some("w"))
}

fn down(key: Key, modifiers: Modifiers) -> Event {
    Event::KeyDown {
        key,
        modifiers,
        is_repeat: false,
    }
}

fn repeat(key: Key, modifiers: Modifiers) -> Event {
    Event::KeyDown {
        key,
        modifiers,
        is_repeat: true,
    }
}

fn engine(mode: QuitMode) -> Engine {
    Engine::new(Configuration {
        quit_enabled: true,
        mode,
    })
}

fn set(engine: &mut Engine, change: impl FnOnce(&mut Configuration)) {
    let mut configuration = engine.configuration();
    change(&mut configuration);
    engine.set_configuration(configuration);
}

/// Feeds one event with the editor in front.
fn at(engine: &mut Engine, event: Event, time: f64) -> Decision {
    engine.consume(event, time, Some(&target()))
}

#[test]
fn double_press_confirms_whichever_of_q_and_command_is_released_first() {
    let mut engine = engine(QuitMode::DoublePress);
    for command_released_first in [false, true] {
        engine.reset();
        assert_eq!(
            at(&mut engine, down(q(), COMMAND), 5.0),
            Decision::Swallow,
            "a single Command-Q only arms"
        );
        let (first, second) = if command_released_first {
            (Event::ModifiersChanged(NONE), Event::KeyUp(q()))
        } else {
            (Event::KeyUp(q()), Event::ModifiersChanged(NONE))
        };
        at(&mut engine, first, 5.1);
        at(&mut engine, second, 5.2);
        at(&mut engine, Event::ModifiersChanged(COMMAND), 5.3);
        assert_eq!(
            at(&mut engine, down(q(), COMMAND), 5.9),
            Decision::Quit(Action {
                target: target(),
                key_code: QUIT_KEY_CODE
            }),
            "second Command-Q at +0.9 s quits after releasing Command"
        );
    }
}

#[test]
fn double_press_needs_a_release_and_confirms_at_the_one_second_boundary() {
    let mut engine = engine(QuitMode::DoublePress);
    assert_eq!(
        at(&mut engine, down(q(), COMMAND), 10.0),
        Decision::Swallow,
        "first quit is swallowed"
    );
    assert_eq!(
        at(&mut engine, repeat(q(), COMMAND), 10.1),
        Decision::Swallow,
        "repeat cannot confirm"
    );
    assert_eq!(
        at(&mut engine, down(q(), COMMAND), 10.2),
        Decision::Swallow,
        "a release is required between presses"
    );
    assert_eq!(
        at(&mut engine, Event::KeyUp(q()), 10.3),
        Decision::Swallow,
        "first release swallowed"
    );
    assert_eq!(
        at(&mut engine, down(q(), COMMAND), 11.0),
        Decision::Quit(Action {
            target: target(),
            key_code: QUIT_KEY_CODE
        }),
        "1 s boundary confirms"
    );
    assert_eq!(
        at(&mut engine, Event::KeyUp(q()), 11.1),
        Decision::Swallow,
        "confirmed release swallowed"
    );
    assert_eq!(
        at(&mut engine, Event::Tick, 11.2),
        Decision::Pass,
        "confirmation runs only once"
    );

    engine.reset();
    at(&mut engine, down(q(), COMMAND), 20.0);
    at(&mut engine, Event::KeyUp(q()), 20.1);
    at(&mut engine, Event::ModifiersChanged(NONE), 20.2);
    at(&mut engine, Event::ModifiersChanged(COMMAND), 20.5);
    assert_eq!(
        at(&mut engine, down(q(), COMMAND), 21.001),
        Decision::Swallow,
        "second Command-Q at +1.001 s starts a new window without quitting"
    );
    at(&mut engine, Event::KeyUp(q()), 21.1);
    assert_eq!(
        engine.consume(down(q(), COMMAND), 21.2, Some(&other())),
        Decision::Swallow,
        "PID change cannot inherit confirmation"
    );
}

#[test]
fn only_plain_command_q_on_a_known_target_is_protected() {
    let mut engine = engine(QuitMode::DoublePress);
    assert_eq!(
        at(&mut engine, down(w(), COMMAND), 30.0),
        Decision::Pass,
        "Command-W is never protected"
    );
    assert_eq!(
        at(
            &mut engine,
            down(q(), COMMAND.union(Modifiers::SHIFT)),
            31.0
        ),
        Decision::Pass,
        "modified shortcuts keep native semantics"
    );
    assert_eq!(
        at(&mut engine, down(q(), NONE), 32.0),
        Decision::Pass,
        "typing passes"
    );
    assert_eq!(
        engine.consume(down(q(), COMMAND), 33.0, None),
        Decision::Pass,
        "unknown target passes"
    );
    assert!(!key(12, Some("x")).is_quit(), "layout wins over keycode");
    assert!(key(14, Some("Q")).is_quit(), "Command layout table wins");
    assert!(key(12, None).is_quit(), "no layout uses physical fallback");
}

#[test]
fn hold_confirms_once_at_800_ms_and_cancels_on_everything_else() {
    let mut engine = engine(QuitMode::Hold);
    at(&mut engine, down(q(), COMMAND), 40.0);
    assert_eq!(
        at(&mut engine, Event::Tick, 40.799),
        Decision::Pass,
        "hold before 800 ms waits"
    );
    assert_eq!(
        at(&mut engine, Event::Tick, 40.8),
        Decision::Quit(Action {
            target: target(),
            key_code: QUIT_KEY_CODE
        }),
        "800 ms hold confirms"
    );
    assert_eq!(
        at(&mut engine, Event::Tick, 40.9),
        Decision::Pass,
        "hold confirms once"
    );
    at(&mut engine, Event::KeyUp(q()), 41.0);
    at(&mut engine, down(q(), COMMAND), 42.0);
    assert_eq!(
        at(&mut engine, Event::KeyUp(q()), 42.799),
        Decision::Swallow,
        "early release swallowed"
    );
    assert_eq!(
        at(&mut engine, Event::Tick, 43.0),
        Decision::Pass,
        "early release cancels hold"
    );
    at(&mut engine, down(q(), COMMAND), 44.0);
    assert_eq!(
        engine.consume(Event::Tick, 44.8, Some(&other())),
        Decision::Pass,
        "switching apps cancels hold"
    );
    engine.reset();
    at(&mut engine, down(q(), COMMAND), 50.0);
    at(&mut engine, Event::Tick, 49.0);
    assert_eq!(
        at(&mut engine, Event::Tick, 51.0),
        Decision::Pass,
        "clock rollback cancels"
    );
    assert_eq!(
        at(&mut engine, Event::Tick, f64::NAN),
        Decision::Pass,
        "invalid clock cancels"
    );
    at(&mut engine, down(q(), COMMAND), 60.0);
    assert_eq!(
        at(&mut engine, Event::KeyUp(q()), 60.8),
        Decision::Quit(Action {
            target: target(),
            key_code: QUIT_KEY_CODE
        }),
        "late key-up confirms a completed hold"
    );
    at(&mut engine, down(q(), COMMAND), 61.0);
    set(&mut engine, |configuration| {
        configuration.quit_enabled = false;
    });
    assert_eq!(
        at(&mut engine, Event::KeyUp(q()), 61.1),
        Decision::Swallow,
        "config change preserves paired release"
    );
    assert_eq!(
        at(&mut engine, Event::Tick, 62.0),
        Decision::Pass,
        "config change cancels hold"
    );
    set(&mut engine, |configuration| {
        configuration.quit_enabled = true;
    });
    at(&mut engine, down(q(), COMMAND), 63.0);
    assert_eq!(
        at(&mut engine, down(key(53, None), NONE), 63.1),
        Decision::Swallow,
        "Escape cancels pending confirmation"
    );
    assert_eq!(
        at(&mut engine, Event::Tick, 64.0),
        Decision::Pass,
        "cancelled hold cannot fire"
    );
}

#[test]
fn a_lost_release_is_recovered_by_modifiers_or_another_key() {
    let mut engine = engine(QuitMode::Hold);
    at(&mut engine, down(q(), COMMAND), 70.0);
    at(&mut engine, Event::ModifiersChanged(NONE), 70.1);
    assert_eq!(
        at(&mut engine, Event::Tick, 70.8),
        Decision::Pass,
        "releasing Command cancels a hold"
    );
    assert_eq!(
        at(&mut engine, down(q(), NONE), 70.9),
        Decision::Pass,
        "modifier change recovers a lost Q release"
    );
    at(&mut engine, down(q(), COMMAND), 71.0);
    at(&mut engine, down(key(0, Some("a")), NONE), 71.1);
    assert_eq!(
        at(&mut engine, down(q(), NONE), 71.2),
        Decision::Pass,
        "another key recovers a lost Q release"
    );
    engine.reset();
    at(&mut engine, down(q(), COMMAND), 72.0);
    at(&mut engine, Event::ModifiersChanged(COMMAND), 72.2);
    assert_eq!(
        at(&mut engine, Event::KeyUp(q()), 72.4),
        Decision::Swallow,
        "Q released after pressing the other Command stays swallowed"
    );
    assert_eq!(
        at(&mut engine, Event::Tick, 72.8),
        Decision::Pass,
        "that release cancels the hold"
    );
}

#[test]
fn the_app_switcher_owns_q_until_command_is_released() {
    let mut engine = engine(QuitMode::Hold);
    let tab = || key(48, None);
    assert_eq!(
        at(&mut engine, down(tab(), COMMAND), 80.0),
        Decision::Pass,
        "Command-Tab passes"
    );
    assert_eq!(
        at(&mut engine, down(q(), COMMAND), 80.1),
        Decision::Pass,
        "Command-Q inside the app switcher never arms"
    );
    assert_eq!(
        at(
            &mut engine,
            down(tab(), COMMAND.union(Modifiers::SHIFT)),
            80.2
        ),
        Decision::Pass,
        "Command-Shift-Tab keeps switching"
    );
    assert_eq!(
        at(&mut engine, down(w(), COMMAND), 80.3),
        Decision::Pass,
        "Command-W inside the app switcher never arms"
    );
    assert_eq!(engine.deadline(), None, "switching leaves nothing pending");
    at(&mut engine, Event::ModifiersChanged(NONE), 80.4);
    assert_eq!(
        at(&mut engine, down(q(), COMMAND), 80.5),
        Decision::Swallow,
        "releasing Command after switching arms again"
    );
    assert_eq!(
        at(&mut engine, down(tab(), COMMAND), 80.6),
        Decision::Pass,
        "Command-Tab mid-hold passes"
    );
    assert_eq!(
        at(&mut engine, Event::Tick, 81.5),
        Decision::Pass,
        "Command-Tab cancels a pending hold"
    );
    at(&mut engine, down(q(), NONE), 81.6);
    assert_eq!(
        at(&mut engine, down(q(), COMMAND), 81.7),
        Decision::Swallow,
        "a key without Command recovers a lost Command release after switching"
    );
}

#[test]
fn reset_clears_a_half_armed_confirmation() {
    let mut engine = engine(QuitMode::Hold);
    at(&mut engine, down(q(), COMMAND), 90.0);
    engine.reset();
    assert_eq!(engine.deadline(), None, "reset clears a half-armed hold");
    assert_eq!(
        at(&mut engine, Event::KeyUp(q()), 90.6),
        Decision::Pass,
        "reset forgets the swallowed key-up"
    );
    set(&mut engine, |configuration| {
        configuration.mode = QuitMode::DoublePress;
    });
    at(&mut engine, down(q(), COMMAND), 91.0);
    at(&mut engine, Event::KeyUp(q()), 91.1);
    engine.reset();
    assert_eq!(
        at(&mut engine, down(q(), COMMAND), 91.2),
        Decision::Swallow,
        "reset clears a half-armed double press"
    );
    assert_eq!(
        Engine::default().configuration(),
        Configuration::default(),
        "engine defaults match the stored defaults"
    );
}

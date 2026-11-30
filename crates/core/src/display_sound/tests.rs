use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    time::Duration,
};

use super::*;
use crate::Rect;

fn fraction(value: f32) -> Fraction {
    Fraction::new(value).unwrap()
}

fn seconds(value: u64) -> Duration {
    Duration::from_secs(value)
}

fn screen(number: u32, uuid: &str, x: f64, built_in: bool) -> Screen {
    Screen {
        id: DisplayId {
            number,
            uuid: uuid.to_string(),
        },
        name: "Display".to_string(),
        bounds: Rect {
            x,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        },
        built_in,
    }
}

#[derive(Default)]
struct FakeShades {
    output: HashMap<DisplayId, Fraction>,
    fail: bool,
}

impl PictureDimming for FakeShades {
    fn set_picture_output(
        &mut self,
        display: &DisplayId,
        output: Fraction,
    ) -> Result<(), BrightnessError> {
        if self.fail {
            return Err(BrightnessError::NotResponding);
        }
        if output == Fraction::FULL {
            self.output.remove(display);
        } else {
            self.output.insert(display.clone(), output);
        }
        Ok(())
    }

    fn clear_shades(&mut self) {
        self.output.clear();
    }
}

#[test]
fn same_name_displays_have_independent_levels_and_keep_system_order() {
    let a = screen(4, "a", 0.0, true);
    let b = screen(2, "b", 100.0, false);
    let mut shades = FakeShades::default();
    let mut brightness = Brightness::default();
    assert!(brightness.rows().is_none());
    brightness.refresh(Vec::new(), &mut shades);
    assert!(brightness.rows().unwrap().is_empty());
    brightness.refresh(vec![a.clone(), b.clone()], &mut shades);
    let write = brightness.request_slider(&b.id, 0.125).unwrap().unwrap();
    brightness.apply_slider(write, &mut shades);
    let rows = brightness.rows().unwrap();
    assert_eq!(rows[0].screen, a);
    assert_eq!(rows[0].level(), Fraction::FULL);
    assert_eq!(rows[1].screen, b);
    assert_eq!(rows[1].level().percent(), 13);
    assert_eq!(shades.output.len(), 1);
    let unnamed = Screen {
        name: String::new(),
        ..b
    };
    assert_eq!(unnamed.label(), "b");
}

#[test]
fn slider_coalesces_writes_and_rolls_back_after_failure() {
    let display = screen(1, "a", 0.0, false);
    let mut shades = FakeShades::default();
    let mut brightness = Brightness::default();
    brightness.refresh(vec![display.clone()], &mut shades);
    let write = brightness
        .request_slider(&display.id, 0.25)
        .unwrap()
        .unwrap();
    assert!(
        brightness
            .request_slider(&display.id, 0.5)
            .unwrap()
            .is_none()
    );
    assert!(
        brightness
            .request_slider(&display.id, 0.75)
            .unwrap()
            .is_none()
    );
    assert_eq!(brightness.rows().unwrap()[0].level(), fraction(0.75));

    let latest = brightness.apply_slider(write, &mut shades).unwrap();
    assert_eq!(shades.output[&display.id], picture_output(0.25));
    shades.fail = true;
    assert!(brightness.apply_slider(latest, &mut shades).is_none());
    assert_eq!(brightness.rows().unwrap()[0].level(), fraction(0.25));
    assert!(brightness.rows().unwrap()[0].failed());

    shades.fail = false;
    let write = brightness
        .request_slider(&display.id, 2.0)
        .unwrap()
        .unwrap();
    brightness.apply_slider(write, &mut shades);
    assert_eq!(brightness.rows().unwrap()[0].level(), Fraction::FULL);
    assert!(!brightness.rows().unwrap()[0].failed());
    assert!(matches!(
        brightness.request_slider(&display.id, f32::NAN),
        Err(BrightnessError::InvalidLevel)
    ));
    assert!(matches!(
        brightness.request_slider(&display.id, f32::INFINITY),
        Err(BrightnessError::InvalidLevel)
    ));
}

fn picture_output(level: f32) -> Fraction {
    fraction(0.95_f32.mul_add(level, 0.05))
}

#[test]
fn shade_recovery_caps_darkness_and_rejects_recycled_display_numbers() {
    let original = screen(1, "a", 0.0, false);
    let replacement = screen(1, "b", 0.0, false);
    let reconnected = screen(2, "a", 0.0, false);
    let mut shades = FakeShades::default();
    let mut brightness = Brightness::default();
    brightness.refresh(vec![original.clone()], &mut shades);
    let write = brightness
        .request_slider(&original.id, -1.0)
        .unwrap()
        .unwrap();
    brightness.apply_slider(write, &mut shades);
    assert_eq!(shades.output[&original.id], fraction(0.05));

    let stale = brightness
        .request_slider(&original.id, 0.5)
        .unwrap()
        .unwrap();
    brightness.refresh(vec![replacement.clone()], &mut shades);
    assert!(brightness.apply_slider(stale, &mut shades).is_none());
    assert!(shades.output.is_empty());
    brightness.refresh(vec![replacement.clone(), reconnected.clone()], &mut shades);
    assert_eq!(shades.output[&reconnected.id], fraction(0.25));
    assert!(!shades.output.contains_key(&replacement.id));

    let write = brightness
        .request_slider(&reconnected.id, 0.0)
        .unwrap()
        .unwrap();
    brightness.apply_slider(write, &mut shades);
    brightness.sleep(&mut shades);
    assert!(shades.output.is_empty());
    brightness.refresh(vec![reconnected.clone()], &mut shades);
    assert!(shades.output.is_empty());
    brightness.wake(vec![reconnected.clone()], &mut shades);
    assert_eq!(shades.output[&reconnected.id], fraction(0.25));
}

#[test]
fn disabling_extra_dimming_clears_shade_and_cancels_pending_writes() {
    let display = screen(1, "a", 0.0, false);
    let mut shades = FakeShades::default();
    let mut brightness = Brightness::default();
    brightness.refresh(vec![display.clone()], &mut shades);
    let write = brightness
        .request_slider(&display.id, 0.0)
        .unwrap()
        .unwrap();
    brightness.apply_slider(write, &mut shades);
    let pending = brightness
        .request_slider(&display.id, 0.5)
        .unwrap()
        .unwrap();

    brightness.set_switches(Switch::On, Switch::Off, &mut shades);
    assert_eq!(brightness.rows().unwrap()[0].level(), Fraction::FULL);
    assert!(matches!(
        brightness.request_slider(&display.id, 0.5),
        Err(BrightnessError::Disabled)
    ));
    brightness.set_switches(Switch::Off, Switch::Off, &mut shades);
    assert!(brightness.rows().is_none());
    brightness.set_switches(Switch::On, Switch::On, &mut shades);
    brightness.apply_slider(pending, &mut shades);
    assert!(shades.output.is_empty());
}

#[test]
fn brightness_steps_to_the_next_grid_point_and_stops_at_ends() {
    let display = screen(1, "a", 0.0, false);
    let mut shades = FakeShades::default();
    let mut brightness = Brightness::default();
    brightness.refresh(vec![display.clone()], &mut shades);
    for (initial, direction, step, expected) in [
        (0.51, Direction::Up, Step::Normal, 0.5625),
        (0.51, Direction::Down, Step::Normal, 0.5),
        (0.5, Direction::Down, Step::Fine, 0.484375),
        (0.0, Direction::Down, Step::Fine, 0.0),
        (1.0, Direction::Up, Step::Normal, 1.0),
    ] {
        let write = brightness
            .request_slider(&display.id, initial)
            .unwrap()
            .unwrap();
        brightness.apply_slider(write, &mut shades);
        let feedback = brightness
            .step(&display.id, direction, step, &mut shades)
            .unwrap();
        assert_eq!(feedback.fraction(), fraction(expected));
        assert_eq!(
            feedback.percent(),
            brightness.rows().unwrap()[0].level().percent()
        );
    }
}

fn event(key: Key, phase: KeyPhase) -> KeyEvent {
    KeyEvent {
        key,
        origin: KeyOrigin::Media,
        phase,
        modifiers: Modifiers::Unmodified,
        pointer: (20.0, 20.0),
        timestamp: seconds(100),
        replay: false,
    }
}

#[test]
fn level_keys_own_only_an_eligible_press_and_its_release() {
    let brightness = Brightness::default();
    let mut keys = MediaKeys::default();
    let volume = Key::VolumeUp;
    let tap = |keys: &mut MediaKeys<()>, phase| keys.route(event(volume, phase), (), &brightness);
    assert_eq!(tap(&mut keys, KeyPhase::Up), Disposition::Pass);
    assert_eq!(tap(&mut keys, KeyPhase::Repeat), Disposition::Pass);
    let shortcut = KeyEvent {
        modifiers: Modifiers::Other,
        ..event(volume, KeyPhase::Down)
    };
    assert_eq!(keys.route(shortcut, (), &brightness), Disposition::Pass);
    assert_eq!(tap(&mut keys, KeyPhase::Down), Disposition::Consume);
    assert_eq!(tap(&mut keys, KeyPhase::Down), Disposition::Consume);
    assert_eq!(tap(&mut keys, KeyPhase::Repeat), Disposition::Consume);
    assert_eq!(tap(&mut keys, KeyPhase::Up), Disposition::Consume);
    assert_eq!(tap(&mut keys, KeyPhase::Up), Disposition::Pass);
    assert_eq!(tap(&mut keys, KeyPhase::Down), Disposition::Consume);
    let unrelated_release = KeyEvent {
        origin: KeyOrigin::Keyboard,
        ..event(volume, KeyPhase::Up)
    };
    assert_eq!(
        keys.route(unrelated_release, (), &brightness),
        Disposition::Pass
    );
    assert_eq!(tap(&mut keys, KeyPhase::Up), Disposition::Consume);
    let replay = KeyEvent {
        replay: true,
        ..event(volume, KeyPhase::Down)
    };
    assert_eq!(keys.route(replay, (), &brightness), Disposition::Pass);
    assert_eq!(keys.next_press().unwrap().event.phase, KeyPhase::Down);
    assert_eq!(keys.next_press().unwrap().event.phase, KeyPhase::Repeat);
    assert_eq!(keys.next_press().unwrap().event.phase, KeyPhase::Down);
    assert!(keys.next_press().is_none());
}

#[test]
fn repeated_volume_keeps_latest_adjacent_event_and_mute_fires_once() {
    let brightness = Brightness::default();
    let mut keys = MediaKeys::default();
    for (phase, token) in [
        (KeyPhase::Down, 1),
        (KeyPhase::Repeat, 2),
        (KeyPhase::Repeat, 3),
    ] {
        assert_eq!(
            keys.route(event(Key::VolumeDown, phase), token, &brightness),
            Disposition::Consume
        );
    }
    for (phase, token) in [
        (KeyPhase::Down, 4),
        (KeyPhase::Repeat, 5),
        (KeyPhase::Up, 6),
    ] {
        assert_eq!(
            keys.route(event(Key::Mute, phase), token, &brightness),
            Disposition::Consume
        );
    }
    assert_eq!(keys.next_press().unwrap().replay, 1);
    assert_eq!(keys.next_press().unwrap().replay, 3);
    assert_eq!(keys.next_press().unwrap().action, KeyAction::Mute);
    assert!(keys.next_press().is_none());
}

#[test]
fn brightness_targets_pointer_and_leaves_native_keys_available() {
    let builtin = screen(1, "a", 0.0, true);
    let external = screen(2, "b", 100.0, false);
    let mut brightness = Brightness::default();
    brightness.refresh(vec![builtin, external.clone()], &mut FakeShades::default());
    let mut keys = MediaKeys::default();
    let f14 = KeyEvent {
        origin: KeyOrigin::Keyboard,
        pointer: (110.0, 0.0),
        ..event(Key::F14, KeyPhase::Down)
    };
    assert_eq!(keys.route(f14, (), &brightness), Disposition::Pass);
    keys.configure(BrightnessKeys::ExternalPicture, Switch::Off, Switch::Off);
    assert_eq!(keys.route(f14, (), &brightness), Disposition::Pass);
    keys.configure(BrightnessKeys::ExternalPicture, Switch::On, Switch::Off);
    assert_eq!(
        keys.route(
            KeyEvent {
                modifiers: Modifiers::OptionShift,
                ..f14
            },
            (),
            &brightness
        ),
        Disposition::Pass
    );
    assert_eq!(keys.route(f14, (), &brightness), Disposition::Consume);
    assert_eq!(
        keys.next_press().unwrap().action,
        KeyAction::Brightness(external.id.clone(), Direction::Down, Step::Normal)
    );
    assert_eq!(
        keys.route(event(Key::BrightnessUp, KeyPhase::Down), (), &brightness),
        Disposition::Pass
    );
    let fine = KeyEvent {
        key: Key::BrightnessUp,
        modifiers: Modifiers::OptionShift,
        ..f14
    };
    assert_eq!(keys.route(fine, (), &brightness), Disposition::Consume);
    assert_eq!(
        keys.next_press().unwrap().action,
        KeyAction::Brightness(external.id, Direction::Up, Step::Fine)
    );
    assert_eq!(
        keys.route(event(Key::VolumeUp, KeyPhase::Down), (), &brightness),
        Disposition::Pass
    );
}

#[derive(Default)]
struct Players {
    running: bool,
    force: bool,
    normal: bool,
    calls: RefCell<Vec<&'static str>>,
}

impl MusicApplications for Players {
    fn music_is_running(&self) -> bool {
        self.running
    }

    fn force_quit(&self, _: MusicProcess) -> bool {
        self.calls.borrow_mut().push("force");
        self.force
    }

    fn quit(&self, _: MusicProcess) -> bool {
        self.calls.borrow_mut().push("normal");
        self.normal
    }
}

fn player(pid: i32) -> MusicProcess {
    MusicProcess {
        pid,
        app: MusicApp::AppleMusic,
    }
}

fn live_music_block() -> MusicBlock {
    let mut music = MusicBlock::default();
    music.configure(Switch::On, TapAvailability::Live);
    music
}

#[test]
fn only_initial_transport_events_with_time_and_a_live_tap_arm_music() {
    let players = Players {
        force: true,
        ..Players::default()
    };
    for key in [
        Key::PlayPause,
        Key::Next,
        Key::Previous,
        Key::FastForward,
        Key::Rewind,
    ] {
        let mut music = live_music_block();
        music.observe(event(key, KeyPhase::Repeat), &players);
        music.observe(event(key, KeyPhase::Up), &players);
        music.observe(
            KeyEvent {
                replay: true,
                ..event(key, KeyPhase::Down)
            },
            &players,
        );
        music.observe(
            KeyEvent {
                timestamp: Duration::ZERO,
                ..event(key, KeyPhase::Down)
            },
            &players,
        );
        assert_eq!(
            music.launched(player(1), seconds(100), &players),
            MusicLaunch::Allow
        );
        music.observe(event(key, KeyPhase::Down), &players);
        assert_eq!(
            music.launched(player(2), seconds(100), &players),
            MusicLaunch::Stopped
        );
    }

    let mut music = live_music_block();
    music.observe(event(Key::Mute, KeyPhase::Down), &players);
    assert_eq!(
        music.launched(player(3), seconds(100), &players),
        MusicLaunch::Allow
    );
    music.observe(event(Key::PlayPause, KeyPhase::Down), &players);
    music.configure(Switch::On, TapAvailability::NeedsAccessibility);
    music.observe(event(Key::Next, KeyPhase::Down), &players);
    music.configure(Switch::On, TapAvailability::Live);
    assert_eq!(
        music.launched(player(4), seconds(101), &players),
        MusicLaunch::Allow
    );
}

#[test]
fn music_block_checks_elapsed_time_and_newer_manual_gestures() {
    let players = Players {
        force: true,
        ..Players::default()
    };
    for (now, after_key, expected) in [
        (seconds(100), None, MusicLaunch::Stopped),
        (seconds(102), Some(seconds(99)), MusicLaunch::Stopped),
        (Duration::from_millis(102_001), None, MusicLaunch::Allow),
        (seconds(99), None, MusicLaunch::Allow),
        (seconds(101), Some(seconds(100)), MusicLaunch::Allow),
        (
            seconds(101),
            Some(Duration::from_millis(100_500)),
            MusicLaunch::Allow,
        ),
    ] {
        let mut music = live_music_block();
        music.observe(event(Key::PlayPause, KeyPhase::Down), &players);
        if let Some(at) = after_key {
            music.gesture(at);
        }
        assert_eq!(music.launched(player(1), now, &players), expected);
        assert_eq!(
            music.launched(player(2), seconds(101), &players),
            MusicLaunch::Allow
        );
    }
}

#[test]
fn music_ignores_invalid_pids_and_an_already_running_player_disarms() {
    let mut music = live_music_block();
    let mut players = Players {
        normal: true,
        ..Players::default()
    };
    let transport = event(Key::PlayPause, KeyPhase::Down);
    music.observe(transport, &players);
    players.running = true;
    music.observe(transport, &players);
    assert_eq!(
        music.launched(player(1), seconds(100), &players),
        MusicLaunch::Allow
    );
    players.running = false;
    music.observe(transport, &players);
    assert_eq!(
        music.launched(player(0), seconds(100), &players),
        MusicLaunch::Allow
    );
    let itunes = MusicProcess {
        pid: 3,
        app: MusicApp::ITunes,
    };
    assert_eq!(
        music.launched(itunes, seconds(100), &players),
        MusicLaunch::Stopped
    );
    music.observe(transport, &players);
    assert_eq!(
        music.launched(itunes, seconds(100), &players),
        MusicLaunch::Allow
    );
    assert_eq!(*players.calls.borrow(), ["force", "normal"]);
    players.normal = false;
    assert_eq!(
        music.launched(player(4), seconds(100), &players),
        MusicLaunch::TerminationRejected
    );
    assert_eq!(
        *players.calls.borrow(),
        ["force", "normal", "force", "normal"]
    );
}

#[test]
fn disabling_music_block_forgets_processes_that_may_exit_while_disabled() {
    let mut music = live_music_block();
    let players = Players {
        force: true,
        ..Players::default()
    };
    let transport = event(Key::PlayPause, KeyPhase::Down);
    music.observe(transport, &players);
    assert_eq!(
        music.launched(player(1), seconds(100), &players),
        MusicLaunch::Stopped
    );

    music.configure(Switch::Off, TapAvailability::Live);
    music.configure(Switch::On, TapAvailability::Live);
    music.observe(transport, &players);
    assert_eq!(
        music.launched(player(1), seconds(100), &players),
        MusicLaunch::Stopped
    );
}

#[derive(Debug)]
struct FakeAudio {
    output: Cell<Option<OutputId>>,
    controls: Vec<(VolumeControl, Fraction)>,
    channels: Vec<u32>,
    muted: Option<bool>,
    refuse_writes: bool,
    refuse_mute: bool,
    round_below: Option<Fraction>,
    swap_on_readback: bool,
    writes: Vec<(VolumeControl, Fraction)>,
    waits: Cell<u32>,
}

impl Default for FakeAudio {
    fn default() -> Self {
        Self {
            output: Cell::new(Some(OutputId(1))),
            controls: vec![(VolumeControl::Main, Fraction::HALF)],
            channels: Vec::new(),
            muted: Some(false),
            refuse_writes: false,
            refuse_mute: false,
            round_below: None,
            swap_on_readback: false,
            writes: Vec::new(),
            waits: Cell::new(0),
        }
    }
}

impl AudioOutput for FakeAudio {
    fn default_output(&self) -> Option<OutputId> {
        self.output.get()
    }

    fn stereo_channels(&self, _: OutputId) -> Vec<u32> {
        self.channels.clone()
    }

    fn has_volume(&self, output: OutputId, control: VolumeControl) -> bool {
        self.volume(output, control).is_some()
    }

    fn can_set_volume(&self, _: OutputId, _: VolumeControl) -> bool {
        !self.refuse_writes
    }

    fn volume(&self, _: OutputId, control: VolumeControl) -> Option<Fraction> {
        self.controls
            .iter()
            .find(|row| row.0 == control)
            .map(|row| row.1)
    }

    fn set_volume(&mut self, _: OutputId, control: VolumeControl, level: Fraction) -> bool {
        self.writes.push((control, level));
        if let Some((_, stored)) = self.controls.iter_mut().find(|row| row.0 == control)
            && self.round_below.is_none_or(|floor| level >= floor)
        {
            *stored = level;
        }
        true
    }

    fn muted(&self, _: OutputId) -> Option<bool> {
        self.muted
    }

    fn set_muted(&mut self, _: OutputId, muted: Switch) -> bool {
        if self.refuse_mute {
            return false;
        }
        self.muted = Some(muted.enabled());
        true
    }

    fn wait_for_readback(&self, interval: Duration) {
        assert_eq!(interval, Duration::from_millis(20));
        self.waits.set(self.waits.get() + 1);
        if self.swap_on_readback {
            self.output.set(Some(OutputId(2)));
        }
    }
}

fn sound(volume: f32, muted: bool) -> Level {
    Level::Volume {
        volume: Some(fraction(volume)),
        muted,
    }
}

#[test]
fn volume_steps_keep_mute_on_down_and_try_unmute_on_up() {
    let mut levels = AudioLevels::default();
    let mut audio = FakeAudio {
        muted: Some(true),
        ..FakeAudio::default()
    };
    let up = AudioAction::Step(Direction::Up, Step::Normal);
    let down = AudioAction::Step(Direction::Down, Step::Fine);
    assert_eq!(
        levels.run(up, &mut audio, || false),
        Ok(sound(0.5625, false))
    );
    audio.muted = Some(true);
    assert_eq!(
        levels.run(down, &mut audio, || false),
        Ok(sound(0.546875, true))
    );
    audio.refuse_mute = true;
    assert_eq!(levels.run(up, &mut audio, || false), Ok(sound(0.625, true)));
    assert_eq!(audio.writes.len(), 3);
}

#[test]
fn volume_skips_driver_rounding_with_bounded_readbacks() {
    for (step, floor, expected) in [(Step::Normal, 0.625, 2), (Step::Fine, 0.5625, 4)] {
        let mut levels = AudioLevels::default();
        let mut audio = FakeAudio {
            round_below: Some(fraction(floor)),
            ..FakeAudio::default()
        };
        assert_eq!(
            levels.run(AudioAction::Step(Direction::Up, step), &mut audio, || false),
            Ok(sound(floor, false))
        );
        assert_eq!(audio.writes.len(), expected);
        assert_eq!(audio.waits.get(), (expected as u32 - 1) * 4 + 1);
    }
    let mut audio = FakeAudio {
        round_below: Some(Fraction::FULL),
        ..FakeAudio::default()
    };
    assert_eq!(
        AudioLevels::default().run(
            AudioAction::Step(Direction::Up, Step::Fine),
            &mut audio,
            || false
        ),
        Err(AudioError::Unavailable)
    );
    assert_eq!(audio.waits.get(), 16);
}

#[test]
fn volume_uses_virtual_main_then_main_then_distinct_sorted_stereo() {
    use VolumeControl::{Channel, Main, VirtualMain};
    let mut levels = AudioLevels::default();
    let mut audio = FakeAudio {
        controls: vec![
            (Channel(2), fraction(0.25)),
            (Channel(1), fraction(0.5)),
            (Main, fraction(0.2)),
            (VirtualMain, Fraction::HALF),
        ],
        channels: vec![2, 1, 2],
        ..FakeAudio::default()
    };
    assert_eq!(
        AudioLevels::read(&audio).unwrap().volume,
        Some(Fraction::HALF)
    );
    audio.controls.pop();
    assert_eq!(
        AudioLevels::read(&audio).unwrap().volume,
        Some(fraction(0.2))
    );
    audio.controls.pop();
    assert_eq!(
        AudioLevels::read(&audio).unwrap().volume,
        Some(fraction(0.375))
    );
    assert_eq!(
        levels.run(
            AudioAction::Step(Direction::Up, Step::Normal),
            &mut audio,
            || false
        ),
        Ok(sound(0.4375, false))
    );
    assert_eq!(
        audio.writes,
        [
            (Channel(1), fraction(0.4375)),
            (Channel(2), fraction(0.4375))
        ]
    );
}

#[test]
fn blocked_missing_or_replaced_output_does_not_report_success() {
    let action = AudioAction::Step(Direction::Up, Step::Normal);
    let mut levels = AudioLevels::default();
    let mut audio = FakeAudio {
        refuse_writes: true,
        ..FakeAudio::default()
    };
    assert_eq!(
        levels.run(action, &mut audio, || false),
        Err(AudioError::Unavailable)
    );
    assert!(audio.writes.is_empty());
    audio.output.set(None);
    assert_eq!(
        levels.run(action, &mut audio, || false),
        Err(AudioError::Unavailable)
    );
    audio.output.set(Some(OutputId(1)));
    audio.refuse_writes = false;
    audio.swap_on_readback = true;
    assert_eq!(
        levels.run(action, &mut audio, || false),
        Err(AudioError::Cancelled)
    );
    assert_eq!(audio.writes.len(), 1);
    assert_eq!(
        levels.run(action, &mut audio, || true),
        Err(AudioError::Cancelled)
    );
}

#[test]
fn unchanging_end_stop_and_explicit_audio_actions_return_actual_levels() {
    let mut levels = AudioLevels::default();
    let mut audio = FakeAudio {
        controls: vec![(VolumeControl::Main, Fraction::FULL)],
        ..FakeAudio::default()
    };
    assert_eq!(
        levels.run(
            AudioAction::Step(Direction::Up, Step::Normal),
            &mut audio,
            || false
        ),
        Ok(sound(1.0, false))
    );
    assert!(audio.writes.is_empty());
    audio.muted = Some(true);
    assert_eq!(
        levels.run(AudioAction::SetVolume(fraction(0.75)), &mut audio, || false),
        Ok(sound(0.75, false))
    );
    audio.muted = None;
    assert_eq!(
        levels.run(AudioAction::MediaMute, &mut audio, || false),
        Err(AudioError::Unavailable)
    );
    assert_eq!(
        levels.run(AudioAction::ToggleMute, &mut audio, || false),
        Ok(sound(0.0, false))
    );
    assert_eq!(
        levels.run(AudioAction::ToggleMute, &mut audio, || false),
        Ok(sound(0.75, false))
    );
}

#[test]
fn audio_observation_stays_quiet_on_first_read_same_value_or_device_change() {
    let mut levels = AudioLevels::default();
    let mut audio = FakeAudio::default();
    assert_eq!(levels.observe(&audio, Switch::On), None);
    assert_eq!(levels.observe(&audio, Switch::On), None);
    audio.output.set(Some(OutputId(2)));
    audio.controls[0].1 = fraction(0.25);
    assert_eq!(levels.observe(&audio, Switch::On), None);
    audio.muted = Some(true);
    assert_eq!(levels.observe(&audio, Switch::On), Some(sound(0.25, true)));
    audio.muted = None;
    assert_eq!(levels.observe(&audio, Switch::On), None);
    audio.controls[0].1 = fraction(0.3);
    assert_eq!(levels.observe(&audio, Switch::Off), None);
    assert_eq!(levels.observe(&audio, Switch::On), None);
}

#[test]
fn level_feedback_replaces_previous_kind_refreshes_dwell_and_masks_mute() {
    let mut island = LevelPresentation::default();
    let brightness = Level::Brightness {
        picture: fraction(0.125),
    };
    let volume = sound(0.5, true);
    assert_eq!(brightness.percent(), 13);
    assert_eq!(brightness.label(), "Brightness");
    assert_eq!(brightness.icon(), LevelIcon::DimmedSun);
    assert_eq!(volume.percent(), 0);
    assert_eq!(volume.label(), "Volume");
    assert_eq!(volume.icon(), LevelIcon::MutedSpeaker);
    assert_eq!(
        Level::Volume {
            volume: None,
            muted: false
        }
        .percent(),
        0
    );
    assert_eq!(
        island.show(brightness, seconds(1)),
        Duration::from_millis(2500)
    );
    assert_eq!(island.current(seconds(2)), Some(brightness));
    assert_eq!(island.show(volume, seconds(2)), Duration::from_millis(3500));
    assert_eq!(island.current(Duration::from_millis(2500)), Some(volume));
    assert_eq!(island.current(Duration::from_millis(3500)), None);
}

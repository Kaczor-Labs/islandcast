use std::{
    cell::{Cell, RefCell},
    time::Duration,
};

use super::*;

fn fraction(value: f32) -> Fraction {
    Fraction::new(value).unwrap()
}

fn seconds(value: u64) -> Duration {
    Duration::from_secs(value)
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
    let mut keys = MediaKeys::default();
    let volume = Key::VolumeUp;
    let tap = |keys: &mut MediaKeys<()>, phase| keys.route(event(volume, phase), ());
    assert_eq!(tap(&mut keys, KeyPhase::Up), Disposition::Pass);
    assert_eq!(tap(&mut keys, KeyPhase::Repeat), Disposition::Pass);
    let shortcut = KeyEvent {
        modifiers: Modifiers::Other,
        ..event(volume, KeyPhase::Down)
    };
    assert_eq!(keys.route(shortcut, ()), Disposition::Pass);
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
    assert_eq!(keys.route(unrelated_release, ()), Disposition::Pass);
    assert_eq!(tap(&mut keys, KeyPhase::Up), Disposition::Consume);
    let replay = KeyEvent {
        replay: true,
        ..event(volume, KeyPhase::Down)
    };
    assert_eq!(keys.route(replay, ()), Disposition::Pass);
    assert_eq!(keys.next_press().unwrap().event.phase, KeyPhase::Down);
    assert_eq!(keys.next_press().unwrap().event.phase, KeyPhase::Repeat);
    assert_eq!(keys.next_press().unwrap().event.phase, KeyPhase::Down);
    assert!(keys.next_press().is_none());
}

#[test]
fn repeated_volume_keeps_latest_adjacent_event_and_mute_fires_once() {
    let mut keys = MediaKeys::default();
    for (phase, token) in [
        (KeyPhase::Down, 1),
        (KeyPhase::Repeat, 2),
        (KeyPhase::Repeat, 3),
    ] {
        assert_eq!(
            keys.route(event(Key::VolumeDown, phase), token),
            Disposition::Consume
        );
    }
    for (phase, token) in [
        (KeyPhase::Down, 4),
        (KeyPhase::Repeat, 5),
        (KeyPhase::Up, 6),
    ] {
        assert_eq!(
            keys.route(event(Key::Mute, phase), token),
            Disposition::Consume
        );
    }
    assert_eq!(keys.next_press().unwrap().replay, 1);
    assert_eq!(keys.next_press().unwrap().replay, 3);
    assert_eq!(keys.next_press().unwrap().action, KeyAction::Mute);
    assert!(keys.next_press().is_none());
}

#[test]
fn enabled_brightness_owns_both_key_routes_until_the_worker_picks_a_display() {
    let mut keys = MediaKeys::default();
    let f14 = KeyEvent {
        origin: KeyOrigin::Keyboard,
        ..event(Key::F14, KeyPhase::Down)
    };
    keys.configure(BrightnessKeys::Native, Switch::On, Switch::On);
    assert_eq!(keys.route(f14, ()), Disposition::Pass);
    keys.configure(BrightnessKeys::Enabled, Switch::Off, Switch::Off);
    assert_eq!(keys.route(f14, ()), Disposition::Pass);
    keys.configure(BrightnessKeys::Enabled, Switch::On, Switch::Off);
    assert_eq!(
        keys.route(
            KeyEvent {
                modifiers: Modifiers::OptionShift,
                ..f14
            },
            ()
        ),
        Disposition::Pass
    );
    assert_eq!(keys.route(f14, ()), Disposition::Consume);
    assert_eq!(
        keys.next_press().unwrap().action,
        KeyAction::Brightness(Direction::Down, Step::Normal)
    );
    assert_eq!(
        keys.route(event(Key::BrightnessUp, KeyPhase::Down), ()),
        Disposition::Consume
    );
    assert_eq!(
        keys.route(event(Key::VolumeUp, KeyPhase::Down), ()),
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
pub(super) struct FakeAudio {
    output: Cell<Option<OutputId>>,
    uid: Cell<&'static str>,
    controls: Vec<(VolumeControl, Fraction)>,
    channels: Vec<u32>,
    muted: Option<bool>,
    pub(super) refuse_writes: bool,
    pub(super) display_name: Option<String>,
    refuse_mute: bool,
    reject_channel: Option<VolumeControl>,
    round_below: Option<Fraction>,
    swap_on_readback: bool,
    change_uid_on_readback: bool,
    change_uid_on_read: Cell<bool>,
    writes: Vec<(VolumeControl, Fraction)>,
    waits: Cell<u32>,
}

impl Default for FakeAudio {
    fn default() -> Self {
        Self {
            output: Cell::new(Some(OutputId(1))),
            uid: Cell::new("original"),
            controls: vec![(VolumeControl::Main, Fraction::HALF)],
            channels: Vec::new(),
            muted: Some(false),
            refuse_writes: false,
            display_name: None,
            refuse_mute: false,
            reject_channel: None,
            round_below: None,
            swap_on_readback: false,
            change_uid_on_readback: false,
            change_uid_on_read: Cell::new(false),
            writes: Vec::new(),
            waits: Cell::new(0),
        }
    }
}

impl AudioOutput for FakeAudio {
    fn display_audio_name(&self) -> Option<String> {
        self.display_name.clone()
    }

    fn default_output(&self) -> Option<OutputId> {
        self.output.get()
    }

    fn output_uid(&self, _: OutputId) -> Option<String> {
        Some(self.uid.get().into())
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
        if self.reject_channel == Some(control) {
            return false;
        }
        if let Some((_, stored)) = self.controls.iter_mut().find(|row| row.0 == control)
            && self.round_below.is_none_or(|floor| level >= floor)
        {
            *stored = level;
        }
        true
    }

    fn muted(&self, _: OutputId) -> Option<bool> {
        if self.change_uid_on_read.replace(false) {
            self.uid.set("reconnected");
        }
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
        if self.change_uid_on_readback {
            self.uid.set("replacement");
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
fn a_reused_output_id_cancels_the_step_when_its_uid_changes() {
    let mut levels = AudioLevels::default();
    let mut audio = FakeAudio {
        muted: Some(true),
        change_uid_on_readback: true,
        ..FakeAudio::default()
    };
    assert_eq!(
        levels.run(
            AudioAction::Step(Direction::Up, Step::Normal),
            &mut audio,
            || false
        ),
        Err(AudioError::Cancelled)
    );
    assert_eq!(audio.output.get(), Some(OutputId(1)));
    assert_eq!(audio.uid.get(), "replacement");
    assert_eq!(audio.writes.len(), 1);
    assert_eq!(audio.waits.get(), 1);
    assert_eq!(audio.muted, Some(true), "never unmute the replacement");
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
fn audio_observation_ignores_a_reused_output_id() {
    let mut levels = AudioLevels::default();
    let mut audio = FakeAudio::default();
    assert_eq!(levels.observe(&audio, Switch::On), None);

    audio.uid.set("replacement");
    audio.controls[0].1 = fraction(0.25);
    assert_eq!(levels.observe(&audio, Switch::On), None);

    audio.controls[0].1 = fraction(0.75);
    assert_eq!(levels.observe(&audio, Switch::On), Some(sound(0.75, false)));

    audio.change_uid_on_read.set(true);
    assert_eq!(AudioLevels::read(&audio), None);
}

#[test]
fn level_feedback_replaces_previous_kind_refreshes_dwell_and_masks_mute() {
    let mut island = LevelPresentation::default();
    let brightness = Level::Brightness {
        level: BrightnessLevel::new(0.125, BrightnessControl::Software, Switch::On),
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

// Ported from Tinycast, Tests/VolumeTests.swift, fa0347111, AGPL-3.0-or-later.
#[test]
fn launcher_volume_uses_five_percent_steps_from_the_nearest_line() {
    let step = |at, direction| launcher_volume_step(Fraction::new(at).unwrap(), direction);
    assert_eq!(step(0.37, Direction::Up).percent(), 40);
    assert_eq!(step(0.37, Direction::Down).percent(), 30);
    assert_eq!(step(0.021, Direction::Up).percent(), 5);
    assert_eq!(step(0.0, Direction::Down), Fraction::ZERO);
    assert_eq!(step(1.0, Direction::Up), Fraction::FULL);
    for percent in (0..=100).step_by(5) {
        let volume = f32::from(percent) / 100.0;
        assert_eq!(
            step(volume, Direction::Up).percent(),
            (percent + 5).min(100)
        );
        assert_eq!(
            step(volume, Direction::Down).percent(),
            percent.saturating_sub(5)
        );
    }
}

#[test]
fn the_blocked_launch_returns_the_latest_eligible_transport_key_once() {
    let players = Players::default();
    let mut music = live_music_block();
    music.observe(event(Key::PlayPause, KeyPhase::Down), &players);
    music.observe(event(Key::Next, KeyPhase::Down), &players);
    music.observe(event(Key::PlayPause, KeyPhase::Repeat), &players);
    assert_eq!(music.claim_launch(player(1), seconds(100)), Some(Key::Next));
    assert_eq!(music.claim_launch(player(1), seconds(100)), None);
    assert_eq!(music.claim_launch(player(2), seconds(100)), None);

    music.observe(event(Key::PlayPause, KeyPhase::Down), &players);
    music.configure(Switch::Off, TapAvailability::Live);
    assert_eq!(music.claim_launch(player(3), seconds(100)), None);
}

#[test]
fn absolute_stereo_volume_rejects_partial_writes_and_preserves_balance() {
    use VolumeControl::Channel;
    let original = vec![(Channel(1), fraction(0.3)), (Channel(2), fraction(0.7))];
    let mut audio = FakeAudio {
        controls: original.clone(),
        channels: vec![1, 2],
        reject_channel: Some(Channel(2)),
        ..FakeAudio::default()
    };
    let mut levels = AudioLevels::default();
    let action = AudioAction::SetVolume(fraction(0.8));
    assert_eq!(
        levels.run(action, &mut audio, || false),
        Err(AudioError::Unavailable)
    );
    assert_eq!(audio.controls, original);
    audio.reject_channel = None;
    assert_eq!(
        levels.run(AudioAction::SetVolume(Fraction::HALF), &mut audio, || false),
        Ok(sound(0.5, false))
    );
    assert_eq!(
        audio.controls,
        [(Channel(1), Fraction::HALF), (Channel(2), Fraction::HALF)]
    );
}

#[test]
fn explicit_volume_uses_stereo_channels_without_preferred_properties() {
    let mut audio = FakeAudio {
        controls: vec![
            (VolumeControl::Channel(1), Fraction::HALF),
            (VolumeControl::Channel(2), Fraction::HALF),
        ],
        ..FakeAudio::default()
    };
    let mut levels = AudioLevels::default();
    assert_eq!(
        levels.run(AudioAction::SetVolume(fraction(0.8)), &mut audio, || false),
        Ok(sound(0.8, false))
    );
    assert_eq!(
        AudioLevels::read(&audio).unwrap().volume,
        Some(fraction(0.8))
    );
    assert_eq!(
        levels.run(
            AudioAction::Step(Direction::Down, Step::Normal),
            &mut audio,
            || false
        ),
        Err(AudioError::Unavailable)
    );
}

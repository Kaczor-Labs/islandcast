use std::{collections::HashMap, time::Duration};

use crate::Rect;

use super::*;

fn at(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

fn baseline() -> Gamma {
    Gamma {
        red: vec![0.0, 0.5, 1.0],
        green: vec![0.0, 0.4, 0.9],
        blue: vec![0.1, 0.5, 1.0],
    }
}

struct Monitor {
    screen: Screen,
    online: bool,
    awake: bool,
    system: Option<f64>,
    gamma: Gamma,
    accepts_gamma: bool,
    link: bool,
    accepts_ddc: bool,
    ignores_volume_write: bool,
    replies: bool,
    values: HashMap<u8, (u16, u16)>,
    jumps_on_unmute: Option<u16>,
}

impl Monitor {
    fn new(number: u32) -> Self {
        Self {
            screen: Screen {
                id: DisplayId {
                    number,
                    uuid: format!("DISPLAY-{number}"),
                },
                name: format!("Screen {number}"),
                bounds: Rect {
                    x: 100.0 * f64::from(number),
                    y: 0.0,
                    width: 100.0,
                    height: 100.0,
                },
                built_in: false,
            },
            online: true,
            awake: true,
            system: None,
            gamma: baseline(),
            accepts_gamma: true,
            link: false,
            accepts_ddc: true,
            ignores_volume_write: false,
            replies: true,
            values: HashMap::new(),
            jumps_on_unmute: None,
        }
    }

    fn ddc(number: u32, current: u16, maximum: u16) -> Self {
        let mut monitor = Self::new(number);
        monitor.link = true;
        monitor
            .values
            .insert(Vcp::Luminance as u8, (current, maximum));
        monitor
    }

    fn speakers(number: u32) -> Self {
        let mut monitor = Self::ddc(number, 50, 100);
        monitor.values.insert(Vcp::Volume as u8, (50, 100));
        monitor.values.insert(Vcp::Mute as u8, (2, 2));
        monitor
    }
}

#[derive(Default)]
struct Rack {
    monitors: Vec<Monitor>,
    requests: usize,
    discoveries: usize,
    writes: Vec<(String, Vec<u8>)>,
    last: Option<(String, u8)>,
}

impl Rack {
    fn new(monitors: Vec<Monitor>) -> Self {
        Self {
            monitors,
            ..Self::default()
        }
    }

    fn screens(&self) -> Vec<Screen> {
        self.monitors
            .iter()
            .filter(|monitor| monitor.online && monitor.awake)
            .map(|monitor| monitor.screen.clone())
            .collect()
    }

    fn id(&self, index: usize) -> DisplayId {
        self.monitors[index].screen.id.clone()
    }

    fn refresh(&mut self, state: &mut Brightness, now: Duration) {
        state.refresh(self.screens(), now, self);
    }
}

impl Ddc for Rack {
    fn invalidate(&mut self) {}

    fn discover(&mut self) {
        self.discoveries += 1;
    }

    fn has_link(&self, uuid: &str) -> bool {
        self.monitors
            .iter()
            .any(|monitor| monitor.link && monitor.online && monitor.screen.id.uuid == uuid)
    }

    fn send(&mut self, uuid: &str, packet: &[u8]) -> bool {
        let Some(monitor) = self.monitors.iter_mut().find(|monitor| {
            monitor.screen.id.uuid == uuid && monitor.online && monitor.link && monitor.accepts_ddc
        }) else {
            return false;
        };
        match packet {
            [0x82, 1, code, _] => {
                self.last = Some((uuid.to_owned(), *code));
                self.requests += 1;
            }
            [0x84, 3, code, high, low, _] => {
                let value = u16::from_be_bytes([*high, *low]);
                if !(monitor.ignores_volume_write && *code == Vcp::Volume as u8)
                    && let Some((current, _)) = monitor.values.get_mut(code)
                {
                    *current = value;
                }
                if *code == Vcp::Mute as u8
                    && value == 2
                    && let Some(loud) = monitor.jumps_on_unmute
                {
                    monitor.values.get_mut(&(Vcp::Volume as u8)).unwrap().0 = loud;
                }
                self.writes.push((uuid.to_owned(), packet.to_vec()));
            }
            _ => return false,
        }
        true
    }

    fn receive(&mut self, uuid: &str) -> Option<[u8; DDC_REPLY_LENGTH]> {
        let (target, code) = self.last.take()?;
        let monitor = self
            .monitors
            .iter()
            .find(|monitor| monitor.replies && monitor.screen.id.uuid == uuid && target == uuid)?;
        let &(current, maximum) = monitor.values.get(&code)?;
        let [max_high, max_low] = maximum.to_be_bytes();
        let [high, low] = current.to_be_bytes();
        let mut packet = [0x6e, 0x88, 2, 0, code, 0, max_high, max_low, high, low, 0];
        packet[10] = packet[..10].iter().fold(0x50, |sum, byte| sum ^ byte);
        Some(packet)
    }
}

impl DisplayHardware for Rack {
    fn online_displays(&self) -> Option<Vec<DisplayId>> {
        Some(
            self.monitors
                .iter()
                .filter(|monitor| monitor.online)
                .map(|monitor| monitor.screen.id.clone())
                .collect(),
        )
    }

    fn available(&self, id: &DisplayId) -> bool {
        self.monitors
            .iter()
            .any(|monitor| monitor.online && monitor.awake && monitor.screen.id == *id)
    }

    fn read_system(&self, id: &DisplayId) -> Option<f64> {
        self.monitors
            .iter()
            .find(|monitor| monitor.screen.id == *id)?
            .system
    }

    fn write_system(&mut self, id: &DisplayId, level: f64) -> bool {
        let Some(monitor) = self
            .monitors
            .iter_mut()
            .find(|monitor| monitor.screen.id == *id && monitor.system.is_some())
        else {
            return false;
        };
        monitor.system = Some(level);
        true
    }

    fn read_gamma(&self, id: &DisplayId) -> Option<Gamma> {
        Some(
            self.monitors
                .iter()
                .find(|monitor| monitor.screen.id == *id)?
                .gamma
                .clone(),
        )
    }

    fn write_gamma(&mut self, id: &DisplayId, gamma: &Gamma) -> bool {
        let Some(monitor) = self
            .monitors
            .iter_mut()
            .find(|monitor| monitor.screen.id == *id && monitor.accepts_gamma)
        else {
            return false;
        };
        monitor.gamma = gamma.clone();
        true
    }
}

fn set(state: &mut Brightness, rack: &mut Rack, index: usize, level: f64) {
    let write = state
        .request_slider(&rack.id(index), level)
        .unwrap()
        .unwrap();
    assert!(state.apply_slider(write, rack).is_none());
    assert!(!state.rows().unwrap()[index].failed());
}

#[test]
fn combined_range_preserves_the_hardware_transition_and_the_signal_floor() {
    let level = |value| BrightnessLevel::new(value, BrightnessControl::System, Switch::On);
    assert_eq!(level(-1.0).value(), -0.25);
    assert_eq!(level(-0.25).picture(), 0.05);
    assert_eq!(level(-0.125).fraction().percent(), 10);
    assert_eq!(level(0.0).fraction().percent(), 20);
    assert_eq!(level(0.03125).fraction().percent(), 23);
    assert_eq!(level(1.0).picture(), 1.0);
    assert_eq!(level(2.0).fraction().percent(), 100);
}

#[test]
fn mccs_packets_reject_wrong_control_checksum_and_range() {
    assert_eq!(ddc_chip(Some("AppleDCPMCDP29XX")), 0xb7);
    assert_eq!(ddc_chip(None), 0x37);
    assert_eq!(ddc_request(Vcp::Luminance), [0x82, 1, 0x10, 0xac]);
    assert_eq!(ddc_write(Vcp::Luminance, 50), [0x84, 3, 0x10, 0, 50, 0x9a]);
    let mut rack = Rack::new(vec![Monitor::ddc(1, 40, 100)]);
    let id = rack.id(0);
    rack.send(&id.uuid, &ddc_request(Vcp::Luminance));
    let mut reply = rack.receive(&id.uuid).unwrap();
    assert_eq!(ddc_reply(&reply, Vcp::Luminance), Some((40, 100)));
    assert_eq!(ddc_reply(&reply, Vcp::Volume), None);
    reply[9] = 41;
    assert_eq!(ddc_reply(&reply, Vcp::Luminance), None);
    reply[9] = 101;
    reply[10] = reply[..10].iter().fold(0x50, |sum, byte| sum ^ byte);
    assert_eq!(ddc_reply(&reply, Vcp::Luminance), None);
}

#[test]
fn route_order_and_gamma_restore_are_per_display() {
    let mut builtin = Monitor::ddc(1, 80, 100);
    builtin.screen.built_in = true;
    builtin.system = Some(0.5);
    let mut rack = Rack::new(vec![builtin, Monitor::ddc(2, 40, 100), Monitor::new(3)]);
    let mut state = Brightness::default();
    assert!(state.rows().is_none());
    rack.refresh(&mut state, Duration::ZERO);
    let routes: Vec<_> = state
        .rows()
        .unwrap()
        .iter()
        .map(|row| row.control)
        .collect();
    assert_eq!(
        routes,
        [
            BrightnessControl::System,
            BrightnessControl::Ddc,
            BrightnessControl::Software
        ]
    );
    assert_eq!(rack.requests, 1);
    assert_eq!(state.target_at(100.0, 10.0), Some(&rack.id(0)));

    set(&mut state, &mut rack, 0, -0.25);
    set(&mut state, &mut rack, 2, 0.5);
    assert_eq!(rack.monitors[0].system, Some(0.0));
    assert_eq!(rack.monitors[0].gamma, baseline().scaled(0.05));
    let external = rack.monitors[2].gamma.clone();
    set(&mut state, &mut rack, 0, 0.25);
    assert_eq!(rack.monitors[0].gamma, baseline());
    assert_eq!(rack.monitors[2].gamma, external);
    let id = rack.id(0);
    assert!(matches!(
        state.request_slider(&id, f64::NAN),
        Err(BrightnessError::InvalidLevel)
    ));
    let feedback = state
        .step(&id, Direction::Down, Step::Fine, &mut rack)
        .unwrap();
    assert_eq!(
        feedback,
        Level::Brightness {
            level: BrightnessLevel::new(0.25 - 1.0 / 64.0, BrightnessControl::System, Switch::On)
        }
    );
    assert!(state.restore_all(&mut rack));
    assert_eq!(rack.monitors[2].gamma, baseline());
}

#[test]
fn write_only_links_keep_the_reported_scale_and_retry_only_after_a_reply() {
    let mut rack = Rack::new(vec![
        Monitor::ddc(1, 51, 255),
        Monitor::ddc(2, 0, 100),
        Monitor::ddc(3, 0, 100),
    ]);
    let mut state = Brightness::default();
    rack.monitors[1].replies = false;
    rack.monitors[2].accepts_ddc = false;
    rack.refresh(&mut state, at(0));
    assert_eq!(state.rows().unwrap()[0].level().value(), 0.2);
    assert_eq!(
        state.rows().unwrap()[1].control,
        BrightnessControl::WriteOnlyDdc
    );
    assert_eq!(
        state.rows().unwrap()[2].control,
        BrightnessControl::Software
    );
    assert_eq!(state.next_deadline(), None);

    rack.monitors[0].replies = false;
    rack.refresh(&mut state, at(1));
    assert_eq!(state.next_deadline(), Some(at(3)));
    let requests = rack.requests;
    rack.refresh(&mut state, at(2));
    assert_eq!(rack.requests, requests);
    set(&mut state, &mut rack, 0, 0.5);
    assert_eq!(
        rack.writes.last().unwrap().1,
        ddc_write(Vcp::Luminance, 128)
    );
    rack.monitors[0].replies = true;
    state.recover(at(3), None, &mut rack);
    assert_eq!(rack.requests, requests);
    assert_eq!(state.next_deadline(), Some(at(8)));
    state.recover(at(8), None, &mut rack);
    assert_eq!(state.rows().unwrap()[0].control, BrightnessControl::Ddc);
    assert_eq!(state.next_deadline(), None);

    assert!(state.restore_all(&mut rack));
    rack.monitors[0].replies = false;
    rack.refresh(&mut state, at(9));
    set(&mut state, &mut rack, 0, 0.2);
    assert_eq!(rack.writes.last().unwrap().1, ddc_write(Vcp::Luminance, 51));
}

#[test]
fn refused_restore_is_retried_and_external_gamma_changes_are_respected() {
    let mut panel = Monitor::new(1);
    panel.system = Some(0.5);
    let mut rack = Rack::new(vec![panel, Monitor::new(2)]);
    let mut state = Brightness::default();
    rack.refresh(&mut state, at(0));
    set(&mut state, &mut rack, 0, -0.25);
    set(&mut state, &mut rack, 1, 0.5);
    rack.monitors[0].accepts_gamma = false;
    let profile = baseline().scaled(0.7);
    rack.monitors[1].gamma = profile.clone();
    state.set_switches(Switch::On, Switch::Off, at(0), &mut rack);
    assert_eq!(state.rows().unwrap()[0].level().value(), 0.0);
    assert_eq!(state.rows().unwrap()[1].level().value(), 1.0);
    assert!(!state.rows().unwrap()[1].slider_enabled());
    assert_eq!(rack.monitors[1].gamma, profile);
    rack.monitors[0].accepts_gamma = true;
    state.recover(at(2), None, &mut rack);
    assert_eq!(rack.monitors[0].gamma, baseline());
    assert_eq!(state.next_deadline(), None);
}

#[test]
fn wake_drops_extra_hardware_dimming_and_restores_software_from_original_baseline() {
    let mut builtin = Monitor::new(1);
    builtin.system = Some(0.5);
    let mut rack = Rack::new(vec![builtin, Monitor::new(2), Monitor::new(3)]);
    let mut state = Brightness::default();
    rack.refresh(&mut state, at(0));
    set(&mut state, &mut rack, 0, -0.25);
    set(&mut state, &mut rack, 1, 0.4);
    set(&mut state, &mut rack, 2, 0.4);
    rack.monitors[2].accepts_gamma = false;
    state.sleep(at(0), &mut rack);
    assert_eq!(rack.monitors[0].gamma, baseline());
    assert_eq!(rack.monitors[1].gamma, baseline());
    let profile = baseline().scaled(0.9);
    rack.monitors[1].gamma = profile.clone();
    rack.monitors[2].gamma = profile.clone();
    rack.monitors[2].accepts_gamma = true;
    state.schedule_refresh(at(1), true);
    state.schedule_refresh(at(2), false);
    assert_eq!(state.next_deadline(), Some(at(4)));
    state.recover(at(2), None, &mut rack);
    assert_eq!(rack.monitors[2].gamma, profile);
    assert_eq!(state.next_deadline(), Some(at(4)));
    state.recover(at(4), Some(rack.screens()), &mut rack);
    let dim = BrightnessLevel::new(0.4, BrightnessControl::Software, Switch::On).picture();
    assert_eq!(rack.monitors[0].gamma, baseline());
    assert_eq!(state.rows().unwrap()[0].level().value(), 0.0);
    assert_eq!(rack.monitors[1].gamma, profile.scaled(dim));
    assert_eq!(rack.monitors[2].gamma, baseline().scaled(dim));
}

#[test]
fn disconnected_gamma_debt_survives_switch_off_until_the_display_returns() {
    let mut rack = Rack::new(vec![Monitor::new(1), Monitor::new(2)]);
    let mut state = Brightness::default();
    rack.refresh(&mut state, at(0));
    set(&mut state, &mut rack, 0, 0.0);
    set(&mut state, &mut rack, 1, 0.5);
    rack.monitors[0].online = false;
    rack.monitors[1].accepts_gamma = false;
    state.set_switches(Switch::Off, Switch::On, at(1), &mut rack);
    assert!(state.has_restore_debt());
    rack.monitors[0].online = true;
    rack.monitors[1].accepts_gamma = true;
    state.schedule_refresh(at(2), false);
    state.recover(at(3), None, &mut rack);
    assert!(!state.has_restore_debt());
    assert!(
        rack.monitors
            .iter()
            .all(|monitor| monitor.gamma == baseline())
    );
}

#[test]
fn speaker_fallback_targets_ambiguity_and_restores_the_saved_level_on_reconnect() {
    let mut rack = Rack::new(vec![Monitor::speakers(1), Monitor::speakers(2)]);
    let mut speakers = DisplaySpeakers::default();
    let up = AudioAction::Step(Direction::Up, Step::Normal);
    let id = rack.id(0).uuid;
    let screens = rack.screens();
    assert!(speakers.apply(up, "HDMI", &screens, &mut rack).is_none());
    let change = speakers
        .apply(up, " screen 1 ", &screens, &mut rack)
        .unwrap();
    assert_eq!(change.level.volume.percent(), 56);
    let change = speakers
        .apply(AudioAction::MediaMute, "Screen 1", &screens, &mut rack)
        .unwrap();
    assert!(change.level.muted);
    assert_eq!(rack.monitors[1].values[&(Vcp::Volume as u8)].0, 50);
    speakers.displays_changed(at(0), [id.clone()].into());
    speakers.displays_changed(at(1), [].into());
    rack.monitors[0].values.insert(Vcp::Volume as u8, (90, 200));
    rack.monitors[0].values.insert(Vcp::Mute as u8, (2, 2));
    speakers.displays_changed(at(2), [id].into());
    speakers.recover(at(4), &mut rack);
    assert_eq!(rack.monitors[0].values[&(Vcp::Volume as u8)].0, 90);
    speakers.recover(at(5), &mut rack);
    assert_eq!(rack.monitors[0].values[&(Vcp::Volume as u8)].0, 112);
    assert_eq!(rack.monitors[0].values[&(Vcp::Mute as u8)].0, 1);
}

#[test]
fn latched_zero_unmute_confirms_landing_and_mutes_a_monitor_that_jumps_to_loudness() {
    let mut rack = Rack::new(vec![Monitor::speakers(1)]);
    rack.monitors[0].values.insert(Vcp::Volume as u8, (0, 100));
    rack.monitors[0].values.insert(Vcp::Mute as u8, (0, 2));
    let mut speakers = DisplaySpeakers::default();
    let up = AudioAction::Step(Direction::Up, Step::Normal);
    let screens = rack.screens();
    assert_eq!(
        speakers
            .apply(up, "Screen 1", &screens, &mut rack)
            .unwrap()
            .level
            .volume
            .percent(),
        6
    );

    rack.monitors[0].values.insert(Vcp::Volume as u8, (0, 100));
    rack.monitors[0].values.insert(Vcp::Mute as u8, (0, 2));
    rack.monitors[0].jumps_on_unmute = Some(80);
    assert!(
        speakers
            .apply(up, "Screen 1", &screens, &mut rack)
            .is_none()
    );
    assert_eq!(rack.monitors[0].values[&(Vcp::Mute as u8)].0, 1);
}

#[test]
fn silent_speaker_is_skipped_until_display_change_and_a_known_speaker_recovers() {
    let mut rack = Rack::new(vec![Monitor::speakers(1)]);
    let mut speakers = DisplaySpeakers::default();
    let screens = rack.screens();
    let up = AudioAction::Step(Direction::Up, Step::Normal);
    rack.monitors[0].replies = false;
    assert!(
        speakers
            .apply(up, "Screen 1", &screens, &mut rack)
            .is_none()
    );
    assert_eq!(rack.requests, 3);
    assert!(
        speakers
            .apply(up, "Screen 1", &screens, &mut rack)
            .is_none()
    );
    assert_eq!(rack.requests, 3);
    speakers.displays_changed(at(1), [rack.id(0).uuid].into());
    rack.monitors[0].replies = true;
    assert!(
        speakers
            .apply(up, "Screen 1", &screens, &mut rack)
            .is_some()
    );
    rack.monitors[0].replies = false;
    assert!(
        speakers
            .apply(up, "Screen 1", &screens, &mut rack)
            .is_none()
    );
    rack.monitors[0].replies = true;
    assert!(
        speakers
            .apply(up, "Screen 1", &screens, &mut rack)
            .is_some()
    );
}

#[test]
fn uncontended_quit_restores_before_return_and_refuses_new_work() {
    let worker = DisplayWorker::new(Rack::new(vec![Monitor::new(1)]));
    worker
        .transact(|brightness, rack| {
            rack.refresh(brightness, at(0));
            set(brightness, rack, 0, 0.3);
        })
        .unwrap();
    worker.restore_before_exit();
    worker.inspect_hardware(|rack| assert_eq!(rack.monitors[0].gamma, baseline()));
    assert_eq!(worker.transact(|_, _| unreachable!()), None::<()>);
}

#[test]
fn transaction_restores_on_exit_after_contended_quit_without_waiting_in_the_test() {
    let worker = DisplayWorker::new(Rack::new(vec![Monitor::new(1)]));
    let finished = worker.transact(|brightness, rack| {
        rack.refresh(brightness, at(0));
        worker.close(|| false);
        set(brightness, rack, 0, 0.3);
        assert_ne!(rack.monitors[0].gamma, baseline());
    });
    assert_eq!(finished, None);
    worker.inspect_hardware(|rack| assert_eq!(rack.monitors[0].gamma, baseline()));
    assert_eq!(worker.transact(|_, _| unreachable!()), None::<()>);
}

#[test]
fn ddc_key_reads_current_monitor_level_before_stepping_and_refuses_stale_read() {
    let mut rack = Rack::new(vec![Monitor::ddc(1, 50, 100)]);
    let mut state = Brightness::default();
    let id = rack.id(0);
    rack.refresh(&mut state, at(0));
    rack.monitors[0]
        .values
        .insert(Vcp::Luminance as u8, (80, 100));
    let result = state
        .step(&id, Direction::Up, Step::Normal, &mut rack)
        .unwrap();
    assert_eq!(
        result,
        Level::Brightness {
            level: BrightnessLevel::new(0.8125, BrightnessControl::Ddc, Switch::On)
        }
    );
    assert_eq!(rack.writes.last().unwrap().1, ddc_write(Vcp::Luminance, 81));
    rack.monitors[0].replies = false;
    rack.writes.clear();
    assert_eq!(
        state.step(&id, Direction::Up, Step::Normal, &mut rack),
        Err(BrightnessError::NotResponding)
    );
    assert!(rack.writes.is_empty());
}

#[test]
fn reconnect_drops_below_backlight_minimum_and_caps_software_darkness() {
    let mut rack = Rack::new(vec![Monitor::ddc(1, 50, 100), Monitor::new(2)]);
    let mut state = Brightness::default();
    rack.refresh(&mut state, at(0));
    set(&mut state, &mut rack, 0, -0.25);
    set(&mut state, &mut rack, 1, 0.0);
    for monitor in &mut rack.monitors {
        monitor.online = false;
    }
    rack.refresh(&mut state, at(1));
    for monitor in &mut rack.monitors {
        monitor.online = true;
    }
    rack.refresh(&mut state, at(2));
    assert_eq!(state.rows().unwrap()[0].level().value(), 0.0);
    assert_eq!(rack.monitors[0].gamma, baseline());
    assert_eq!(rack.monitors[1].gamma, baseline().scaled(0.25));
}

#[test]
fn queued_keys_use_current_pointer_display_and_the_coreaudio_failure_path() {
    use super::tests::FakeAudio;

    let mut rack = Rack::new(vec![Monitor::speakers(1)]);
    let mut brightness = Brightness::default();
    let mut speakers = DisplaySpeakers::default();
    let mut audio = AudioLevels::default();
    let mut output = FakeAudio::default();
    output.refuse_writes = true;
    output.display_name = Some("Screen 1".to_owned());
    let screens = rack.screens();
    rack.refresh(&mut brightness, at(0));
    let event = KeyEvent {
        key: Key::BrightnessDown,
        origin: KeyOrigin::Media,
        phase: KeyPhase::Down,
        modifiers: Modifiers::Unmodified,
        pointer: (0.0, 0.0),
        timestamp: at(1),
        replay: false,
    };
    let mut keys = MediaKeys::default();
    assert_eq!(keys.route(event, 1), Disposition::Consume);
    let queued = keys.next_press().unwrap();
    let state = KeyState {
        brightness: &mut brightness,
        audio: &mut audio,
        speakers: &mut speakers,
        screens: &screens,
    };
    assert_eq!(
        queued.apply(state, &mut rack, &mut output, || false),
        KeyFeedback::Replay(1)
    );

    let event = KeyEvent {
        key: Key::VolumeUp,
        ..event
    };
    assert_eq!(keys.route(event, 2), Disposition::Consume);
    let queued = keys.next_press().unwrap();
    let state = KeyState {
        brightness: &mut brightness,
        audio: &mut audio,
        speakers: &mut speakers,
        screens: &screens,
    };
    let KeyFeedback::Speaker(change) = queued.apply(state, &mut rack, &mut output, || false) else {
        panic!("CoreAudio failure did not reach the monitor speakers");
    };
    assert_eq!(change.uuid, rack.id(0).uuid);
    assert_eq!(change.level.volume.percent(), 56);
}

#[test]
fn pending_slider_keeps_the_latest_request_and_resets_to_confirmed_after_a_refusal() {
    let mut rack = Rack::new(vec![Monitor::new(1)]);
    let id = rack.id(0);
    let mut brightness = Brightness::default();
    rack.refresh(&mut brightness, at(0));
    let first = brightness.request_slider(&id, 0.25).unwrap().unwrap();
    assert!(brightness.request_slider(&id, 0.5).unwrap().is_none());
    assert!(brightness.request_slider(&id, 0.75).unwrap().is_none());
    assert_eq!(brightness.rows().unwrap()[0].level().value(), 0.75);
    let latest = brightness.apply_slider(first, &mut rack).unwrap();
    rack.monitors[0].accepts_gamma = false;
    assert!(brightness.apply_slider(latest, &mut rack).is_none());
    assert_eq!(brightness.rows().unwrap()[0].level().value(), 0.25);
    assert!(brightness.rows().unwrap()[0].failed());
    assert_eq!(
        rack.monitors[0].gamma,
        baseline().scaled(0.05 + 0.95 * 0.25)
    );
}

#[test]
fn missing_speaker_link_is_skipped_until_displays_change() {
    let mut rack = Rack::new(vec![Monitor::speakers(1)]);
    rack.monitors[0].link = false;
    let screens = rack.screens();
    let mut speakers = DisplaySpeakers::default();
    let up = AudioAction::Step(Direction::Up, Step::Normal);
    for _ in 0..2 {
        assert!(
            speakers
                .apply(up, "Screen 1", &screens, &mut rack)
                .is_none()
        );
    }
    assert_eq!(rack.discoveries, 1);
    speakers.displays_changed(at(1), [rack.id(0).uuid].into());
    rack.monitors[0].link = true;
    assert!(
        speakers
            .apply(up, "Screen 1", &screens, &mut rack)
            .is_some()
    );
}

#[test]
fn brightness_keys_use_current_display_bounds_and_pass_disabled_software_routes() {
    let mut rack = Rack::new(vec![Monitor::new(1), Monitor::new(2)]);
    rack.monitors[0].system = Some(0.5);
    rack.monitors[0].screen.bounds.x = 0.0;
    rack.monitors[1].screen.bounds.x = 1000.0;
    let mut brightness = Brightness::default();
    rack.refresh(&mut brightness, at(0));
    rack.monitors[0].screen.bounds.x = 1000.0;
    rack.monitors[1].screen.bounds.x = 0.0;
    let screens = rack.screens();
    let event = KeyEvent {
        key: Key::BrightnessDown,
        origin: KeyOrigin::Media,
        phase: KeyPhase::Down,
        modifiers: Modifiers::Unmodified,
        pointer: (1.0, 1.0),
        timestamp: at(1),
        replay: false,
    };
    let mut keys = MediaKeys::default();
    let mut audio = AudioLevels::default();
    let mut speakers = DisplaySpeakers::default();
    let mut output = super::tests::FakeAudio::default();
    let mut press = |brightness: &mut Brightness, rack: &mut Rack| {
        keys.route(
            KeyEvent {
                phase: KeyPhase::Up,
                ..event
            },
            (),
        );
        keys.route(event, ());
        keys.next_press().unwrap().apply(
            KeyState {
                brightness,
                audio: &mut audio,
                speakers: &mut speakers,
                screens: &screens,
            },
            rack,
            &mut output,
            || false,
        )
    };
    assert!(matches!(
        press(&mut brightness, &mut rack),
        KeyFeedback::Level(_)
    ));
    assert_eq!(rack.monitors[0].system, Some(0.5));
    assert_ne!(rack.monitors[1].gamma, baseline());
    brightness.set_switches(Switch::On, Switch::Off, at(1), &mut rack);
    assert_eq!(press(&mut brightness, &mut rack), KeyFeedback::Replay(()));
}

#[test]
fn brightness_retry_waits_through_sleep_and_wake_settle() {
    let mut rack = Rack::new(vec![Monitor::ddc(1, 50, 100)]);
    let mut state = Brightness::default();
    rack.refresh(&mut state, at(0));
    rack.monitors[0].replies = false;
    rack.refresh(&mut state, at(1));
    assert_eq!(state.next_deadline(), Some(at(3)));
    state.sleep(at(2), &mut rack);
    assert_eq!(state.next_deadline(), None);
    state.schedule_refresh(at(3), true);
    assert_eq!(state.next_deadline(), Some(at(6)));
    let requests = rack.requests;
    state.recover(at(3), None, &mut rack);
    assert_eq!(rack.requests, requests);
    rack.monitors[0].replies = true;
    state.recover(at(6), Some(rack.screens()), &mut rack);
    assert_eq!(state.rows().unwrap()[0].control, BrightnessControl::Ddc);
}

#[test]
fn ddc_ack_without_a_speaker_level_change_does_not_publish_success() {
    let mut rack = Rack::new(vec![Monitor::speakers(1)]);
    rack.monitors[0].ignores_volume_write = true;
    let screens = rack.screens();
    let mut speakers = DisplaySpeakers::default();
    let action = AudioAction::Step(Direction::Up, Step::Normal);
    assert!(
        speakers
            .apply(action, "Screen 1", &screens, &mut rack)
            .is_none()
    );
}

#[test]
fn reenabled_speakers_keep_saved_levels_and_start_without_a_restore_timer() {
    let mut rack = Rack::new(vec![Monitor::speakers(1)]);
    let screens = rack.screens();
    let uuid = rack.id(0).uuid;
    let now_online = || [uuid.clone()].into();
    let mut speakers = DisplaySpeakers::new(Default::default(), now_online());
    let action = AudioAction::Step(Direction::Up, Step::Normal);
    let saved = speakers
        .apply(action, "Screen 1", &screens, &mut rack)
        .unwrap();
    speakers.displays_changed(at(1), Default::default());
    speakers.displays_changed(at(2), now_online());
    assert_eq!(speakers.next_deadline(), Some(at(5)));
    speakers.reset_tracking(Default::default());
    speakers.reset_tracking(now_online());
    assert_eq!(speakers.next_deadline(), None);
    rack.monitors[0].values.insert(Vcp::Volume as u8, (10, 100));
    speakers.recover(at(5), &mut rack);
    assert_eq!(rack.monitors[0].values[&(Vcp::Volume as u8)].0, 10);
    speakers.displays_changed(at(6), Default::default());
    speakers.displays_changed(at(7), now_online());
    speakers.recover(at(10), &mut rack);
    assert_eq!(
        rack.monitors[0].values[&(Vcp::Volume as u8)].0,
        u16::from(saved.level.volume.percent())
    );
}

#[test]
fn cancelling_a_slider_drops_its_in_flight_and_queued_values() {
    let mut rack = Rack::new(vec![Monitor::new(1)]);
    let id = rack.id(0);
    let mut brightness = Brightness::default();
    rack.refresh(&mut brightness, at(0));
    let first = brightness.request_slider(&id, 0.25).unwrap().unwrap();
    assert!(brightness.request_slider(&id, 0.75).unwrap().is_none());
    assert!(
        brightness
            .apply_slider_while_active(first, &mut rack, &|| true)
            .is_none()
    );
    let row = &brightness.rows().unwrap()[0];
    assert_eq!(row.level().value(), 1.0);
    assert!(!row.failed());
    assert_eq!(rack.monitors[0].gamma, baseline());
    assert!(brightness.request_slider(&id, 0.5).unwrap().is_some());
}

#[test]
fn a_live_refresh_cancels_a_pending_ddc_retry() {
    let mut rack = Rack::new(vec![Monitor::ddc(1, 50, 100)]);
    let mut state = Brightness::default();
    rack.refresh(&mut state, at(0));
    rack.monitors[0].accepts_ddc = false;
    rack.refresh(&mut state, at(1));
    assert_eq!(state.next_deadline(), Some(at(3)));
    rack.monitors[0].accepts_ddc = true;
    rack.refresh(&mut state, at(2));
    assert_eq!(state.rows().unwrap()[0].control, BrightnessControl::Ddc);
    assert_eq!(state.next_deadline(), None);
    let requests = rack.requests;
    state.recover(at(3), None, &mut rack);
    assert_eq!(rack.requests, requests);
}

#[test]
fn disabling_brightness_restores_its_gamma_immediately() {
    let mut rack = Rack::new(vec![Monitor::new(1)]);
    let mut brightness = Brightness::default();
    brightness.set_switches(Switch::On, Switch::On, at(0), &mut rack);
    rack.refresh(&mut brightness, at(0));
    set(&mut brightness, &mut rack, 0, 0.3);
    assert_ne!(rack.monitors[0].gamma, baseline());

    brightness.set_switches(Switch::Off, Switch::On, at(1), &mut rack);
    assert_eq!(rack.monitors[0].gamma, baseline());
    assert!(!brightness.has_restore_debt());
}

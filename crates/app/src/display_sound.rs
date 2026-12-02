// Ported from Tinycast, DisplaySoundModule.swift, DisplaySoundRecovery.swift and
// IslandPresenter.swift, fa0347111, AGPL-3.0-or-later.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use async_channel::{Receiver, Sender, bounded, unbounded};
use gpui_kit::{App, AppContext, AsyncApp, Entity, Task, Window, div, prelude::*, px};
use islandcast_core::{
    Rect,
    display_sound::{
        AudioAction, AudioError, AudioLevels, BrightnessKeys, DisplayId, DisplaySpeakers,
        Disposition, Fraction, Key, KeyAction, KeyFeedback, KeyState, LastPlayer, Level,
        LevelPresentation, MediaKeys, MusicApplications, MusicBlock, MusicLaunch, Preferences,
        Press, Screen, Switch, TapAvailability, Toggle,
    },
    island::PILL_HEIGHT,
};
use islandcast_mac::{
    Panel,
    display_sound::{
        AudioChanges, CoreAudio, KeyTap, MacDisplays, MusicEvent, ReplayKey, ResumeError,
        SpotifyProcess, TapEvent, TapMode, WorkspaceEvent, WorkspaceEvents, WorkspaceMusic,
        accessibility, function_keys_adjust_brightness, online_external_displays,
        open_accessibility_settings, open_automation_settings, replay_key, screens, uptime,
    },
};
use islandcast_ui::{
    display_sound::{
        Feedback, Indicator, MessageTone, MusicNotice, NOTICE_WIDTH, OpenAutomationSettings,
    },
    settings::display_sound::{Change, Controls, DisplayRow, Options},
    theme,
};

use crate::{data_folder, images, panel_options};

mod shortcuts;

enum Request {
    Initialize,
    RecheckTap,
    Display(WorkspaceEvent),
    AudioChanged,
    MusicFailed,
    PlayerPlaying(LastPlayer),
    MusicStopped(Key),
    ResumeFailed(MusicNotice),
    Keys,
    TapLost,
    Toggle(Toggle, Switch),
    Slider(DisplayId),
    Recover(Duration),
    Audio(AudioAction, Sender<Result<Level, AudioError>>),
    ReadVolume(Sender<Option<Fraction>>),
}

#[derive(Clone, Copy)]
struct RoutedKey {
    replay: ReplayKey,
    generation: u64,
}

#[derive(Default)]
struct Cancellation {
    brightness: AtomicU64,
    volume: AtomicU64,
}

#[derive(Default)]
struct Input {
    keys: RefCell<MediaKeys<RoutedKey>>,
    music: Arc<Mutex<MusicBlock>>,
    key_wake: Cell<bool>,
    audio_wake: Arc<AtomicBool>,
    cancellation: Arc<Cancellation>,
    sliders: RefCell<HashMap<DisplayId, f64>>,
}

impl Input {
    fn configure_music(&self, enabled: Switch, availability: TapAvailability) {
        self.music
            .lock()
            .expect("music launch policy lock poisoned")
            .configure(enabled, availability);
    }

    fn reset_tap(&self) {
        self.cancellation.brightness.fetch_add(1, Ordering::AcqRel);
        self.cancellation.volume.fetch_add(1, Ordering::AcqRel);
        self.keys.borrow_mut().reset();
        self.configure_music(Switch::Off, TapAvailability::Unavailable);
    }
}

#[derive(Debug)]
struct Audio {
    levels: AudioLevels,
    speakers: DisplaySpeakers,
}

struct Runtime {
    prefs: Option<Rc<Preferences>>,
    options: Options,
    controls: Entity<Controls>,
    feedback: Entity<Feedback>,
    input: Rc<Input>,
    displays: Arc<MacDisplays>,
    audio: Arc<Mutex<Audio>>,
    key_tap: Option<(TapMode, KeyTap)>,
    audio_changes: Option<AudioChanges>,
    music_watch: Option<WorkspaceEvents>,
    last_player: Option<LastPlayer>,
    resume: Option<Task<()>>,
    _display_watch: WorkspaceEvents,
    sender: Sender<Request>,
    recovery: Option<(Duration, Task<()>)>,
    level: Rc<RefCell<LevelPresentation>>,
    expiry: Option<Task<()>>,
    notice_expiry: Option<Task<()>>,
}

pub(crate) struct Feature {
    pub(crate) controls: Entity<Controls>,
    pub(crate) feedback: Entity<Feedback>,
    bindings: shortcuts::Bindings,
    presentation: Cell<(Option<f32>, bool)>,
    message_expiry: RefCell<Option<Task<()>>>,
    band: Option<Panel>,
    sender: Sender<Request>,
}

impl Feature {
    pub(crate) fn start(cx: &mut App) -> Self {
        let prefs = data_folder().and_then(|path| match Preferences::open(&path) {
            Ok(prefs) => Some(Rc::new(prefs)),
            Err(error) => {
                eprintln!("{error}");
                None
            }
        });
        let mut options = Options::default();
        for toggle in Toggle::ALL {
            if let Some(prefs) = &prefs {
                match prefs.read(toggle) {
                    Ok(value) => options.set(toggle, value),
                    Err(error) => eprintln!("{error}"),
                }
            }
        }
        let speaker_levels = prefs
            .as_ref()
            .and_then(|prefs| match prefs.speaker_levels() {
                Ok(levels) => Some(levels),
                Err(error) => {
                    eprintln!("{error}");
                    None
                }
            })
            .unwrap_or_default();

        let last_player = prefs.as_ref().and_then(|prefs| match prefs.last_player() {
            Ok(player) => player,
            Err(error) => {
                eprintln!("{error}");
                None
            }
        });
        let controls = cx.new(|_| Controls::new(options.clone(), None));
        let feedback = cx.new(|_| Feedback::default());
        cx.subscribe(&feedback, |_, _: &OpenAutomationSettings, cx| {
            cx.spawn(async move |_| open_automation_settings()).detach();
        })
        .detach();
        let band = {
            let feedback = feedback.clone();
            let window = cx.open_window(
                panel_options(f64::from(NOTICE_WIDTH), PILL_HEIGHT),
                move |_, cx| {
                    let indicator = cx.new(|_| Indicator::new(feedback, images()));
                    cx.new(|_| Report(indicator))
                },
            );
            match window {
                Ok(window) => match window.update(cx, |_, window, _| Panel::adopt_level(window)) {
                    Ok(Some(panel)) => Some(panel),
                    _ => {
                        let _ = window.update(cx, |_, window, _| window.remove_window());
                        eprintln!("Islandcast could not adopt its display and sound report window");
                        None
                    }
                },
                Err(error) => {
                    eprintln!(
                        "Islandcast could not open its display and sound report window: {error}"
                    );
                    None
                }
            }
        };

        let (sender, receiver) = unbounded();
        let input = Rc::new(Input::default());
        cx.subscribe(&controls, {
            let (sender, input) = (sender.clone(), input.clone());
            move |_, change: &Change, _| match change {
                Change::Toggle(toggle, enabled) => {
                    match toggle {
                        Toggle::DisplayBrightness | Toggle::ExtraDimming => {
                            input.cancellation.brightness.fetch_add(1, Ordering::AcqRel);
                        }
                        Toggle::VolumeInIsland => {
                            input.cancellation.volume.fetch_add(1, Ordering::AcqRel);
                        }
                        Toggle::StopMusicOpening if !enabled.enabled() => {
                            input.configure_music(Switch::Off, TapAvailability::Unavailable);
                        }
                        Toggle::StopMusicOpening | Toggle::ResumeLastPlayer => {}
                    }
                    if *toggle == Toggle::DisplayBrightness && !enabled.enabled() {
                        input.sliders.borrow_mut().clear();
                    }
                    let _ = sender.try_send(Request::Toggle(*toggle, *enabled));
                }
                Change::Brightness(id, value) => {
                    let mut sliders = input.sliders.borrow_mut();
                    if sliders.insert(id.clone(), *value).is_none() {
                        let _ = sender.try_send(Request::Slider(id.clone()));
                    }
                }
                Change::OpenAccessibility => {
                    open_accessibility_settings();
                }
                Change::RefreshPermissions => {
                    let _ = sender.try_send(Request::RecheckTap);
                }
            }
        })
        .detach();

        let display_watch = WorkspaceEvents::watch_displays({
            let (sender, cancellation) = (sender.clone(), input.cancellation.clone());
            move |event| {
                if event == WorkspaceEvent::DisplaysSleeping {
                    cancellation.brightness.fetch_add(1, Ordering::AcqRel);
                    cancellation.volume.fetch_add(1, Ordering::AcqRel);
                }
                let _ = sender.try_send(Request::Display(event));
            }
        });
        let displays = Arc::new(MacDisplays::default());
        cx.on_app_quit({
            let displays = displays.clone();
            let sender = sender.clone();
            move |_| {
                sender.close();
                displays.restore_before_exit();
                async {}
            }
        })
        .detach();

        let bindings = shortcuts::Bindings::new(prefs.clone(), cx);
        let runtime = Runtime {
            prefs,
            options,
            controls: controls.clone(),
            feedback: feedback.clone(),
            input,
            displays,
            audio: Arc::new(Mutex::new(Audio {
                levels: AudioLevels::default(),
                speakers: DisplaySpeakers::new(
                    speaker_levels,
                    online_external_displays().unwrap_or_default(),
                ),
            })),
            key_tap: None,
            audio_changes: None,
            music_watch: None,
            last_player,
            resume: None,
            _display_watch: display_watch,
            sender: sender.clone(),
            recovery: None,
            level: Rc::new(RefCell::new(LevelPresentation::default())),
            expiry: None,
            notice_expiry: None,
        };
        let _ = sender.try_send(Request::Initialize);
        cx.spawn(async move |cx| runtime.run(receiver, cx).await)
            .detach();

        Self {
            controls,
            feedback,
            bindings,
            presentation: Cell::default(),
            message_expiry: RefCell::new(None),
            band,
            sender,
        }
    }

    pub(crate) fn show_message(
        &self,
        message: islandcast_core::launcher::system_action::Feedback,
        cx: &mut AsyncApp,
    ) {
        // Tinycast's message HUD dwells for 2.4 seconds. A new one replaces it and resets the timer.
        let feedback = self.feedback.clone();
        let tone = if message.is_no_op {
            MessageTone::Info
        } else {
            MessageTone::Success
        };
        feedback.update(cx, |view, cx| {
            view.message(Some((message.title.into(), tone)), cx)
        });
        let wait = cx.background_executor().timer(Duration::from_millis(2400));
        *self.message_expiry.borrow_mut() = Some(cx.spawn(async move |cx| {
            wait.await;
            feedback.update(cx, |view, cx| view.message(None, cx));
        }));
    }

    pub(crate) fn recheck_tap(&self) {
        let _ = self.sender.try_send(Request::RecheckTap);
    }

    pub(crate) fn place(&self, pill: &Panel, resting: Option<Rect>, open_panel: Option<Rect>) {
        let (width, interactive) = self.presentation.get();
        let width = width.map(f64::from);
        if let Some(band) = &self.band {
            band.set_level_interactive(interactive);
        }
        if let Some(panel) = open_panel {
            if let Some(band) = &self.band {
                band.place(width.map(|width| Rect {
                    x: panel.x + ((panel.width - width) / 2.0).floor(),
                    y: panel.y - PILL_HEIGHT - f64::from(theme::spacing::XS),
                    width,
                    height: PILL_HEIGHT,
                }));
            }
        } else {
            if let Some(band) = &self.band {
                band.place(if resting.is_none() {
                    width.and_then(built_in_feedback_frame)
                } else {
                    None
                });
            }
            pill.place(resting.map(|mut frame| {
                if let Some(width) = width {
                    frame.x += ((frame.width - width) / 2.0).floor();
                    frame.width = width;
                }
                frame
            }));
        }
    }

    pub(crate) async fn volume(&self) -> Option<Fraction> {
        let (reply, result) = bounded(1);
        self.sender.try_send(Request::ReadVolume(reply)).ok()?;
        result.recv().await.ok()?
    }

    pub(crate) async fn run_audio(&self, action: AudioAction) -> Result<(), AudioError> {
        let (reply, result) = bounded(1);
        self.sender
            .try_send(Request::Audio(action, reply))
            .map_err(|_| AudioError::Cancelled)?;
        result.recv().await.map_err(|_| AudioError::Cancelled)??;
        Ok(())
    }
}

struct Report(Entity<Indicator>);

impl Render for Report {
    fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(theme::black(0.6))
            .rounded_full()
            .border(px(0.5))
            .border_color(theme::white(0.25))
            .child(self.0.clone())
    }
}

enum DisplayJob {
    Configure(Switch, Switch, Option<Vec<Screen>>),
    Event(WorkspaceEvent),
    Recover(Option<Vec<Screen>>),
    Key(Press<RoutedKey>, Option<Vec<Screen>>),
    Slider(DisplayId, f64),
}

impl Runtime {
    async fn run(mut self, receiver: Receiver<Request>, cx: &mut AsyncApp) {
        while let Ok(request) = receiver.recv().await {
            if receiver.is_closed() {
                break;
            }
            match request {
                Request::Initialize => {
                    self.configure(cx);
                    self.refresh_brightness(cx).await;
                    self.observe_audio(Switch::Off, cx).await;
                }
                Request::RecheckTap => self.configure(cx),
                Request::Display(event) => {
                    self.configure(cx);
                    if event == WorkspaceEvent::DisplaysSleeping {
                        self.input.sliders.borrow_mut().clear();
                        self.input.keys.borrow_mut().reset();
                    }
                    self.display(DisplayJob::Event(event), cx).await;
                }
                Request::AudioChanged => {
                    self.input.audio_wake.store(false, Ordering::Release);
                    self.observe_audio(self.options.get(Toggle::VolumeInIsland), cx)
                        .await
                }
                Request::MusicFailed => self.show_music_notice(MusicNotice::BlockFailed, cx),
                Request::PlayerPlaying(player) => self.remember_player(player),
                Request::MusicStopped(key) => self.resume_player(key, cx),
                Request::ResumeFailed(notice) => {
                    if self.options.get(Toggle::StopMusicOpening).enabled() {
                        self.show_music_notice(notice, cx);
                    }
                }
                Request::Keys => self.next_key(cx).await,
                Request::TapLost => {
                    self.configure(cx);
                }
                Request::Toggle(toggle, enabled) => {
                    if let Some(prefs) = &self.prefs
                        && let Err(error) = prefs.write(toggle, enabled)
                    {
                        eprintln!("{error}");
                    }
                    self.options.set(toggle, enabled);
                    self.configure(cx);
                    match toggle {
                        Toggle::DisplayBrightness | Toggle::ExtraDimming => {
                            self.refresh_brightness(cx).await;
                        }
                        Toggle::VolumeInIsland => self.observe_audio(Switch::Off, cx).await,
                        Toggle::StopMusicOpening | Toggle::ResumeLastPlayer => {}
                    }
                }
                Request::Slider(id) => {
                    let value = self.input.sliders.borrow_mut().remove(&id);
                    if let Some(value) = value {
                        self.display(DisplayJob::Slider(id, value), cx).await;
                    }
                }
                Request::Recover(deadline) => {
                    if self
                        .recovery
                        .as_ref()
                        .is_some_and(|(current, _)| *current == deadline)
                    {
                        self.recovery = None;
                        self.display(DisplayJob::Recover(screens()), cx).await;
                    }
                }
                Request::Audio(action, reply) => {
                    let audio = self.audio.clone();
                    let outcome = cx
                        .background_spawn(async move {
                            let mut audio = audio.lock().expect("display audio lock poisoned");
                            audio.levels.run(action, &mut CoreAudio, || false)
                        })
                        .await;
                    if let Ok(level) = outcome {
                        self.show(level, cx);
                    }
                    let _ = reply.try_send(outcome);
                }
                Request::ReadVolume(reply) => {
                    let volume = cx
                        .background_spawn(async {
                            AudioLevels::read(&CoreAudio).and_then(|reading| reading.volume)
                        })
                        .await;
                    let _ = reply.try_send(volume);
                }
            }
        }
    }

    fn configure(&mut self, cx: &mut AsyncApp) {
        let brightness = self.options.get(Toggle::DisplayBrightness);
        let volume = self.options.get(Toggle::VolumeInIsland);
        let music = self.options.get(Toggle::StopMusicOpening);
        let mode = if brightness.enabled() || volume.enabled() {
            Some(TapMode::OwnLevels)
        } else {
            music.enabled().then_some(TapMode::Observe)
        };
        let access = accessibility();
        if self
            .key_tap
            .as_ref()
            .is_some_and(|(current, _)| Some(*current) != mode || !access.enabled())
        {
            self.key_tap = None;
            self.input.reset_tap();
        }
        let availability = if let Some((_, tap)) = &self.key_tap {
            tap.resume()
        } else if let Some(mode) = mode {
            let (input, sender) = (self.input.clone(), self.sender.clone());
            match KeyTap::install(mode, move |event| match event {
                TapEvent::Key(key, replay) => {
                    if key.key.is_transport() {
                        input
                            .music
                            .lock()
                            .expect("music launch policy lock poisoned")
                            .observe(key, &WorkspaceMusic::default());
                    }
                    let generation = match key.key {
                        Key::BrightnessDown | Key::BrightnessUp | Key::F14 | Key::F15 => {
                            &input.cancellation.brightness
                        }
                        _ => &input.cancellation.volume,
                    }
                    .load(Ordering::Acquire);
                    let disposition = input
                        .keys
                        .borrow_mut()
                        .route(key, RoutedKey { replay, generation });
                    if disposition == Disposition::Consume && !input.key_wake.replace(true) {
                        let _ = sender.try_send(Request::Keys);
                    }
                    disposition
                }
                TapEvent::Disabled => {
                    input.reset_tap();
                    let _ = sender.try_send(Request::TapLost);
                    Disposition::Pass
                }
            }) {
                Ok(tap) => {
                    let availability = tap.availability();
                    self.key_tap = Some((mode, tap));
                    availability
                }
                Err(error) => error,
            }
        } else {
            TapAvailability::Unavailable
        };

        self.options.tap = availability;
        self.input.keys.borrow_mut().configure(
            if brightness.enabled() {
                BrightnessKeys::Enabled
            } else {
                BrightnessKeys::Native
            },
            function_keys_adjust_brightness(),
            volume,
        );
        self.input.configure_music(music, availability);
        if music.enabled() && self.music_watch.is_none() {
            let (sender, policy) = (self.sender.clone(), self.input.music.clone());
            let playback = self.sender.clone();
            self.music_watch = Some(WorkspaceEvents::watch_music(
                move |event, platform| match event {
                    MusicEvent::Launched {
                        process,
                        at,
                        last_gesture,
                    } => {
                        let trigger = {
                            let mut policy =
                                policy.lock().expect("music launch policy lock poisoned");
                            if let Some(gesture) = last_gesture {
                                policy.gesture(gesture);
                            }
                            policy.claim_launch(process, at)
                        };
                        if let Some(key) = trigger {
                            let request = if platform.force_quit(process) || platform.quit(process)
                            {
                                Request::MusicStopped(key)
                            } else {
                                Request::MusicFailed
                            };
                            let _ = sender.try_send(request);
                        }
                    }
                    MusicEvent::Exited(process) => policy
                        .lock()
                        .expect("music launch policy lock poisoned")
                        .exited(process),
                },
                move |player| {
                    let _ = playback.try_send(Request::PlayerPlaying(player));
                },
            ));
        } else if !music.enabled() {
            self.music_watch = None;
            self.resume = None;
        }
        if volume.enabled() && self.audio_changes.is_none() {
            let (sender, pending) = (self.sender.clone(), self.input.audio_wake.clone());
            self.audio_changes = AudioChanges::watch(move || {
                if !pending.swap(true, Ordering::AcqRel) {
                    let _ = sender.try_send(Request::AudioChanged);
                }
            });
        } else if !volume.enabled() {
            self.audio_changes = None;
        }
        let options = self.options.clone();
        self.controls
            .update(cx, |controls, cx| controls.set_options(options, cx));
    }

    async fn refresh_brightness(&mut self, cx: &mut AsyncApp) {
        self.display(
            DisplayJob::Configure(
                self.options.get(Toggle::DisplayBrightness),
                self.options.get(Toggle::ExtraDimming),
                screens(),
            ),
            cx,
        )
        .await;
    }

    async fn next_key(&mut self, cx: &mut AsyncApp) {
        let press = self.input.keys.borrow_mut().next_press();
        if let Some(press) = press {
            self.display(DisplayJob::Key(press, screens()), cx).await;
            let _ = self.sender.try_send(Request::Keys);
        } else {
            self.input.key_wake.set(false);
        }
    }

    async fn observe_audio(&mut self, enabled: Switch, cx: &mut AsyncApp) {
        if let Some(changes) = &mut self.audio_changes {
            changes.refresh();
        }
        let audio = self.audio.clone();
        let level = cx
            .background_spawn(async move {
                audio
                    .lock()
                    .expect("display audio lock poisoned")
                    .levels
                    .observe(&CoreAudio, enabled)
            })
            .await;
        if let Some(level) = level {
            self.show(level, cx);
        }
    }

    async fn display(&mut self, job: DisplayJob, cx: &mut AsyncApp) {
        let displays = self.displays.clone();
        let audio = self.audio.clone();
        let cancellation = self.input.cancellation.clone();
        let slider_generation = cancellation.brightness.load(Ordering::Acquire);
        let volume = self.options.get(Toggle::VolumeInIsland);
        let result = cx
            .background_spawn(async move {
                displays.transact(|brightness, hardware| {
                    let now = uptime();
                    let mut audio = audio.lock().expect("display audio lock poisoned");
                    let mut feedback = None;
                    match job {
                        DisplayJob::Configure(enabled, extra, screens) => {
                            brightness.set_switches(enabled, extra, now, hardware);
                            if brightness.rows().is_none()
                                && let Some(screens) = screens
                            {
                                brightness.refresh(screens, now, hardware);
                            }
                        }
                        DisplayJob::Event(WorkspaceEvent::DisplaysSleeping) => {
                            brightness.sleep(now, hardware)
                        }
                        DisplayJob::Event(event) => {
                            brightness.schedule_refresh(now, event == WorkspaceEvent::DisplaysWoke);
                            if volume.enabled()
                                && let Some(online) = online_external_displays()
                            {
                                audio.speakers.displays_changed(now, online);
                            }
                        }
                        DisplayJob::Recover(screens) => {
                            brightness.recover(now, screens, hardware);
                            if volume.enabled() {
                                audio.speakers.recover(now, hardware);
                            }
                        }
                        DisplayJob::Key(press, screens) => {
                            let generation = match press.action {
                                KeyAction::Brightness(..) => &cancellation.brightness,
                                _ => &cancellation.volume,
                            };
                            let queued_generation = press.replay.generation;
                            let cancelled =
                                || generation.load(Ordering::Acquire) != queued_generation;
                            let Audio { levels, speakers } = &mut *audio;
                            feedback = Some(press.apply(
                                KeyState {
                                    brightness,
                                    audio: levels,
                                    speakers,
                                    screens: screens.as_deref().unwrap_or_default(),
                                },
                                hardware,
                                &mut CoreAudio,
                                cancelled,
                            ));
                        }
                        DisplayJob::Slider(id, value) => {
                            if cancellation.brightness.load(Ordering::Acquire) == slider_generation
                                && let Ok(Some(write)) = brightness.request_slider(&id, value)
                            {
                                let mut next = Some(write);
                                while let Some(write) = next {
                                    next = brightness.apply_slider(write, hardware);
                                }
                            }
                        }
                    }
                    let deadline = brightness
                        .next_deadline()
                        .into_iter()
                        .chain(
                            volume
                                .enabled()
                                .then(|| audio.speakers.next_deadline())
                                .flatten(),
                        )
                        .min();
                    let rows = brightness
                        .rows()
                        .map(|rows| rows.iter().map(DisplayRow::from).collect::<Vec<_>>());
                    (feedback, rows, deadline)
                })
            })
            .await;
        let Some((feedback, rows, deadline)) = result else {
            return;
        };
        let rows = rows.map(|mut rows| {
            let pending = self.input.sliders.borrow();
            for row in &mut rows {
                if let Some(value) = pending.get(row.id()) {
                    row.set_requested_value(*value);
                }
            }
            rows
        });
        self.controls
            .update(cx, |controls, cx| controls.set_rows(rows, cx));
        if let Some(feedback) = feedback {
            match feedback {
                KeyFeedback::Level(level) => self.show(level, cx),
                KeyFeedback::Speaker(change) => {
                    if let Some(prefs) = &self.prefs
                        && let Err(error) = prefs.write_speaker(&change)
                    {
                        eprintln!("{error}");
                    }
                    self.show(change.level.feedback(), cx);
                }
                KeyFeedback::Replay(key) => {
                    replay_key(key.replay);
                }
                KeyFeedback::Cancelled => {}
            }
        }
        self.schedule_recovery(deadline, cx);
    }

    fn schedule_recovery(&mut self, deadline: Option<Duration>, cx: &mut AsyncApp) {
        if self.recovery.as_ref().map(|(deadline, _)| *deadline) == deadline {
            return;
        }
        self.recovery = deadline.map(|deadline| {
            let wait = cx
                .background_executor()
                .timer(deadline.saturating_sub(uptime()));
            let sender = self.sender.clone();
            (
                deadline,
                cx.spawn(async move |_| {
                    wait.await;
                    let _ = sender.try_send(Request::Recover(deadline));
                }),
            )
        });
    }

    fn show(&mut self, level: Level, cx: &mut AsyncApp) {
        let latest = self.level.clone();
        let deadline = latest.borrow_mut().show(level, uptime());
        let feedback = self.feedback.clone();
        feedback.update(cx, |view, cx| view.level(Some(level), cx));
        let wait = cx
            .background_executor()
            .timer(deadline.saturating_sub(uptime()));
        self.expiry = Some(cx.spawn(async move |cx| {
            wait.await;
            let level = latest.borrow_mut().current(deadline);
            feedback.update(cx, |view, cx| view.level(level, cx));
        }));
    }

    fn remember_player(&mut self, player: LastPlayer) {
        self.last_player = Some(player);
        if let Some(prefs) = &self.prefs
            && let Err(error) = prefs.write_last_player(player)
        {
            eprintln!("{error}");
        }
    }

    fn resume_player(&mut self, key: Key, cx: &mut AsyncApp) {
        if !self.options.get(Toggle::StopMusicOpening).enabled()
            || !LastPlayer::should_resume(
                self.last_player,
                key,
                self.options.get(Toggle::ResumeLastPlayer),
            )
        {
            return;
        }
        let Some(spotify) = SpotifyProcess::running() else {
            return;
        };

        let sender = self.sender.clone();
        self.resume = Some(cx.spawn(async move |cx| {
            let play = cx
                .background_executor()
                .spawn(async move { spotify.resume() });
            let notice = match play.await {
                Ok(()) => return,
                Err(ResumeError::AutomationRefused) => MusicNotice::AutomationRefused,
                Err(error) => {
                    eprintln!("{error}");
                    MusicNotice::ResumeFailed
                }
            };
            let _ = sender.try_send(Request::ResumeFailed(notice));
        }));
    }

    fn show_music_notice(&mut self, notice: MusicNotice, cx: &mut AsyncApp) {
        let feedback = self.feedback.clone();
        feedback.update(cx, |view, cx| view.music_notice(Some(notice), cx));
        let wait = cx.background_executor().timer(MusicLaunch::FAILURE_DWELL);
        self.notice_expiry = Some(cx.spawn(async move |cx| {
            wait.await;
            feedback.update(cx, |view, cx| view.music_notice(None, cx));
        }));
    }
}

pub(crate) fn observe_feedback(island: &Rc<crate::Island>, cx: &mut App) {
    shortcuts::Bindings::start(island, cx);
    let weak = Rc::downgrade(island);
    cx.observe(&island.display_sound.feedback, move |feedback, cx| {
        if let Some(island) = weak.upgrade() {
            let feedback = feedback.read(cx);
            let presentation = (feedback.width(), feedback.opens_automation_settings());
            if island.display_sound.presentation.replace(presentation) != presentation {
                cx.spawn(async move |cx| place_feedback(&island, cx))
                    .detach();
            }
        }
    })
    .detach();
}

pub(crate) fn place_feedback(island: &crate::Island, cx: &AsyncApp) {
    let resting = crate::Island::resting_frame();
    let open = if island.launcher.is_visible() {
        resting.map(|pill| island.launcher_frame(pill, cx))
    } else {
        None
    };
    // The resting pill is as wide as the download it shows; a level being shown narrows it again.
    let pill = resting.map(|frame| island.download_pill_frame(frame));
    island.display_sound.place(&island.pill, pill, open);
    cx.update(crate::downloads_extras::update_notice_clock);
    cx.update(crate::timer::update_clock);
}

pub(crate) fn dispatch(
    island: &Rc<crate::Island>,
    action: islandcast_core::launcher::system_action::SystemAction,
    cx: &mut App,
) -> bool {
    use islandcast_core::display_sound::Direction;
    use islandcast_core::launcher::system_action::SystemAction;

    let audio = match action {
        SystemAction::ToggleMute => Some(AudioAction::ToggleMute),
        SystemAction::VolumeUp => Some(AudioAction::StepVolume(Direction::Up)),
        SystemAction::VolumeDown => Some(AudioAction::StepVolume(Direction::Down)),
        _ => action
            .volume()
            .and_then(Fraction::new)
            .map(AudioAction::SetVolume),
    };
    if let Some(audio) = audio {
        let island = island.clone();
        cx.spawn(async move |cx| {
            island.hide(cx);
            if let Err(error) = island.display_sound.run_audio(audio).await {
                action_failed(&island, action, error.to_string(), None, cx);
            }
        })
        .detach();
        return true;
    }
    if action == SystemAction::SetVolume {
        let island = island.clone();
        cx.spawn(async move |cx| {
            if let Some(level) = island.display_sound.volume().await {
                if !island.launcher_is_open(cx) {
                    island.show(cx);
                }
                island
                    .view
                    .update(cx, |view, cx| view.ask_volume(level, images(), cx));
            } else {
                action_failed(
                    &island,
                    action,
                    AudioError::Unavailable.to_string(),
                    None,
                    cx,
                );
            }
        })
        .detach();
        return true;
    }
    let key = match action {
        SystemAction::PlayPause => Key::PlayPause,
        SystemAction::NextTrack => Key::Next,
        SystemAction::PreviousTrack => Key::Previous,
        _ => return false,
    };
    let island = island.clone();
    cx.spawn(async move |cx| {
        island.hide(cx);
        if !islandcast_mac::display_sound::post_transport_key(key) {
            action_failed(
                &island,
                action,
                "Allow Islandcast to control your Mac in Accessibility settings, then try again."
                    .to_owned(),
                Some(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
                ),
                cx,
            );
        }
    })
    .detach();
    true
}

pub(crate) fn stop_recording(island: &Rc<crate::Island>, cx: &mut AsyncApp) {
    shortcuts::cancel(island, cx);
}

pub(crate) fn hyper_key_changed(island: &Rc<crate::Island>, cx: &mut AsyncApp) {
    shortcuts::retarget(island, cx);
}

pub(crate) fn apply_volume(island: &Rc<crate::Island>, level: Fraction, cx: &mut App) {
    let island = island.clone();
    cx.spawn(async move |cx| {
        island.hide(cx);
        if let Err(error) = island
            .display_sound
            .run_audio(AudioAction::SetVolume(level))
            .await
        {
            action_failed(
                &island,
                islandcast_core::launcher::system_action::SystemAction::SetVolume,
                error.to_string(),
                None,
                cx,
            );
        }
    })
    .detach();
}

fn action_failed(
    island: &Rc<crate::Island>,
    action: islandcast_core::launcher::system_action::SystemAction,
    message: String,
    settings: Option<&'static str>,
    cx: &mut AsyncApp,
) {
    use islandcast_ui::launcher::{Answer, Dialog};

    island.show(cx);
    island.view.update(cx, |view, cx| {
        view.ask(
            Dialog {
                symbol: action.sf_symbol(),
                title: format!("“{}” Failed", action.name()),
                message,
                confirm_title: settings.map(|_| "Open System Settings…".to_owned()),
                answer: settings.map_or(Answer::Nothing, Answer::OpenSettings),
            },
            cx,
        );
    });
}

fn built_in_feedback_frame(width: f64) -> Option<Rect> {
    let displays = islandcast_mac::displays();
    let display = displays.first()?;
    let screen = display.frame;
    Some(Rect {
        x: screen.x + ((screen.width - width) / 2.0).floor(),
        y: screen.y + screen.height - display.menu_bar_height - PILL_HEIGHT,
        width,
        height: PILL_HEIGHT,
    })
}

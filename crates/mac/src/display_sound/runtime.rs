// Ported from Tinycast, DisplaySoundModule.swift and DisplaySoundRecovery.swift,
// fa0347111, AGPL-3.0-or-later.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::{Rc, Weak},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use dispatch2::{DispatchQueue, DispatchRetained};
use islandcast_core::display_sound::{
    AudioAction, AudioError, AudioLevels, AudioReading, BrightnessKeys, Ddc, DisplayId,
    DisplaySpeakers, Disposition, KeyFeedback, KeyState, Level, MediaKeys, Press, Screen,
    SpeakerChange, SpeakerLevel, Switch,
};

use crate::deadline::Deadline;

use super::{
    AudioChanges, CoreAudio, KeyTap, MacDisplays, ReplayKey, TapEvent, TapMode, WorkspaceEvent,
    WorkspaceEvents, function_keys_adjust_brightness, online_external_displays, replay_key,
    screens, uptime,
};

/// The saved switches that control display recovery and level keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub brightness: Switch,
    pub extra_dimming: Switch,
    pub volume_feedback: Switch,
}

/// Latest display rows and the latest reported level. A read performs no hardware I/O.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub displays: Vec<DisplayRow>,
    pub level: Option<Level>,
    pub audio: Option<AudioReading>,
    pub revision: u64,
    pub audio_command: Option<(u64, Result<(), AudioError>)>,
}

/// A display and its confirmed brightness slider state.
#[derive(Clone, Debug)]
pub struct DisplayRow {
    pub screen: Screen,
    pub value: f64,
    pub minimum: f64,
    pub adjustable: bool,
    pub caption: &'static str,
}

struct State {
    audio: AudioLevels,
    speakers: DisplaySpeakers,
    volume: Switch,
}

struct Owner {
    queue: DispatchRetained<DispatchQueue>,
    displays: MacDisplays,
    state: Mutex<State>,
    snapshot: Mutex<Snapshot>,
    wake: Mutex<Option<(Duration, Deadline)>>,
    active: AtomicBool,
    epoch: AtomicU64,
    next_audio_command: AtomicU64,
    changed: Box<dyn Fn() + Send + Sync>,
    save_speaker: Box<dyn Fn(&SpeakerChange) + Send + Sync>,
}

enum DisplayJob {
    Configure(Options, Option<Vec<Screen>>),
    Workspace(WorkspaceEvent),
    Recover(Option<Vec<Screen>>, u64),
    Slider(DisplayId, f64, u64),
    Key(Press<ReplayKey>, Vec<Screen>, u64),
}

thread_local! {
    static AUDIO_WATCH: RefCell<Weak<RefCell<Option<AudioChanges>>>> =
        const { RefCell::new(Weak::new()) };
}

/// Owns the display and default audio output observers until the app quits.
pub struct Runtime {
    owner: Arc<Owner>,
    options: Options,
    audio_watch: Rc<RefCell<Option<AudioChanges>>>,
    keys: Rc<RefCell<MediaKeys<ReplayKey>>>,
    tap: Rc<RefCell<Option<KeyTap>>>,
    _workspace: Option<WorkspaceEvents>,
}

impl Runtime {
    /// Starts the serial hardware owner and installs observers on the main thread.
    pub fn start(
        options: Options,
        speaker_levels: BTreeMap<String, SpeakerLevel>,
        save_speaker: impl Fn(&SpeakerChange) + Send + Sync + 'static,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let mut runtime = Self::new(options, speaker_levels, save_speaker, changed);
        runtime._workspace = Some(WorkspaceEvents::watch_displays({
            let weak = Arc::downgrade(&runtime.owner);
            move |event| {
                if let Some(owner) = weak.upgrade() {
                    owner.epoch.fetch_add(1, Ordering::AcqRel);
                    owner.display(DisplayJob::Workspace(event));
                }
            }
        }));
        AUDIO_WATCH.set(Rc::downgrade(&runtime.audio_watch));
        runtime.configure(options);
        runtime
    }

    fn new(
        options: Options,
        speaker_levels: BTreeMap<String, SpeakerLevel>,
        save_speaker: impl Fn(&SpeakerChange) + Send + Sync + 'static,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let owner = Arc::new(Owner {
            queue: DispatchQueue::new("islandcast.display-sound", None),
            displays: MacDisplays::default(),
            state: Mutex::new(State {
                audio: AudioLevels::default(),
                speakers: DisplaySpeakers::new(speaker_levels, Default::default()),
                volume: Switch::Off,
            }),
            snapshot: Mutex::default(),
            wake: Mutex::default(),
            active: AtomicBool::new(true),
            epoch: AtomicU64::default(),
            next_audio_command: AtomicU64::new(1),
            changed: Box::new(changed),
            save_speaker: Box::new(save_speaker),
        });
        Self {
            owner,
            options,
            audio_watch: Rc::default(),
            keys: Rc::default(),
            tap: Rc::default(),
            _workspace: None,
        }
    }

    /// Applies saved display options and restores owned gamma when brightness is disabled.
    pub fn configure(&mut self, options: Options) {
        self.owner.epoch.fetch_add(1, Ordering::AcqRel);
        self.options = options;
        self.owner.display(DisplayJob::Configure(
            options,
            options.brightness.enabled().then(screens).flatten(),
        ));
        if options.volume_feedback.enabled() {
            if self.audio_watch.borrow().is_none() {
                let weak = Arc::downgrade(&self.owner);
                let watch = AudioChanges::watch(move || {
                    AUDIO_WATCH.with_borrow(|slot| {
                        if let Some(watch) = slot.upgrade()
                            && let Some(watch) = watch.borrow_mut().as_mut()
                        {
                            watch.refresh();
                        }
                    });
                    if let Some(owner) = weak.upgrade() {
                        owner.audio(None);
                    }
                });
                self.audio_watch.replace(watch);
                self.owner.audio(None);
            }
        } else {
            self.audio_watch.borrow_mut().take();
        }
        self.refresh_permissions();
    }

    /// Refreshes the passive trust check and installs the level-key tap when permitted.
    pub fn refresh_permissions(&self) {
        let needed = (self.options.brightness.enabled() || self.options.volume_feedback.enabled())
            && super::accessibility().enabled();
        let brightness = if self.options.brightness.enabled() {
            BrightnessKeys::Enabled
        } else {
            BrightnessKeys::Native
        };
        self.keys.borrow_mut().configure(
            brightness,
            function_keys_adjust_brightness(),
            self.options.volume_feedback,
        );
        if !needed {
            self.tap.borrow_mut().take();
            self.keys.borrow_mut().reset();
            return;
        }
        if self.tap.borrow().as_ref().is_some_and(|tap| {
            tap.resume() == islandcast_core::display_sound::TapAvailability::Live
        }) {
            return;
        }
        self.tap.borrow_mut().take();
        let weak = Arc::downgrade(&self.owner);
        let keys = self.keys.clone();
        let tap_slot = Rc::downgrade(&self.tap);
        let tap = KeyTap::install(TapMode::OwnLevels, move |event| {
            let Some(owner) = weak.upgrade() else {
                return Disposition::Pass;
            };
            let mut keys = keys.borrow_mut();
            let TapEvent::Key(event, replay) = event else {
                keys.reset();
                owner.epoch.fetch_add(1, Ordering::AcqRel);
                if let Some(slot) = tap_slot.upgrade()
                    && let Some(tap) = slot.borrow().as_ref()
                {
                    tap.resume();
                }
                return Disposition::Pass;
            };
            let action = keys.route(event, replay);
            if let Some(press) = keys.next_press() {
                let epoch = owner.epoch.load(Ordering::Acquire);
                DispatchQueue::main().exec_async(move || {
                    if owner.active.load(Ordering::Acquire)
                        && owner.epoch.load(Ordering::Acquire) == epoch
                    {
                        owner.display(DisplayJob::Key(press, screens().unwrap_or_default(), epoch));
                    }
                });
            }
            action
        });
        self.tap.replace(tap.ok());
    }

    /// Queues a brightness write for the selected display number and UUID.
    pub fn brightness(&self, id: DisplayId, value: f64) {
        self.owner.display(DisplayJob::Slider(
            id,
            value,
            self.owner.epoch.load(Ordering::Acquire),
        ));
    }

    /// Queues an explicit volume action. Pass None for a read only.
    pub fn audio(&self, action: Option<AudioAction>) -> Option<u64> {
        let request = action.map(|action| {
            (
                self.owner
                    .next_audio_command
                    .fetch_add(1, Ordering::Relaxed),
                action,
            )
        });
        self.owner.audio(request);
        request.map(|(id, _)| id)
    }

    /// Copies the latest hardware result for the native host.
    pub fn snapshot(&self) -> Snapshot {
        self.owner
            .snapshot
            .lock()
            .expect("display snapshot lock poisoned")
            .clone()
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.owner.active.store(false, Ordering::Release);
        self.tap.borrow_mut().take();
        self.audio_watch.borrow_mut().take();
        AUDIO_WATCH.set(Weak::new());
        self.owner
            .wake
            .lock()
            .expect("display wake lock poisoned")
            .take();
        self.owner.displays.restore_before_exit();
    }
}

impl Owner {
    fn display(self: &Arc<Self>, job: DisplayJob) {
        let owner = self.clone();
        self.queue.exec_async(move || owner.run_display(job));
    }

    fn run_display(self: &Arc<Self>, job: DisplayJob) {
        if !self.active.load(Ordering::Acquire) {
            return;
        }
        let input_epoch = match &job {
            DisplayJob::Key(_, _, epoch) => Some(*epoch),
            _ => None,
        };
        let result = self.displays.transact(|brightness, hardware| {
            let now = uptime();
            let mut state = self.state.lock().expect("display state lock poisoned");
            let mut feedback = None;
            let cancelled = |epoch| {
                !self.active.load(Ordering::Acquire) || self.epoch.load(Ordering::Acquire) != epoch
            };
            match job {
                DisplayJob::Configure(options, screens) => {
                    if state.volume != options.volume_feedback {
                        state.volume = options.volume_feedback;
                        let online = state
                            .volume
                            .enabled()
                            .then(online_external_displays)
                            .flatten();
                        state.speakers.reset_tracking(online.unwrap_or_default());
                        state.audio.observe(&CoreAudio, Switch::Off);
                    }
                    brightness.set_switches(
                        options.brightness,
                        options.extra_dimming,
                        now,
                        hardware,
                    );
                    if brightness.rows().is_none()
                        && let Some(screens) = screens
                    {
                        brightness.refresh(screens, now, hardware);
                    }
                }
                DisplayJob::Workspace(event) => {
                    hardware.invalidate();
                    if event == WorkspaceEvent::DisplaysSleeping {
                        brightness.sleep(now, hardware);
                        state.speakers.pause_restore();
                    } else {
                        brightness.schedule_refresh(now, event == WorkspaceEvent::DisplaysWoke);
                        if state.volume.enabled()
                            && let Some(online) = online_external_displays()
                        {
                            state.speakers.displays_changed(now, online);
                        }
                    }
                }
                DisplayJob::Recover(screens, epoch) => {
                    brightness.recover(now, screens, hardware);
                    if state.volume.enabled() {
                        state
                            .speakers
                            .recover_while_active(now, hardware, &|| cancelled(epoch));
                    }
                }
                DisplayJob::Slider(id, value, epoch) => {
                    if !cancelled(epoch)
                        && let Ok(Some(write)) = brightness.request_slider(&id, value)
                    {
                        let mut next = Some(write);
                        while let Some(write) = next {
                            next = brightness
                                .apply_slider_while_active(write, hardware, &|| cancelled(epoch));
                        }
                    }
                }
                DisplayJob::Key(press, screens, epoch) => {
                    let State {
                        audio, speakers, ..
                    } = &mut *state;
                    feedback = Some(press.apply(
                        KeyState {
                            brightness,
                            audio,
                            speakers,
                            screens: &screens,
                        },
                        hardware,
                        &mut CoreAudio,
                        || cancelled(epoch),
                    ));
                }
            }
            let rows = brightness
                .rows()
                .unwrap_or_default()
                .iter()
                .map(|row| DisplayRow {
                    screen: row.screen.clone(),
                    value: row.level().value(),
                    minimum: row.level().minimum(),
                    adjustable: row.slider_enabled(),
                    caption: row.caption(),
                })
                .collect();
            let deadline = brightness
                .next_deadline()
                .into_iter()
                .chain(state.speakers.next_deadline())
                .min();
            (rows, deadline, feedback)
        });
        let Some((rows, deadline, feedback)) = result else {
            return;
        };
        let level = match feedback {
            Some(KeyFeedback::Level(level)) => Some(level),
            Some(KeyFeedback::Speaker(change)) => {
                (self.save_speaker)(&change);
                Some(change.level.feedback())
            }
            Some(KeyFeedback::Replay(key)) => {
                let weak = Arc::downgrade(self);
                DispatchQueue::main().exec_async(move || {
                    if weak.upgrade().is_some_and(|owner| {
                        owner.active.load(Ordering::Acquire)
                            && input_epoch == Some(owner.epoch.load(Ordering::Acquire))
                    }) {
                        replay_key(key);
                    }
                });
                None
            }
            _ => None,
        };
        self.schedule(deadline);
        self.publish(|snapshot| {
            snapshot.displays = rows;
            if let Some(level) = level {
                snapshot.level = Some(level);
                snapshot.revision = snapshot.revision.wrapping_add(1);
            }
        });
    }

    fn audio(self: &Arc<Self>, request: Option<(u64, AudioAction)>) {
        let owner = self.clone();
        self.queue.exec_async(move || {
            if !owner.active.load(Ordering::Acquire) {
                return;
            }
            let mut state = owner.state.lock().expect("display state lock poisoned");
            let volume = state.volume;
            let result = match request {
                Some((_, action)) => state
                    .audio
                    .run(action, &mut CoreAudio, || {
                        !owner.active.load(Ordering::Acquire)
                    })
                    .map(Some),
                None => Ok(state.audio.observe(&CoreAudio, volume)),
            };
            let audio = AudioLevels::read(&CoreAudio);
            drop(state);
            owner.publish(|snapshot| {
                snapshot.audio = audio;
                if let Some((id, _)) = request {
                    snapshot.audio_command =
                        Some((id, result.as_ref().map(|_| ()).map_err(|error| *error)));
                }
                if let Ok(Some(level)) = result {
                    snapshot.level = Some(level);
                    snapshot.revision = snapshot.revision.wrapping_add(1);
                }
            });
        });
    }

    fn schedule(self: &Arc<Self>, at: Option<Duration>) {
        let mut wake = self.wake.lock().expect("display wake lock poisoned");
        if !self.active.load(Ordering::Acquire) || wake.as_ref().map(|(at, _)| *at) == at {
            return;
        }
        *wake = at.map(|at| {
            let weak = Arc::downgrade(self);
            let deadline = Deadline::after(at.saturating_sub(uptime()), move || {
                if let Some(owner) = weak.upgrade()
                    && owner.active.load(Ordering::Acquire)
                {
                    let mut wake = owner.wake.lock().expect("display wake lock poisoned");
                    if wake.as_ref().is_some_and(|(current, _)| *current == at) {
                        wake.take();
                        let epoch = owner.epoch.load(Ordering::Acquire);
                        owner.display(DisplayJob::Recover(screens(), epoch));
                    }
                }
            });
            (at, deadline)
        });
    }

    fn publish(self: &Arc<Self>, update: impl FnOnce(&mut Snapshot)) {
        update(
            &mut self
                .snapshot
                .lock()
                .expect("display snapshot lock poisoned"),
        );
        let weak = Arc::downgrade(self);
        DispatchQueue::main().exec_async(move || {
            if let Some(owner) = weak.upgrade()
                && owner.active.load(Ordering::Acquire)
            {
                (owner.changed)();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_the_runtime_closes_the_worker_with_an_owner_still_alive() {
        let runtime = Runtime::new(Options::default(), BTreeMap::new(), |_| {}, || {});
        let owner = runtime.owner.clone();
        assert_eq!(owner.displays.transact(|_, _| true), Some(true));
        drop(runtime);
        assert_eq!(owner.displays.transact(|_, _| true), None);
    }
}

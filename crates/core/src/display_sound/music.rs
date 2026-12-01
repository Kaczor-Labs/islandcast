// Ported from Vorssaint Utils, Sources/Vorssaint/Services/Audio/MusicLaunchBlocker.swift
// and MusicLaunchSupport.swift, 89d2626, GPL-3.0-or-later.

use std::{collections::HashSet, time::Duration};

use super::{Key, KeyEvent, KeyPhase, Switch};

/// A system player whose launch may be attributed to a transport key.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum MusicApp {
    AppleMusic,
    ITunes,
}

/// The target received from the workspace launch notification.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct MusicProcess {
    pub app: MusicApp,
    pub pid: i32,
}

/// Reads and terminates the two system players through the platform.
pub trait MusicApplications {
    /// Reports whether either system player is already running.
    fn music_is_running(&self) -> bool;

    /// Requests immediate termination of the identified process.
    fn force_quit(&self, process: MusicProcess) -> bool;

    /// Requests a normal quit of the identified process.
    fn quit(&self, process: MusicProcess) -> bool;
}

/// Result of judging a system player launch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MusicLaunch {
    Allow,
    Stopped,
    TerminationRejected,
}

impl MusicLaunch {
    pub const FAILURE_DWELL: Duration = Duration::from_secs(4);
    pub const FAILURE_MESSAGE: &str = "Couldn't Stop Apple Music Opening";
}

/// Session-only attribution of player launches to pass-through media keys.
#[derive(Debug, Default)]
pub struct MusicBlock {
    enabled: Switch,
    tap_live: bool,
    trigger: Option<(Key, Duration)>,
    last_gesture: Option<Duration>,
    judged: HashSet<MusicProcess>,
}

impl MusicBlock {
    /// Applies the setting and disarms when media-key observation becomes unavailable.
    pub fn configure(&mut self, enabled: Switch, tap: TapAvailability) {
        self.enabled = enabled;
        self.tap_live = tap == TapAvailability::Live;
        if !self.enabled.enabled() {
            self.judged.clear();
        }
        if !self.enabled.enabled() || !self.tap_live {
            self.trigger = None;
            self.last_gesture = None;
        }
    }

    /// Records a mouse click or ordinary key down as evidence of manual launch.
    pub fn gesture(&mut self, timestamp: Duration) {
        if self.tap_live && !timestamp.is_zero() {
            self.last_gesture = self.last_gesture.max(Some(timestamp));
        }
    }

    /// Observes an initial transport key while allowing the original event through.
    pub fn observe(&mut self, event: KeyEvent, platform: &impl MusicApplications) {
        if self.enabled.enabled()
            && self.tap_live
            && event.key.is_transport()
            && event.phase == KeyPhase::Down
            && !event.replay
            && !event.timestamp.is_zero()
        {
            self.trigger = (!platform.music_is_running()).then_some((event.key, event.timestamp));
        }
    }

    /// Judges one eligible system player launch and spends its pending trigger.
    pub fn launched(
        &mut self,
        process: MusicProcess,
        now: Duration,
        platform: &impl MusicApplications,
    ) -> MusicLaunch {
        if self.claim_launch(process, now).is_none() {
            return MusicLaunch::Allow;
        }
        if platform.force_quit(process) || platform.quit(process) {
            MusicLaunch::Stopped
        } else {
            MusicLaunch::TerminationRejected
        }
    }

    /// Spends the pending trigger and returns the transport key that caused the launch.
    pub fn claim_launch(&mut self, process: MusicProcess, now: Duration) -> Option<Key> {
        if process.pid <= 0
            || !self.tap_live
            || !self.enabled.enabled()
            || !self.judged.insert(process)
        {
            return None;
        }
        let (key, timestamp) = self.trigger.take()?;
        (now.checked_sub(timestamp)
            .is_some_and(|age| age <= Duration::from_secs(2))
            && self.last_gesture.is_none_or(|gesture| gesture < timestamp))
        .then_some(key)
    }

    /// Forgets the judged process when it exits, allowing later PID reuse.
    pub fn exited(&mut self, process: MusicProcess) {
        self.judged.remove(&process);
    }
}

/// Status shown by Settings for the session key tap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TapAvailability {
    NeedsAccessibility,
    Unavailable,
    Live,
}

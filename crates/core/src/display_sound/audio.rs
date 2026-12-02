use std::fmt;
use std::time::Duration;

use super::{Direction, Fraction, Level, Step, Switch};

/// Identity of a CoreAudio output.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutputId(pub u32);

/// An output volume property.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VolumeControl {
    VirtualMain,
    Main,
    Channel(u32),
}

/// The default output's current level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioReading {
    pub output: OutputId,
    pub volume: Option<Fraction>,
    pub muted: Option<bool>,
}

impl AudioReading {
    /// Returns island level data using the actual reported volume and mute.
    pub fn level(self) -> Level {
        Level::Volume {
            volume: self.volume,
            muted: self.muted == Some(true),
        }
    }
}

/// A fakeable boundary for applying and observing output levels.
pub trait AudioOutput {
    /// Names the default output when it is an HDMI or DisplayPort device.
    fn display_audio_name(&self) -> Option<String> {
        None
    }

    /// Returns the current default output, if present.
    fn default_output(&self) -> Option<OutputId>;

    /// Returns the device UID when the host can distinguish reuse of an output ID.
    fn output_uid(&self, _output: OutputId) -> Option<String> {
        None
    }

    /// Returns the preferred stereo channel elements for a device.
    fn stereo_channels(&self, output: OutputId) -> Vec<u32>;

    /// Reports whether the device exposes the volume property.
    fn has_volume(&self, output: OutputId, control: VolumeControl) -> bool;

    /// Reports whether the volume property is writable.
    fn can_set_volume(&self, output: OutputId, control: VolumeControl) -> bool;

    /// Reads a volume property without requiring it to be writable.
    fn volume(&self, output: OutputId, control: VolumeControl) -> Option<Fraction>;

    /// Writes a volume property, returning whether the driver accepted the request.
    fn set_volume(&mut self, output: OutputId, control: VolumeControl, volume: Fraction) -> bool;

    /// Reads a device's mute property.
    fn muted(&self, output: OutputId) -> Option<bool>;

    /// Writes device mute, returning whether the driver accepted the request.
    fn set_muted(&mut self, output: OutputId, muted: Switch) -> bool;

    /// Allows time for a driver to report an accepted write.
    fn wait_for_readback(&self, interval: Duration);
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct OutputTarget {
    id: OutputId,
    uid: Option<String>,
}

impl OutputTarget {
    pub(super) fn current(platform: &impl AudioOutput) -> Option<Self> {
        let id = platform.default_output()?;
        let uid = platform.output_uid(id);
        Some(Self { id, uid })
    }

    pub(super) fn is_current(&self, platform: &impl AudioOutput) -> bool {
        platform.default_output() == Some(self.id) && platform.output_uid(self.id) == self.uid
    }
}

/// A media-key action or an explicit launcher action.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AudioAction {
    Step(Direction, Step),
    MediaMute,
    SetVolume(Fraction),
    ToggleMute,
    StepVolume(Direction),
}

/// The reason an audio action could not return a level.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioError {
    Unavailable,
    Cancelled,
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "No responsive output control",
            Self::Cancelled => "Audio action cancelled",
        })
    }
}

impl std::error::Error for AudioError {}

/// Audio observations and the level parked by an explicit mute action.
#[derive(Debug, Default)]
pub struct AudioLevels {
    observed: Option<(OutputTarget, AudioReading)>,
    parked: Option<Fraction>,
}

impl AudioLevels {
    /// Samples the default output, preferring virtual main, main, then readable stereo channels.
    pub fn read(platform: &impl AudioOutput) -> Option<AudioReading> {
        Self::sample(platform).map(|(_, reading)| reading)
    }

    fn sample(platform: &impl AudioOutput) -> Option<(OutputTarget, AudioReading)> {
        let target = OutputTarget::current(platform)?;
        let controls = Controls::new(platform, target.id, ChannelSelection::Explicit);
        let reading = controls.reading(platform, target.id)?;
        target.is_current(platform).then_some((target, reading))
    }

    /// Returns a level only for a changed readable value on the same default output.
    pub fn observe(&mut self, platform: &impl AudioOutput, enabled: Switch) -> Option<Level> {
        let sample = Self::sample(platform);
        let (previous_target, previous) = std::mem::replace(&mut self.observed, sample)?;
        let (current_target, current) = self.observed.as_ref()?;
        (enabled.enabled()
            && &previous_target == current_target
            && (changed(previous.volume, current.volume) || changed(previous.muted, current.muted)))
        .then(|| current.level())
    }

    /// Applies an audio action and returns the actual level.
    ///
    /// # Errors
    ///
    /// Replay an owned media key on [`AudioError::Unavailable`]. Discard it on
    /// [`AudioError::Cancelled`], including when the default output changes.
    pub fn run(
        &mut self,
        action: AudioAction,
        platform: &mut impl AudioOutput,
        cancelled: impl Fn() -> bool,
    ) -> Result<Level, AudioError> {
        if cancelled() {
            return Err(AudioError::Cancelled);
        }
        let target = OutputTarget::current(platform).ok_or(AudioError::Unavailable)?;
        self.run_on_output(action, platform, &target, cancelled)
    }

    pub(super) fn run_on_output(
        &mut self,
        action: AudioAction,
        platform: &mut impl AudioOutput,
        target: &OutputTarget,
        cancelled: impl Fn() -> bool,
    ) -> Result<Level, AudioError> {
        let check = |platform: &_| {
            if cancelled() || !target.is_current(platform) {
                Err(AudioError::Cancelled)
            } else {
                Ok(())
            }
        };
        check(platform)?;
        let output = target.id;
        let selection = match action {
            AudioAction::Step(..) | AudioAction::MediaMute => ChannelSelection::Preferred,
            _ => ChannelSelection::Explicit,
        };
        let controls = Controls::new(platform, output, selection);
        let before = controls.reading(platform, output);
        check(platform)?;
        let before = before.ok_or(AudioError::Unavailable)?;
        let reading = match action {
            AudioAction::MediaMute | AudioAction::ToggleMute if before.muted.is_some() => {
                let requested = if before.muted == Some(true) {
                    Switch::Off
                } else {
                    Switch::On
                };
                controls.set_mute(platform, output, requested, &check)?
            }
            AudioAction::MediaMute => return Err(AudioError::Unavailable),
            AudioAction::ToggleMute => {
                let volume = before.volume.ok_or(AudioError::Unavailable)?;
                let target = if volume == Fraction::ZERO {
                    self.parked.unwrap_or(Fraction::HALF)
                } else {
                    Fraction::ZERO
                };
                let reading = controls.write(platform, output, Change::Absolute(target), &check)?;
                if target == Fraction::ZERO {
                    self.parked = Some(volume);
                }
                reading
            }
            AudioAction::Step(direction, step) => {
                let reading =
                    controls.write(platform, output, Change::Step(direction, step), &check)?;
                if direction == Direction::Up {
                    controls.unmute(platform, reading, &check)?
                } else {
                    reading
                }
            }
            AudioAction::SetVolume(_) | AudioAction::StepVolume(_) => {
                let target = match action {
                    AudioAction::SetVolume(target) => target,
                    AudioAction::StepVolume(direction) => launcher_volume_step(
                        before.volume.ok_or(AudioError::Unavailable)?,
                        direction,
                    ),
                    _ => unreachable!("only explicit volume actions reach this arm"),
                };
                let reading = controls.write(platform, output, Change::Absolute(target), &check)?;
                if target > Fraction::ZERO {
                    controls.unmute(platform, reading, &check)?
                } else {
                    reading
                }
            }
        };
        check(platform)?;
        self.observed = Some((target.clone(), reading));
        Ok(reading.level())
    }
}

/// Moves one 5% step from the nearest line, as the launcher and its picker do.
pub fn launcher_volume_step(volume: Fraction, direction: Direction) -> Fraction {
    const STEPS: f32 = 20.0;
    let line = (volume.get() * STEPS).round();
    let next = match direction {
        Direction::Down => line - 1.0,
        Direction::Up => line + 1.0,
    };
    Fraction((next / STEPS).clamp(0.0, 1.0))
}

fn changed<T: PartialEq>(previous: Option<T>, current: Option<T>) -> bool {
    previous
        .zip(current)
        .is_some_and(|(previous, current)| previous != current)
}

#[derive(Clone, Copy)]
enum Change {
    Step(Direction, Step),
    Absolute(Fraction),
}

impl Change {
    fn attempts(self) -> u8 {
        match self {
            Self::Step(_, Step::Normal) => 2,
            Self::Step(_, Step::Fine) => 4,
            Self::Absolute(_) => 1,
        }
    }

    fn target(self, current: Fraction, attempt: u8) -> Fraction {
        match self {
            Self::Absolute(target) => target,
            Self::Step(direction, step) => {
                let grid = step.grid();
                let start = (current.get() * grid).round();
                let offset = f32::from(attempt + 1);
                let next = match direction {
                    Direction::Down => start - offset,
                    Direction::Up => start + offset,
                };
                Fraction((next / grid).clamp(0.0, 1.0))
            }
        }
    }
}

const VOLUME_TOLERANCE: f32 = 0.0001;
const READBACK_INTERVAL: Duration = Duration::from_millis(20);

fn volume_matches(level: Fraction, target: Fraction) -> bool {
    (level.get() - target.get()).abs() <= VOLUME_TOLERANCE
}

enum ChannelSelection {
    Preferred,
    Explicit,
}

struct Controls(Vec<VolumeControl>);

impl Controls {
    fn new(platform: &impl AudioOutput, output: OutputId, selection: ChannelSelection) -> Self {
        for control in [VolumeControl::VirtualMain, VolumeControl::Main] {
            if platform.has_volume(output, control) {
                return Self(vec![control]);
            }
        }
        let mut channels = platform.stereo_channels(output);
        channels.retain(|&channel| channel != 0);
        if channels.is_empty() && matches!(selection, ChannelSelection::Explicit) {
            channels.extend([1, 2]);
        }
        channels.sort_unstable();
        channels.dedup();
        Self(
            channels
                .into_iter()
                .map(VolumeControl::Channel)
                .filter(|&control| platform.has_volume(output, control))
                .collect(),
        )
    }

    fn reading(&self, platform: &impl AudioOutput, output: OutputId) -> Option<AudioReading> {
        let volume = self.volume(platform, output);
        let muted = platform.muted(output);
        (volume.is_some() || muted.is_some()).then_some(AudioReading {
            output,
            volume,
            muted,
        })
    }

    fn volume(&self, platform: &impl AudioOutput, output: OutputId) -> Option<Fraction> {
        if self.0.is_empty() {
            return None;
        }
        let sum = self.0.iter().try_fold(0.0, |sum, &control| {
            Some(sum + platform.volume(output, control)?.get())
        })?;
        Some(Fraction(sum / self.0.len() as f32))
    }

    fn write<P: AudioOutput>(
        &self,
        platform: &mut P,
        output: OutputId,
        change: Change,
        check: &impl Fn(&P) -> Result<(), AudioError>,
    ) -> Result<AudioReading, AudioError> {
        let original: Vec<_> = self
            .0
            .iter()
            .map(|&control| {
                platform
                    .volume(output, control)
                    .ok_or(AudioError::Unavailable)
            })
            .collect::<Result<_, _>>()?;
        if original.is_empty() {
            return Err(AudioError::Unavailable);
        }
        let current =
            Fraction(original.iter().map(|value| value.get()).sum::<f32>() / original.len() as f32);
        let mut last_target = None;
        for attempt in 0..change.attempts() {
            check(platform)?;
            let target = change.target(current, attempt);
            let at_target = match change {
                Change::Absolute(_) => original.iter().all(|&level| volume_matches(level, target)),
                Change::Step(..) => volume_matches(current, target),
            };
            if at_target {
                return Ok(AudioReading {
                    output,
                    volume: Some(current),
                    muted: platform.muted(output),
                });
            }
            if last_target == Some(target) {
                break;
            }
            last_target = Some(target);
            if !self
                .0
                .iter()
                .all(|&control| platform.can_set_volume(output, control))
            {
                break;
            }
            for (index, &control) in self.0.iter().enumerate() {
                check(platform)?;
                if !platform.set_volume(output, control, target) {
                    self.restore_volume(platform, output, &original[..index], check)?;
                    return Err(AudioError::Unavailable);
                }
            }
            for _ in 0..4 {
                check(platform)?;
                platform.wait_for_readback(READBACK_INTERVAL);
                check(platform)?;
                let Some(reading) = self.reading(platform, output) else {
                    continue;
                };
                let Some(actual) = reading.volume else {
                    continue;
                };
                let difference = actual.get() - current.get();
                let advanced = match change {
                    Change::Step(Direction::Up, _) => difference > VOLUME_TOLERANCE,
                    Change::Step(Direction::Down, _) => difference < -VOLUME_TOLERANCE,
                    Change::Absolute(_) => self.0.iter().all(|&control| {
                        platform.volume(output, control).is_some_and(|level| {
                            volume_matches(level, target)
                                || (target > Fraction::ZERO
                                    && target < Fraction::FULL
                                    && level.percent() == target.percent())
                        })
                    }),
                };
                if advanced {
                    return Ok(reading);
                }
            }
            if matches!(change, Change::Absolute(_)) {
                self.restore_volume(platform, output, &original, check)?;
            }
        }
        Err(AudioError::Unavailable)
    }

    fn restore_volume<P: AudioOutput>(
        &self,
        platform: &mut P,
        output: OutputId,
        original: &[Fraction],
        check: &impl Fn(&P) -> Result<(), AudioError>,
    ) -> Result<(), AudioError> {
        for (&control, &level) in self.0.iter().zip(original) {
            check(platform)?;
            platform.set_volume(output, control, level);
        }
        Ok(())
    }

    fn set_mute<P: AudioOutput>(
        &self,
        platform: &mut P,
        output: OutputId,
        requested: Switch,
        check: &impl Fn(&P) -> Result<(), AudioError>,
    ) -> Result<AudioReading, AudioError> {
        check(platform)?;
        if !platform.set_muted(output, requested) {
            return Err(AudioError::Unavailable);
        }
        for _ in 0..4 {
            check(platform)?;
            platform.wait_for_readback(READBACK_INTERVAL);
            check(platform)?;
            let reading = self
                .reading(platform, output)
                .ok_or(AudioError::Unavailable)?;
            if reading.muted == Some(requested.enabled()) {
                return Ok(reading);
            }
        }
        Err(AudioError::Unavailable)
    }

    fn unmute<P: AudioOutput>(
        &self,
        platform: &mut P,
        reading: AudioReading,
        check: &impl Fn(&P) -> Result<(), AudioError>,
    ) -> Result<AudioReading, AudioError> {
        if reading.muted != Some(true) {
            return Ok(reading);
        }
        match self.set_mute(platform, reading.output, Switch::Off, check) {
            Err(AudioError::Unavailable) => Ok(reading),
            result => result,
        }
    }
}

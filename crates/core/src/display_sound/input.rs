use std::collections::{HashSet, VecDeque};
use std::time::Duration;

use super::audio::OutputTarget;
use super::{
    AudioAction, AudioError, AudioLevels, AudioOutput, Brightness, BrightnessError, BrightnessKeys,
    DisplayHardware, DisplaySpeakers, Level, Screen, SpeakerChange, Switch,
};

/// A step toward or away from the top of a level range.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Down,
    Up,
}

/// The normal or fine level grid.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Normal,
    Fine,
}

impl Step {
    pub(super) fn grid(self) -> f32 {
        match self {
            Self::Normal => 16.0,
            Self::Fine => 64.0,
        }
    }
}

/// A media key or physical function key delivered by the session tap.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Key {
    BrightnessDown,
    BrightnessUp,
    F14,
    F15,
    VolumeDown,
    VolumeUp,
    Mute,
    PlayPause,
    Next,
    Previous,
    FastForward,
    Rewind,
}

impl Key {
    /// Identifies transport keys that may cause the system to start a music player.
    pub fn is_transport(self) -> bool {
        matches!(
            self,
            Self::PlayPause | Self::Next | Self::Previous | Self::FastForward | Self::Rewind
        )
    }
}

/// The phase of a media key or physical function key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyPhase {
    Down,
    Repeat,
    Up,
}

/// Normalized shortcuts with raw platform flags preserved for native replay.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Modifiers {
    Unmodified,
    OptionShift,
    Other,
}

/// Distinguishes a media event from its physical keyboard equivalent.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum KeyOrigin {
    Media,
    Keyboard,
}

/// A decoded event carrying the context needed by the brightness, sound, and media-key rules.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyEvent {
    pub key: Key,
    pub origin: KeyOrigin,
    pub phase: KeyPhase,
    pub modifiers: Modifiers,
    pub pointer: (f64, f64),
    pub timestamp: Duration,
    pub replay: bool,
}

/// How the session tap should handle the original event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Disposition {
    Pass,
    Consume,
}

/// A queued action resolved against the current displays when executed.
#[derive(Debug, PartialEq, Eq)]
pub enum KeyAction {
    Brightness(Direction, Step),
    Volume(Direction, Step),
    Mute,
}

/// A key paired with its queued action and the token needed for a native replay.
#[derive(Debug)]
pub struct Press<T> {
    pub event: KeyEvent,
    pub action: KeyAction,
    pub replay: T,
}

/// Ownership and coalescing for level keys, separate from passive transport-key observation.
#[derive(Debug)]
pub struct MediaKeys<T> {
    owned: HashSet<(Key, KeyOrigin)>,
    pending: VecDeque<Press<T>>,
    brightness: BrightnessKeys,
    function_keys: Switch,
    volume: Switch,
}

impl<T> Default for MediaKeys<T> {
    fn default() -> Self {
        Self {
            owned: HashSet::new(),
            pending: VecDeque::new(),
            brightness: BrightnessKeys::Enabled,
            function_keys: Switch::On,
            volume: Switch::On,
        }
    }
}

impl<T> MediaKeys<T> {
    /// Applies level-key settings and discards queued work that became stale.
    pub fn configure(&mut self, brightness: BrightnessKeys, function_keys: Switch, volume: Switch) {
        self.pending.retain(|press| match &press.action {
            KeyAction::Brightness(..) => {
                brightness == self.brightness
                    && (!matches!(press.event.key, Key::F14 | Key::F15) || function_keys.enabled())
            }
            KeyAction::Volume(..) | KeyAction::Mute => volume.enabled(),
        });
        self.owned.retain(|(key, _)| match key {
            Key::BrightnessDown | Key::BrightnessUp | Key::F14 | Key::F15 => {
                brightness == BrightnessKeys::Enabled
            }
            _ => volume.enabled(),
        });
        self.brightness = brightness;
        self.function_keys = function_keys;
        self.volume = volume;
    }

    /// Returns an event to macOS or owns its down, repeat and matching release.
    pub fn route(&mut self, event: KeyEvent, replay: T) -> Disposition {
        if event.replay {
            return Disposition::Pass;
        }
        let identity = (event.key, event.origin);
        if event.phase == KeyPhase::Up {
            return if self.owned.remove(&identity) {
                Disposition::Consume
            } else {
                Disposition::Pass
            };
        }
        let owned = self.owned.contains(&identity);
        if owned && (event.phase == KeyPhase::Down || event.key == Key::Mute) {
            return Disposition::Consume;
        }
        if !owned && event.phase == KeyPhase::Repeat {
            return Disposition::Pass;
        }
        let Some(action) = self.action(event) else {
            return if owned {
                Disposition::Consume
            } else {
                Disposition::Pass
            };
        };
        self.owned.insert(identity);
        let press = Press {
            event,
            action,
            replay,
        };
        if event.phase == KeyPhase::Repeat
            && self.pending.back().is_some_and(|last| {
                last.event.phase == KeyPhase::Repeat
                    && (last.event.key, last.event.origin) == identity
            })
        {
            self.pending.pop_back();
        }
        self.pending.push_back(press);
        Disposition::Consume
    }

    fn action(&self, event: KeyEvent) -> Option<KeyAction> {
        let step = match event.modifiers {
            Modifiers::Unmodified => Step::Normal,
            Modifiers::OptionShift => Step::Fine,
            Modifiers::Other if event.phase == KeyPhase::Repeat => Step::Normal,
            Modifiers::Other => return None,
        };
        let direction = match event.key {
            Key::VolumeDown if self.volume.enabled() => {
                return Some(KeyAction::Volume(Direction::Down, step));
            }
            Key::VolumeUp if self.volume.enabled() => {
                return Some(KeyAction::Volume(Direction::Up, step));
            }
            Key::Mute if self.volume.enabled() => return Some(KeyAction::Mute),
            Key::BrightnessDown => Direction::Down,
            Key::BrightnessUp => Direction::Up,
            Key::F14
                if self.function_keys.enabled() && event.modifiers == Modifiers::Unmodified =>
            {
                Direction::Down
            }
            Key::F15
                if self.function_keys.enabled() && event.modifiers == Modifiers::Unmodified =>
            {
                Direction::Up
            }
            _ => return None,
        };
        (self.brightness == BrightnessKeys::Enabled)
            .then_some(KeyAction::Brightness(direction, step))
    }

    /// Takes the next owned action for processing outside the session tap.
    pub fn next_press(&mut self) -> Option<Press<T>> {
        self.pending.pop_front()
    }

    /// Clears ownership and queued work after a tap loss.
    pub fn reset(&mut self) {
        self.owned.clear();
        self.pending.clear();
    }
}

/// The result of handling an owned key on the serial display and audio worker.
#[derive(Debug, PartialEq)]
pub enum KeyFeedback<T> {
    Level(Level),
    Speaker(SpeakerChange),
    Replay(T),
    Cancelled,
}

/// The feature state and active screen snapshot for a queued key.
pub struct KeyState<'a> {
    pub brightness: &'a mut Brightness,
    pub audio: &'a mut AudioLevels,
    pub speakers: &'a mut DisplaySpeakers,
    pub screens: &'a [Screen],
}

impl<T> Press<T> {
    /// Applies brightness or volume, trying monitor speakers before replaying a failed audio key.
    pub fn apply(
        self,
        state: KeyState<'_>,
        hardware: &mut impl DisplayHardware,
        output: &mut impl AudioOutput,
        cancelled: impl Fn() -> bool,
    ) -> KeyFeedback<T> {
        if cancelled() {
            return KeyFeedback::Cancelled;
        }
        let KeyState {
            brightness,
            audio,
            speakers,
            screens,
        } = state;
        let action = match self.action {
            KeyAction::Brightness(direction, step) => {
                let (x, y) = self.event.pointer;
                let Some(id) = screens.iter().find_map(|screen| {
                    let b = screen.bounds;
                    (x >= b.x && x < b.x + b.width && y >= b.y && y < b.y + b.height)
                        .then_some(&screen.id)
                }) else {
                    return KeyFeedback::Replay(self.replay);
                };
                return match brightness.step_while_active(id, direction, step, hardware, &cancelled)
                {
                    _ if cancelled() => KeyFeedback::Cancelled,
                    Ok(level) if hardware.available(id) => KeyFeedback::Level(level),
                    Ok(_) | Err(BrightnessError::Disabled) => KeyFeedback::Cancelled,
                    Err(_) => KeyFeedback::Replay(self.replay),
                };
            }
            KeyAction::Volume(direction, step) => AudioAction::Step(direction, step),
            KeyAction::Mute => AudioAction::MediaMute,
        };
        let Some(target) = OutputTarget::current(output) else {
            return KeyFeedback::Replay(self.replay);
        };
        match audio.run_on_output(action, output, &target, &cancelled) {
            Ok(level) => KeyFeedback::Level(level),
            Err(AudioError::Cancelled) => KeyFeedback::Cancelled,
            Err(AudioError::Unavailable) => {
                let cancelled = || cancelled() || !target.is_current(output);
                let level = if cancelled() {
                    None
                } else {
                    output.display_audio_name().and_then(|name| {
                        speakers.apply_while_active(action, &name, screens, hardware, &cancelled)
                    })
                };
                if cancelled() {
                    return KeyFeedback::Cancelled;
                }
                level.map_or(KeyFeedback::Replay(self.replay), KeyFeedback::Speaker)
            }
        }
    }
}

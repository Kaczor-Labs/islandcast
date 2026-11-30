use std::collections::{HashSet, VecDeque};
use std::time::Duration;

use super::{Brightness, BrightnessKeys, DisplayId, Switch};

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

/// A queued action whose target is captured when the key was received.
#[derive(Debug, PartialEq, Eq)]
pub enum KeyAction {
    Brightness(DisplayId, Direction, Step),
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
            brightness: BrightnessKeys::Native,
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
        self.brightness = brightness;
        self.function_keys = function_keys;
        self.volume = volume;
    }

    /// Returns an event to macOS or owns its down, repeat and matching release.
    pub fn route(&mut self, event: KeyEvent, replay: T, displays: &Brightness) -> Disposition {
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
        let Some(action) = self.action(event, displays) else {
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

    fn action(&self, event: KeyEvent, displays: &Brightness) -> Option<KeyAction> {
        let step = match event.modifiers {
            Modifiers::Unmodified => Step::Normal,
            Modifiers::OptionShift => Step::Fine,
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
            Key::F14 if self.function_keys.enabled() && step == Step::Normal => Direction::Down,
            Key::F15 if self.function_keys.enabled() && step == Step::Normal => Direction::Up,
            _ => return None,
        };
        let id = displays.target_at(event.pointer.0, event.pointer.1, self.brightness)?;
        Some(KeyAction::Brightness(id.clone(), direction, step))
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

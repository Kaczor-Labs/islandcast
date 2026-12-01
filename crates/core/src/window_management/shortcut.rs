// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/HotKeys/Model/ModifierKeyDetector.swift @ 3eaa27dc0a44e7f4ccde7942ee57ddd88e24722a
// Tinycast/Features/HotKeys/Service/KeyShortcut.swift @ f74cd29fb8a51f46c687402ad8347a714e373efd
// Tinycast/Features/HotKeys/Service/ShortcutCaptureSession.swift @ f74cd29fb8a51f46c687402ad8347a714e373efd
// Tinycast/Features/HotKeys/Service/ModifierTapMonitor.swift @ 876b61dc64397444a8f1c45629530e5657552d3e

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::chord::{self, Capture};

pub use crate::chord::{Chord, Modifiers};

/// A physical modifier, with the two sides distinguished where macOS reports them separately.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[repr(u8)]
pub enum ModifierKey {
    LeftCommand,
    RightCommand,
    LeftOption,
    RightOption,
    LeftControl,
    RightControl,
    LeftShift,
    RightShift,
    Function,
}

impl ModifierKey {
    /// Physical modifiers in detection order.
    pub const ALL: [Self; 9] = [
        Self::LeftCommand,
        Self::RightCommand,
        Self::LeftOption,
        Self::RightOption,
        Self::LeftControl,
        Self::RightControl,
        Self::LeftShift,
        Self::RightShift,
        Self::Function,
    ];

    /// Resolves the virtual key code emitted by a modifier transition.
    pub fn from_key_code(code: u16) -> Option<Self> {
        use ModifierKey::*;
        Some(match code {
            55 => LeftCommand,
            54 => RightCommand,
            58 => LeftOption,
            61 => RightOption,
            59 => LeftControl,
            62 => RightControl,
            56 => LeftShift,
            60 => RightShift,
            63 => Function,
            _ => return None,
        })
    }
}

/// How many taps make a modifier-only shortcut.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TapCount {
    Single,
    Double,
}

/// An ordinary chord or a physical modifier tap shortcut.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shortcut {
    Chord(Chord),
    Modifier { key: ModifierKey, taps: TapCount },
}

impl Shortcut {
    /// Returns the keycaps for a result row or a shortcut field.
    pub fn keycaps(self) -> Vec<String> {
        use crate::chord::GLOBE_GLYPH;

        match self {
            Shortcut::Chord(chord) => chord.keycaps(),
            Shortcut::Modifier { key, taps } => {
                let (side, glyph) = match key {
                    ModifierKey::LeftCommand => (Some("L"), "⌘"),
                    ModifierKey::RightCommand => (Some("R"), "⌘"),
                    ModifierKey::LeftOption => (Some("L"), "⌥"),
                    ModifierKey::RightOption => (Some("R"), "⌥"),
                    ModifierKey::LeftControl => (Some("L"), "⌃"),
                    ModifierKey::RightControl => (Some("R"), "⌃"),
                    ModifierKey::LeftShift => (Some("L"), "⇧"),
                    ModifierKey::RightShift => (Some("R"), "⇧"),
                    ModifierKey::Function => (None, GLOBE_GLYPH),
                };
                side.into_iter()
                    .chain([glyph])
                    .chain((taps == TapCount::Double).then_some("×2"))
                    .map(str::to_owned)
                    .collect()
            }
        }
    }

    /// Validates a binding read from storage or received from the recorder.
    pub fn is_valid(self) -> bool {
        match self {
            Self::Chord(chord) => chord.is_valid(),
            Self::Modifier { .. } => true,
        }
    }
}

/// The recorder's response to a non-modifier key-down event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaptureKey {
    Ignore,
    Cancel,
    Clear,
    Bind(Shortcut),
}

/// Applies the recorder's Escape, Delete and ordinary chord rules.
pub fn capture_key(chord: Chord) -> CaptureKey {
    match chord::capture(chord) {
        Capture::Ignore => CaptureKey::Ignore,
        Capture::Cancel => CaptureKey::Cancel,
        Capture::Clear => CaptureKey::Clear,
        Capture::Bind(chord) => CaptureKey::Bind(Shortcut::Chord(chord)),
    }
}

/// Whether a modifier detector is recording or dispatching a binding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TapMode {
    Capture,
    Dispatch,
}

/// The physical modifiers that are currently held.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HeldModifiers(u16);

impl FromIterator<ModifierKey> for HeldModifiers {
    fn from_iter<T: IntoIterator<Item = ModifierKey>>(keys: T) -> Self {
        Self(
            keys.into_iter()
                .fold(0, |flags, key| flags | (1 << key as u8)),
        )
    }
}

impl HeldModifiers {
    fn contains(self, key: ModifierKey) -> bool {
        self.0 & (1 << key as u8) != 0
    }

    fn single(self) -> Option<ModifierKey> {
        if self.0.count_ones() != 1 {
            return None;
        }
        ModifierKey::ALL.into_iter().find(|&key| self.contains(key))
    }
}

/// A modifier snapshot or an event that interrupts a tap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TapEvent {
    Modifiers(HeldModifiers),
    Interrupt,
    Reset,
}

/// Classifies modifier taps using caller-supplied monotonic timestamps.
#[derive(Debug)]
pub struct ModifierTaps {
    mode: TapMode,
    single_bindings: HeldModifiers,
    double_bindings: HeldModifiers,
    held: HeldModifiers,
    pressed: Option<(ModifierKey, Duration)>,
    last_release: Option<(ModifierKey, Duration)>,
    pending: Option<(ModifierKey, Duration)>,
}

impl ModifierTaps {
    const HOLD: Duration = Duration::from_millis(250);
    const BETWEEN: Duration = Duration::from_millis(300);
    const SINGLE_DELAY: Duration = Duration::from_millis(570);

    /// Starts with the keyboard released and the specified single and double tap dispatch
    /// bindings.
    pub fn new(
        mode: TapMode,
        single_bindings: HeldModifiers,
        double_bindings: HeldModifiers,
    ) -> Self {
        Self {
            mode,
            single_bindings,
            double_bindings,
            held: HeldModifiers::default(),
            pressed: None,
            last_release: None,
            pending: None,
        }
    }

    /// Returns the next single-tap deadline, if a timer is needed.
    pub fn deadline(&self) -> Option<Duration> {
        self.pending.map(|(_, at)| at)
    }

    /// Delivers the single tap once its deadline has elapsed.
    pub fn advance(&mut self, now: Duration) -> Option<Shortcut> {
        if self.deadline().is_some_and(|deadline| now >= deadline) {
            let (key, _) = self.pending.take()?;
            return Some(Shortcut::Modifier {
                key,
                taps: TapCount::Single,
            });
        }
        None
    }

    /// Consumes an input event and yields a completed binding when one can be committed.
    pub fn event(&mut self, event: TapEvent, now: Duration) -> Option<Shortcut> {
        let TapEvent::Modifiers(keys) = event else {
            if event == TapEvent::Reset {
                self.held = HeldModifiers::default();
            }
            self.cancel();
            return None;
        };
        let previous = std::mem::replace(&mut self.held, keys);
        if previous == keys {
            return None;
        }
        if keys.0 == 0 {
            let (key, down) = self.pressed.take()?;
            return self.release(key, down, now);
        }
        if let Some(key) = keys.single().filter(|_| previous.0 == 0) {
            if self.pending.is_some_and(|(first, _)| first != key) {
                self.pending = None;
            }
            if self.last_release.is_some_and(|(first, _)| first != key) {
                self.last_release = None;
            }
            self.pressed = Some((key, now));
        } else {
            self.cancel();
        }
        None
    }

    fn release(&mut self, key: ModifierKey, down: Duration, now: Duration) -> Option<Shortcut> {
        self.pending = None;
        let held = now.saturating_sub(down) > Self::HOLD;
        let double = !held
            && self.last_release.is_some_and(|(last, released)| {
                last == key && down.saturating_sub(released) <= Self::BETWEEN
            });
        self.last_release = (!held && !double).then_some((key, now));

        let capture = self.mode == TapMode::Capture;
        let double_enabled = capture || self.double_bindings.contains(key);
        let taps = if held {
            if !capture {
                return None;
            }
            TapCount::Single
        } else if double && double_enabled {
            TapCount::Double
        } else if double_enabled {
            // The source waits for a second tap only when the single tap runs something.
            if capture || self.single_bindings.contains(key) {
                self.pending = Some((key, now.saturating_add(Self::SINGLE_DELAY)));
            }
            return None;
        } else {
            self.last_release = None;
            TapCount::Single
        };
        Some(Shortcut::Modifier { key, taps })
    }

    fn cancel(&mut self) {
        self.pressed = None;
        self.last_release = None;
        self.pending = None;
    }
}

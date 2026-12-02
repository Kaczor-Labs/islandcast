//! Display and sound preferences, input policy, and island feedback.

mod audio;
mod brightness;
mod ddc;
mod input;
mod last_player;
mod music;
#[cfg(feature = "storage")]
mod preferences;
mod speakers;
mod toggle;
mod worker;

pub use audio::*;
pub use brightness::*;
pub use ddc::*;
pub use input::*;
pub use last_player::LastPlayer;
pub use music::*;
#[cfg(feature = "storage")]
pub use preferences::*;
pub use speakers::*;
pub use toggle::Toggle;
pub use worker::DisplayWorker;

use std::time::Duration;

/// Shared island level data with the display label, icon choice and scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level {
    Brightness {
        level: BrightnessLevel,
    },
    Volume {
        volume: Option<Fraction>,
        muted: bool,
    },
}

/// The icon role for a level without prescribing a view or icon set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LevelIcon {
    Sun,
    DimmedSun,
    Speaker,
    MutedSpeaker,
}

impl Level {
    /// Returns the accessible label for the kind of level.
    pub fn label(self) -> &'static str {
        match self {
            Self::Brightness { .. } => "Brightness",
            Self::Volume { .. } => "Volume",
        }
    }

    /// Returns the icon role corresponding to the actual brightness or mute state.
    pub fn icon(self) -> LevelIcon {
        match self {
            Self::Brightness { level } if level.picture() < 1.0 => LevelIcon::DimmedSun,
            Self::Brightness { .. } => LevelIcon::Sun,
            Self::Volume { muted: true, .. } => LevelIcon::MutedSpeaker,
            Self::Volume { .. } => LevelIcon::Speaker,
        }
    }

    /// Returns the fraction the island should fill.
    pub fn fraction(self) -> Fraction {
        match self {
            Self::Brightness { level } => level.fraction(),
            Self::Volume {
                volume,
                muted: false,
            } => volume.unwrap_or(Fraction::ZERO),
            Self::Volume { muted: true, .. } => Fraction::ZERO,
        }
    }

    /// Returns the whole percent shown in the island and exposed to accessibility.
    pub fn percent(self) -> u8 {
        self.fraction().percent()
    }

    /// Returns the lifetime of a level update.
    pub const DWELL: Duration = Duration::from_millis(1500);
}

/// Latest level with a single deadline, independent of where the island renders it.
#[derive(Debug, Default)]
pub struct LevelPresentation(Option<(Level, Duration)>);

impl LevelPresentation {
    /// Replaces the level and returns its new one-shot expiry deadline.
    pub fn show(&mut self, level: Level, now: Duration) -> Duration {
        let deadline = now.saturating_add(Level::DWELL);
        self.0 = Some((level, deadline));
        deadline
    }

    /// Returns the current one-shot expiry deadline, if a level is visible.
    pub fn deadline(&self) -> Option<Duration> {
        self.0.map(|(_, deadline)| deadline)
    }

    /// Returns the current level and clears it when its deadline has elapsed.
    pub fn current(&mut self, now: Duration) -> Option<Level> {
        if self.0.is_some_and(|(_, expires)| now >= expires) {
            self.0 = None;
        }
        self.0.map(|(level, _)| level)
    }
}

/// A finite fraction clamped to 0 through 1.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Fraction(f32);

impl Fraction {
    pub const ZERO: Self = Self(0.0);
    pub const HALF: Self = Self(0.5);
    pub const FULL: Self = Self(1.0);

    /// Clamps finite values and rejects NaN and infinity.
    pub fn new(value: f32) -> Option<Self> {
        value.is_finite().then(|| Self(value.clamp(0.0, 1.0)))
    }

    /// Returns the normalized value.
    pub fn get(self) -> f32 {
        self.0
    }

    /// Rounds to the nearest whole percent.
    pub fn percent(self) -> u8 {
        (self.0 * 100.0).round() as u8
    }
}

/// Whether a setting is enabled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Switch {
    Off,
    #[default]
    On,
}

impl Switch {
    /// Returns whether the setting is on.
    pub fn enabled(self) -> bool {
        self == Self::On
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod display_tests;

/// The independent controls under Display & Sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    DisplayBrightness,
    ExtraDimming,
    StopMusicOpening,
    VolumeInIsland,
}

impl Toggle {
    pub const ALL: [Self; 4] = [
        Self::DisplayBrightness,
        Self::ExtraDimming,
        Self::StopMusicOpening,
        Self::VolumeInIsland,
    ];

    /// Returns the Settings label.
    pub fn label(self) -> &'static str {
        match self {
            Self::DisplayBrightness => "Display Brightness",
            Self::ExtraDimming => "Extra dimming",
            Self::StopMusicOpening => "Stop Apple Music opening on media keys",
            Self::VolumeInIsland => "Volume in Island",
        }
    }

    #[cfg(feature = "storage")]
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::DisplayBrightness => "displayBrightness",
            Self::ExtraDimming => "extraDimming",
            Self::StopMusicOpening => "musicBlockAppleMusic",
            Self::VolumeInIsland => "volumeLevels",
        }
    }

    /// Searches labels and related terms in Settings order.
    pub fn search(query: &str) -> impl Iterator<Item = Self> {
        let query = query.trim().to_lowercase();
        Self::ALL.into_iter().filter(move |toggle| {
            let terms = match toggle {
                Self::DisplayBrightness => "display screen brightness",
                Self::ExtraDimming => "screen shade dimming",
                Self::StopMusicOpening => "sound play pause media keys",
                Self::VolumeInIsland => "sound volume mute level",
            };
            query
                .split_whitespace()
                .all(|word| terms.contains(word) || toggle.label().to_lowercase().contains(word))
        })
    }
}

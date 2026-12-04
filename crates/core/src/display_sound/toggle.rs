/// The controls under Display & Sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    DisplayBrightness,
    ExtraDimming,
    StopMusicOpening,
    ResumeLastPlayer,
    VolumeInIsland,
}

impl Toggle {
    pub const ALL: [Self; 5] = [
        Self::DisplayBrightness,
        Self::ExtraDimming,
        Self::StopMusicOpening,
        Self::ResumeLastPlayer,
        Self::VolumeInIsland,
    ];

    /// Returns the Settings label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::DisplayBrightness => "Display Brightness",
            Self::ExtraDimming => "Extra dimming",
            Self::StopMusicOpening => "Stop Apple Music opening on media keys",
            Self::ResumeLastPlayer => "Play key resumes the last player",
            Self::VolumeInIsland => "Volume in Island",
        }
    }

    /// Describes which player can be resumed from the media key.
    pub const RESUME_DESCRIPTION: &str =
        "When nothing is playing, the play key resumes Spotify if you played it last.";

    #[cfg(feature = "storage")]
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::DisplayBrightness => "displayBrightness",
            Self::ExtraDimming => "extraDimming",
            Self::StopMusicOpening => "musicBlockAppleMusic",
            Self::ResumeLastPlayer => "musicBlockResumeLastPlayer",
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
                Self::ResumeLastPlayer => Self::RESUME_DESCRIPTION,
                Self::VolumeInIsland => "sound volume mute level",
            };
            let terms = terms.to_lowercase();
            let label = toggle.label().to_lowercase();
            query
                .split_whitespace()
                .all(|word| terms.contains(word) || label.contains(word))
        })
    }
}

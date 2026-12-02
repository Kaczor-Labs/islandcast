//! Built-in command metadata and user preferences shared by search and Settings.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[cfg(feature = "storage")]
use super::{Store, StoreError};

#[cfg(feature = "storage")]
const SETTINGS: &str = "settings";

/// Preferences for the feature switches and built-in commands.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct Settings {
    pub downloads: bool,
    pub fast_downloads: bool,
    pub distill: bool,
    pub timestamps: bool,
    pub markdown_folder: Option<PathBuf>,
    pub torrents: bool,
    pub bonding: bool,
    pub small_tools: bool,
    pub scripts: bool,
    pub english_numbers: bool,
    pub timer: bool,
    pub commands: BTreeMap<Builtin, CommandPreferences>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            downloads: false,
            fast_downloads: false,
            distill: true,
            timestamps: false,
            markdown_folder: None,
            torrents: false,
            bonding: false,
            small_tools: false,
            scripts: false,
            english_numbers: false,
            timer: true,
            commands: BTreeMap::new(),
        }
    }
}

/// The user controls attached to a command's stable identity.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct CommandPreferences {
    pub alias: String,
    pub shortcut: Option<String>,
    pub shown: bool,
}

impl Default for CommandPreferences {
    fn default() -> Self {
        Self {
            alias: String::new(),
            shortcut: None,
            shown: true,
        }
    }
}

impl CommandPreferences {
    /// Returns the recorded physical chord, if one is stored.
    pub fn chord(&self) -> Option<crate::chord::Chord> {
        serde_json::from_str(self.shortcut.as_deref()?).ok()
    }

    /// Retains the chord even while the command is hidden.
    pub fn set_chord(&mut self, chord: Option<crate::chord::Chord>) {
        self.shortcut = chord.and_then(|chord| serde_json::to_string(&chord).ok());
    }
}

/// A feature command with a stable identity across alias and visibility edits.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Builtin {
    Video,
    Audio,
    Transcript,
    Webpage,
    AddToDistill,
    RunDistill,
    TorrentClipboard,
    TorrentFile,
    CancelTorrents,
    Password,
    ShortLink,
    AirDrop,
    CleanUrl,
    CalculatorHistory,
    StartTimer,
    Timer5,
    Timer10,
    Timer15,
    Timer25,
    PauseResumeTimer,
    AddTimerMinute,
    StopTimer,
}

impl Builtin {
    pub const ALL: [Self; 22] = [
        Self::Video,
        Self::Audio,
        Self::Transcript,
        Self::Webpage,
        Self::AddToDistill,
        Self::RunDistill,
        Self::TorrentClipboard,
        Self::TorrentFile,
        Self::CancelTorrents,
        Self::Password,
        Self::ShortLink,
        Self::AirDrop,
        Self::CleanUrl,
        Self::CalculatorHistory,
        Self::StartTimer,
        Self::Timer5,
        Self::Timer10,
        Self::Timer15,
        Self::Timer25,
        Self::PauseResumeTimer,
        Self::AddTimerMinute,
        Self::StopTimer,
    ];

    /// The Timer feature's commands, as Settings lists them.
    pub const TIMER: [Self; 8] = [
        Self::StartTimer,
        Self::Timer5,
        Self::Timer10,
        Self::Timer15,
        Self::Timer25,
        Self::PauseResumeTimer,
        Self::AddTimerMinute,
        Self::StopTimer,
    ];
    pub const SMALL_TOOLS: [Self; 4] = [
        Self::Password,
        Self::ShortLink,
        Self::AirDrop,
        Self::CleanUrl,
    ];

    /// Stable launcher row identifier.
    pub fn entry_id(self) -> &'static str {
        match self {
            Self::Video => "downloads-extras:download-video",
            Self::Audio => "downloads-extras:download-audio",
            Self::Transcript => "downloads-extras:download-transcript",
            Self::Webpage => "downloads-extras:save-webpage",
            Self::AddToDistill => "downloads-extras:add-to-distill",
            Self::RunDistill => "downloads-extras:run-distill",
            Self::TorrentClipboard => "downloads-extras:torrent-clipboard",
            Self::TorrentFile => "downloads-extras:torrent-file",
            Self::CancelTorrents => "downloads-extras:cancel-torrents",
            Self::Password => "downloads-extras:password",
            Self::ShortLink => "downloads-extras:short-link",
            Self::AirDrop => "downloads-extras:air-drop",
            Self::CleanUrl => "downloads-extras:clean-url",
            Self::CalculatorHistory => "downloads-extras:calculator-history",
            Self::StartTimer => "downloads-extras:timer",
            Self::Timer5 => "downloads-extras:timer-5m",
            Self::Timer10 => "downloads-extras:timer-10m",
            Self::Timer15 => "downloads-extras:timer-15m",
            Self::Timer25 => "downloads-extras:timer-25m",
            Self::PauseResumeTimer => "downloads-extras:timer-pause-resume",
            Self::AddTimerMinute => "downloads-extras:timer-add-minute",
            Self::StopTimer => "downloads-extras:timer-stop",
        }
    }

    /// Finds the feature command associated with a launcher entry.
    pub fn for_entry(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|command| command.entry_id() == id)
    }

    /// The reference SF Symbol used in the launcher and command settings.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Audio => "waveform",
            Self::Transcript => "text.bubble",
            Self::Webpage => "doc.text",
            Self::AddToDistill => "text.badge.plus",
            Self::RunDistill => "play",
            Self::TorrentClipboard => "arrow.down.doc",
            Self::TorrentFile => "doc.badge.arrow.up",
            Self::CancelTorrents => "xmark.circle",
            Self::Password => "key.fill",
            Self::ShortLink => "link",
            Self::AirDrop => "airplayaudio",
            Self::CleanUrl => "wand.and.stars",
            Self::CalculatorHistory => "plus.forwardslash.minus",
            Self::StartTimer | Self::Timer5 | Self::Timer10 | Self::Timer15 | Self::Timer25 => {
                "timer"
            }
            Self::PauseResumeTimer => "playpause",
            Self::AddTimerMinute => "plus.circle",
            Self::StopTimer => "stop.circle",
        }
    }

    /// The tile colour: Tinycast's for Calculator History, the launcher's own otherwise.
    pub fn tint(self) -> crate::IconTint {
        match self {
            Self::CalculatorHistory => crate::IconTint::Green,
            command if Self::TIMER.contains(&command) => crate::IconTint::Orange,
            _ => crate::IconTint::Cyan,
        }
    }

    /// Returns the launcher title and additional search terms.
    pub fn metadata(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Video => ("Download Video", &[]),
            Self::Audio => ("Download Audio", &[]),
            Self::Transcript => ("Download Transcript", &["youtube"]),
            Self::Webpage => ("Save Webpage as Markdown", &[]),
            Self::AddToDistill => ("Add Links to Distill", &[]),
            Self::RunDistill => ("Run Distill", &[]),
            Self::TorrentClipboard => ("Download Torrent from Clipboard", &[]),
            Self::TorrentFile => ("Open Torrent File…", &[]),
            Self::CancelTorrents => ("Cancel All Torrents", &[]),
            Self::Password => ("Generate Password", &["random", "secure"]),
            Self::ShortLink => ("Shorten Link", &["url", "tinyurl"]),
            Self::AirDrop => ("AirDrop Selected Files", &["share", "finder"]),
            Self::CleanUrl => (
                "Clean URL",
                &["link", "tracking", "utm", "strip", "clipboard"],
            ),
            Self::CalculatorHistory => ("Calculator History", &[]),
            Self::StartTimer => ("Timer", &["countdown", "start timer"]),
            Self::Timer5 => ("Timer 5m", &["countdown"]),
            Self::Timer10 => ("Timer 10m", &["countdown"]),
            Self::Timer15 => ("Timer 15m", &["countdown"]),
            Self::Timer25 => ("Timer 25m", &["countdown", "focus"]),
            Self::PauseResumeTimer => ("Pause / Resume Timer", &["countdown"]),
            Self::AddTimerMinute => ("Add 1 Minute", &["timer", "countdown"]),
            Self::StopTimer => ("Stop Timer", &["cancel", "countdown"]),
        }
    }

    /// Reports whether the command may dispatch, including via its shortcut.
    pub fn enabled(self, settings: &Settings) -> bool {
        match self {
            Self::Video | Self::Audio | Self::Transcript | Self::Webpage => settings.downloads,
            Self::AddToDistill | Self::RunDistill => settings.distill,
            Self::TorrentClipboard | Self::TorrentFile | Self::CancelTorrents => settings.torrents,
            Self::Password | Self::ShortLink | Self::AirDrop | Self::CleanUrl => {
                settings.small_tools
            }
            Self::CalculatorHistory => true,
            Self::StartTimer
            | Self::Timer5
            | Self::Timer10
            | Self::Timer15
            | Self::Timer25
            | Self::PauseResumeTimer
            | Self::AddTimerMinute
            | Self::StopTimer => settings.timer,
        }
    }

    /// The length a preset Timer command starts.
    pub fn timer_preset(self) -> Option<std::time::Duration> {
        let minutes = match self {
            Self::Timer5 => 5,
            Self::Timer10 => 10,
            Self::Timer15 => 15,
            Self::Timer25 => 25,
            _ => return None,
        };
        Some(std::time::Duration::from_secs(minutes * 60))
    }
}

impl Settings {
    #[cfg(feature = "storage")]
    /// Reads saved settings or the feature defaults.
    pub fn load(store: &Store) -> Result<Self, StoreError> {
        Ok(store.read(SETTINGS)?.unwrap_or_default())
    }

    #[cfg(feature = "storage")]
    /// Applies a settings edit against the current saved value in one transaction.
    pub fn edit(store: &mut Store, edit: impl FnOnce(&mut Self)) -> Result<(), StoreError> {
        store.update(SETTINGS, |settings| {
            edit(settings);
            Ok(())
        })
    }

    /// Returns preferences for a command, applying fresh-install defaults.
    pub fn command(&self, id: Builtin) -> CommandPreferences {
        self.commands.get(&id).cloned().unwrap_or_default()
    }

    /// Returns enabled and shown built-ins matching the name, alias or keywords.
    pub fn search(&self, query: &str) -> impl Iterator<Item = Builtin> + '_ {
        let query = query.trim().to_lowercase();
        Builtin::ALL.into_iter().filter(move |id| {
            let prefs = self.command(*id);
            let (title, terms) = id.metadata();
            id.enabled(self) && prefs.shown && matches(&query, title, &prefs.alias, terms)
        })
    }

    /// Returns a bound command and whether dispatch is allowed, even if hidden.
    pub fn shortcut(&self, shortcut: &str) -> Option<(Builtin, bool)> {
        self.commands.iter().find_map(|(&id, prefs)| {
            (prefs.shortcut.as_deref() == Some(shortcut)).then(|| (id, id.enabled(self)))
        })
    }

    /// Returns whether Settings should offer Wi-Fi and USB iPhone bonding.
    pub fn offers_bonding(&self) -> bool {
        self.torrents || (self.downloads && self.fast_downloads)
    }
}

pub(super) fn matches(query: &str, title: &str, alias: &str, terms: &[&str]) -> bool {
    let title = title.to_lowercase();
    let alias = alias.to_lowercase();
    query.split_whitespace().all(|word| {
        title.contains(word) || alias.contains(word) || terms.iter().any(|term| term.contains(word))
    })
}

#[cfg(all(test, feature = "storage"))]
mod tests {
    use super::*;

    #[test]
    fn disabled_and_hidden_commands_keep_their_bindings() {
        let mut store = Store::memory();
        Settings::edit(&mut store, |settings| {
            settings.commands.insert(
                Builtin::Video,
                CommandPreferences {
                    alias: "movie".into(),
                    shortcut: Some("cmd-v".into()),
                    shown: false,
                },
            );
        })
        .unwrap();
        let settings = Settings::load(&store).unwrap();
        assert_eq!(settings.shortcut("cmd-v"), Some((Builtin::Video, false)));
        assert_eq!(settings.search("movie").count(), 0);
        Settings::edit(&mut store, |settings| {
            settings.downloads = true;
            settings.commands.get_mut(&Builtin::Video).unwrap().shown = true;
        })
        .unwrap();
        let settings = Settings::load(&store).unwrap();
        assert_eq!(
            settings.search("movie").collect::<Vec<_>>(),
            [Builtin::Video]
        );
        assert_eq!(
            settings.search("youtube").collect::<Vec<_>>(),
            [Builtin::Transcript]
        );
    }
}

// Playback rules derived from Vorssaint Utils, GPL-3.0-or-later,
// Sources/Vorssaint/Services/Audio/MusicLaunchBlocker.swift, faada18d.

use super::{Key, Switch};

/// A player whose distributed playback announcements are recognized.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LastPlayer {
    Spotify,
    AppleMusic,
}

impl LastPlayer {
    /// Players to observe while the Music launch blocker is enabled.
    pub const ALL: [Self; 2] = [Self::Spotify, Self::AppleMusic];

    /// The stable identifier used to persist the player and find its running process.
    pub const fn bundle_id(self) -> &'static str {
        match self {
            Self::Spotify => "com.spotify.client",
            Self::AppleMusic => "com.apple.Music",
        }
    }

    /// The distributed notification each player posts as its playback state changes.
    pub const fn announcement(self) -> &'static str {
        match self {
            Self::Spotify => "com.spotify.client.PlaybackStateChanged",
            Self::AppleMusic => "com.apple.Music.playerInfo",
        }
    }

    /// Recognizes the saved bundle identifier of a known player.
    pub fn from_bundle_id(bundle_id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|player| player.bundle_id() == bundle_id)
    }

    /// Records a known player only when it reports that it started or continued playing.
    pub fn playing(announcement: &str, state: Option<&str>) -> Option<Self> {
        if !state.is_some_and(|state| state.eq_ignore_ascii_case("playing")) {
            return None;
        }
        Self::ALL
            .into_iter()
            .find(|player| player.announcement() == announcement)
    }

    /// Decides whether a successfully blocked launch should hand Play to Spotify.
    pub fn should_resume(last: Option<Self>, key: Key, setting: Switch) -> bool {
        setting.enabled() && key == Key::PlayPause && last == Some(Self::Spotify)
    }
}

#[cfg(test)]
mod tests {
    use super::{Key, LastPlayer, Switch};

    #[test]
    fn only_a_known_playing_announcement_replaces_the_saved_player() {
        let spotify = "com.spotify.client.PlaybackStateChanged";
        let music = "com.apple.Music.playerInfo";
        assert_eq!(
            LastPlayer::playing(spotify, Some("Playing")),
            Some(LastPlayer::Spotify)
        );
        assert_eq!(
            LastPlayer::playing(music, Some("PLAYING")),
            Some(LastPlayer::AppleMusic)
        );
        for state in [Some("Paused"), Some("Stopped"), Some(""), None] {
            assert_eq!(LastPlayer::playing(spotify, state), None, "{state:?}");
        }
        assert_eq!(
            LastPlayer::playing("org.example.player", Some("Playing")),
            None
        );
        assert_eq!(LastPlayer::from_bundle_id("org.example.player"), None);
    }

    #[test]
    fn only_play_resumes_spotify_with_resume_enabled() {
        let spotify = Some(LastPlayer::Spotify);
        assert!(LastPlayer::should_resume(
            spotify,
            Key::PlayPause,
            Switch::On
        ));
        assert!(!LastPlayer::should_resume(
            spotify,
            Key::PlayPause,
            Switch::Off
        ));
        assert!(!LastPlayer::should_resume(None, Key::PlayPause, Switch::On));
        assert!(!LastPlayer::should_resume(
            Some(LastPlayer::AppleMusic),
            Key::PlayPause,
            Switch::On,
        ));
        for key in [Key::Next, Key::Previous, Key::FastForward, Key::Rewind] {
            assert!(
                !LastPlayer::should_resume(spotify, key, Switch::On),
                "{key:?}"
            );
        }
    }
}

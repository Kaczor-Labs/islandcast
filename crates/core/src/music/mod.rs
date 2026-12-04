//! Now Playing: what a music app plays, how far it has got, and what the closed island shows.
//!
//! Every time here is a monotonic `Duration` the caller reads from one clock. Nothing in this
//! module asks for time, so a paused or stopped player needs no timer.

use std::time::Duration;

use crate::launcher::index::{Entry, Kind};

/// A music app whose playback announcements and controls the island understands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    AppleMusic,
    Spotify,
}

impl Source {
    pub const ALL: [Self; 2] = [Self::AppleMusic, Self::Spotify];

    pub const fn bundle_id(self) -> &'static str {
        match self {
            Self::AppleMusic => "com.apple.Music",
            Self::Spotify => "com.spotify.client",
        }
    }

    /// The distributed notification the app posts each time its playback changes.
    pub const fn announcement(self) -> &'static str {
        match self {
            Self::AppleMusic => "com.apple.Music.playerInfo",
            Self::Spotify => "com.spotify.client.PlaybackStateChanged",
        }
    }

    /// The announcement's key for the track length, in milliseconds for both apps.
    pub const fn duration_key(self) -> &'static str {
        match self {
            Self::AppleMusic => "Total Time",
            Self::Spotify => "Duration",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::AppleMusic => "Music",
            Self::Spotify => "Spotify",
        }
    }

    pub fn from_announcement(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|source| source.announcement() == name)
    }

    /// How many seconds one unit of the snapshot's track length is.
    fn snapshot_duration_unit(self) -> f64 {
        match self {
            Self::AppleMusic => 1.0,
            Self::Spotify => 0.001,
        }
    }
}

/// The announcement's other keys, the same for both apps.
pub mod key {
    pub const STATE: &str = "Player State";
    pub const TITLE: &str = "Name";
    pub const ARTIST: &str = "Artist";
    pub const ALBUM: &str = "Album";
    /// Seconds into the track. Only Spotify sends it.
    pub const POSITION: &str = "Playback Position";
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlaybackState {
    Playing,
    Paused,
    #[default]
    Stopped,
}

impl PlaybackState {
    /// Reads the state either app reports, in any letter case.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        [Self::Playing, Self::Paused, Self::Stopped]
            .into_iter()
            .find(|state| state.label().eq_ignore_ascii_case(text))
    }

    fn label(self) -> &'static str {
        match self {
            Self::Playing => "playing",
            Self::Paused => "paused",
            Self::Stopped => "stopped",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: Option<Duration>,
}

/// The fields of one playback announcement, read by key from its user info.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Announcement<'a> {
    pub state: Option<&'a str>,
    pub title: Option<&'a str>,
    pub artist: Option<&'a str>,
    pub album: Option<&'a str>,
    /// Milliseconds, from [`Source::duration_key`].
    pub duration: Option<f64>,
    /// Seconds, from [`key::POSITION`].
    pub position: Option<f64>,
}

/// One thing an app said about its playback, from an announcement or a snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub source: Source,
    pub state: PlaybackState,
    pub track: Option<Track>,
    pub position: Option<Duration>,
}

impl Report {
    /// `None` when the announcement carries no state the island knows.
    pub fn from_announcement(source: Source, announcement: &Announcement<'_>) -> Option<Self> {
        let state = PlaybackState::parse(announcement.state?)?;
        let track =
            (announcement.title.is_some() || announcement.artist.is_some()).then(|| Track {
                title: announcement.title.unwrap_or_default().to_owned(),
                artist: announcement.artist.unwrap_or_default().to_owned(),
                album: announcement.album.unwrap_or_default().to_owned(),
                duration: announcement.duration.and_then(|ms| seconds(ms / 1000.0)),
            });
        Some(Self {
            source,
            state,
            track,
            position: announcement.position.and_then(seconds),
        })
    }

    /// Reads what [`snapshot_script`] prints. `None` when the app is closed or the text is not
    /// the script's.
    pub fn from_snapshot(source: Source, output: &str) -> Option<Self> {
        let mut fields = output.trim_end_matches(['\n', '\r']).split(FIELD_SEPARATOR);
        let state = PlaybackState::parse(fields.next()?)?;
        if state == PlaybackState::Stopped {
            return Some(Self {
                source,
                state,
                track: None,
                position: None,
            });
        }
        let [title, artist, album, duration, position] =
            std::array::from_fn(|_| fields.next().unwrap_or_default());
        let duration =
            number(duration).and_then(|value| seconds(value * source.snapshot_duration_unit()));
        Some(Self {
            source,
            state,
            track: Some(Track {
                title: title.to_owned(),
                artist: artist.to_owned(),
                album: album.to_owned(),
                duration,
            }),
            position: number(position).and_then(seconds),
        })
    }
}

/// Reads a number AppleScript printed with either decimal mark.
fn number(text: &str) -> Option<f64> {
    text.trim().replace(',', ".").parse().ok()
}

fn seconds(value: f64) -> Option<Duration> {
    Duration::try_from_secs_f64(value).ok()
}

/// A track and where in it the app was at `sampled_at`.
#[derive(Clone, Debug, PartialEq)]
pub struct NowPlaying {
    source: Source,
    track: Track,
    state: PlaybackState,
    position: Duration,
    sampled_at: Duration,
}

impl NowPlaying {
    pub fn source(&self) -> Source {
        self.source
    }

    pub fn track(&self) -> &Track {
        &self.track
    }

    pub fn state(&self) -> PlaybackState {
        self.state
    }

    /// How far into the track playback is at `now`: the sample, moved on by the time since it
    /// while playing, and never past the track's end.
    pub fn elapsed(&self, now: Duration) -> Duration {
        let elapsed = match self.state {
            PlaybackState::Playing => self
                .position
                .saturating_add(now.saturating_sub(self.sampled_at)),
            PlaybackState::Paused | PlaybackState::Stopped => self.position,
        };
        self.track
            .duration
            .map_or(elapsed, |duration| elapsed.min(duration))
    }

    /// The elapsed share of the track, 0 through 1. `None` while the length is unknown.
    pub fn progress(&self, now: Duration) -> Option<f32> {
        let duration = self.track.duration.filter(|duration| !duration.is_zero())?;
        Some((self.elapsed(now).as_secs_f64() / duration.as_secs_f64()) as f32)
    }
}

/// What the closed island shows while a track plays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub title: String,
    pub source: Source,
}

/// The latest playback the apps reported, kept only while the feature is on.
#[derive(Debug, Default)]
pub struct Player {
    enabled: bool,
    current: Option<NowPlaying>,
}

impl Player {
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn enable(&mut self) {
        self.enabled = true;
    }

    /// Turns the feature off and forgets the track.
    pub fn disable(&mut self) {
        self.enabled = false;
        self.current = None;
    }

    pub fn now_playing(&self) -> Option<&NowPlaying> {
        self.current.as_ref()
    }

    /// Takes one report received at `now`. Returns whether what the island shows changed.
    ///
    /// Another app's pause or stop leaves a playing app in place; its play takes over.
    pub fn apply(&mut self, report: Report, now: Duration) -> bool {
        if !self.enabled {
            return false;
        }
        let same_source = self
            .current
            .as_ref()
            .filter(|current| current.source == report.source);
        if same_source.is_none()
            && report.state != PlaybackState::Playing
            && self
                .current
                .as_ref()
                .is_some_and(|current| current.state == PlaybackState::Playing)
        {
            return false;
        }
        let track = report
            .track
            .or_else(|| same_source.map(|current| current.track.clone()))
            .unwrap_or_default();
        let same_track = same_source.is_some_and(|current| current.track == track);
        let position = match (report.state, report.position) {
            (PlaybackState::Stopped, _) => Duration::ZERO,
            (_, Some(position)) => position,
            _ if same_track => same_source.map_or(Duration::ZERO, |current| current.elapsed(now)),
            _ => Duration::ZERO,
        };
        let next = NowPlaying {
            source: report.source,
            track,
            state: report.state,
            position,
            sampled_at: now,
        };
        let changed = self.current.as_ref().is_none_or(|current| {
            current.source != next.source
                || current.state != next.state
                || current.track != next.track
                || (report.position.is_some() && current.elapsed(now) != next.position)
        });
        self.current = Some(next);
        changed
    }

    /// The closed island's line: only while the feature is on and a track plays.
    pub fn closed_summary(&self) -> Option<Summary> {
        let current = self
            .current
            .as_ref()
            .filter(|current| self.enabled && current.state == PlaybackState::Playing)?;
        let title = if current.track.title.trim().is_empty() {
            current.source.name().to_owned()
        } else {
            current.track.title.clone()
        };
        Some(Summary {
            title,
            source: current.source,
        })
    }
}

/// A transport button on the Now Playing page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    PlayPause,
    Previous,
    Next,
}

impl Control {
    pub const ALL: [Self; 3] = [Self::PlayPause, Self::Previous, Self::Next];

    fn verb(self) -> &'static str {
        match self {
            Self::PlayPause => "playpause",
            Self::Previous => "previous track",
            Self::Next => "next track",
        }
    }

    /// AppleScript that sends the control to `source` only if it is already running.
    pub fn script(self, source: Source) -> String {
        let id = source.bundle_id();
        format!(
            "if application id \"{id}\" is running then\n\ttell application id \"{id}\" to {}\nend if",
            self.verb()
        )
    }
}

/// Separates the snapshot's fields: no track title holds it.
const FIELD_SEPARATOR: char = '\u{1f}';

/// AppleScript that prints `source`'s state and, unless stopped, its track and position,
/// without launching a closed app. [`Report::from_snapshot`] reads its output.
pub fn snapshot_script(source: Source) -> String {
    let id = source.bundle_id();
    format!(
        "if application id \"{id}\" is running then
	tell application id \"{id}\"
		set s to (player state as text)
		if s is \"stopped\" then return s
		set t to current track
		set d to character id 31
		return s & d & (name of t) & d & (artist of t) & d & (album of t) & d & ((duration of t) as text) & d & ((player position) as text)
	end tell
end if
return \"\""
    )
}

/// `m:ss`, or `h:mm:ss` from an hour up.
pub fn clock_text(time: Duration) -> String {
    let total = time.as_secs();
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// The launcher's music rows, listed only while the feature is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    NowPlaying,
    PlayPause,
}

impl Command {
    pub const ALL: [Self; 2] = [Self::NowPlaying, Self::PlayPause];

    pub fn id(self) -> &'static str {
        match self {
            Self::NowPlaying => "music:now-playing",
            Self::PlayPause => "music:play-pause",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|command| command.id() == id)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::NowPlaying => "Now Playing",
            Self::PlayPause => "Play or Pause Music",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::NowPlaying => "music.note",
            Self::PlayPause => "playpause.fill",
        }
    }

    pub fn entry(self) -> Entry {
        let mut entry = Entry::new(self.id(), self.title(), Kind::Command);
        entry.symbol = Some(self.symbol().to_owned());
        entry.keywords = ["music", "song", "track", "spotify", "player"]
            .map(str::to_owned)
            .to_vec();
        entry.build_search_profile();
        entry
    }
}

#[cfg(test)]
mod tests;

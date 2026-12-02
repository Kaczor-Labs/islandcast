use std::time::Duration;

use core_rules::music::{self, Announcement, Control, PlaybackState, Player, Report, Source};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub(in crate::native) struct Input {
    now_ms: u64,
    #[serde(flatten)]
    event: Event,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum App {
    Music,
    Spotify,
}

impl From<App> for Source {
    fn from(app: App) -> Self {
        match app {
            App::Music => Self::AppleMusic,
            App::Spotify => Self::Spotify,
        }
    }
}

fn name(source: Source) -> &'static str {
    match source {
        Source::AppleMusic => "music",
        Source::Spotify => "spotify",
    }
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event {
    Tick,
    Enable,
    Disable,
    Script {
        source: App,
    },
    Control {
        control: Action,
        running: Vec<App>,
    },
    Snapshot {
        source: App,
        output: String,
    },
    Announcement {
        source: App,
        state: Option<String>,
        title: Option<String>,
        artist: Option<String>,
        album: Option<String>,
        duration: Option<f64>,
        position: Option<f64>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    PlayPause,
    Previous,
    Next,
}

impl Input {
    pub(in crate::native) fn apply(self, player: &mut Player) -> Value {
        let now = Duration::from_millis(self.now_ms);
        let mut script = None;
        let mut target = None;
        match self.event {
            Event::Tick => {}
            Event::Enable => player.enable(),
            Event::Disable => player.disable(),
            _ if !player.is_enabled() => {}
            Event::Script { source } => script = Some(music::snapshot_script(source.into())),
            Event::Control { control, running } => {
                let source = player
                    .now_playing()
                    .map(|current| current.source())
                    .or_else(|| running.first().copied().map(Source::from));
                if let Some(source) = source {
                    let control = match control {
                        Action::PlayPause => Control::PlayPause,
                        Action::Previous => Control::Previous,
                        Action::Next => Control::Next,
                    };
                    script = Some(control.script(source));
                    target = Some(name(source));
                }
            }
            Event::Snapshot { source, output } => {
                if let Some(report) = Report::from_snapshot(source.into(), &output) {
                    player.apply(report, now);
                }
            }
            Event::Announcement {
                source,
                state,
                title,
                artist,
                album,
                duration,
                position,
            } => {
                let announcement = Announcement {
                    state: state.as_deref(),
                    title: title.as_deref(),
                    artist: artist.as_deref(),
                    album: album.as_deref(),
                    duration,
                    position,
                };
                if let Some(report) = Report::from_announcement(source.into(), &announcement) {
                    player.apply(report, now);
                }
            }
        }
        let current = player.now_playing();
        json!({
            "badge": player.closed_summary().map(|summary| summary.title),
            "script": script, "target": target,
            "title": current.map(|item| item.track().title.as_str()),
            "artist": current.map(|item| item.track().artist.as_str()),
            "album": current.map(|item| item.track().album.as_str()),
            "source": current.map(|item| item.source().name()),
            "playing": current.is_some_and(|item| item.state() == PlaybackState::Playing),
            "elapsed": current.map(|item| music::clock_text(item.elapsed(now))),
            "duration": current.and_then(|item| item.track().duration).map(music::clock_text),
            "progress": current.and_then(|item| item.progress(now)),
        })
    }
}

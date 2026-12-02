use std::time::Duration;

use super::*;

const SEC: Duration = Duration::from_secs(1);

fn track(title: &str, seconds: u64) -> Track {
    Track {
        title: title.to_owned(),
        artist: "Artist".to_owned(),
        album: "Album".to_owned(),
        duration: Some(Duration::from_secs(seconds)),
    }
}

fn report(source: Source, state: PlaybackState, position: Option<u64>) -> Report {
    Report {
        source,
        state,
        track: Some(track("Song", 200)),
        position: position.map(Duration::from_secs),
    }
}

fn enabled() -> Player {
    let mut player = Player::default();
    player.enable();
    player
}

#[test]
fn the_player_starts_disabled_and_ignores_reports_until_enabled() {
    let mut player = Player::default();
    assert!(!player.is_enabled());
    assert!(!player.apply(
        report(Source::AppleMusic, PlaybackState::Playing, Some(0)),
        SEC
    ));
    assert_eq!(player.now_playing(), None);
    assert_eq!(player.closed_summary(), None);
}

#[test]
fn states_move_between_playing_paused_and_stopped() {
    let mut player = enabled();
    assert!(player.apply(
        report(Source::Spotify, PlaybackState::Playing, Some(10)),
        SEC
    ));
    assert_eq!(
        player.now_playing().unwrap().state(),
        PlaybackState::Playing
    );
    player.apply(
        report(Source::Spotify, PlaybackState::Paused, None),
        5 * SEC,
    );
    let paused = player.now_playing().unwrap();
    assert_eq!(paused.state(), PlaybackState::Paused);
    // A pause without a position freezes where playback had reached.
    assert_eq!(paused.elapsed(100 * SEC), 14 * SEC);
    player.apply(
        report(Source::Spotify, PlaybackState::Playing, None),
        20 * SEC,
    );
    assert_eq!(player.now_playing().unwrap().elapsed(23 * SEC), 17 * SEC);
    player.apply(
        report(Source::Spotify, PlaybackState::Stopped, None),
        30 * SEC,
    );
    let stopped = player.now_playing().unwrap();
    assert_eq!(stopped.state(), PlaybackState::Stopped);
    assert_eq!(stopped.elapsed(40 * SEC), Duration::ZERO);
}

#[test]
fn a_new_track_starts_from_zero_unless_the_report_says_otherwise() {
    let mut player = enabled();
    player.apply(
        report(Source::AppleMusic, PlaybackState::Playing, Some(50)),
        SEC,
    );
    let mut next = report(Source::AppleMusic, PlaybackState::Playing, None);
    next.track = Some(track("Next", 180));
    player.apply(next, 10 * SEC);
    let now = player.now_playing().unwrap();
    assert_eq!(now.track().title, "Next");
    assert_eq!(now.elapsed(10 * SEC), Duration::ZERO);
}

#[test]
fn elapsed_interpolates_only_while_playing_and_is_clamped_to_the_duration() {
    let mut player = enabled();
    player.apply(
        report(Source::Spotify, PlaybackState::Playing, Some(190)),
        SEC,
    );
    let now = player.now_playing().unwrap();
    assert_eq!(now.elapsed(6 * SEC), 195 * SEC);
    assert_eq!(now.elapsed(500 * SEC), 200 * SEC);
    assert_eq!(now.progress(500 * SEC), Some(1.0));
    // A clock that reads earlier than the sample never goes backwards past the sample.
    assert_eq!(now.elapsed(Duration::ZERO), 190 * SEC);
    let mut unknown = report(Source::Spotify, PlaybackState::Playing, Some(3));
    unknown.track.as_mut().unwrap().duration = None;
    player.apply(unknown, SEC);
    assert_eq!(player.now_playing().unwrap().progress(2 * SEC), None);
    let mut zero = report(Source::Spotify, PlaybackState::Playing, Some(3));
    zero.track.as_mut().unwrap().duration = Some(Duration::ZERO);
    player.apply(zero, SEC);
    assert_eq!(player.now_playing().unwrap().progress(2 * SEC), None);
}

#[test]
fn a_position_past_the_end_is_clamped() {
    let mut player = enabled();
    player.apply(
        report(Source::AppleMusic, PlaybackState::Paused, Some(900)),
        SEC,
    );
    let now = player.now_playing().unwrap();
    assert_eq!(now.elapsed(SEC), 200 * SEC);
    assert_eq!(now.progress(SEC), Some(1.0));
}

#[test]
fn the_closed_island_shows_only_an_enabled_playing_track() {
    let mut player = enabled();
    player.apply(
        report(Source::Spotify, PlaybackState::Playing, Some(0)),
        SEC,
    );
    assert_eq!(
        player.closed_summary(),
        Some(Summary {
            title: "Song".to_owned(),
            source: Source::Spotify,
        })
    );
    player.apply(report(Source::Spotify, PlaybackState::Paused, None), SEC);
    assert_eq!(player.closed_summary(), None);
    player.apply(report(Source::Spotify, PlaybackState::Playing, None), SEC);
    player.apply(report(Source::Spotify, PlaybackState::Stopped, None), SEC);
    assert_eq!(player.closed_summary(), None);
    player.apply(report(Source::Spotify, PlaybackState::Playing, None), SEC);
    assert!(player.closed_summary().is_some());
    player.disable();
    assert_eq!(player.closed_summary(), None);
    assert_eq!(player.now_playing(), None, "disabling forgets the track");
}

#[test]
fn an_untitled_track_is_summarised_by_its_app() {
    let mut player = enabled();
    let mut untitled = report(Source::AppleMusic, PlaybackState::Playing, None);
    untitled.track = None;
    player.apply(untitled, SEC);
    assert_eq!(player.closed_summary().unwrap().title, "Music");
}

#[test]
fn another_app_pausing_does_not_replace_the_playing_one() {
    let mut player = enabled();
    player.apply(
        report(Source::Spotify, PlaybackState::Playing, Some(0)),
        SEC,
    );
    assert!(!player.apply(report(Source::AppleMusic, PlaybackState::Paused, None), SEC));
    assert_eq!(player.now_playing().unwrap().source(), Source::Spotify);
    assert!(player.apply(
        report(Source::AppleMusic, PlaybackState::Playing, None),
        SEC
    ));
    assert_eq!(player.now_playing().unwrap().source(), Source::AppleMusic);
}

#[test]
fn announcements_parse_each_apps_units() {
    let music = Announcement {
        state: Some("Playing"),
        title: Some("Song"),
        artist: Some("Artist"),
        album: None,
        duration: Some(215_000.0),
        position: None,
    };
    let parsed = Report::from_announcement(Source::AppleMusic, &music).unwrap();
    assert_eq!(parsed.state, PlaybackState::Playing);
    assert_eq!(
        parsed.track.unwrap().duration,
        Some(Duration::from_secs(215))
    );
    let spotify = Announcement {
        state: Some("paused"),
        position: Some(12.5),
        ..music
    };
    let parsed = Report::from_announcement(Source::Spotify, &spotify).unwrap();
    assert_eq!(parsed.state, PlaybackState::Paused);
    assert_eq!(parsed.position, Some(Duration::from_millis(12_500)));
    let broken = Announcement {
        state: Some("Buffering"),
        ..music
    };
    assert_eq!(Report::from_announcement(Source::Spotify, &broken), None);
    let negative = Announcement {
        duration: Some(-1.0),
        position: Some(f64::NAN),
        ..music
    };
    let parsed = Report::from_announcement(Source::Spotify, &negative).unwrap();
    assert_eq!(parsed.track.unwrap().duration, None);
    assert_eq!(parsed.position, None);
}

#[test]
fn snapshots_parse_with_either_decimal_mark() {
    let spotify = "playing\u{1f}Song\u{1f}Artist\u{1f}Album\u{1f}200000\u{1f}12,5";
    let parsed = Report::from_snapshot(Source::Spotify, spotify).unwrap();
    assert_eq!(parsed.state, PlaybackState::Playing);
    assert_eq!(parsed.track.as_ref().unwrap().title, "Song");
    assert_eq!(
        parsed.track.unwrap().duration,
        Some(Duration::from_secs(200))
    );
    assert_eq!(parsed.position, Some(Duration::from_millis(12_500)));
    let music = "paused\u{1f}Song\u{1f}Artist\u{1f}Album\u{1f}200.5\u{1f}3";
    let parsed = Report::from_snapshot(Source::AppleMusic, music).unwrap();
    assert_eq!(
        parsed.track.unwrap().duration,
        Some(Duration::from_millis(200_500))
    );
    let stopped = Report::from_snapshot(Source::AppleMusic, "stopped\n").unwrap();
    assert_eq!(stopped.state, PlaybackState::Stopped);
    assert_eq!(stopped.track, None);
    assert_eq!(Report::from_snapshot(Source::Spotify, ""), None);
    assert_eq!(Report::from_snapshot(Source::Spotify, "garbage"), None);
}

#[test]
fn control_scripts_never_launch_a_closed_app() {
    for source in Source::ALL {
        for control in Control::ALL {
            let script = control.script(source);
            assert!(
                script.starts_with(&format!(
                    "if application id \"{}\" is running then",
                    source.bundle_id()
                )),
                "{script}"
            );
        }
        assert!(snapshot_script(source).starts_with(&format!(
            "if application id \"{}\" is running then",
            source.bundle_id()
        )));
    }
    assert!(Control::Next.script(Source::Spotify).contains("next track"));
    assert!(
        Control::PlayPause
            .script(Source::AppleMusic)
            .contains("playpause")
    );
}

#[test]
fn sources_are_found_by_their_announcement() {
    assert_eq!(
        Source::from_announcement("com.apple.Music.playerInfo"),
        Some(Source::AppleMusic)
    );
    assert_eq!(
        Source::from_announcement("com.spotify.client.PlaybackStateChanged"),
        Some(Source::Spotify)
    );
    assert_eq!(Source::from_announcement("org.example.player"), None);
}

#[test]
fn time_reads_as_minutes_and_seconds() {
    assert_eq!(clock_text(Duration::from_secs(0)), "0:00");
    assert_eq!(clock_text(Duration::from_secs(75)), "1:15");
    assert_eq!(clock_text(Duration::from_millis(3_599_900)), "59:59");
    assert_eq!(clock_text(Duration::from_secs(3_725)), "1:02:05");
}

#[test]
fn launcher_rows_read_back_by_id() {
    for command in Command::ALL {
        let entry = command.entry();
        assert_eq!(Command::from_id(&entry.id), Some(command));
        assert_eq!(entry.symbol.as_deref(), Some(command.symbol()));
    }
    assert_eq!(Command::from_id("command:settings"), None);
}

#[test]
fn a_new_position_on_the_same_track_is_a_change() {
    let mut player = enabled();
    player.apply(
        report(Source::AppleMusic, PlaybackState::Playing, None),
        SEC,
    );
    assert!(player.apply(
        report(Source::AppleMusic, PlaybackState::Playing, Some(30)),
        SEC
    ));
    assert_eq!(player.now_playing().unwrap().elapsed(SEC), 30 * SEC);
    // The same position again, as interpolation predicts it, changes nothing.
    assert!(!player.apply(
        report(Source::AppleMusic, PlaybackState::Playing, Some(32)),
        3 * SEC
    ));
}

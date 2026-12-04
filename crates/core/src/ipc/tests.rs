use std::time::Duration;

use super::*;

const SECONDS: fn(u64) -> Duration = Duration::from_secs;

fn args(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_owned).collect()
}

fn alert(id: &str) -> PushEvent {
    PushEvent::Alert {
        id: id.into(),
        source: "ci".into(),
        title: format!("Waiting: {id}"),
        detail: None,
        target_url: None,
        tone: Tone::Warning,
        ttl_secs: None,
    }
}

fn notice(id: &str, ttl_secs: Option<u64>) -> PushEvent {
    PushEvent::Notice {
        id: id.into(),
        title: format!("Notice {id}"),
        detail: None,
        tone: Tone::Success,
        ttl_secs,
    }
}

#[test]
fn a_frame_round_trips_as_one_versioned_json_line() {
    let event = PushEvent::Alert {
        id: "review".into(),
        source: "agent".into(),
        title: "Needs your answer".into(),
        detail: Some("Line one\nline two".into()),
        target_url: Some("https://example.com/item/1".into()),
        tone: Tone::Danger,
        ttl_secs: Some(60),
    };
    let line = encode(&event).expect("a small event encodes");
    assert!(line.ends_with('\n'));
    assert_eq!(line.matches('\n').count(), 1, "one line per frame");
    assert!(line.starts_with(r#"{"v":1,"#), "the version leads: {line}");
    assert_eq!(decode(line.as_bytes()), Ok(event));
    assert_eq!(
        decode(br#"{"v":1,"event":{"kind":"clear_all"}}"#),
        Ok(PushEvent::ClearAll)
    );
}

#[test]
fn oversized_malformed_and_foreign_frames_are_refused() {
    let big = format!(
        r#"{{"v":1,"event":{{"kind":"clear","id":"{}"}}}}"#,
        "x".repeat(MAX_FRAME)
    );
    assert_eq!(decode(big.as_bytes()), Err(FrameError::TooLarge));
    assert!(matches!(decode(b"not json"), Err(FrameError::Malformed(_))));
    assert!(matches!(decode(b""), Err(FrameError::Malformed(_))));
    assert_eq!(
        decode(br#"{"v":2,"event":{"kind":"clear_all"}}"#),
        Err(FrameError::Version(2))
    );
    // A frame without a version, an unknown kind or an unknown field is not guessed at.
    for frame in [
        r#"{"event":{"kind":"clear_all"}}"#,
        r#"{"v":1,"event":{"kind":"explode"}}"#,
        r#"{"v":1,"event":{"kind":"clear","id":"a","extra":1}}"#,
        r#"{"v":1,"event":{"kind":"clear_all"},"extra":1}"#,
    ] {
        assert!(
            matches!(decode(frame.as_bytes()), Err(FrameError::Malformed(_))),
            "{frame}"
        );
    }
    assert_eq!(
        decode(b"{\"v\":1,\"event\":{\"kind\":\"clear_all\"}}\n{\"v\":1}"),
        Err(FrameError::NotOneLine)
    );
    assert_eq!(
        decode(br#"{"v":1,"event":{"kind":"clear","id":""}}"#),
        Err(FrameError::Invalid("id"))
    );
    let long_title = format!(
        r#"{{"v":1,"event":{{"kind":"notice","id":"a","title":"{}"}}}}"#,
        "t".repeat(MAX_TITLE + 1)
    );
    assert_eq!(
        decode(long_title.as_bytes()),
        Err(FrameError::Invalid("title"))
    );
    assert_eq!(
        decode(br#"{"v":1,"event":{"kind":"notice","id":"a","title":"t","ttl_secs":0}}"#),
        Err(FrameError::Invalid("ttl_secs"))
    );
    let huge = PushEvent::Notice {
        id: "a".into(),
        title: "t".into(),
        detail: Some("d".repeat(MAX_FRAME)),
        tone: Tone::Neutral,
        ttl_secs: None,
    };
    assert!(encode(&huge).is_err());
}

#[test]
fn progress_is_clamped_to_zero_through_one_and_nan_is_refused() {
    let frame = |fraction: &str| {
        format!(
            r#"{{"v":1,"event":{{"kind":"progress","id":"p","title":"Copy","fraction":{fraction}}}}}"#
        )
    };
    let fraction = |text: &str| match decode(frame(text).as_bytes()) {
        Ok(PushEvent::Progress { fraction, .. }) => Some(fraction),
        _ => None,
    };
    assert_eq!(fraction("1.7"), Some(1.0));
    assert_eq!(fraction("-3"), Some(0.0));
    assert_eq!(fraction("0.25"), Some(0.25));
    let nan = PushEvent::Progress {
        id: "p".into(),
        title: "Copy".into(),
        fraction: f64::NAN,
        detail: None,
    };
    assert_eq!(encode(&nan), Err(FrameError::Invalid("fraction")));
}

#[test]
fn only_web_links_open() {
    assert_eq!(
        openable_url("https://example.com/a?b=c"),
        Some("https://example.com/a?b=c")
    );
    assert_eq!(
        openable_url("http://localhost:8080/"),
        Some("http://localhost:8080/")
    );
    for refused in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "x-apple.systempreferences:com.apple.preference",
        "ssh://host",
        "https://",
        "not a url",
        "",
    ] {
        assert_eq!(openable_url(refused), None, "{refused}");
    }
}

#[test]
fn the_board_updates_an_entry_in_place_by_id() {
    let mut board = Board::default();
    assert!(board.apply(alert("a"), SECONDS(0)));
    assert!(board.apply(alert("b"), SECONDS(1)));
    let mut changed = alert("a");
    if let PushEvent::Alert { title, .. } = &mut changed {
        *title = "Changed".into();
    }
    assert!(board.apply(changed, SECONDS(2)));
    assert_eq!(board.len(), 2);
    let ids: Vec<_> = board.entries().map(|entry| entry.id.as_str()).collect();
    assert_eq!(
        ids,
        ["b", "a"],
        "newest first, and an update keeps its place"
    );
    let first = board.entries().last().expect("an entry");
    assert!(matches!(&first.item, Item::Alert { title, .. } if title == "Changed"));
}

#[test]
fn a_full_board_drops_its_oldest_entry() {
    let mut board = Board::default();
    for index in 0..MAX_ENTRIES {
        board.apply(alert(&index.to_string()), SECONDS(0));
    }
    assert_eq!(board.len(), MAX_ENTRIES);
    // Updating one that is up takes no room.
    board.apply(alert("0"), SECONDS(1));
    assert_eq!(board.len(), MAX_ENTRIES);
    board.apply(alert("new"), SECONDS(2));
    assert_eq!(board.len(), MAX_ENTRIES);
    assert!(board.entries().all(|entry| entry.id != "0"));
    assert_eq!(
        board.entries().next().map(|entry| entry.id.as_str()),
        Some("new")
    );
}

#[test]
fn entries_expire_when_their_time_is_up_and_a_repost_restarts_it() {
    let mut board = Board::default();
    board.apply(notice("short", Some(5)), SECONDS(0));
    board.apply(notice("forever", None), SECONDS(0));
    assert_eq!(board.next_expiry(), Some(SECONDS(5)));
    board.apply(notice("short", Some(5)), SECONDS(3));
    assert_eq!(board.next_expiry(), Some(SECONDS(8)));
    assert!(!board.expire(SECONDS(7)));
    assert_eq!(board.len(), 2);
    assert!(board.expire(SECONDS(8)));
    assert_eq!(board.len(), 1);
    assert_eq!(board.next_expiry(), None);
    // An event applied after the deadline finds the expired entry gone.
    board.apply(notice("gone", Some(1)), SECONDS(10));
    board.apply(alert("later"), SECONDS(20));
    assert!(board.entries().all(|entry| entry.id != "gone"));
}

#[test]
fn dismiss_clear_and_clear_all_take_entries_down() {
    let mut board = Board::default();
    board.apply(alert("a"), SECONDS(0));
    board.apply(alert("b"), SECONDS(0));
    board.apply(alert("c"), SECONDS(0));
    assert!(board.dismiss("a"));
    assert!(!board.dismiss("a"), "already gone");
    assert!(board.apply(PushEvent::Clear { id: "b".into() }, SECONDS(1)));
    assert!(!board.apply(PushEvent::Clear { id: "zzz".into() }, SECONDS(1)));
    assert_eq!(board.len(), 1);
    assert!(board.apply(PushEvent::ClearAll, SECONDS(2)));
    assert!(board.is_empty());
    assert!(!board.apply(PushEvent::ClearAll, SECONDS(3)));
}

#[test]
fn the_closed_island_counts_alerts_before_showing_progress_or_a_notice() {
    let mut board = Board::default();
    assert_eq!(board.badge(), None);
    board.apply(notice("n", None), SECONDS(0));
    assert_eq!(
        board.badge(),
        Some(Badge::Notice {
            title: "Notice n".into(),
            tone: Tone::Success
        })
    );
    board.apply(
        PushEvent::Progress {
            id: "p".into(),
            title: "Upload".into(),
            fraction: 0.5,
            detail: None,
        },
        SECONDS(1),
    );
    assert_eq!(
        board.badge(),
        Some(Badge::Progress {
            title: "Upload".into(),
            fraction: 0.5
        })
    );
    board.apply(alert("a"), SECONDS(2));
    board.apply(alert("b"), SECONDS(2));
    assert_eq!(board.badge(), Some(Badge::Alerts(2)));
    assert_eq!(Badge::Alerts(2).label(), "2 waiting");
    assert_eq!(Badge::Alerts(1).label(), "1 waiting");
    assert_eq!(board.alert_count(), 2);
}

#[test]
fn the_push_command_line_builds_each_kind() {
    assert_eq!(
        parse_push(&args(
            "--kind alert --id pr-7 --source ci --title Review --detail Ready --url https://example.com --tone warning --ttl 90"
        )),
        Ok(PushEvent::Alert {
            id: "pr-7".into(),
            source: "ci".into(),
            title: "Review".into(),
            detail: Some("Ready".into()),
            target_url: Some("https://example.com".into()),
            tone: Tone::Warning,
            ttl_secs: Some(90),
        })
    );
    assert_eq!(
        parse_push(&args(
            "--kind progress --id up --title Upload --fraction 0.4"
        )),
        Ok(PushEvent::Progress {
            id: "up".into(),
            title: "Upload".into(),
            fraction: 0.4,
            detail: None,
        })
    );
    assert_eq!(
        parse_push(&args("--kind notice --id n --title Done")),
        Ok(PushEvent::Notice {
            id: "n".into(),
            title: "Done".into(),
            detail: None,
            tone: Tone::Neutral,
            ttl_secs: None,
        })
    );
    assert_eq!(
        parse_push(&args("--kind clear --id n")),
        Ok(PushEvent::Clear { id: "n".into() })
    );
    assert_eq!(
        parse_push(&args("--kind clear-all")),
        Ok(PushEvent::ClearAll)
    );
    assert_eq!(
        parse_push(&[
            "--kind".into(),
            "notice".into(),
            "--id".into(),
            "n".into(),
            "--title".into(),
            "Two words".into()
        ]),
        Ok(PushEvent::Notice {
            id: "n".into(),
            title: "Two words".into(),
            detail: None,
            tone: Tone::Neutral,
            ttl_secs: None,
        })
    );
}

#[test]
fn the_push_command_line_refuses_what_it_cannot_send() {
    for line in [
        "",
        "--kind",
        "--kind shout --id a",
        "--kind notice --title Missing-id",
        "--kind alert --id a --title t",
        "--kind progress --id a --title t",
        "--kind progress --id a --title t --fraction lots",
        "--kind notice --id a --title t --tone loud",
        "--kind notice --id a --title t --ttl -1",
        "--kind notice --id a --title t --what x",
        "--kind notice --id a --id b --title t",
        "--kind clear-all --id a",
    ] {
        assert!(parse_push(&args(line)).is_err(), "{line}");
    }
}

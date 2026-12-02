use std::time::Duration;

use super::*;

const fn secs(value: u64) -> Duration {
    Duration::from_secs(value)
}

fn millis(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn spec(text: &str) -> Spec {
    text.parse().expect("a valid timer")
}

#[test]
fn a_spec_reads_a_duration_and_an_optional_label() {
    let cases: [(&str, u64, Option<&str>); 13] = [
        ("5m", 300, None),
        ("25m focus", 1500, Some("focus")),
        ("1h30m", 5400, None),
        ("90s", 90, None),
        ("10", 600, None),
        ("1h 30m tea  break", 5400, Some("tea break")),
        ("2 min", 120, None),
        ("45SEC", 45, None),
        ("10 pushups", 600, Some("pushups")),
        ("5m 10 pushups", 300, Some("10 pushups")),
        ("5m 2026 standup", 300, Some("2026 standup")),
        ("1h 30 min", 5400, None),
        ("1h 30 min 10 laps", 5400, Some("10 laps")),
    ];
    for (text, seconds, label) in cases {
        assert_eq!(
            text.parse(),
            Ok(Spec {
                duration: secs(seconds),
                label: label.map(str::to_owned),
            }),
            "{text}"
        );
    }
}

#[test]
fn a_spec_says_what_is_wrong_with_it() {
    assert_eq!("".parse::<Spec>(), Err(ParseSpecError::Empty));
    assert_eq!("   ".parse::<Spec>(), Err(ParseSpecError::Empty));
    assert_eq!(
        "focus 5m".parse::<Spec>(),
        Err(ParseSpecError::Invalid("focus".into()))
    );
    assert_eq!(
        "5x".parse::<Spec>(),
        Err(ParseSpecError::Invalid("5x".into()))
    );
    assert_eq!("0m".parse::<Spec>(), Err(ParseSpecError::Zero));
    assert_eq!("25h".parse::<Spec>(), Err(ParseSpecError::TooLong));
    assert_eq!(
        "99999999999999999999h".parse::<Spec>(),
        Err(ParseSpecError::TooLong)
    );
    assert_eq!("24h".parse::<Spec>().map(|spec| spec.duration), Ok(MAX));
    assert_eq!(
        ParseSpecError::Invalid("x".into()).to_string(),
        "“x” is not a duration"
    );
}

#[test]
fn a_long_label_is_cut_to_its_limit() {
    let label = "a".repeat(LABEL_LIMIT + 5);
    let parsed = spec(&format!("5m {label}"));
    assert_eq!(
        parsed.label.map(|label| label.chars().count()),
        Some(LABEL_LIMIT)
    );
}

#[test]
fn only_a_query_that_starts_with_timer_is_a_timer() {
    assert_eq!(query("Timer 25m focus"), Some(Ok(spec("25m focus"))));
    assert_eq!(query("  timer   90s"), Some(Ok(spec("90s"))));
    assert_eq!(query("timer"), None);
    assert_eq!(query("timers 5m"), None);
    assert_eq!(query("5m"), None);
    assert_eq!(
        query("timer soon"),
        Some(Err(ParseSpecError::Invalid("soon".into())))
    );
}

#[test]
fn a_running_timer_counts_down_and_finishes_once() {
    let mut timer = Timer::default();
    assert_eq!(timer.next_expiry(secs(0)), None, "idle has no wake");
    timer.start(spec("5m focus"), secs(100));
    assert_eq!(timer.remaining(secs(160)), Some(secs(240)));
    assert_eq!(timer.next_expiry(secs(160)), Some(secs(240)));
    assert!(!timer.advance(secs(399)));
    assert!(timer.advance(secs(400)), "it finishes at its deadline");
    assert_eq!(
        timer.state(),
        &State::Finished {
            label: Some("focus".into())
        }
    );
    assert!(!timer.advance(secs(500)), "it finishes only once");
    assert_eq!(timer.next_expiry(secs(500)), None, "finished has no wake");
    assert_eq!(timer.next_tick(secs(500)), None);
}

#[test]
fn a_hidden_countdown_finishes_once_at_its_first_wake_after_sleep() {
    let mut timer = Timer::default();
    timer.start(spec("1m"), secs(100));
    assert_eq!(timer.next_expiry(secs(110)), Some(secs(50)));
    assert!(!timer.advance(secs(110)));

    let woke = secs(190);
    assert_eq!(timer.next_expiry(woke), Some(Duration::ZERO));
    assert!(timer.advance(woke));
    assert_eq!(timer.next_expiry(woke), None);
    assert!(!timer.advance(woke));
}

#[test]
fn pause_and_resume_keep_the_exact_remaining_time() {
    let mut timer = Timer::default();
    timer.start(spec("5m"), secs(0));
    timer.pause(millis(61_300));
    assert_eq!(timer.remaining(secs(5_000)), Some(millis(238_700)));
    assert_eq!(timer.next_expiry(secs(5_000)), None, "paused has no wake");
    assert_eq!(timer.next_tick(secs(5_000)), None);
    timer.resume(secs(1_000));
    assert_eq!(timer.remaining(secs(1_100)), Some(millis(138_700)));
    timer.toggle(secs(1_100));
    timer.toggle(secs(2_000));
    assert_eq!(timer.remaining(secs(2_000)), Some(millis(138_700)));
    assert!(timer.advance(millis(2_138_700)));
}

#[test]
fn a_pause_after_the_deadline_finishes_instead() {
    let mut timer = Timer::default();
    timer.start(spec("1m"), secs(0));
    timer.pause(secs(61));
    assert_eq!(timer.state(), &State::Finished { label: None });
}

#[test]
fn add_minute_extends_a_timer_and_restarts_a_finished_one() {
    let mut timer = Timer::default();
    timer.add_minute(secs(0));
    assert_eq!(timer.state(), &State::Idle, "nothing to extend");
    timer.start(spec("2m tea"), secs(0));
    timer.add_minute(secs(30));
    assert_eq!(timer.remaining(secs(30)), Some(secs(150)));
    timer.pause(secs(40));
    timer.add_minute(secs(50));
    assert_eq!(timer.remaining(secs(50)), Some(secs(200)));
    timer.resume(secs(50));
    assert!(timer.advance(secs(250)));
    timer.add_minute(secs(300));
    assert_eq!(timer.remaining(secs(300)), Some(secs(60)));
    assert_eq!(timer.label(), Some("tea"));
    timer.start(spec("23h59m30s"), secs(0));
    timer.add_minute(secs(0));
    assert_eq!(timer.remaining(secs(0)), Some(MAX), "it stops at the limit");
}

#[test]
fn reset_puts_the_full_time_back_and_stop_clears_it() {
    let mut timer = Timer::default();
    timer.start(spec("10m"), secs(0));
    timer.reset(secs(120));
    assert_eq!(timer.remaining(secs(120)), Some(secs(600)));
    timer.pause(secs(180));
    timer.reset(secs(200));
    assert_eq!(
        timer.state(),
        &State::Paused {
            remaining: secs(600),
            label: None
        }
    );
    timer.resume(secs(200));
    assert!(timer.advance(secs(800)));
    timer.reset(secs(900));
    assert_eq!(timer.remaining(secs(900)), Some(secs(600)), "it runs again");
    timer.stop();
    assert_eq!(timer.state(), &State::Idle);
    timer.reset(secs(1_000));
    assert_eq!(timer.state(), &State::Idle);
}

#[test]
fn the_pill_reads_whole_seconds_rounded_up() {
    let mut timer = Timer::default();
    assert_eq!(timer.pill_text(secs(0)), None);
    timer.start(spec("5m"), secs(0));
    let text = |timer: &Timer, now| timer.pill_text(now).map(|clock| clock.to_string());
    assert_eq!(text(&timer, secs(0)).as_deref(), Some("05:00"));
    assert_eq!(text(&timer, millis(1)).as_deref(), Some("05:00"));
    assert_eq!(text(&timer, millis(1_000)).as_deref(), Some("04:59"));
    assert_eq!(text(&timer, millis(299_500)).as_deref(), Some("00:01"));
    timer.start(spec("1h30m"), secs(0));
    assert_eq!(text(&timer, secs(0)).as_deref(), Some("01:30:00"));
    assert_eq!(text(&timer, secs(1_801)).as_deref(), Some("59:59"));
    timer.start(spec("24h"), secs(0));
    assert_eq!(text(&timer, secs(0)).as_deref(), Some("24:00:00"));
}

#[test]
fn the_clock_is_formatted_without_the_heap() {
    assert!(!std::mem::needs_drop::<Clock>());
    let clock = Clock::new(Duration::from_secs(3_599) + Duration::from_nanos(1));
    assert_eq!(clock.as_str(), "01:00:00");
    assert_eq!(Clock::new(Duration::ZERO).as_str(), "00:00");
    assert!(Clock::new(Duration::MAX).as_str().starts_with("99:"));
}

#[test]
fn a_tick_lands_when_the_shown_second_changes() {
    let mut timer = Timer::default();
    timer.start(spec("5m"), secs(0));
    assert_eq!(timer.next_tick(secs(0)), Some(secs(1)));
    assert_eq!(timer.next_tick(millis(250)), Some(millis(750)));
    assert_eq!(timer.next_tick(millis(299_600)), Some(millis(400)));
    timer.pause(millis(250));
    timer.resume(secs(10));
    assert_eq!(timer.next_tick(secs(10)), Some(millis(750)));
}

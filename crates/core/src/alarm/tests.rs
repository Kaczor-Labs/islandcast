use super::*;

/// 1970-01-05, the first Monday after the epoch, at local midnight when the offset is zero.
const MONDAY: i64 = 4 * DAY;
const HOUR: i64 = 3600;

/// A wall clock frozen at `now`, `offset` seconds ahead of UTC, or a different offset from
/// `change` on, as a daylight-saving switch does.
#[derive(Clone, Copy)]
struct Fixed {
    now: i64,
    offset: i32,
    change: Option<(i64, i32)>,
}

impl Clock for Fixed {
    fn now(&self) -> i64 {
        self.now
    }

    fn offset(&self, unix: i64) -> i32 {
        match self.change {
            Some((from, offset)) if unix >= from => offset,
            _ => self.offset,
        }
    }
}

fn at(now: i64) -> Fixed {
    Fixed {
        now,
        offset: 0,
        change: None,
    }
}

fn spec(text: &str) -> Spec {
    text.parse().expect("a valid alarm")
}

fn time(hour: u8, minute: u8) -> Time {
    Time::new(hour, minute).expect("a valid time")
}

#[test]
fn typed_times_read_as_24_hour_or_am_pm() {
    let cases = [
        ("07:30 standup", time(7, 30), Some("standup")),
        ("7:30am", time(7, 30), None),
        ("7:30 PM", time(19, 30), None),
        ("15:00", time(15, 0), None),
        ("12am", time(0, 0), None),
        ("12:05pm lunch", time(12, 5), Some("lunch")),
        ("0:00", time(0, 0), None),
        ("6 am wake up", time(6, 0), Some("wake up")),
        ("7:30a.m.", time(7, 30), None),
        ("7:30P.M. gym", time(19, 30), Some("gym")),
        ("9 a.m.", time(9, 0), None),
    ];
    for (text, expected, label) in cases {
        let parsed = spec(text);
        assert_eq!(parsed.time, expected, "{text}");
        assert_eq!(parsed.label.as_deref(), label, "{text}");
        assert_eq!(parsed.repeat, Days::ONCE, "{text}");
    }
}

#[test]
fn repeat_words_follow_the_time_and_the_rest_is_the_label() {
    let cases = [
        ("6:45 weekdays gym", Days::WEEKDAYS, Some("gym")),
        ("9:00 weekends", Days::WEEKENDS, None),
        ("7:00 daily", Days::EVERY_DAY, None),
        ("7:00 every day stretch", Days::EVERY_DAY, Some("stretch")),
        (
            "8:15 mon wed,fri run",
            Days::day(0).union(Days::day(2)).union(Days::day(4)),
            Some("run"),
        ),
        ("10:00 Sunday call mum", Days::day(6), Some("call mum")),
    ];
    for (text, repeat, label) in cases {
        let parsed = spec(text);
        assert_eq!(parsed.repeat, repeat, "{text}");
        assert_eq!(parsed.label.as_deref(), label, "{text}");
    }
    assert_eq!(Days::WEEKDAYS.to_string(), "Weekdays");
    assert_eq!(Days::ONCE.to_string(), "Once");
    assert_eq!(
        Days::day(0).union(Days::day(2)).to_string(),
        "Mon, Wed",
        "other days are listed by name"
    );
}

#[test]
fn bad_times_say_why() {
    assert_eq!("".parse::<Spec>(), Err(ParseSpecError::Empty));
    for text in ["25:00", "7:60", "13pm", "0am", "7", "soon", "7:3", "-1:00"] {
        assert_eq!(
            text.parse::<Spec>(),
            Err(ParseSpecError::Invalid(
                text.split_whitespace().next().unwrap().to_owned()
            )),
            "{text}"
        );
    }
    let long = format!("7:00 {}", "x".repeat(LABEL_LIMIT + 10));
    assert_eq!(spec(&long).label.unwrap().chars().count(), LABEL_LIMIT);
}

#[test]
fn only_the_alarm_word_with_something_after_it_is_a_query() {
    assert_eq!(
        query("Alarm 07:30 standup"),
        Some(Ok(spec("07:30 standup")))
    );
    assert_eq!(query("  alarm 7am"), Some(Ok(spec("7am"))));
    assert_eq!(
        query("alarm soon"),
        Some(Err(ParseSpecError::Invalid("soon".into())))
    );
    for text in ["Alarm", "Alarm   ", "Alarms", "alarmclock 7:00", "timer 5m"] {
        assert_eq!(query(text), None, "{text}");
    }
}

#[test]
fn a_one_off_alarm_rings_at_its_next_time_once() {
    let mut alarms = Alarms::default();
    let morning = at(MONDAY + 6 * HOUR);
    let id = alarms.add(spec("07:30 standup"), &morning).unwrap();
    assert_eq!(alarms.next_deadline(), Some(MONDAY + 7 * HOUR + 30 * 60));

    assert!(!alarms.advance(&at(MONDAY + 7 * HOUR)), "not yet");
    assert!(alarms.advance(&at(MONDAY + 7 * HOUR + 30 * 60)));
    let ringing = alarms.ringing().expect("it rings");
    assert_eq!(
        (ringing.id(), ringing.time(), ringing.label()),
        (id, time(7, 30), Some("standup"))
    );
    assert_eq!(
        alarms.next_deadline(),
        None,
        "a ringing one-off holds no wake"
    );
    assert!(
        !alarms.advance(&at(MONDAY + 8 * HOUR)),
        "it rings only once"
    );

    assert!(alarms.dismiss(&at(MONDAY + 8 * HOUR)));
    assert_eq!(alarms.ringing(), None);
    assert!(!alarms.list()[0].is_enabled(), "a dismissed one-off is off");
    assert_eq!(alarms.next_deadline(), None);
}

#[test]
fn the_first_wake_after_sleep_rings_the_overdue_alarm_once() {
    let mut alarms = Alarms::default();
    let id = alarms.add(spec("07:30"), &at(MONDAY + 7 * HOUR)).unwrap();
    let deadline = MONDAY + 7 * HOUR + 30 * 60;
    assert_eq!(alarms.next_deadline(), Some(deadline));
    assert!(!alarms.advance(&at(deadline - 1)));
    let woke = at(deadline + HOUR);
    assert!(alarms.advance(&woke));
    assert_eq!(alarms.ringing().unwrap().id(), id);
    assert_eq!(alarms.next_deadline(), None);
    assert!(!alarms.advance(&woke));
}

#[test]
fn a_time_already_past_today_rings_tomorrow() {
    let mut alarms = Alarms::default();
    alarms
        .add(spec("07:30"), &at(MONDAY + 7 * HOUR + 30 * 60))
        .unwrap();
    assert_eq!(
        alarms.next_deadline(),
        Some(MONDAY + DAY + 7 * HOUR + 30 * 60)
    );
}

#[test]
fn snooze_rings_again_five_minutes_later() {
    let mut alarms = Alarms::default();
    alarms.add(spec("07:30"), &at(MONDAY)).unwrap();
    assert!(
        !alarms.snooze(&at(MONDAY)),
        "nothing rings, nothing to snooze"
    );
    let rang = MONDAY + 7 * HOUR + 30 * 60;
    assert!(alarms.advance(&at(rang + 20)));

    assert!(alarms.snooze(&at(rang + 20)));
    assert_eq!(alarms.ringing(), None);
    assert_eq!(alarms.next_deadline(), Some(rang + 20 + SNOOZE));
    assert!(alarms.list()[0].is_enabled());

    assert!(alarms.advance(&at(rang + 20 + SNOOZE)));
    assert!(alarms.ringing().is_some(), "the snoozed alarm rings again");
}

#[test]
fn a_repeating_alarm_keeps_its_days_after_ringing() {
    let mut alarms = Alarms::default();
    // Friday 08:00, so the next weekday is Monday.
    let friday = MONDAY + 4 * DAY;
    alarms.add(spec("6:45 weekdays gym"), &at(friday)).unwrap();
    let rings = friday + 6 * HOUR + 45 * 60;
    assert_eq!(alarms.next_deadline(), Some(rings));

    assert!(alarms.advance(&at(rings)));
    assert_eq!(
        alarms.next_deadline(),
        Some(MONDAY + 7 * DAY + 6 * HOUR + 45 * 60),
        "it skips the weekend while it rings"
    );
    assert!(alarms.dismiss(&at(rings + 60)));
    assert!(alarms.list()[0].is_enabled(), "a repeating alarm stays on");
    assert_eq!(
        alarms.next_deadline(),
        Some(MONDAY + 7 * DAY + 6 * HOUR + 45 * 60)
    );
}

#[test]
fn local_time_follows_the_offset_and_its_changes() {
    let mut alarms = Alarms::default();
    // Two hours ahead of UTC: 07:30 local is 05:30 UTC.
    let ahead = Fixed {
        now: MONDAY,
        offset: 2 * HOUR as i32,
        change: None,
    };
    alarms.add(spec("07:30"), &ahead).unwrap();
    assert_eq!(alarms.next_deadline(), Some(MONDAY + 5 * HOUR + 30 * 60));

    // The offset grows by an hour at 03:00 UTC, before the alarm.
    let mut alarms = Alarms::default();
    let switching = Fixed {
        now: MONDAY,
        offset: HOUR as i32,
        change: Some((MONDAY + 3 * HOUR, 2 * HOUR as i32)),
    };
    alarms.add(spec("07:30"), &switching).unwrap();
    assert_eq!(alarms.next_deadline(), Some(MONDAY + 5 * HOUR + 30 * 60));
}

#[test]
fn an_alarm_in_a_skipped_hour_rings_after_the_clock_moves_forward() {
    let sunday = MONDAY + 6 * DAY;
    for offset_hours in [1, -8] {
        let change = sunday + (2 - offset_hours) * HOUR;
        let mut clock = Fixed {
            now: change - 2 * HOUR,
            offset: (offset_hours * HOUR) as i32,
            change: Some((change, ((offset_hours + 1) * HOUR) as i32)),
        };
        let mut alarms = Alarms::default();
        alarms.add(spec("02:30"), &clock).unwrap();
        assert_eq!(
            alarms.next_deadline(),
            Some(change + 30 * 60),
            "offset before the clock change: {offset_hours} hours"
        );
        let mut after = Alarms::default();
        after.add(spec("03:30"), &clock).unwrap();
        assert_eq!(
            after.next_deadline(),
            Some(change + 30 * 60),
            "first hour after the jump, offset {offset_hours} hours"
        );
        clock.now = change - 30 * 60;
        assert!(!alarms.advance(&clock));
        clock.now = change + 30 * 60;
        assert!(alarms.advance(&clock));
    }
}

#[test]
fn switching_off_or_deleting_drops_the_wake_and_the_ring() {
    let mut alarms = Alarms::default();
    let clock = at(MONDAY);
    let first = alarms.add(spec("07:30"), &clock).unwrap();
    let second = alarms.add(spec("09:00"), &clock).unwrap();
    assert_eq!(alarms.next_deadline(), Some(MONDAY + 7 * HOUR + 30 * 60));

    assert!(alarms.set_enabled(first, false, &clock));
    assert_eq!(alarms.next_deadline(), Some(MONDAY + 9 * HOUR));
    assert!(alarms.delete(second));
    assert_eq!(
        alarms.next_deadline(),
        None,
        "nothing armed, nothing to wake for"
    );

    assert!(alarms.set_enabled(first, true, &at(MONDAY + 8 * HOUR)));
    assert_eq!(
        alarms.next_deadline(),
        Some(MONDAY + DAY + 7 * HOUR + 30 * 60)
    );
    assert!(alarms.advance(&at(MONDAY + DAY + 7 * HOUR + 30 * 60)));
    assert!(alarms.set_enabled(first, false, &clock));
    assert_eq!(
        alarms.ringing(),
        None,
        "turning a ringing alarm off silences it"
    );
    assert!(!alarms.delete(second), "an unknown id changes nothing");
}

#[test]
fn the_list_is_bounded() {
    let mut alarms = Alarms::default();
    let clock = at(MONDAY);
    for minute in 0..MAX_ALARMS {
        alarms
            .add(spec(&format!("6:{minute:02}")), &clock)
            .expect("room for it");
    }
    assert_eq!(alarms.add(spec("7:00"), &clock), Err(AddError::Full));
    assert_eq!(alarms.list().len(), MAX_ALARMS);
    let ids: std::collections::HashSet<_> = alarms.list().iter().map(Alarm::id).collect();
    assert_eq!(ids.len(), MAX_ALARMS, "every alarm has its own id");
}

#[test]
fn the_store_round_trips_and_writes_atomically() {
    let folder = tempfile::tempdir().expect("a temporary folder");
    let path = folder.path().join("nested").join(FILE_NAME);
    let clock = at(MONDAY);
    let mut alarms = Alarms::default();
    alarms.add(spec("07:30 weekdays standup"), &clock).unwrap();
    let off = alarms.add(spec("9pm"), &clock).unwrap();
    alarms.set_enabled(off, false, &clock);
    let store = Store {
        enabled: false,
        sound: false,
        alarms: alarms.list().to_vec(),
    };
    store.save(&path).expect("the store saves");

    let files: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(files, [FILE_NAME], "no temporary file is left behind");

    let loaded = Store::load(&path);
    assert_eq!((loaded.enabled, loaded.sound), (false, false));
    let reloaded = Alarms::new(loaded.alarms, &clock);
    assert_eq!(reloaded.list().len(), 2);
    assert_eq!(reloaded.list()[0].label(), Some("standup"));
    assert_eq!(reloaded.list()[0].repeat(), Days::WEEKDAYS);
    assert!(!reloaded.list()[1].is_enabled());
    assert_eq!(reloaded.next_deadline(), Some(MONDAY + 7 * HOUR + 30 * 60));
}

#[test]
fn a_damaged_store_keeps_what_it_can() {
    assert_eq!(Store::from_json("not json"), Store::default());
    assert!(Store::default().enabled && Store::default().sound);
    let mut many = (0..40)
        .map(|id| format!(r#"{{"id":{id},"time":{{"hour":7,"minute":0}}}}"#))
        .collect::<Vec<_>>();
    many.push(r#"{"id":3,"time":{"hour":8,"minute":0}}"#.into());
    let text = format!(
        r#"{{"sound":false,"alarms":[{{"id":99,"time":{{"hour":25,"minute":0}}}},"junk",{{"id":100,"time":{{"hour":6,"minute":0}},"repeat":255,"label":""}},{}]}}"#,
        many.join(",")
    );
    let store = Store::from_json(&text);
    assert!(store.enabled, "a missing key takes its default");
    assert!(!store.sound);
    assert_eq!(store.alarms.len(), MAX_ALARMS, "the list stays bounded");
    assert_eq!(store.alarms[0].id(), 100, "an impossible time is dropped");
    assert_eq!(store.alarms[0].repeat(), Days::EVERY_DAY);
    assert_eq!(store.alarms[0].label(), None);
    let ids: std::collections::HashSet<_> = store.alarms.iter().map(Alarm::id).collect();
    assert_eq!(ids.len(), store.alarms.len(), "a repeated id is dropped");
}

#[test]
fn a_missing_store_reads_as_the_defaults() {
    let folder = tempfile::tempdir().expect("a temporary folder");
    assert_eq!(
        Store::load(&folder.path().join(FILE_NAME)),
        Store::default()
    );
}

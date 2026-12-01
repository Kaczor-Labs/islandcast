// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcTimeZone.swift
// and CalcZoneSchedule.swift, commit ea30b309809b1337a7716c4239a28a119d831fc5,
// AGPL-3.0-or-later.

use std::{collections::HashMap, sync::LazyLock};

use chrono::{DateTime, Duration, FixedOffset, Utc};
use chrono_tz::{TZ_VARIANTS, Tz};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use super::calculator::{card, collapse, text};
use super::dates::{self, Bias, Zone};
use super::inline::{Calculation, Environment, Value};
use super::zone_names;

pub(super) fn evaluate(input: &str, env: &Environment) -> Option<Calculation> {
    if input.len() > 512 || !input.contains(char::is_whitespace) {
        return None;
    }
    let now = DateTime::from_timestamp(env.unix_seconds, 0)?;
    let home = dates::home(env);
    let query = collapse(
        &input
            .to_lowercase()
            .replace("a.m.", "am")
            .replace("p.m.", "pm"),
    );
    let query = query
        .strip_prefix("local ")
        .unwrap_or(&query)
        .replace(" local time", " time");
    evaluate_words(&query, now, home, env)
}

fn evaluate_words(
    query: &str,
    now: DateTime<Utc>,
    home: Zone,
    env: &Environment,
) -> Option<Calculation> {
    let query_owned = query
        .strip_prefix("time now ")
        .map(|rest| format!("time {rest}"));
    let query = query_owned.as_deref().unwrap_or(query);
    let query = if query.starts_with("time ") {
        query.strip_suffix(" now").unwrap_or(query)
    } else {
        query
    };
    let words: Vec<_> = query.split(' ').collect();
    if let Some((head, tail)) = query.split_once(" when ") {
        let drop = |word| {
            matches!(
                word,
                "what"
                    | "what's"
                    | "whats"
                    | "is"
                    | "it"
                    | "its"
                    | "it's"
                    | "it’s"
                    | "in"
                    | "at"
                    | "the"
            )
        };
        let asked: Vec<_> = head.split(' ').filter(|word| !drop(word)).collect();
        if let ["time", names @ ..] = asked.as_slice()
            && let Some(target) = zone(&names.join(" "))
        {
            let time = tail
                .split(' ')
                .filter(|word| !drop(word))
                .collect::<Vec<_>>()
                .join(" ");
            let (instant, source) = source_moment(&time, now, home)?;
            return Some(clock_card(instant, source, target, env));
        }
    }

    if let Some(diff) = query
        .strip_prefix("time ")
        .unwrap_or(query)
        .strip_prefix("diff ")
        .or_else(|| {
            query
                .strip_prefix("time ")
                .unwrap_or(query)
                .strip_prefix("difference ")
        })
    {
        return difference(diff.trim_start_matches("between "), now, home, env);
    }

    if let Some(place) = query
        .strip_prefix("date ")
        .map(|place| place.trim_start_matches("in ").trim_start_matches("at "))
        .or_else(|| query.strip_suffix(" date"))
        && let Some(zone) = zone(place)
    {
        let day = zone.local(now).date_naive();
        return Some(card(
            query,
            "Date",
            zone.label(),
            text(dates::date_text(day, day, true, env), false),
        ));
    }

    if query.contains(',')
        && let Some((head, tail)) = target_split(query, &[" in ", " to "])
    {
        let names = tail.replace(" and ", ",");
        let names: Vec<_> = names.split(',').map(str::trim).collect();
        if (2..=6).contains(&names.len()) {
            let (instant, source) = source_moment(head, now, home)?;
            return multi_clock(instant, source, &names, env);
        }
    }

    if let Some((head, target)) = query.rsplit_once(" to ")
        && let Some(from) = [" time zone", " timezone", " time"]
            .into_iter()
            .find_map(|suffix| head.strip_suffix(suffix).and_then(zone))
        && let Some(target) = zone(target)
    {
        return Some(clock_card(now, from, target, env));
    }
    if let Some(place) = query
        .strip_prefix("time ")
        .or_else(|| query.strip_prefix("timezone "))
        .and_then(zone)
        .or_else(|| {
            [" time zone", " timezone", " time"]
                .into_iter()
                .find_map(|tail| query.strip_suffix(tail).and_then(zone))
        })
    {
        return Some(clock_card(now, home, place, env));
    }

    let (shifted, offset) = split_offset(query);
    if let Some(answer) = schedule(shifted, offset, now, home, env) {
        return Some(answer);
    }
    if let Some((head, name)) = target_split(shifted, &[" in ", " to ", " at "]) {
        if head == "timezone" && !shifted.starts_with("timezone in ") {
            return None;
        }
        let target = zone(name).or_else(|| dates::clock_duration(name).map(|_| home))?;
        let (mut instant, source) = source_moment(head, now, home)?;
        let ahead = if zone(name).is_none() {
            if head
                .split_whitespace()
                .any(|part| matches!(part, "in" | "at" | "timezone"))
                || name.bytes().all(|byte| byte.is_ascii_digit())
            {
                return None;
            }
            dates::clock_duration(name)?
        } else {
            0
        };
        instant = instant.checked_add_signed(Duration::try_seconds(ahead.checked_add(offset)?)?)?;
        return Some(clock_card(instant, source, target, env));
    }
    if words.len() >= 2
        && let Some((instant, source)) = source_moment(shifted, now, home)
    {
        if dates::parse_clock(shifted, false).is_some() || shifted.starts_with("now ") {
            return None;
        }
        let instant = instant.checked_add_signed(Duration::try_seconds(offset)?)?;
        return Some(clock_card(instant, source, home, env));
    }
    None
}

fn source_moment(query: &str, now: DateTime<Utc>, home: Zone) -> Option<(DateTime<Utc>, Zone)> {
    let filtered: Vec<_> = query
        .split_whitespace()
        .filter(|word| !matches!(*word, "what" | "whats" | "the" | "is" | "it" | "current"))
        .collect();
    let joined = filtered.join(" ");
    let mut leading = joined.as_str();
    let mut ahead = 0;
    if let Some((head, tail)) = target_split(leading, &[" in ", " at "])
        && !tail.bytes().all(|byte| byte.is_ascii_digit())
        && let Some(duration) = dates::clock_duration(tail)
    {
        ahead = duration;
        leading = head;
    }
    let mut words = leading.split_whitespace();
    let head = words.next()?;
    let tail: Vec<_> = words.collect();
    let (head, tail) = if let Some((&mark @ ("am" | "pm"), rest)) = tail.split_first() {
        (format!("{head}{mark}"), rest)
    } else {
        (head.to_owned(), tail.as_slice())
    };

    let tail = if matches!(tail.first(), Some(&"in" | &"at")) {
        if tail.len() < 2 {
            return None;
        }
        &tail[1..]
    } else {
        tail
    };
    let tail = if tail == ["now"] { &[][..] } else { tail };
    let home = if tail.is_empty() {
        home
    } else {
        zone(&tail.join(" "))?
    };
    let instant = if matches!(head.as_str(), "time" | "now" | "clock" | "timezone") {
        now
    } else {
        home.instant(
            home.local(now)
                .date_naive()
                .and_time(dates::parse_clock(&head, false)?),
        )?
    };
    Some((
        instant.checked_add_signed(Duration::try_seconds(ahead)?)?,
        home,
    ))
}

fn zone(name: &str) -> Option<Zone> {
    if name.is_empty() {
        return None;
    }
    static CITIES: LazyLock<HashMap<String, Tz>> = LazyLock::new(|| {
        let mut cities = HashMap::new();
        for zone in TZ_VARIANTS {
            let id = zone.name();
            if !id.starts_with("Etc/")
                && let Some((_, city)) = id.rsplit_once('/')
            {
                cities.insert(city.replace('_', " ").to_lowercase(), zone);
            }
            cities.insert(id.to_lowercase(), zone);
        }
        cities
    });
    let folded: String = name.nfd().filter(|ch| !is_combining_mark(*ch)).collect();
    let fold = folded.to_lowercase();
    if let Some(value) = zone_names::alias(&fold)
        .and_then(|zone| zone.parse().ok())
        .or_else(|| CITIES.get(&fold).copied())
    {
        return Some(Zone::Iana(value));
    }
    let (sign, count) = fold
        .strip_prefix("utc")
        .or_else(|| fold.strip_prefix("gmt"))?
        .split_at_checked(1)?;
    let sign = match sign {
        "+" => 1,
        "-" => -1,
        _ => return None,
    };
    let (hours, minutes) = count.split_once(':').unwrap_or((count, "00"));
    if !(1..=2).contains(&hours.len()) || minutes.len() != 2 {
        return None;
    }
    let hours: i32 = hours.parse().ok()?;
    let minutes: i32 = minutes.parse().ok()?;
    if !(0..=14).contains(&hours) || !(0..60).contains(&minutes) || (hours == 14 && minutes != 0) {
        return None;
    }
    FixedOffset::east_opt((hours * 60 + minutes) * 60 * sign).map(Zone::Fixed)
}

fn clock_card(
    instant: DateTime<Utc>,
    source: Zone,
    target: Zone,
    env: &Environment,
) -> Calculation {
    let local = source.local(instant);
    let dest = target.local(instant);
    let copy = dates::clock(dest.time(), env, false);
    let note = day_offset(local.date_naive(), dest.date_naive());
    let shown = format!("{copy}{note}");
    card(
        dates::clock(local.time(), env, false),
        source.label(),
        target.label(),
        Value::Answer {
            display: shown,
            copy,
            chainable: false,
        },
    )
}

fn multi_clock(
    instant: DateTime<Utc>,
    source: Zone,
    names: &[&str],
    env: &Environment,
) -> Option<Calculation> {
    let mut badges = Vec::new();
    let mut display = Vec::new();
    let mut copy = Vec::new();
    let expression = dates::clock(source.local(instant).time(), env, false);
    for name in names {
        let place = zone(name)?;
        let answer = clock_card(instant, source, place, env);
        let Value::Answer {
            display: time,
            copy: clock,
            ..
        } = answer.value
        else {
            return None;
        };
        let name = place.label();
        copy.push(format!("{name} {clock}"));
        badges.push(name);
        display.push(time);
    }
    Some(card(
        expression,
        source.label(),
        badges.join(" · "),
        Value::Answer {
            display: display.join(" · "),
            copy: copy.join(", "),
            chainable: false,
        },
    ))
}

fn difference(
    query: &str,
    now: DateTime<Utc>,
    home: Zone,
    env: &Environment,
) -> Option<Calculation> {
    let explicit = query
        .split_once(" and ")
        .or_else(|| query.split_once(" & "));
    let (from, to) = if let Some((first, second)) = explicit {
        (zone(first)?, zone(second)?)
    } else if let Some(pair) = query
        .match_indices(' ')
        .find_map(|(index, _)| Some((zone(&query[..index])?, zone(&query[index + 1..])?)))
    {
        pair
    } else {
        (home, zone(query)?)
    };
    let from_time = from.local(now);
    let to_time = to.local(now);
    let minutes = (to_time.offset().local_minus_utc() - from_time.offset().local_minus_utc()) / 60;
    let (hours, mins) = (minutes.unsigned_abs() / 60, minutes.unsigned_abs() % 60);
    let sign = if minutes < 0 { '-' } else { '+' };
    let copy = if mins == 0 {
        format!("{sign}{hours}h")
    } else {
        format!("{sign}{hours}h {mins}m")
    };
    let shown = format!("{} ({copy})", dates::clock(to_time.time(), env, false));
    Some(card(
        dates::clock(from_time.time(), env, false),
        from.label(),
        to.label(),
        Value::Answer {
            display: shown,
            copy,
            chainable: false,
        },
    ))
}

fn day_offset(from: chrono::NaiveDate, to: chrono::NaiveDate) -> String {
    match (to - from).num_days() {
        0 => String::new(),
        1 => " (tomorrow)".into(),
        -1 => " (yesterday)".into(),
        days if days < 0 => format!(" ({} days ago)", -days),
        days => format!(" (in {days} days)"),
    }
}

fn target_split<'a>(query: &'a str, connectors: &[&str]) -> Option<(&'a str, &'a str)> {
    connectors
        .iter()
        .filter_map(|separator| query.rsplit_once(separator))
        .max_by_key(|(before, _)| before.len())
}

fn split_offset(query: &str) -> (&str, i64) {
    for (separator, sign) in [(" + ", 1), (" - ", -1)] {
        if let Some((leading, trailing)) = query.rsplit_once(separator)
            && let Some(seconds) = dates::clock_duration(trailing)
        {
            return (leading, seconds * sign);
        }
    }
    (query, 0)
}

fn schedule(
    query: &str,
    offset: i64,
    now: DateTime<Utc>,
    home: Zone,
    env: &Environment,
) -> Option<Calculation> {
    let (head, target) = target_split(query, &[" in ", " to "])
        .and_then(|(head, name)| Some((head, zone(name)?)))
        .unwrap_or((query, home));
    let mut words = Vec::new();
    for word in head.split(' ').filter(|word| !matches!(*word, "at" | "on")) {
        if matches!(word, "am" | "pm")
            && let Some(prior) = words.last_mut()
        {
            let combined = format!("{prior}{word}");
            if dates::parse_clock(&combined, false).is_some() {
                *prior = combined;
                continue;
            }
        }
        if let Some((first, second)) = word.split_once(['-', '–'])
            && dates::parse_clock(first, false).is_some()
            && dates::parse_clock(second, false).is_some()
        {
            words.extend([first.to_owned(), "-".into(), second.to_owned()]);
        } else {
            words.push(word.to_owned());
        }
    }
    if let Some(index) = words.windows(3).position(|parts| {
        dates::parse_clock(&parts[0], false).is_some()
            && matches!(parts[1].as_str(), "-" | "to" | "until")
            && dates::parse_clock(&parts[2], false).is_some()
    }) {
        let clocks = [words[index].clone(), words[index + 2].clone()];
        words.drain(index..index + 3);
        let span = |from: Zone, dates: &[String]| -> Option<Calculation> {
            if from.label() == target.label() {
                return None;
            }
            let dated = !dates.is_empty();
            let day = if dated {
                dates.join(" ")
            } else {
                "today".into()
            };
            let first = dates::moment(
                &format!("{day} at {}", clocks[0]),
                now,
                from,
                Bias::Nearest,
                false,
            )?
            .instant;
            let mut last = dates::moment(
                &format!("{day} at {}", clocks[1]),
                now,
                from,
                Bias::Nearest,
                false,
            )?
            .instant;
            if last <= first {
                let local = from.local(last);
                last = from.instant(local.date_naive().succ_opt()?.and_time(local.time()))?;
            }
            let show = |zone: Zone| {
                let beginning = zone.local(first);
                let ending = zone.local(last);
                let times = format!(
                    "{} – {}",
                    dates::clock(beginning.time(), env, false),
                    dates::clock(ending.time(), env, false)
                );
                if dated {
                    format!(
                        "{}, {times}",
                        dates::date_text(
                            beginning.date_naive(),
                            zone.local(now).date_naive(),
                            true,
                            env
                        )
                    )
                } else {
                    times
                }
            };
            let copy = show(target);
            let note = if dated {
                String::new()
            } else {
                day_offset(
                    from.local(first).date_naive(),
                    target.local(first).date_naive(),
                )
            };
            Some(card(
                show(from),
                from.label(),
                target.label(),
                Value::Answer {
                    display: format!("{copy}{note}"),
                    copy,
                    chainable: false,
                },
            ))
        };
        return extract_zone(&words, 0, span).or_else(|| span(home, &words));
    }
    if words
        .iter()
        .any(|word| dates::parse_clock(word, false).is_some())
    {
        return extract_zone(&words, 2, |from, words| {
            let (clock, day) = if let Some((last, day)) = words.split_last()
                && dates::parse_clock(last, false).is_some()
            {
                (last, day)
            } else if let Some((first, day)) = words.split_first()
                && dates::parse_clock(first, false).is_some()
            {
                (first, day)
            } else {
                return None;
            };
            let date = dates::moment(
                &format!("{} at {clock}", day.join(" ")),
                now,
                from,
                Bias::Nearest,
                false,
            )?
            .instant;
            let instant = date.checked_add_signed(Duration::try_seconds(offset)?)?;
            let show = |zone: Zone| {
                let local = zone.local(instant);
                format!(
                    "{} at {}",
                    dates::date_text(local.date_naive(), zone.local(now).date_naive(), true, env),
                    dates::clock(local.time(), env, false)
                )
            };
            Some(card(
                show(from),
                from.label(),
                target.label(),
                text(show(target), false),
            ))
        });
    }
    None
}

fn extract_zone(
    words: &[String],
    minimum_rest: usize,
    accept: impl Fn(Zone, &[String]) -> Option<Calculation>,
) -> Option<Calculation> {
    let max_zone_len = words.len().saturating_sub(minimum_rest).min(3);
    for len in (1..=max_zone_len).rev() {
        for start in (0..=words.len() - len).rev() {
            if let Some(zone) = zone(&words[start..start + len].join(" ")) {
                let remaining = [&words[..start], &words[start + len..]].concat();
                if let Some(answer) = accept(zone, &remaining) {
                    return Some(answer);
                }
            }
        }
    }
    None
}

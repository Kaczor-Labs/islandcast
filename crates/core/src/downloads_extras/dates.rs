// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcDateTime.swift,
// CalcDateFacts.swift, CalcTimestamp.swift and CalcHolidays.swift,
// commit ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::sync::LazyLock;

use chrono::format::{Fixed, Item, StrftimeItems};
use chrono::{
    DateTime, Datelike, Duration, FixedOffset, LocalResult, Months, NaiveDate, NaiveDateTime,
    NaiveTime, TimeZone, Timelike, Utc, Weekday,
};
use chrono_tz::Tz;
use regex::Regex;

use super::calculator::{card, collapse, display, text, timespan};
use super::inline::{Calculation, Environment, WeekRules};

#[derive(Clone, Copy, Debug)]
pub(super) enum Zone {
    Iana(Tz),
    Fixed(FixedOffset),
}

impl Zone {
    pub(super) fn local(self, instant: DateTime<Utc>) -> DateTime<FixedOffset> {
        match self {
            Self::Iana(zone) => instant.with_timezone(&zone).fixed_offset(),
            Self::Fixed(zone) => instant.with_timezone(&zone),
        }
    }

    pub(super) fn instant(self, local: NaiveDateTime) -> Option<DateTime<Utc>> {
        match self {
            Self::Iana(zone) => match zone.from_local_datetime(&local) {
                LocalResult::Single(value) | LocalResult::Ambiguous(value, _) => {
                    Some(value.to_utc())
                }
                LocalResult::None => None,
            },
            Self::Fixed(zone) => zone
                .from_local_datetime(&local)
                .single()
                .map(|value| value.to_utc()),
        }
    }

    pub(super) fn label(self) -> String {
        match self {
            Self::Iana(zone) => {
                let name = zone.name();
                if matches!(name, "GMT" | "UTC" | "Etc/UTC" | "Etc/GMT") {
                    return "UTC".into();
                }
                name.rsplit('/').next().unwrap_or(name).replace('_', " ")
            }
            Self::Fixed(offset) => {
                let minutes = offset.local_minus_utc().unsigned_abs() / 60;
                let sign = if offset.local_minus_utc() < 0 {
                    '-'
                } else {
                    '+'
                };
                if minutes.is_multiple_of(60) {
                    format!("UTC{sign}{}", minutes / 60)
                } else {
                    format!("UTC{sign}{}:{:02}", minutes / 60, minutes % 60)
                }
            }
        }
    }
}

pub(super) fn home(env: &Environment) -> Zone {
    Zone::Iana(env.time_zone.parse().unwrap_or(chrono_tz::UTC))
}

pub(super) fn clock(time: NaiveTime, env: &Environment, seconds: bool) -> String {
    let pattern = match (env.twelve_hour_clock, seconds && time.second() != 0) {
        (true, false) => "%-I:%M %p",
        (true, true) => "%-I:%M:%S %p",
        (false, false) => "%H:%M",
        (false, true) => "%H:%M:%S",
    };
    let output = time.format(pattern).to_string();
    if env.twelve_hour_clock
        && let Some(symbols) = &env.meridiem
        && let Some((digits, _)) = output.rsplit_once(' ')
    {
        return format!("{digits} {}", symbols[usize::from(time.hour() >= 12)]);
    }
    output
}

fn local_date(date: NaiveDate, pattern: &str, env: &Environment) -> String {
    let Some(names) = &env.calendar_names else {
        return date.format(pattern).to_string();
    };
    let month = date.month0() as usize;
    let weekday = date.weekday().num_days_from_sunday() as usize;
    let items = StrftimeItems::new(pattern).map(|item| match item {
        Item::Fixed(Fixed::LongMonthName) => Item::Literal(&names.months[month]),
        Item::Fixed(Fixed::ShortMonthName) => Item::Literal(&names.short_months[month]),
        Item::Fixed(Fixed::LongWeekdayName) => Item::Literal(&names.weekdays[weekday]),
        Item::Fixed(Fixed::ShortWeekdayName) => Item::Literal(&names.short_weekdays[weekday]),
        _ => item,
    });
    date.format_with_items(items).to_string()
}

pub(super) fn date_text(
    date: NaiveDate,
    today: NaiveDate,
    weekday: bool,
    env: &Environment,
) -> String {
    let date_format = if date.year() == today.year() {
        "%-d %B"
    } else {
        "%-d %B, %Y"
    };
    let written = local_date(date, date_format, env);
    if weekday {
        format!("{}, {written}", local_date(date, "%A", env))
    } else {
        written
    }
}

#[derive(Clone, Copy)]
pub(super) struct Moment {
    pub(super) instant: DateTime<Utc>,
    pub(super) time: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Bias {
    Nearest,
    Future,
    Past,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Second,
    Minute,
    Hour,
    Day,
    Weekday,
    Week,
    Month,
    Year,
}

impl Unit {
    fn parse(name: &str) -> Option<Self> {
        Some(match name.trim() {
            "s" | "sec" | "secs" | "second" | "seconds" => Self::Second,
            "m" | "min" | "mins" | "minute" | "minutes" => Self::Minute,
            "h" | "hr" | "hrs" | "hour" | "hours" => Self::Hour,
            "d" | "day" | "days" => Self::Day,
            "weekday" | "weekdays" | "business day" | "business days" | "businessday"
            | "businessdays" | "work day" | "work days" | "workday" | "workdays" | "week day"
            | "week days" | "working day" | "working days" | "workingday" | "workingdays" => {
                Self::Weekday
            }
            "w" | "wk" | "wks" | "week" | "weeks" => Self::Week,
            "mo" | "mos" | "month" | "months" => Self::Month,
            "yr" | "yrs" | "year" | "years" => Self::Year,
            _ => return None,
        })
    }

    fn seconds(self) -> Option<f64> {
        Some(match self {
            Self::Second => 1.0,
            Self::Minute => 60.0,
            Self::Hour => 3600.0,
            _ => return None,
        })
    }

    fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Second => ("second", "seconds"),
            Self::Minute => ("minute", "minutes"),
            Self::Hour => ("hour", "hours"),
            Self::Day => ("day", "days"),
            Self::Weekday => ("weekday", "weekdays"),
            Self::Week => ("week", "weeks"),
            Self::Month => ("month", "months"),
            Self::Year => ("year", "years"),
        }
    }

    fn short(self) -> &'static str {
        match self {
            Self::Second => "s",
            Self::Minute => "min",
            Self::Hour => "hr",
            Self::Day => "day",
            Self::Weekday => "weekdays",
            Self::Week => "wk",
            Self::Month => "mo",
            Self::Year => "yr",
        }
    }
}

pub(super) fn evaluate(raw: &str, env: &Environment) -> Option<Calculation> {
    let mut answer = evaluate_date(raw, env)?;
    let lowered = raw.to_lowercase();
    if (lowered.contains("ramadan")
        || lowered
            .split(|ch: char| !ch.is_alphabetic())
            .any(|word| matches!(word, "fitr" | "adha" | "azha")))
        && let super::inline::Value::Answer { display, .. } = &mut answer.value
    {
        display.push_str(" (±1 day)");
    }
    Some(answer)
}

fn evaluate_date(raw: &str, env: &Environment) -> Option<Calculation> {
    let zone = home(env);
    let now = DateTime::from_timestamp(env.unix_seconds, 0)?;
    let today = zone.local(now).date_naive();
    let query = collapse(
        &raw.to_lowercase()
            .replace(['\'', '’'], "")
            .replace("a.m.", "am")
            .replace("p.m.", "pm"),
    );
    let query = query
        .replace("previous ", "last ")
        .replace("midday", "noon");
    if query == "time" {
        return Some(card(
            raw,
            date_text(today, today, true, env),
            zone.label(),
            text(clock(zone.local(now).time(), env, false), false),
        ));
    }
    if !query.chars().any(|ch| ch.is_ascii_digit() || ch == ' ')
        && !matches!(query.as_str(), "now" | "today" | "tomorrow" | "yesterday")
    {
        return None;
    }
    if let Some(answer) = timestamp(&query, raw, now, zone, env) {
        return Some(answer);
    }
    if let Some(answer) = facts(&query, now, zone, env) {
        return Some(answer);
    }
    for (connector, bias) in [
        (" until ", Bias::Future),
        (" till ", Bias::Future),
        (" til ", Bias::Future),
        (" since ", Bias::Past),
    ] {
        if let Some((unit, name)) = query.split_once(connector)
            && let Some(unit) = Unit::parse(unit)
            && let Some(to) = moment(name, now, zone, bias, true)
        {
            let (start, end) = if matches!(bias, Bias::Past) {
                (to.instant, now)
            } else {
                (now, to.instant)
            };
            let format = |date| {
                let date = zone.local(date);
                if unit.seconds().is_some() {
                    clock(date.time(), env, true)
                } else {
                    date_text(date.date_naive(), today, true, env)
                }
            };
            let magnitude = measure(start, end, zone, unit);
            let (single, many) = unit.words();
            let word = if magnitude.abs() == 1.0 { single } else { many };
            return Some(card(
                raw,
                format(start),
                format(end),
                text(format!("{} {word}", display(magnitude)), false),
            ));
        }
    }
    if let Some(answer) = interval_words(&query, raw, now, zone, env) {
        return Some(answer);
    }
    if let Some(answer) = arithmetic(&query, raw, now, zone, env) {
        return Some(answer);
    }
    if let Some(result) = offset(&query, now, zone) {
        return Some(moment_card(raw, result.0, result.1, now, zone, env));
    }
    if let Some((name, offset)) = query.split_once(" in ")
        && let Some(weekday) = weekday(name)
        && let Some(steps) = durations(offset, None)
        && let [(count, unit)] = steps.as_slice()
        && unit.seconds().is_none()
        && *unit != Unit::Weekday
        && let Some(landing) = shift(
            Moment {
                instant: now,
                time: false,
            },
            &[(*count, *unit)],
            1.0,
            zone,
        )
    {
        let day = zone.local(landing.instant).date_naive();
        let delta = i64::from(env.week_rules.days_since_start(weekday))
            - i64::from(env.week_rules.days_since_start(day.weekday()));
        let target = day.checked_add_signed(Duration::days(delta))?;
        return Some(moment_card(
            raw,
            Moment {
                instant: zone.instant(target.and_time(NaiveTime::MIN))?,
                time: false,
            },
            Moment {
                instant: now,
                time: false,
            },
            now,
            zone,
            env,
        ));
    }
    let direct = matches!(query.as_str(), "now" | "today" | "tomorrow" | "yesterday")
        || query.starts_with("this ")
        || query.starts_with("next ")
        || query.starts_with("last ")
        || query.contains(" at ")
        || query.chars().any(|ch| ch.is_ascii_digit())
            && (query.chars().any(char::is_alphabetic) && parse_clock(&query, false).is_none()
                || query.contains('-')
                || dotted_date(&query))
        || period_boundary(&query, today).is_some();
    if direct && let Some(value) = moment(&query, now, zone, Bias::Nearest, false) {
        return Some(moment_card(
            raw,
            value,
            Moment {
                instant: now,
                time: false,
            },
            now,
            zone,
            env,
        ));
    }
    None
}

pub(super) fn parse_clock(raw: &str, allow_plain_hour: bool) -> Option<NaiveTime> {
    let raw = raw.trim();
    if matches!(raw, "noon" | "midday") {
        return NaiveTime::from_hms_opt(12, 0, 0);
    }
    if raw == "midnight" {
        return Some(NaiveTime::MIN);
    }
    let marker = raw
        .strip_suffix("am")
        .map(|text| (text, false))
        .or_else(|| raw.strip_suffix("pm").map(|text| (text, true)));
    let body = marker.map_or(raw, |(time, _)| time).trim();
    if !allow_plain_hour && marker.is_none() && !body.contains(':') {
        return None;
    }
    let mut fields = body.split(':');
    let hour: u32 = fields.next()?.parse().ok()?;
    // One-digit minutes count, as in Tinycast/Features/Calculator/Model/CalcTimeZone.swift:372.
    let minute = fields.next().map_or(Some(0), |value| {
        matches!(value.len(), 1 | 2)
            .then(|| value.parse().ok())
            .flatten()
    })?;
    let second = fields.next().map_or(Some(0), |value| {
        (value.len() == 2).then(|| value.parse().ok()).flatten()
    })?;
    if fields.next().is_some() {
        return None;
    }
    let hour = match marker {
        Some((_, pm)) if (1..=12).contains(&hour) => hour % 12 + if pm { 12 } else { 0 },
        Some(_) => return None,
        None => hour,
    };
    NaiveTime::from_hms_opt(hour, minute, second)
}

pub(super) fn moment(
    query: &str,
    now: DateTime<Utc>,
    zone: Zone,
    bias: Bias,
    pair: bool,
) -> Option<Moment> {
    let local = zone.local(now);
    let today = local.date_naive();
    let query = query.trim().trim_start_matches("the ");
    if query == "now" {
        return Some(Moment {
            instant: now,
            time: true,
        });
    }
    if let Some(instant) = epoch(query) {
        return Some(Moment {
            instant,
            time: true,
        });
    }
    if let Ok(date) = DateTime::parse_from_rfc3339(&query.replace('t', "T").replace('z', "Z")) {
        return Some(Moment {
            instant: date.to_utc(),
            time: true,
        });
    }
    let (day, time) = if let Some((day, time)) = query.split_once(" at ") {
        (day, Some(parse_clock(time, true)?))
    } else if let Some(time) = parse_clock(query, false) {
        ("", Some(time))
    } else {
        (query, None)
    };
    let mut date = if day.is_empty() {
        today
    } else {
        parse_day(day, today, bias, pair)?
    };
    // A bare weekday in the past is never today: `days since friday` on a Friday is a week ago
    // (Tinycast/Features/Calculator/Model/CalcDateTime.swift:1028).
    if time.is_none() && matches!(bias, Bias::Past) && date == today && weekday(day).is_some() {
        date = date.checked_sub_signed(Duration::days(7))?;
    }
    let time_present = time.is_some();
    let time = time.unwrap_or(NaiveTime::MIN);
    let mut instant = zone.instant(date.and_time(time))?;
    if time_present && date == today && !matches!(day, "today" | "yesterday" | "tomorrow") {
        let adjust = match bias {
            Bias::Future if instant < now => {
                if weekday(day).is_some() {
                    7
                } else if day.is_empty() {
                    1
                } else {
                    0
                }
            }
            Bias::Past if instant > now => {
                if weekday(day).is_some() {
                    -7
                } else if day.is_empty() {
                    -1
                } else {
                    0
                }
            }
            _ => 0,
        };
        if adjust != 0 {
            date = date.checked_add_signed(Duration::days(adjust))?;
            instant = zone.instant(date.and_time(time))?;
        } else if !day.is_empty()
            && named_date(day, today.year(), pair).is_some()
            && matches!(bias, Bias::Future)
            && instant < now
        {
            instant = zone.instant(named_date(day, today.year() + 1, pair)?.and_time(time))?;
        }
    }
    Some(Moment {
        instant,
        time: time_present,
    })
}

fn parse_day(phrase: &str, today: NaiveDate, bias: Bias, pair: bool) -> Option<NaiveDate> {
    let phrase = phrase.trim_start_matches("the ");
    if let Some(day) = period_boundary(phrase, today) {
        return Some(day);
    }
    match phrase {
        "today" => return Some(today),
        "tomorrow" => return today.succ_opt(),
        "yesterday" => return today.pred_opt(),
        _ => (),
    }
    let (name, relative) = if let Some(name) = phrase.strip_prefix("next ") {
        (name, Some(1))
    } else if let Some(name) = phrase.strip_prefix("last ") {
        (name, Some(-1))
    } else {
        (phrase.trim_start_matches("this "), None)
    };
    if let Some(weekday) = weekday(name) {
        let ahead = (i64::from(weekday.num_days_from_monday())
            - i64::from(today.weekday().num_days_from_monday()))
        .rem_euclid(7);
        let delta = match (relative, bias) {
            (Some(1), _) => {
                if ahead == 0 {
                    7
                } else {
                    ahead
                }
            }
            (Some(-1), _) => ahead - 7,
            (_, Bias::Past) if ahead > 0 => ahead - 7,
            _ => ahead,
        };
        return today.checked_add_signed(Duration::days(delta));
    }
    if let Some(sign) = relative
        && let Some(unit) = Unit::parse(name)
    {
        if unit == Unit::Week {
            return today.checked_add_signed(Duration::days(sign * 7));
        }
        if unit == Unit::Month || unit == Unit::Year {
            let months = if unit == Unit::Year { 12 } else { 1 };
            return if sign > 0 {
                today.checked_add_months(Months::new(months))
            } else {
                today.checked_sub_months(Months::new(months))
            };
        }
    }
    if let Some((date, true)) = explicit_date(name, today.year(), pair) {
        return Some(date);
    }
    if let Some((holiday, year)) = name.rsplit_once(' ')
        && let Ok(year) = year.parse::<i32>()
        && let Some(day) = holiday_date(holiday, year)
    {
        return Some(day);
    }
    let date = named_date(name, today.year(), pair)?;
    // `next May` on 1 May is today (CalcDateTime.swift:938); other named days skip today.
    let skips_today = month(name).is_none();
    let adjust = match (relative, bias) {
        (Some(1), _) if date < today || date == today && skips_today => 1,
        (Some(-1), _) if date > today || date == today && skips_today => -1,
        (_, Bias::Future) if date < today => 1,
        (_, Bias::Past) if date > today => -1,
        _ => 0,
    };
    named_date(name, today.year() + adjust, pair)
}

fn named_date(name: &str, year: i32, pair: bool) -> Option<NaiveDate> {
    holiday_date(name, year)
        .or_else(|| explicit_date(name, year, pair).map(|(date, _)| date))
        .or_else(|| NaiveDate::from_ymd_opt(year, month(name)?, 1))
}

fn explicit_date(text: &str, year: i32, pair: bool) -> Option<(NaiveDate, bool)> {
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:(\d{1,2})(?:st|nd|rd|th|\.)?\s*(?:of\s+)?([a-z]+)|([a-z]+)\s*(\d{1,2})(?:st|nd|rd|th)?)(?:[ ,]+(\d{2,4}))?$").expect("built-in date pattern")
    });
    if let Ok(date) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return Some((date, true));
    }
    if let Some(parts) = NAMED.captures(text) {
        let d = parts
            .get(1)
            .or_else(|| parts.get(4))?
            .as_str()
            .parse()
            .ok()?;
        let m = month(parts.get(2).or_else(|| parts.get(3))?.as_str())?;
        let explicit = parts.get(5);
        let year = explicit.map_or(Some(year), |value| date_year(value.as_str()))?;
        return Some((NaiveDate::from_ymd_opt(year, m, d)?, explicit.is_some()));
    }
    let text = text.trim_end_matches('.');
    let parts: Vec<_> = text.split(['.', '/']).collect();
    let (a, b, year, explicit) = match parts.as_slice() {
        [a, b, y] if matches!(y.len(), 2 | 4) => (
            a.parse::<u32>().ok()?,
            b.parse::<u32>().ok()?,
            date_year(y)?,
            true,
        ),
        [a, b] if pair || text.contains('/') => (a.parse().ok()?, b.parse().ok()?, year, false),
        _ => return None,
    };
    // A slash pair is month/day whenever that is a date (CalcDateTime.swift:960).
    let (day, month) = if text.contains('/') && a <= 12 {
        (b, a)
    } else {
        (a, b)
    };
    Some((NaiveDate::from_ymd_opt(year, month, day)?, explicit))
}

fn date_year(text: &str) -> Option<i32> {
    let year: i32 = text.parse().ok()?;
    let year = if text.len() == 2 {
        if year <= 68 { year + 2000 } else { year + 1900 }
    } else {
        year
    };
    (1..=9999).contains(&year).then_some(year)
}

fn weekday(name: &str) -> Option<Weekday> {
    match name {
        "sun" | "sunday" => Some(Weekday::Sun),
        "mon" | "monday" => Some(Weekday::Mon),
        "tue" | "tues" | "tuesday" => Some(Weekday::Tue),
        "wed" | "weds" | "wednesday" => Some(Weekday::Wed),
        "thu" | "thur" | "thurs" | "thursday" => Some(Weekday::Thu),
        "fri" | "friday" => Some(Weekday::Fri),
        "sat" | "saturday" => Some(Weekday::Sat),
        _ => None,
    }
}

fn month(name: &str) -> Option<u32> {
    Some(match name.trim_end_matches('.') {
        "jan" | "january" => 1,
        "feb" | "february" => 2,
        "mar" | "march" => 3,
        "apr" | "april" => 4,
        "may" => 5,
        "jun" | "june" => 6,
        "jul" | "july" => 7,
        "aug" | "august" => 8,
        "sep" | "sept" | "september" => 9,
        "oct" | "october" => 10,
        "nov" | "november" => 11,
        "dec" | "december" => 12,
        _ => return None,
    })
}

fn period_boundary(query: &str, today: NaiveDate) -> Option<NaiveDate> {
    let (edge, period) = query.split_once(" of ")?;
    if !matches!(edge, "end" | "start" | "beginning") {
        return None;
    }
    let period = period.trim_start_matches("the ");
    let (period, offset) = if let Some(period) = period.strip_prefix("next ") {
        (period, 1)
    } else if let Some(period) = period.strip_prefix("last ") {
        (period, -1)
    } else {
        (period.trim_start_matches("this "), 0)
    };
    let start = match period {
        "year" => NaiveDate::from_ymd_opt(today.year() + offset, 1, 1)?,
        "month" => {
            let day = today.with_day(1)?;
            match offset {
                1 => day.checked_add_months(Months::new(1))?,
                -1 => day.checked_sub_months(Months::new(1))?,
                _ => day,
            }
        }
        _ => return None,
    };
    if edge == "end" {
        start
            .checked_add_months(Months::new(if period == "year" { 12 } else { 1 }))?
            .pred_opt()
    } else {
        Some(start)
    }
}

fn moment_text(
    value: Moment,
    today: NaiveDate,
    zone: Zone,
    env: &Environment,
    weekday: bool,
) -> String {
    let date = zone.local(value.instant);
    let day = date_text(date.date_naive(), today, weekday, env);
    if value.time {
        format!("{day} at {}", clock(date.time(), env, true))
    } else {
        day
    }
}

fn moment_card(
    raw: &str,
    target: Moment,
    source: Moment,
    now: DateTime<Utc>,
    zone: Zone,
    env: &Environment,
) -> Calculation {
    let today = zone.local(now).date_naive();
    card(
        raw,
        moment_text(source, today, zone, env, true),
        local_date(zone.local(target.instant).date_naive(), "%A", env),
        text(moment_text(target, today, zone, env, false), false),
    )
}

fn durations(mut query: &str, unitless: Option<Unit>) -> Option<Vec<(f64, Unit)>> {
    static AMOUNT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(\d+(?:\.\d+)?|\.\d+)").expect("built-in duration pattern"));
    query = query.trim();
    let mut steps = Vec::new();
    while !query.is_empty() {
        let matched = AMOUNT.find(query)?;
        let amount: f64 = matched.as_str().parse().ok()?;
        if !amount.is_finite() || amount > 1e9 {
            return None;
        }
        query = query[matched.end()..].trim_start();
        let end = query
            .find(|ch: char| ch.is_ascii_digit() || matches!(ch, '.' | ','))
            .unwrap_or(query.len());
        let unit = if query.is_empty() {
            if !steps.is_empty() {
                return None;
            }
            unitless?
        } else {
            Unit::parse(&query[..end])?
        };
        if amount.fract() != 0.0 && unit.seconds().is_none() {
            return None;
        }
        steps.push((amount, unit));
        query = query[end..]
            .trim_start_matches([',', ' '])
            .trim_start_matches("and ")
            .trim_start();
    }
    (!steps.is_empty()).then_some(steps)
}

pub(super) fn clock_duration(query: &str) -> Option<i64> {
    let duration = durations(query, Some(Unit::Hour))?;
    let mut seconds = 0.0;
    for (count, unit) in duration {
        seconds += count * unit.seconds()?
    }
    Some(seconds.round() as i64)
}

fn shift(mut anchor: Moment, duration: &[(f64, Unit)], sign: f64, zone: Zone) -> Option<Moment> {
    for &(amount, unit) in duration {
        let amount = amount * sign;
        if let Some(seconds) = unit.seconds() {
            anchor.instant = anchor.instant.checked_add_signed(Duration::milliseconds(
                (amount * seconds * 1000.0).round() as i64,
            ))?;
            anchor.time = true;
        } else {
            let current = zone.local(anchor.instant);
            let date = current.date_naive();
            let count = amount as i64;
            let date = match unit {
                Unit::Day => date.checked_add_signed(Duration::try_days(count)?)?,
                Unit::Week => date.checked_add_signed(Duration::try_weeks(count)?)?,
                Unit::Weekday => weekdays(date, count)?,
                Unit::Month | Unit::Year => {
                    let scale = if unit == Unit::Year { 12 } else { 1 };
                    let months = Months::new(u32::try_from(count.unsigned_abs() * scale).ok()?);
                    if count >= 0 {
                        date.checked_add_months(months)?
                    } else {
                        date.checked_sub_months(months)?
                    }
                }
                _ => return None,
            };
            anchor.instant = zone.instant(date.and_time(current.time()))?;
        }
    }
    Some(anchor)
}

fn weekdays(mut date: NaiveDate, mut days: i64) -> Option<NaiveDate> {
    let direction = days.signum();
    while days != 0 && date.weekday().num_days_from_monday() >= 5 {
        date = date.checked_add_signed(Duration::days(direction))?;
        if date.weekday().num_days_from_monday() < 5 {
            days -= direction
        }
    }
    date = date.checked_add_signed(Duration::try_days(days / 5 * 7)?)?;
    days %= 5;
    while days != 0 {
        date = date.checked_add_signed(Duration::days(direction))?;
        if date.weekday().num_days_from_monday() < 5 {
            days -= direction
        }
    }
    Some(date)
}

fn offset(query: &str, now: DateTime<Utc>, zone: Zone) -> Option<(Moment, Moment)> {
    let (duration, source, sign) = if let Some(tail) = query.strip_prefix("in ") {
        (tail, "now", 1.0)
    } else if let Some(head) = query.strip_suffix(" ago") {
        (head, "", -1.0)
    } else {
        [(" from ", 1.0), (" after ", 1.0), (" before ", -1.0)]
            .into_iter()
            .find_map(|(connector, sign)| query.split_once(connector).map(|(a, b)| (a, b, sign)))?
    };
    let steps = durations(duration, None)?;
    let clock = steps.iter().any(|(_, unit)| unit.seconds().is_some());
    let source = if source.is_empty() || source == "now" && !clock {
        if clock { "now" } else { "today" }
    } else {
        source
    };
    let anchor = moment(source, now, zone, Bias::Nearest, false)?;
    Some((shift(anchor, &steps, sign, zone)?, anchor))
}

fn measure(start: DateTime<Utc>, end: DateTime<Utc>, zone: Zone, unit: Unit) -> f64 {
    if let Some(seconds) = unit.seconds() {
        return (end - start).num_milliseconds() as f64 / (1000.0 * seconds);
    }
    let (first, last) = (zone.local(start).date_naive(), zone.local(end).date_naive());
    let days = (last - first).num_days();
    match unit {
        Unit::Day => days as f64,
        Unit::Week => days as f64 / 7.0,
        Unit::Weekday => {
            let (first, last, sign) = if first <= last {
                (first, last, 1)
            } else {
                (last, first, -1)
            };
            let count = (last - first).num_days();
            let weeks = count / 7;
            let remainder = (0..count % 7)
                .filter(|offset| {
                    ((i64::from(first.weekday().num_days_from_monday()) + offset) % 7) < 5
                })
                .count() as i64;
            ((weeks * 5 + remainder) * sign) as f64
        }
        Unit::Month | Unit::Year => {
            let (first, last, sign) = if first <= last {
                (first, last, 1)
            } else {
                (last, first, -1)
            };
            let months = (last.year() - first.year()) * 12 + last.month() as i32
                - first.month() as i32
                - i32::from(last.day() < first.day());
            f64::from(
                sign * if unit == Unit::Year {
                    months / 12
                } else {
                    months
                },
            )
        }
        _ => 0.0,
    }
}

fn arithmetic(
    query: &str,
    raw: &str,
    now: DateTime<Utc>,
    zone: Zone,
    env: &Environment,
) -> Option<Calculation> {
    // Tinycast/Features/Calculator/Model/CalcDateTime.swift:385 takes a trailing time unit after
    // `to` or `in` before splitting the terms.
    let (query, target) = [" to ", " in "]
        .into_iter()
        .find_map(|connector| {
            let (head, unit) = query.rsplit_once(connector)?;
            Some((head, Some(Unit::parse(unit)?)))
        })
        .unwrap_or((query, None));
    let mut sections = query.split_whitespace();
    let mut left = Vec::new();
    let mut tail = Vec::new();
    let mut op = "";
    while let Some(word) = sections.next() {
        if matches!(word, "+" | "-") {
            op = word;
            tail.extend(sections);
            break;
        }
        left.push(word);
    }
    if left.is_empty() || tail.is_empty() {
        return None;
    }
    let left = left.join(" ");
    let stop = tail
        .iter()
        .position(|word| matches!(*word, "+" | "-"))
        .unwrap_or(tail.len());
    if stop == 0 {
        return None;
    }
    let first = tail[..stop].join(" ");
    let signals_date = |text: &str| {
        text.chars().any(char::is_alphabetic)
            || text.matches('.').count() >= 2
            || text.matches('-').count() >= 2
            || text.contains(':')
    };
    if !signals_date(&left) && !signals_date(&first) {
        return None;
    }
    let base_bias = if first == "today" {
        Bias::Future
    } else {
        Bias::Nearest
    };
    let base = moment(&left, now, zone, base_bias, false)?;
    let other_bias = if left == "today" {
        Bias::Future
    } else {
        Bias::Nearest
    };
    if op == "-"
        && let Some(other) = moment(&first, now, zone, other_bias, false)
    {
        // Trailing terms shift the first moment before the difference, as
        // Tinycast/Features/Calculator/Model/CalcDateTime.swift:430 does.
        let end = match tail[stop..].split_first() {
            Some((next, rest)) => chain(base, next, rest, zone)?,
            None => base,
        };
        let unit = target.unwrap_or(if end.time || other.time {
            Unit::Second
        } else {
            Unit::Day
        });
        let amount = measure(other.instant, end.instant, zone, unit);
        let value = if target.is_some() {
            format!("{} {}", display(amount), unit.short())
        } else if unit == Unit::Second {
            timespan(amount)
        } else {
            let (one, many) = unit.words();
            format!(
                "{} {}",
                display(amount),
                if amount.abs() == 1.0 { one } else { many }
            )
        };
        let today = zone.local(now).date_naive();
        return Some(card(
            raw,
            moment_text(base, today, zone, env, true),
            moment_text(other, today, zone, env, true),
            text(value, false),
        ));
    }
    if target.is_some() {
        return None;
    }
    let result = chain(base, op, &tail, zone)?;
    Some(moment_card(raw, result, base, now, zone, env))
}

/// Applies `+ 3 days - 2h …` left to right; a bare number counts days on a date, hours on a clock.
fn chain<'a>(
    mut moment: Moment,
    mut op: &'a str,
    mut words: &[&'a str],
    zone: Zone,
) -> Option<Moment> {
    loop {
        let end = words
            .iter()
            .position(|word| matches!(*word, "+" | "-"))
            .unwrap_or(words.len());
        let unit = if moment.time { Unit::Hour } else { Unit::Day };
        let steps = durations(&words[..end].join(" "), Some(unit))?;
        moment = shift(moment, &steps, if op == "+" { 1.0 } else { -1.0 }, zone)?;
        let Some((next, rest)) = words[end..].split_first() else {
            return Some(moment);
        };
        op = next;
        words = rest;
    }
}

fn interval_words(
    query: &str,
    raw: &str,
    now: DateTime<Utc>,
    zone: Zone,
    env: &Environment,
) -> Option<Calculation> {
    let (query, midpoint) = query
        .strip_prefix("halfway ")
        .or_else(|| query.strip_prefix("midpoint "))
        .map_or((query, false), |rest| (rest, true));
    let (mut query, whole) = query
        .strip_prefix("whole ")
        .map_or((query, false), |rest| (rest, true));
    let mut unit = None;
    if let Some((head, tail)) = query.rsplit_once(" in ")
        && let Some(parsed) = Unit::parse(tail)
    {
        query = head;
        unit = Some(parsed);
    }
    let mut led = false;
    if unit.is_none()
        && let Some((head, rest)) = query.split_once(' ')
        && let Some(parsed) = Unit::parse(head)
    {
        unit = Some(parsed);
        query = rest;
        led = true;
    }
    let (from, to, inclusive) = if let Some(tail) = query.strip_prefix("between ")
        && let Some((from, to)) = tail.split_once(" and ")
    {
        (from, to, false)
    } else {
        let phrase = match query.strip_prefix("from ") {
            Some(rest) => rest,
            None if !led => query,
            _ => return None,
        };
        if let Some((from, to)) = phrase.split_once(" through ") {
            (from, to, true)
        } else {
            let (from, to) = phrase.split_once(" to ")?;
            (from, to, false)
        }
    };
    if (whole && unit.is_none()) || (midpoint && (inclusive || unit.is_some())) {
        return None;
    }
    let written_clock = parse_clock(from, false).is_some() && parse_clock(to, false).is_some();
    let date_signal = [from, to].iter().any(|text| {
        text.chars().any(char::is_alphabetic)
            || text.contains('-')
            || text.contains(':')
            || dotted_date(text)
    });
    if unit.is_none() && !date_signal {
        return None;
    }
    let from = moment(from, now, zone, Bias::Nearest, false)?;
    let mut to = moment(to, now, zone, Bias::Nearest, false)?;
    let today = zone.local(now).date_naive();
    if from.time && to.time && to.instant <= from.instant && written_clock {
        to = shift(to, &[(1.0, Unit::Day)], 1.0, zone)?;
    }
    if midpoint {
        let result = if from.time || to.time {
            Moment {
                instant: from
                    .instant
                    .checked_add_signed((to.instant - from.instant) / 2)?,
                time: true,
            }
        } else {
            let days = measure(from.instant, to.instant, zone, Unit::Day);
            shift(from, &[((days / 2.0).round(), Unit::Day)], 1.0, zone)?
        };
        return Some(card(
            raw,
            "Midpoint",
            local_date(zone.local(result.instant).date_naive(), "%A", env),
            text(moment_text(result, today, zone, env, false), false),
        ));
    }
    let labels = (
        moment_text(from, today, zone, env, true),
        moment_text(to, today, zone, env, true),
    );
    if inclusive && !from.time && !to.time {
        to = shift(to, &[(1.0, Unit::Day)], 1.0, zone)?;
    }
    let answer = match unit {
        None if from.time || to.time => {
            timespan(measure(from.instant, to.instant, zone, Unit::Second))
        }
        unit => {
            let unit = unit.unwrap_or(Unit::Day);
            let amount = measure(from.instant, to.instant, zone, unit);
            let amount = if whole { amount.trunc() } else { amount };
            let (one, many) = if unit == Unit::Weekday {
                ("workday", "workdays")
            } else {
                unit.words()
            };
            format!(
                "{} {}",
                display(amount),
                if amount.abs() == 1.0 { one } else { many }
            )
        }
    };
    Some(card(raw, labels.0, labels.1, text(answer, false)))
}

fn epoch(query: &str) -> Option<DateTime<Utc>> {
    let words: Vec<_> = query.split_whitespace().collect();
    let (number, milliseconds) = match words.as_slice() {
        ["unix" | "timestamp", number] | [number, "unix" | "timestamp"] => (*number, false),
        ["unix", "ms", number]
        | ["unix" | "timestamp", number, "ms" | "milliseconds"]
        | [number, "unix" | "timestamp", "ms" | "milliseconds"] => (*number, true),
        ["unix" | "timestamp", number, "s" | "seconds"]
        | [number, "unix" | "timestamp", "s" | "seconds"] => (*number, false),
        _ => return None,
    };
    epoch_instant(number.replace(',', "").parse().ok()?, milliseconds)
}

fn epoch_instant(number: f64, milliseconds: bool) -> Option<DateTime<Utc>> {
    let seconds = if milliseconds {
        number / 1000.0
    } else {
        number
    };
    // Match Tinycast's epoch range and keep local dates representable near either end.
    if !(-62_135_596_800.0..253_402_300_800.0).contains(&seconds) {
        return None;
    }
    // Split before scaling: dividing a whole number of milliseconds by 1000 can land
    // just under the true instant and lose a millisecond.
    let whole = number.floor();
    let fraction = number - whole;
    let whole = whole as i64;
    let (seconds, nanos) = if milliseconds {
        (
            whole.div_euclid(1000),
            whole.rem_euclid(1000) * 1_000_000 + (fraction * 1e6).round() as i64,
        )
    } else {
        (whole, (fraction * 1e9).round() as i64)
    };
    DateTime::from_timestamp(seconds, 0)?.checked_add_signed(Duration::nanoseconds(nanos))
}

fn timestamp(
    query: &str,
    raw: &str,
    now: DateTime<Utc>,
    zone: Zone,
    env: &Environment,
) -> Option<Calculation> {
    let query = if matches!(
        query,
        "current timestamp" | "current unix timestamp" | "new timestamp"
    ) {
        "now to unix"
    } else {
        query
    };
    let (source, target) = if let Some((source, target)) = query.rsplit_once(" to ") {
        (source, target)
    } else if epoch(query).is_some() {
        (query, "date")
    } else {
        return None;
    };
    if !matches!(
        target,
        "unix"
            | "unix ms"
            | "unix s"
            | "unix seconds"
            | "unix milliseconds"
            | "unix timestamp"
            | "timestamp"
            | "timestamp ms"
            | "timestamp milliseconds"
            | "epoch"
            | "iso"
            | "iso8601"
            | "date"
    ) {
        return None;
    }
    let moment = if target == "date"
        && let Ok(number) = source.replace(',', "").parse::<f64>()
    {
        Moment {
            instant: epoch_instant(number, number.abs() >= 100_000_000_000.0)?,
            time: true,
        }
    } else {
        let mut words = source.split_whitespace();
        let initial: Vec<_> = words
            .by_ref()
            .take_while(|word| !matches!(*word, "+" | "-"))
            .collect();
        if source.contains(" + ") || source.contains(" - ") {
            let head = initial.join(" ");
            let mut answer = moment(&head, now, zone, Bias::Nearest, false)?;
            let mut rest = source.get(head.len()..)?.trim_start();
            while !rest.is_empty() {
                let (operator, term) = rest.split_once(' ')?;
                let (term, tail) = [" + ", " - "]
                    .iter()
                    .filter_map(|separator| term.find(separator))
                    .min()
                    .map_or((term, ""), |index| {
                        (&term[..index], term[index + 1..].trim_start())
                    });
                let implied = if answer.time { Unit::Hour } else { Unit::Day };
                let steps = durations(term, Some(implied))?;
                answer = shift(
                    answer,
                    &steps,
                    if operator == "+" { 1.0 } else { -1.0 },
                    zone,
                )?;
                rest = tail;
            }
            answer
        } else {
            moment(source, now, zone, Bias::Nearest, false)?
        }
    };
    let today = zone.local(now).date_naive();
    let local = zone.local(moment.instant);
    let (target, value) = match target {
        "iso" | "iso8601" => (
            "ISO 8601",
            local.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
        ),
        "date" => ("Date", moment_text(moment, today, zone, env, false)),
        // Tinycast/Features/Calculator/Model/CalcTimestamp.swift:67 lists every scale's spelling.
        "unix ms" | "unix milliseconds" | "timestamp ms" | "timestamp milliseconds" => (
            "Unix Milliseconds",
            display(moment.instant.timestamp_millis() as f64),
        ),
        _ => ("Unix Seconds", display(moment.instant.timestamp() as f64)),
    };
    let payload = if target.starts_with("Unix") {
        super::inline::Value::Answer {
            display: value.clone(),
            copy: value.replace(',', ""),
            chainable: false,
        }
    } else {
        text(value, false)
    };
    Some(card(
        raw,
        if target.starts_with("Unix") || target == "ISO 8601" {
            "Date".into()
        } else {
            date_text(local.date_naive(), today, true, env)
        },
        target,
        payload,
    ))
}

fn facts(query: &str, now: DateTime<Utc>, zone: Zone, env: &Environment) -> Option<Calculation> {
    let today = zone.local(now).date_naive();
    if let Some(value) = period_count(query, now, zone, env) {
        return Some(value);
    }
    if let Some(tail) = query.strip_prefix("week ") {
        let mut fields = tail.split_whitespace();
        if let Some(week) = fields.next().and_then(|field| field.parse::<u32>().ok())
            && (1..=53).contains(&week)
        {
            let year = match fields.next() {
                Some(year) => year.parse().ok()?,
                None => week_year(today, env.week_rules)?,
            };
            if !(1..=9999).contains(&year) || fields.next().is_some() {
                return None;
            }
            let start = first_week(year, env.week_rules)?
                .checked_add_signed(Duration::weeks(i64::from(week - 1)))?;
            if start >= first_week(year + 1, env.week_rules)? {
                return None;
            }
            let end = start.checked_add_signed(Duration::days(6))?;
            let display = format!(
                "{} – {}",
                local_date(start, "%a, %-d %b", env),
                local_date(end, "%a, %-d %b, %Y", env)
            );
            return Some(card(
                query,
                year.to_string(),
                "Week of the Year",
                text(display, false),
            ));
        }
    }
    let phrases = [
        ("what day of the year is it", "Day of the Year"),
        ("what day of year is it", "Day of the Year"),
        ("what week number is it", "Week of the Year"),
        ("what week of the year is it", "Week of the Year"),
        ("what week is it", "Week of the Year"),
        ("current week number", "Week of the Year"),
        ("week of the year", "Week of the Year"),
        ("week of year", "Week of the Year"),
        ("week of the month", "Week of the Month"),
        ("week of month", "Week of the Month"),
        ("day of the month", "Day of the Month"),
        ("day of month", "Day of the Month"),
        ("day of the year", "Day of the Year"),
        ("day of the week", "Day of the Week"),
        ("week number", "Week of the Year"),
        ("day of year", "Day of the Year"),
        ("day number", "Day of the Year"),
        ("weekday", "Day of the Week"),
        ("born on", "Age"),
        ("born", "Age"),
        ("age of", "Age"),
        ("age", "Age"),
    ];
    let (rest, kind) = phrases.into_iter().find_map(|(phrase, kind)| {
        let rest = query.strip_prefix(phrase)?;
        (rest.is_empty() || rest.starts_with(' ')).then_some((rest.trim_start(), kind))
    })?;
    let rest = ["of ", "for ", "on "]
        .into_iter()
        .find_map(|lead| rest.strip_prefix(lead))
        .unwrap_or(rest);
    let day = if rest.is_empty() {
        today
    } else {
        parse_day(rest, today, Bias::Nearest, false)?
    };
    let source_pattern = if kind == "Day of the Week" {
        "%-d %B, %Y"
    } else {
        "%A, %-d %B, %Y"
    };
    let source = local_date(day, source_pattern, env);
    let value = match kind {
        "Week of the Year" => {
            let year = week_year(day, env.week_rules)?;
            let first = first_week(year, env.week_rules)?;
            ((day - first).num_weeks() + 1).to_string()
        }
        "Day of the Year" => day.ordinal().to_string(),
        "Day of the Week" => local_date(day, "%A", env),
        "Day of the Month" => day.day().to_string(),
        "Week of the Month" => {
            let first = first_week_of_period(day.with_day(1)?, env.week_rules)?;
            ((day - first).num_days().div_euclid(7) + 1).to_string()
        }
        "Age" => {
            if day > today
                || !rest
                    .split(|ch: char| !ch.is_ascii_digit())
                    .any(|part| part.len() == 4)
            {
                return None;
            }
            let years = today.year()
                - day.year()
                - i32::from((today.month(), today.day()) < (day.month(), day.day()));
            format!("{years} year{}", if years == 1 { "" } else { "s" })
        }
        _ => return None,
    };
    Some(card(query, source, kind, text(value, false)))
}

fn first_week(year: i32, rules: WeekRules) -> Option<NaiveDate> {
    first_week_of_period(NaiveDate::from_ymd_opt(year, 1, 1)?, rules)
}

fn first_week_of_period(day: NaiveDate, rules: WeekRules) -> Option<NaiveDate> {
    let days = rules.days_since_start(day.weekday());
    let offset = if 7 - days < rules.days_in_first_week() {
        i64::from(7 - days)
    } else {
        -i64::from(days)
    };
    day.checked_add_signed(Duration::days(offset))
}

fn week_year(date: NaiveDate, rules: WeekRules) -> Option<i32> {
    let year = date.year();
    if date >= first_week(year + 1, rules)? {
        return Some(year + 1);
    }
    Some(year - i32::from(date < first_week(year, rules)?))
}

fn period_count(
    query: &str,
    now: DateTime<Utc>,
    zone: Zone,
    env: &Environment,
) -> Option<Calculation> {
    let today = zone.local(now).date_naive();
    let (head, phrase) = query.split_once(" in ")?;
    let (head, remaining) = head
        .strip_suffix(" left")
        .or_else(|| head.strip_suffix(" remaining"))
        .map_or((head, false), |head| (head, true));
    let unit = Unit::parse(head)?;
    if matches!(unit, Unit::Month | Unit::Year) {
        return None;
    }
    let phrase = phrase
        .trim_start_matches("the ")
        .trim_start_matches("this ");
    let (start, months) = match phrase {
        "today" | "day" => (today, 0),
        "year" => (NaiveDate::from_ymd_opt(today.year(), 1, 1)?, 12),
        "month" => (today.with_day(1)?, 1),
        _ if phrase.len() == 4 && phrase.bytes().all(|byte| byte.is_ascii_digit()) => {
            (NaiveDate::from_ymd_opt(date_year(phrase)?, 1, 1)?, 12)
        }
        _ => (
            parse_day(&format!("1 {phrase}"), today, Bias::Nearest, false)?,
            1,
        ),
    };
    let end = if months == 0 {
        start.succ_opt()?
    } else {
        start.checked_add_months(Months::new(months))?
    };
    if remaining && today >= end {
        return None;
    }
    let from = if remaining && today >= start {
        if unit.seconds().is_some() {
            now
        } else {
            zone.instant(today.succ_opt()?.and_time(NaiveTime::MIN))?
        }
    } else {
        zone.instant(start.and_time(NaiveTime::MIN))?
    };
    let to = zone.instant(end.and_time(NaiveTime::MIN))?;
    let count = measure(from, to, zone, unit);
    let pattern = match months {
        0 => "%A, %-d %B",
        12 => "%Y",
        _ => "%B %Y",
    };
    let badge = if remaining { "Remaining" } else { "Total" };
    let (one, many) = if unit == Unit::Weekday {
        ("workday", "workdays")
    } else {
        unit.words()
    };
    Some(card(
        query,
        local_date(start, pattern, env),
        badge,
        text(
            format!(
                "{} {}",
                display(count),
                if count.abs() == 1.0 { one } else { many }
            ),
            false,
        ),
    ))
}

fn holiday_date(name: &str, year: i32) -> Option<NaiveDate> {
    if !(1583..=9999).contains(&year) {
        return None;
    }
    let fixed = |month, day| NaiveDate::from_ymd_opt(year, month, day);
    match name {
        "chinese new year" | "lunar new year" | "spring festival" => chinese_new_year(year),
        "chinese new years eve" | "lunar new years eve" => chinese_new_year(year)?.pred_opt(),
        "hanukkah" | "chanukah" | "hanukah" | "start of hanukkah" | "hanukkah start"
        | "end of hanukkah" | "hanukkah end" => {
            let hebrew = icu_calendar::Date::try_new_hebrew_v2(
                year + 3761,
                icu_calendar::types::Month::new(3),
                24,
            )
            .ok()?;
            let shift = if matches!(name, "end of hanukkah" | "hanukkah end") {
                8
            } else {
                0
            };
            iso_date(hebrew.to_calendar(icu_calendar::cal::Iso))?
                .checked_add_signed(Duration::days(shift))
        }
        "ramadan" | "ramadan start" | "start of ramadan" => islamic_date(year, 9, 1, 0),
        "ramadan end" | "end of ramadan" => islamic_date(year, 10, 1, -1),
        "eid al fitr" | "eid al-fitr" | "eid ul fitr" | "eid ul-fitr" | "eid-ul-fitr" => {
            islamic_date(year, 10, 1, 0)
        }
        "eid al adha" | "eid al-adha" | "eid ul adha" | "eid ul-adha" | "eid-ul-adha"
        | "eid ul azha" | "eid ul-azha" | "eid-ul-azha" => islamic_date(year, 12, 10, 0),
        "christmas" | "christmas day" | "xmas" => fixed(12, 25),
        "christmas eve" => fixed(12, 24),
        "boxing day" => fixed(12, 26),
        "new year" | "new years" | "new years day" => fixed(1, 1),
        "new years eve" | "nye" => fixed(12, 31),
        "halloween" => fixed(10, 31),
        "valentines" | "valentines day" | "saint valentines day" => fixed(2, 14),
        "orthodox christmas" | "orthodox christmas day" => fixed(1, 7),
        "easter" | "easter sunday" | "good friday" | "holy friday" | "holy saturday"
        | "easter saturday" | "easter eve" | "easter monday" => {
            let (a, b, c) = (year % 19, year / 100, year % 100);
            let (d, e) = (b / 4, b % 4);
            let g = (b - (b + 8) / 25 + 1) / 3;
            let h = (19 * a + b - d - g + 15) % 30;
            let l = (32 + 2 * e + 2 * (c / 4) - h - c % 4) % 7;
            let m = (a + 11 * h + 22 * l) / 451;
            let f = h + l - 7 * m + 114;
            let delta = match name {
                "good friday" | "holy friday" => -2,
                "holy saturday" | "easter saturday" | "easter eve" => -1,
                "easter monday" => 1,
                _ => 0,
            };
            fixed((f / 31) as u32, (f % 31 + 1) as u32)?.checked_add_signed(Duration::days(delta))
        }
        "orthodox easter"
        | "orthodox easter sunday"
        | "orthodox pascha"
        | "orthodox good friday" => {
            let d = (19 * (year % 19) + 15) % 30;
            let e = (2 * (year % 4) + 4 * (year % 7) - d + 34) % 7;
            let f = d + e + 114;
            let lag = year / 100 - year / 400 - 2;
            let delta = if name == "orthodox good friday" {
                -2
            } else {
                0
            };
            fixed((f / 31) as u32, (f % 31 + 1) as u32)?
                .checked_add_signed(Duration::days(i64::from(lag + delta)))
        }
        _ => None,
    }
}

fn iso_date(date: icu_calendar::Date<icu_calendar::cal::Iso>) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(
        date.year().extended_year(),
        date.month().ordinal.into(),
        date.day_of_month().0.into(),
    )
}

fn chinese_new_year(year: i32) -> Option<NaiveDate> {
    let day = icu_calendar::Date::try_new_chinese_traditional(
        year,
        icu_calendar::types::Month::new(1),
        1,
    )
    .ok()?;
    iso_date(day.to_calendar(icu_calendar::cal::Iso))
}

fn islamic_date(year: i32, month: u8, day: u8, offset: i64) -> Option<NaiveDate> {
    let calendar = icu_calendar::cal::Hijri::new_umm_al_qura();
    let opening = icu_calendar::Date::try_new_iso(year, 1, 1)
        .ok()?
        .to_calendar(calendar)
        .year()
        .extended_year();
    (opening..=opening + 1).find_map(|candidate| {
        let date = icu_calendar::Date::try_new_hijri_with_calendar(candidate, month, day, calendar)
            .ok()?;
        let date = iso_date(date.to_calendar(icu_calendar::cal::Iso))?
            .checked_add_signed(Duration::days(offset))?;
        (date.year() == year).then_some(date)
    })
}

fn dotted_date(query: &str) -> bool {
    let parts: Vec<_> = query.split('.').collect();
    matches!(parts.as_slice(), [a,b,c] if [a,b,c].iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())) && matches!(c.len(),2 | 4))
}

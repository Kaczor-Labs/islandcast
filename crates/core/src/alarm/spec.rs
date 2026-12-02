//! What a typed alarm means: `07:30 standup`, `7:30am`, `15:00`, `6:45 weekdays gym`.

use std::str::FromStr;

use super::{Days, Time};

/// The most characters a label keeps.
pub const LABEL_LIMIT: usize = 40;

/// An alarm to add: when it rings, on which days, and what it is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub time: Time,
    pub repeat: Days,
    pub label: Option<String>,
}

/// Why a typed alarm cannot be added.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ParseSpecError {
    #[error("type a time, like 07:30 or 7:30am")]
    Empty,
    #[error("“{0}” is not a time")]
    Invalid(String),
}

impl FromStr for Spec {
    type Err = ParseSpecError;

    /// The time comes first, then any repeat words, then the label.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut words = text.split_whitespace().peekable();
        let first = words.next().ok_or(ParseSpecError::Empty)?;
        let invalid = || ParseSpecError::Invalid(first.to_owned());
        let (clock, mut half) = split_half(first);
        if half.is_none()
            && let Some(next) = words.peek().and_then(|word| meridiem(word))
        {
            half = Some(next);
            words.next();
        }
        let time = parse_time(clock, half).ok_or_else(invalid)?;
        let mut repeat = Days::ONCE;
        while let Some(&word) = words.peek() {
            let mut ahead = words.clone();
            ahead.next();
            // `every day`, `every monday`: two words for one repeat.
            let (named, taken) = match ahead.peek() {
                Some(next) if word.eq_ignore_ascii_case("every") => (
                    if next.eq_ignore_ascii_case("day") {
                        Some(Days::EVERY_DAY)
                    } else {
                        days(next)
                    },
                    2,
                ),
                _ => (days(word), 1),
            };
            let Some(named) = named else { break };
            repeat = repeat.union(named);
            words.nth(taken - 1);
        }
        let label: String = words
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(LABEL_LIMIT)
            .collect();
        Ok(Self {
            time,
            repeat,
            label: (!label.is_empty()).then_some(label),
        })
    }
}

/// A launcher query such as `Alarm 07:30 standup`: `None` unless it starts with the word `alarm`
/// and has something after it.
pub fn query(text: &str) -> Option<Result<Spec, ParseSpecError>> {
    let text = text.trim_start();
    let head = text.get(..5)?;
    let rest = &text[5..];
    (head.eq_ignore_ascii_case("alarm") && rest.starts_with(char::is_whitespace))
        .then_some(rest)
        .filter(|rest| !rest.trim().is_empty())
        .map(str::parse)
}

#[derive(Clone, Copy)]
enum Half {
    Am,
    Pm,
}

fn meridiem(word: &str) -> Option<Half> {
    match word.to_ascii_lowercase().as_str() {
        "am" | "a.m." => Some(Half::Am),
        "pm" | "p.m." => Some(Half::Pm),
        _ => None,
    }
}

/// `7:30am` or `7:30a.m.` into `7:30` and the half of the day.
fn split_half(word: &str) -> (&str, Option<Half>) {
    [4, 2]
        .into_iter()
        .find_map(|len| {
            let split = word.len().checked_sub(len).filter(|split| *split > 0)?;
            Some((word.get(..split)?, meridiem(word.get(split..)?)?))
        })
        .map_or((word, None), |(clock, half)| (clock, Some(half)))
}

/// `H:MM` or `HH:MM` on the 24-hour clock, or `H`, `H:MM` with am or pm.
fn parse_time(clock: &str, half: Option<Half>) -> Option<Time> {
    let (hour, minute) = match clock.split_once(':') {
        Some((hour, minute)) if minute.len() == 2 => (hour, minute),
        Some(_) => return None,
        None if half.is_some() => (clock, "00"),
        None => return None,
    };
    let digits = |part: &str| {
        (!part.is_empty() && part.len() <= 2 && part.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| part.parse::<u8>().ok())
            .flatten()
    };
    let (hour, minute) = (digits(hour)?, digits(minute)?);
    let hour = match half {
        None => hour,
        Some(_) if !(1..=12).contains(&hour) => return None,
        Some(Half::Am) => hour % 12,
        Some(Half::Pm) => hour % 12 + 12,
    };
    Time::new(hour, minute)
}

/// The days one repeat word names: `weekdays`, `daily`, `mon`, `wed,fri`.
fn days(word: &str) -> Option<Days> {
    let mut all = Days::ONCE;
    for part in word.split(',').filter(|part| !part.is_empty()) {
        let days = match part.to_ascii_lowercase().as_str() {
            "daily" | "everyday" => Days::EVERY_DAY,
            "weekdays" => Days::WEEKDAYS,
            "weekends" => Days::WEEKENDS,
            "mon" | "monday" | "mondays" => Days::day(0),
            "tue" | "tues" | "tuesday" | "tuesdays" => Days::day(1),
            "wed" | "wednesday" | "wednesdays" => Days::day(2),
            "thu" | "thur" | "thurs" | "thursday" | "thursdays" => Days::day(3),
            "fri" | "friday" | "fridays" => Days::day(4),
            "sat" | "saturday" | "saturdays" => Days::day(5),
            "sun" | "sunday" | "sundays" => Days::day(6),
            _ => return None,
        };
        all = all.union(days);
    }
    (!all.is_once()).then_some(all)
}

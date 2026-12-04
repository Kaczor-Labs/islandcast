//! What a typed timer means: `5m`, `25m focus`, `1h30m`, `90s` or a bare `10` minutes.

use std::str::FromStr;
use std::time::Duration;

/// The longest timer.
pub const MAX: Duration = Duration::from_secs(24 * 60 * 60);
/// The most characters a label keeps.
pub const LABEL_LIMIT: usize = 40;

/// A timer to start: how long it runs and what it is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub duration: Duration,
    pub label: Option<String>,
}

/// Why a typed timer cannot start.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ParseSpecError {
    #[error("type a duration, like 5m or 1h30m")]
    Empty,
    #[error("“{0}” is not a duration")]
    Invalid(String),
    #[error("a timer needs at least one second")]
    Zero,
    #[error("a timer runs at most 24 hours")]
    TooLong,
}

impl FromStr for Spec {
    type Err = ParseSpecError;

    /// Leading duration words add up; the words after them are the label.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut words = text.split_whitespace().peekable();
        let mut seconds: Option<u64> = Some(0);
        let mut parts = 0;
        while let Some(&word) = words.peek() {
            let value = if word.bytes().all(|byte| byte.is_ascii_digit()) {
                let mut ahead = words.clone();
                ahead.next();
                // A bare number is minutes unless a unit word follows it: `2 min`. After a
                // duration it starts the label instead: `5m 10 pushups`.
                let unit = ahead.peek().and_then(|next| unit(next));
                if unit.is_none() && parts > 0 {
                    break;
                }
                words.next();
                if unit.is_some() {
                    words.next();
                }
                word.parse::<u64>()
                    .ok()
                    .and_then(|number| number.checked_mul(unit.unwrap_or(60)))
            } else {
                let Some(value) = part(word) else { break };
                words.next();
                value
            };
            seconds = seconds
                .zip(value)
                .and_then(|(total, value)| total.checked_add(value));
            parts += 1;
        }
        if parts == 0 {
            return Err(text
                .split_whitespace()
                .next()
                .map_or(ParseSpecError::Empty, |first| {
                    ParseSpecError::Invalid(first.to_owned())
                }));
        }
        let seconds = seconds.ok_or(ParseSpecError::TooLong)?;
        let duration = Duration::from_secs(seconds);
        if duration.is_zero() {
            return Err(ParseSpecError::Zero);
        }
        if duration > MAX {
            return Err(ParseSpecError::TooLong);
        }
        let label: String = words
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(LABEL_LIMIT)
            .collect();
        Ok(Self {
            duration,
            label: (!label.is_empty()).then_some(label),
        })
    }
}

/// A launcher query such as `Timer 25m focus`: `None` unless it starts with the word `timer`
/// and has something after it.
pub fn query(text: &str) -> Option<Result<Spec, ParseSpecError>> {
    let text = text.trim_start();
    let head = text.get(..5)?;
    let rest = &text[5..];
    (head.eq_ignore_ascii_case("timer") && rest.starts_with(char::is_whitespace))
        .then_some(rest)
        .filter(|rest| !rest.trim().is_empty())
        .map(str::parse)
}

/// One duration word with units in seconds: `1h30m`, `25min`, `90s`. `None` when the word is
/// not a duration, `Some(None)` when it is one too large to hold.
fn part(word: &str) -> Option<Option<u64>> {
    let mut total: Option<u64> = Some(0);
    let mut rest = word;
    while !rest.is_empty() {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let letters = rest[digits..]
            .bytes()
            .take_while(u8::is_ascii_alphabetic)
            .count();
        if digits == 0 || letters == 0 {
            return None;
        }
        let unit = unit(&rest[digits..digits + letters])?;
        let value = rest[..digits].parse::<u64>().ok();
        total = total
            .zip(value)
            .and_then(|(total, value)| total.checked_add(value.checked_mul(unit)?));
        rest = &rest[digits + letters..];
    }
    Some(total)
}

fn unit(name: &str) -> Option<u64> {
    const UNITS: [(&[&str], u64); 3] = [
        (&["h", "hr", "hrs", "hour", "hours"], 3600),
        (&["m", "min", "mins", "minute", "minutes"], 60),
        (&["s", "sec", "secs", "second", "seconds"], 1),
    ];
    UNITS.iter().find_map(|(names, seconds)| {
        names
            .iter()
            .any(|known| known.eq_ignore_ascii_case(name))
            .then_some(*seconds)
    })
}

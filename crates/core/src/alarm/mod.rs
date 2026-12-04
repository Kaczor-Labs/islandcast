//! Alarms on the island: what a typed alarm means, when each one rings next, and what Snooze and
//! Dismiss do.
//!
//! The rules read no clock. Every call that needs the time takes a [`Clock`], so when an alarm
//! rings next is plain arithmetic and the app holds at most one wake: the earliest deadline.

mod spec;
mod store;

pub use spec::{LABEL_LIMIT, ParseSpecError, Spec, query};
pub use store::{FILE_NAME, Store};

use std::fmt;

use serde::{Deserialize, Serialize};

/// The most alarms the list keeps.
pub const MAX_ALARMS: usize = 32;
/// How long Snooze puts a ringing alarm off, in seconds.
pub const SNOOZE: i64 = 5 * 60;
const DAY: i64 = 86_400;

/// The wall clock the rules ask.
pub trait Clock {
    /// Seconds since the Unix epoch.
    fn now(&self) -> i64;
    /// How many seconds local time is ahead of UTC at `unix`.
    fn offset(&self, unix: i64) -> i32;
}

/// A time of day on the 24-hour clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Time {
    hour: u8,
    minute: u8,
}

impl Time {
    pub fn new(hour: u8, minute: u8) -> Option<Self> {
        (hour < 24 && minute < 60).then_some(Self { hour, minute })
    }

    pub fn hour(self) -> u8 {
        self.hour
    }

    pub fn minute(self) -> u8 {
        self.minute
    }
}

impl fmt::Display for Time {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:02}:{:02}", self.hour, self.minute)
    }
}

/// The days an alarm repeats on, one bit each from Monday. No day means it rings once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Days(u8);

impl Days {
    pub const ONCE: Self = Self(0);
    pub const WEEKDAYS: Self = Self(0b001_1111);
    pub const WEEKENDS: Self = Self(0b110_0000);
    pub const EVERY_DAY: Self = Self(0b111_1111);
    const NAMES: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

    /// One day, counted from Monday as 0. Days past Sunday are none.
    pub fn day(from_monday: u8) -> Self {
        Self(1_u8.checked_shl(u32::from(from_monday)).unwrap_or(0) & Self::EVERY_DAY.0)
    }

    pub fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub fn is_once(self) -> bool {
        self.0 == 0
    }

    fn contains(self, from_monday: i64) -> bool {
        self.0 & (1 << from_monday) != 0
    }
}

impl fmt::Display for Days {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let named = match *self {
            Self::ONCE => "Once",
            Self::EVERY_DAY => "Every day",
            Self::WEEKDAYS => "Weekdays",
            Self::WEEKENDS => "Weekends",
            _ => "",
        };
        if !named.is_empty() {
            return formatter.write_str(named);
        }
        let mut first = true;
        for (day, name) in Self::NAMES.iter().enumerate() {
            if self.contains(day as i64) {
                if !first {
                    formatter.write_str(", ")?;
                }
                formatter.write_str(name)?;
                first = false;
            }
        }
        Ok(())
    }
}

fn yes() -> bool {
    true
}

/// One alarm as the list keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alarm {
    id: u64,
    time: Time,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(default)]
    repeat: Days,
    #[serde(default = "yes")]
    enabled: bool,
    /// When it rings next: its own time, or the end of a snooze. Worked out again on load.
    #[serde(skip)]
    next: Option<i64>,
}

impl Alarm {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn time(&self) -> Time {
        self.time
    }

    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }

    pub fn repeat(&self) -> Days {
        self.repeat
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }
}

/// The alarm that is ringing now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ringing {
    id: u64,
    time: Time,
    label: Option<String>,
}

impl Ringing {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn time(&self) -> Time {
        self.time
    }

    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
}

/// Why an alarm could not be added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AddError {
    #[error("you can keep at most 32 alarms")]
    Full,
}

/// Every alarm, and the one ringing, if any.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Alarms {
    list: Vec<Alarm>,
    ringing: Option<u64>,
}

impl Alarms {
    /// The stored alarms, each armed for its next time after now.
    pub fn new(list: Vec<Alarm>, clock: &impl Clock) -> Self {
        let mut alarms = Self {
            list,
            ringing: None,
        };
        let now = clock.now();
        for alarm in &mut alarms.list {
            alarm.next = alarm
                .enabled
                .then(|| next_time(alarm, now, clock))
                .flatten();
        }
        alarms
    }

    pub fn list(&self) -> &[Alarm] {
        &self.list
    }

    pub fn ringing(&self) -> Option<Ringing> {
        let alarm = self.find(self.ringing?)?;
        Some(Ringing {
            id: alarm.id,
            time: alarm.time,
            label: alarm.label.clone(),
        })
    }

    /// Adds an enabled alarm and returns its id.
    pub fn add(&mut self, spec: Spec, clock: &impl Clock) -> Result<u64, AddError> {
        if self.list.len() >= MAX_ALARMS {
            return Err(AddError::Full);
        }
        // The smallest id not in use: at most one past the bounded list's length.
        let id = (1..)
            .find(|id| self.find(*id).is_none())
            .expect("a bounded list leaves an id free");
        let mut alarm = Alarm {
            id,
            time: spec.time,
            label: spec.label,
            repeat: spec.repeat,
            enabled: true,
            next: None,
        };
        alarm.next = next_time(&alarm, clock.now(), clock);
        self.list.push(alarm);
        Ok(id)
    }

    /// True when the alarm was there.
    pub fn set_enabled(&mut self, id: u64, enabled: bool, clock: &impl Clock) -> bool {
        if !enabled && self.ringing == Some(id) {
            self.ringing = None;
        }
        let Some(alarm) = self.find_mut(id) else {
            return false;
        };
        alarm.enabled = enabled;
        alarm.next = enabled
            .then(|| next_time(alarm, clock.now(), clock))
            .flatten();
        true
    }

    /// True when the alarm was there.
    pub fn delete(&mut self, id: u64) -> bool {
        if self.ringing == Some(id) {
            self.ringing = None;
        }
        let before = self.list.len();
        self.list.retain(|alarm| alarm.id != id);
        self.list.len() != before
    }

    /// Rings the alarm whose time has come. True only on the call that starts it ringing.
    ///
    /// When several are due at once the earliest rings; the others count as rung and dismissed,
    /// as does an alarm still ringing from before.
    pub fn advance(&mut self, clock: &impl Clock) -> bool {
        let now = clock.now();
        let Some(rings) = self
            .list
            .iter()
            .filter(|alarm| alarm.enabled && alarm.next.is_some_and(|next| next <= now))
            .min_by_key(|alarm| (alarm.next, alarm.id))
            .map(|alarm| alarm.id)
        else {
            return false;
        };
        if let Some(previous) = self.ringing.take() {
            self.finish(previous, now, clock);
        }
        let due: Vec<u64> = self
            .list
            .iter()
            .filter(|alarm| alarm.enabled && alarm.next.is_some_and(|next| next <= now))
            .map(|alarm| alarm.id)
            .filter(|id| *id != rings)
            .collect();
        for id in due {
            self.finish(id, now, clock);
        }
        if let Some(alarm) = self.find_mut(rings) {
            // A one-off waits for Snooze or Dismiss; a repeating one already knows its next day.
            alarm.next = next_time(alarm, now, clock).filter(|_| !alarm.repeat.is_once());
        }
        self.ringing = Some(rings);
        true
    }

    /// Puts the ringing alarm off for [`SNOOZE`]. False when nothing rings.
    pub fn snooze(&mut self, clock: &impl Clock) -> bool {
        let Some(id) = self.ringing.take() else {
            return false;
        };
        if let Some(alarm) = self.find_mut(id) {
            alarm.next = Some(clock.now().saturating_add(SNOOZE));
        }
        true
    }

    /// Silences the ringing alarm: a one-off turns off, a repeating one waits for its next day.
    pub fn dismiss(&mut self, clock: &impl Clock) -> bool {
        let Some(id) = self.ringing.take() else {
            return false;
        };
        self.finish(id, clock.now(), clock);
        true
    }

    /// The earliest time an enabled alarm rings, in seconds since the Unix epoch.
    pub fn next_deadline(&self) -> Option<i64> {
        self.list
            .iter()
            .filter(|alarm| alarm.enabled)
            .filter_map(|alarm| alarm.next)
            .min()
    }

    fn finish(&mut self, id: u64, now: i64, clock: &impl Clock) {
        if let Some(alarm) = self.find_mut(id) {
            if alarm.repeat.is_once() {
                alarm.enabled = false;
                alarm.next = None;
            } else {
                alarm.next = next_time(alarm, now, clock);
            }
        }
    }

    fn find(&self, id: u64) -> Option<&Alarm> {
        self.list.iter().find(|alarm| alarm.id == id)
    }

    fn find_mut(&mut self, id: u64) -> Option<&mut Alarm> {
        self.list.iter_mut().find(|alarm| alarm.id == id)
    }
}

/// The first time after `now` the alarm's time comes round on one of its days, in seconds since
/// the Unix epoch. Local times are turned into UTC with the offset in force at that moment.
fn next_time(alarm: &Alarm, now: i64, clock: &impl Clock) -> Option<i64> {
    let today = now
        .checked_add(i64::from(clock.offset(now)))?
        .div_euclid(DAY);
    let seconds = i64::from(alarm.time.hour) * 3600 + i64::from(alarm.time.minute) * 60;
    (0..=7).find_map(|ahead| {
        let day = today.checked_add(ahead)?;
        // The epoch fell on a Thursday, day 3 counted from Monday.
        let weekday = (day + 3).rem_euclid(7);
        if !alarm.repeat.is_once() && !alarm.repeat.contains(weekday) {
            return None;
        }
        let local = day.checked_mul(DAY)?.checked_add(seconds)?;
        let guess = local.checked_sub(i64::from(clock.offset(local)))?;
        let offset = clock.offset(guess);
        let unix = local.checked_sub(i64::from(offset))?;
        // In a skipped hour the two guesses straddle the jump. Keep the later one.
        let unix = if guess > unix && clock.offset(unix) < offset {
            guess
        } else {
            unix
        };
        (unix > now).then_some(unix)
    })
}

#[cfg(test)]
mod tests;

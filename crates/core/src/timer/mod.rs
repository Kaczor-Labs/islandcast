//! The island's countdown timer: what a typed duration means and how the countdown moves.
//!
//! Every method takes `now`, a monotonic time the caller reads, so the rules never read a clock
//! or own a wake-up of their own.

mod spec;

pub use spec::{LABEL_LIMIT, MAX, ParseSpecError, Spec, query};

use std::fmt;
use std::time::Duration;

const MINUTE: Duration = Duration::from_secs(60);
const SECOND: Duration = Duration::from_secs(1);

/// Where the countdown is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Idle,
    /// `remaining` was left at `started_at`; the time since then is spent.
    Running {
        started_at: Duration,
        remaining: Duration,
        label: Option<String>,
    },
    Paused {
        remaining: Duration,
        label: Option<String>,
    },
    Finished {
        label: Option<String>,
    },
}

/// One countdown and the length it was started with, which Reset puts back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Timer {
    state: State,
    total: Duration,
}

impl Timer {
    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn label(&self) -> Option<&str> {
        match &self.state {
            State::Idle => None,
            State::Running { label, .. }
            | State::Paused { label, .. }
            | State::Finished { label } => label.as_deref(),
        }
    }

    /// Starts `spec` at `now`, in place of any countdown already there.
    pub fn start(&mut self, spec: Spec, now: Duration) {
        self.total = spec.duration;
        self.state = State::Running {
            started_at: now,
            remaining: spec.duration,
            label: spec.label,
        };
    }

    /// Holds the time left. A countdown already past its deadline finishes instead.
    pub fn pause(&mut self, now: Duration) {
        self.advance(now);
        if let State::Running {
            started_at,
            remaining,
            label,
        } = &mut self.state
        {
            self.state = State::Paused {
                remaining: left(*started_at, *remaining, now),
                label: label.take(),
            };
        }
    }

    pub fn resume(&mut self, now: Duration) {
        if let State::Paused { remaining, label } = &mut self.state {
            self.state = State::Running {
                started_at: now,
                remaining: *remaining,
                label: label.take(),
            };
        }
    }

    /// Pauses a running countdown or resumes a paused one.
    pub fn toggle(&mut self, now: Duration) {
        match self.state {
            State::Running { .. } => self.pause(now),
            State::Paused { .. } => self.resume(now),
            State::Idle | State::Finished { .. } => {}
        }
    }

    /// Adds a minute, up to [`MAX`]. A finished countdown runs again for one minute.
    pub fn add_minute(&mut self, now: Duration) {
        self.advance(now);
        match &mut self.state {
            State::Idle => {}
            State::Running {
                started_at,
                remaining,
                ..
            } => {
                *remaining = (left(*started_at, *remaining, now) + MINUTE).min(MAX);
                *started_at = now;
            }
            State::Paused { remaining, .. } => *remaining = (*remaining + MINUTE).min(MAX),
            State::Finished { label } => {
                self.state = State::Running {
                    started_at: now,
                    remaining: MINUTE,
                    label: label.take(),
                };
            }
        }
    }

    /// Puts the starting length back. A running or paused countdown stays so; a finished one
    /// runs again.
    pub fn reset(&mut self, now: Duration) {
        let total = self.total;
        match &mut self.state {
            State::Idle => {}
            State::Running {
                started_at,
                remaining,
                ..
            } => {
                *started_at = now;
                *remaining = total;
            }
            State::Paused { remaining, .. } => *remaining = total,
            State::Finished { label } => {
                self.state = State::Running {
                    started_at: now,
                    remaining: total,
                    label: label.take(),
                };
            }
        }
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// Finishes a countdown whose deadline has come. True only on the call that finishes it.
    pub fn advance(&mut self, now: Duration) -> bool {
        if let State::Running {
            started_at,
            remaining,
            label,
        } = &mut self.state
            && left(*started_at, *remaining, now).is_zero()
        {
            self.state = State::Finished {
                label: label.take(),
            };
            return true;
        }
        false
    }

    /// The time left on a running or paused countdown.
    pub fn remaining(&self, now: Duration) -> Option<Duration> {
        match self.state {
            State::Running {
                started_at,
                remaining,
                ..
            } => Some(left(started_at, remaining, now)),
            State::Paused { remaining, .. } => Some(remaining),
            State::Idle | State::Finished { .. } => None,
        }
    }

    /// How long until a running countdown finishes; `None` when nothing runs.
    pub fn next_expiry(&self, now: Duration) -> Option<Duration> {
        match self.state {
            State::Running { .. } => self.remaining(now),
            _ => None,
        }
    }

    /// How long until the shown second changes on a running countdown; `None` when nothing runs.
    pub fn next_tick(&self, now: Duration) -> Option<Duration> {
        let remaining = self.next_expiry(now)?;
        Some(match remaining.subsec_nanos() {
            0 if remaining.is_zero() => Duration::ZERO,
            0 => SECOND,
            nanos => Duration::from_nanos(u64::from(nanos)),
        })
    }

    /// The time left as the pill shows it, on a running or paused countdown.
    pub fn pill_text(&self, now: Duration) -> Option<Clock> {
        self.remaining(now).map(Clock::new)
    }
}

fn left(started_at: Duration, remaining: Duration, now: Duration) -> Duration {
    remaining.saturating_sub(now.saturating_sub(started_at))
}

/// A countdown as `mm:ss`, or `hh:mm:ss` from an hour up, in whole seconds rounded up, so a
/// timer shows its full length when it starts and `00:01` in its last second. It lives on the
/// stack.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    bytes: [u8; 8],
    len: u8,
}

impl Clock {
    pub fn new(remaining: Duration) -> Self {
        let seconds = remaining
            .as_secs()
            .saturating_add(u64::from(remaining.subsec_nanos() > 0));
        let fields = [seconds / 3600, seconds / 60 % 60, seconds % 60];
        let fields = if fields[0] == 0 {
            &fields[1..]
        } else {
            &fields[..]
        };
        let mut bytes = [0; 8];
        let mut len = 0;
        for (index, field) in fields.iter().enumerate() {
            if index > 0 {
                bytes[len] = b':';
                len += 1;
            }
            let field = field.min(&99);
            bytes[len] = b'0' + (field / 10) as u8;
            bytes[len + 1] = b'0' + (field % 10) as u8;
            len += 2;
        }
        Self {
            bytes,
            len: len as u8,
        }
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).expect("the clock is ASCII")
    }
}

impl fmt::Display for Clock {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl fmt::Debug for Clock {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), formatter)
    }
}

#[cfg(test)]
mod tests;

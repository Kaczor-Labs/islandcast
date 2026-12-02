//! What the page shows: the last known reports, how fast each window is being used and when it
//! resets.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Account, Error, Report, Window};

/// Opening the island re-reads an account only when its last check is older than this; the
/// Refresh button always re-reads.
pub const MIN_REFRESH_SECS: i64 = 60;

/// How many percentage points use may run ahead of the time gone before the window warns.
pub const PACE_TOLERANCE: f64 = 5.0;

/// One account's last check.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// The last report that succeeded; a failed check keeps it.
    #[serde(default)]
    pub report: Option<Report>,
    /// Why the last check failed, if it did.
    #[serde(default)]
    pub error: Option<String>,
    /// Unix seconds.
    #[serde(default)]
    pub checked_at: i64,
}

/// The last known state of every account, kept between launches.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cache {
    #[serde(default)]
    pub entries: BTreeMap<Uuid, Entry>,
}

impl Cache {
    pub fn record(&mut self, id: Uuid, result: Result<Report, Error>, now: i64) {
        let entry = self.entries.entry(id).or_default();
        entry.checked_at = now;
        match result {
            Ok(report) => {
                entry.report = Some(report);
                entry.error = None;
            }
            Err(error) => entry.error = Some(error.to_string()),
        }
    }

    /// Forgets accounts that are no longer configured.
    pub fn retain(&mut self, accounts: &[Account]) {
        self.entries
            .retain(|id, _| accounts.iter().any(|account| account.id == *id));
    }

    /// The accounts to re-read when the island opens: never checked, or checked longer ago than
    /// [`MIN_REFRESH_SECS`].
    pub fn due(&self, accounts: &[Account], now: i64) -> Vec<Uuid> {
        accounts
            .iter()
            .filter(|account| {
                self.entries
                    .get(&account.id)
                    .is_none_or(|entry| now.saturating_sub(entry.checked_at) >= MIN_REFRESH_SECS)
            })
            .map(|account| account.id)
            .collect()
    }
}

/// The page's order: pinned accounts first, each group in the order they were added.
pub fn ordered(accounts: &[Account]) -> Vec<&Account> {
    let mut sorted: Vec<&Account> = accounts.iter().collect();
    sorted.sort_by_key(|account| !account.pinned);
    sorted
}

/// How a window's use compares with the time gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// The window's start or reset is unknown, or it has already reset.
    Unknown,
    /// Use keeps up with time; the quota lasts until the reset.
    Steady,
    /// At the rate so far the quota runs out at this Unix second, before the reset.
    Ahead {
        runs_out_at: i64,
    },
    Exhausted,
}

/// Compares the share of the window used with the share of its time gone.
pub fn pace(window: &Window, now: i64) -> Pace {
    // A cached report of a window that has since reset says nothing about the new one.
    if window.resets_at.is_some_and(|reset| now >= reset) {
        return Pace::Unknown;
    }
    if window.remaining_percent <= 0.0 {
        return Pace::Exhausted;
    }
    let Some(reset) = window.resets_at else {
        return Pace::Unknown;
    };
    let start = window.starts_at.or_else(|| {
        window
            .minutes
            .and_then(|minutes| minutes.checked_mul(60))
            .and_then(|length| reset.checked_sub(length))
    });
    let Some(start) = start.filter(|start| *start < reset) else {
        return Pace::Unknown;
    };
    let (Some(length), Some(elapsed)) = (reset.checked_sub(start), now.checked_sub(start)) else {
        return Pace::Unknown;
    };
    let elapsed = elapsed.clamp(0, length);
    let used = window.used_percent;
    let time_gone = elapsed as f64 * 100.0 / length as f64;
    if elapsed == 0 || used <= time_gone + PACE_TOLERANCE {
        return Pace::Steady;
    }
    Pace::Ahead {
        runs_out_at: start.saturating_add((elapsed as f64 * 100.0 / used).round() as i64),
    }
}

/// A span of seconds the way a card shows it: `now`, `12m`, `3h 5m`, `2d 4h`.
pub fn countdown(seconds: i64) -> String {
    if seconds <= 0 {
        return "now".to_owned();
    }
    let minutes = seconds.saturating_add(59) / 60;
    match minutes {
        m if m < 60 => format!("{m}m"),
        m if m < 24 * 60 => format!("{}h {}m", m / 60, m % 60),
        m => format!("{}d {}h", m / (24 * 60), m % (24 * 60) / 60),
    }
}

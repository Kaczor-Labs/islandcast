//! The Day page's rules: the weather where the user is, a few market quotes and the rest of
//! today's events, refreshed only while the page is on screen.

pub mod agenda;
pub mod board;
pub mod quotes;
pub mod weather;

#[cfg(test)]
mod tests;

use chrono::{NaiveDate, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};

pub use weather::DayPlace;

/// The settings file, beside the launcher's.
pub const FILE_NAME: &str = "day.json";
/// The launcher command that opens the page.
pub const ENTRY_ID: &str = "day:open";
pub const TITLE: &str = "Day";
pub const SYMBOL: &str = "sun.max";

/// Why a feed has nothing new to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("Not found")]
    NotFound,
    #[error("Unexpected reply")]
    Malformed,
    #[error("Offline")]
    Unavailable,
}

/// What the user set for the page. Off until they turn it on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DaySettings {
    pub enabled: bool,
    pub place: Option<DayPlace>,
    /// As typed; `quotes::symbols_from_text` reads it.
    pub symbols: String,
}

impl DaySettings {
    /// A key that cannot be read, such as a place off the globe, costs only itself.
    pub fn from_json(text: &str) -> Self {
        crate::settings::from_json_by_key(text)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

/// The user's time zone and clock style, from Language & Region.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalClock {
    pub time_zone: chrono_tz::Tz,
    pub twelve_hour: bool,
}

impl LocalClock {
    /// An unknown zone name reads as UTC.
    pub fn new(time_zone: &str, twelve_hour: bool) -> Self {
        Self {
            time_zone: time_zone.parse().unwrap_or(chrono_tz::UTC),
            twelve_hour,
        }
    }

    /// `14:05`, or `2:05 PM` on a 12-hour clock.
    pub fn time(&self, unix: i64) -> String {
        self.format(
            unix,
            if self.twelve_hour {
                "%-I:%M %p"
            } else {
                "%H:%M"
            },
        )
    }

    /// `14:00`, or `2 PM`: a forecast hour.
    pub fn hour(&self, unix: i64) -> String {
        self.format(unix, if self.twelve_hour { "%-I %p" } else { "%H:00" })
    }

    fn format(&self, unix: i64, pattern: &str) -> String {
        self.time_zone
            .timestamp_opt(unix, 0)
            .single()
            .map(|time| time.format(pattern).to_string())
            .unwrap_or_default()
    }

    /// Local midnight before `unix` and the next one, as Unix seconds.
    pub fn day_bounds(&self, unix: i64) -> (i64, i64) {
        let Some(today) = self
            .time_zone
            .timestamp_opt(unix, 0)
            .single()
            .map(|time| time.date_naive())
        else {
            return (unix, unix + 86_400);
        };
        let start = self.midnight(today).unwrap_or(unix);
        let end = today
            .succ_opt()
            .and_then(|tomorrow| self.midnight(tomorrow))
            .unwrap_or(start + 86_400);
        (start, end)
    }

    /// Where a zone skips midnight, the day starts at the first hour it has.
    fn midnight(&self, date: NaiveDate) -> Option<i64> {
        [NaiveTime::MIN, NaiveTime::from_hms_opt(1, 0, 0)?]
            .into_iter()
            .find_map(|time| {
                self.time_zone
                    .from_local_datetime(&date.and_time(time))
                    .earliest()
            })
            .map(|time| time.timestamp())
    }
}

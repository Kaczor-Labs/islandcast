//! What the page shows and when it may ask for more. Nothing is due while the page is hidden.

use super::Error;
use super::agenda::{CalendarAccess, DayEvent};
use super::quotes::Quote;
use super::weather::{DayPlace, Weather};

pub const WEATHER_INTERVAL: i64 = 1800;
pub const QUOTES_INTERVAL: i64 = 300;
/// How soon a failed refresh is tried again.
pub const RETRY: i64 = 60;
/// How long past its interval a value may stand before it is shown as stale.
const STALE_GRACE: i64 = 60;

/// When a feed was last asked and last answered, in Unix seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FeedClock {
    pub attempted_at: Option<i64>,
    pub succeeded_at: Option<i64>,
}

impl FeedClock {
    pub fn attempted(&mut self, now: i64) {
        self.attempted_at = Some(now);
    }

    pub fn succeeded(&mut self, now: i64) {
        self.succeeded_at = Some(now);
    }

    fn last_failed(&self) -> bool {
        self.attempted_at
            .is_some_and(|attempted| self.succeeded_at.is_none_or(|done| done < attempted))
    }

    /// Never asked, past its interval, a minute after a failure, or the clock went back.
    pub fn is_due(&self, now: i64, interval: i64) -> bool {
        let (since, wait) = if self.last_failed() {
            (self.attempted_at, RETRY)
        } else {
            (self.succeeded_at, interval)
        };
        since.is_none_or(|since| {
            let age = now.saturating_sub(since);
            age < 0 || age >= wait
        })
    }

    /// An answer is held but the last refresh failed or it is well past its interval.
    pub fn is_stale(&self, now: i64, interval: i64) -> bool {
        self.succeeded_at.is_some_and(|done| {
            self.last_failed() || now.saturating_sub(done) >= interval + STALE_GRACE
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DayBoard {
    is_visible: bool,
    place: Option<DayPlace>,
    weather: Option<Weather>,
    weather_clock: FeedClock,
    weather_attempt: Option<i64>,
    symbols: Vec<String>,
    quotes: Vec<Quote>,
    quotes_clock: FeedClock,
    quotes_attempt: Option<i64>,
    events: Vec<DayEvent>,
    calendar: CalendarAccess,
}

impl DayBoard {
    pub fn is_visible(&self) -> bool {
        self.is_visible
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.is_visible = visible;
    }

    /// Discards unfinished refreshes without changing the last completed feed checks.
    pub fn cancel_refreshes(&mut self) {
        self.weather_attempt = None;
        self.quotes_attempt = None;
    }

    pub fn place(&self) -> Option<&DayPlace> {
        self.place.as_ref()
    }

    /// A new place drops the old place's weather and asks again.
    pub fn set_place(&mut self, place: Option<DayPlace>) {
        if self.place != place {
            self.place = place;
            self.weather = None;
            self.weather_clock = FeedClock::default();
            self.weather_attempt = None;
        }
    }

    pub fn symbols(&self) -> &[String] {
        &self.symbols
    }

    /// New symbols drop the quotes of removed ones and ask again.
    pub fn set_symbols(&mut self, symbols: Vec<String>) {
        if self.symbols != symbols {
            self.quotes.retain(|quote| symbols.contains(&quote.symbol));
            self.symbols = symbols;
            self.quotes_clock = FeedClock::default();
            self.quotes_attempt = None;
        }
    }

    pub fn weather(&self) -> Option<&Weather> {
        self.weather.as_ref()
    }

    pub fn quote(&self, symbol: &str) -> Option<&Quote> {
        self.quotes.iter().find(|quote| quote.symbol == symbol)
    }

    pub fn events(&self) -> &[DayEvent] {
        &self.events
    }

    pub fn set_events(&mut self, events: Vec<DayEvent>) {
        self.events = events;
    }

    pub fn calendar(&self) -> CalendarAccess {
        self.calendar
    }

    pub fn set_calendar(&mut self, access: CalendarAccess) {
        self.calendar = access;
    }

    pub fn weather_is_due(&self, now: i64) -> bool {
        self.can_ask_weather() && self.weather_clock.is_due(now, WEATHER_INTERVAL)
    }

    pub fn quotes_are_due(&self, now: i64) -> bool {
        self.can_ask_quotes() && self.quotes_clock.is_due(now, QUOTES_INTERVAL)
    }

    fn can_ask_weather(&self) -> bool {
        self.is_visible && self.place.is_some() && self.weather_attempt.is_none()
    }

    fn can_ask_quotes(&self) -> bool {
        self.is_visible && !self.symbols.is_empty() && self.quotes_attempt.is_none()
    }

    pub fn weather_is_stale(&self, now: i64) -> bool {
        self.weather.is_some() && self.weather_clock.is_stale(now, WEATHER_INTERVAL)
    }

    pub fn quotes_are_stale(&self, now: i64) -> bool {
        !self.quotes.is_empty() && self.quotes_clock.is_stale(now, QUOTES_INTERVAL)
    }

    /// The last weather refresh failed and nothing is held.
    pub fn weather_failed(&self) -> bool {
        self.weather.is_none() && self.weather_attempt.is_none() && self.weather_clock.last_failed()
    }

    pub fn is_loading(&self) -> bool {
        self.weather_attempt.is_some() || self.quotes_attempt.is_some()
    }

    /// The place to fetch when a refresh is due, or asked for with `force`.
    pub fn begin_weather(&mut self, now: i64, force: bool) -> Option<DayPlace> {
        if !(self.weather_is_due(now) || force && self.can_ask_weather()) {
            return None;
        }
        self.weather_attempt = Some(now);
        self.place.clone()
    }

    /// An answer for a place no longer set is dropped.
    pub fn finish_weather(&mut self, asked: &DayPlace, now: i64, result: Result<Weather, Error>) {
        if self.place.as_ref() != Some(asked) {
            return;
        }
        let Some(attempt) = self.weather_attempt.take() else {
            return;
        };
        self.weather_clock.attempted(attempt);
        if let Ok(weather) = result {
            self.weather = Some(weather);
            self.weather_clock.succeeded(now);
        }
    }

    /// The symbols to fetch when a refresh is due, or asked for with `force`.
    pub fn begin_quotes(&mut self, now: i64, force: bool) -> Vec<String> {
        if !(self.quotes_are_due(now) || force && self.can_ask_quotes()) {
            return Vec::new();
        }
        self.quotes_attempt = Some(now);
        self.symbols.clone()
    }

    /// Answers for a list no longer set are dropped; one answered symbol counts as a refresh.
    pub fn finish_quotes(
        &mut self,
        asked: &[String],
        now: i64,
        results: Vec<(String, Result<Quote, Error>)>,
    ) {
        if self.symbols != asked {
            return;
        }
        let Some(attempt) = self.quotes_attempt.take() else {
            return;
        };
        self.quotes_clock.attempted(attempt);
        for quote in results.into_iter().filter_map(|(_, result)| result.ok()) {
            if !self.symbols.contains(&quote.symbol) {
                continue;
            }
            self.quotes_clock.succeeded(now);
            self.quotes.retain(|held| held.symbol != quote.symbol);
            self.quotes.push(quote);
        }
    }
}

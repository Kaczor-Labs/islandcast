use std::path::Path;

use core_rules::day::{
    self, DayPlace, DaySettings, Error, LocalClock,
    agenda::{self, CalendarAccess, DayEvent},
    board::DayBoard,
    quotes, weather,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub(in crate::native) struct Input {
    now: i64,
    time_zone: String,
    #[serde(default)]
    twelve_hour: bool,
    #[serde(default)]
    fahrenheit: bool,
    #[serde(flatten)]
    event: Event,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event {
    Status,
    Open,
    Close,
    Calendar {
        authorized: bool,
        events: Vec<CalendarEvent>,
        force: bool,
    },
    Weather {
        place: DayPlace,
        body: Option<String>,
    },
    Quotes {
        symbols: Vec<String>,
        bodies: Vec<Option<String>>,
    },
    SearchCity {
        city: String,
    },
    SaveCity {
        body: String,
    },
    Symbols {
        text: String,
    },
    Enable {
        enabled: bool,
    },
}

#[derive(Deserialize)]
struct CalendarEvent {
    id: String,
    title: String,
    start_unix: i64,
    end_unix: i64,
    is_all_day: bool,
}

#[derive(Default)]
pub(in crate::native) struct Page {
    board: DayBoard,
    settings: Option<DaySettings>,
}

impl Page {
    pub(in crate::native) fn update(&mut self, input: Input, data: Option<&Path>) -> Value {
        let path = data.map(|folder| folder.join(day::FILE_NAME));
        let settings = self.settings.get_or_insert_with(|| {
            let settings = path
                .as_ref()
                .and_then(|path| std::fs::read_to_string(path).ok())
                .map(|text| DaySettings::from_json(&text))
                .unwrap_or_default();
            self.board.set_place(settings.place.clone());
            self.board
                .set_symbols(quotes::symbols_from_text(&settings.symbols));
            settings
        });
        let clock = LocalClock::new(&input.time_zone, input.twelve_hour);
        let (start, end) = clock.day_bounds(input.now);
        let mut force = false;
        let mut changed = false;
        let mut error = None;
        let mut search = None;
        let can_schedule = matches!(
            input.event,
            Event::Calendar { .. } | Event::SaveCity { .. } | Event::Symbols { .. }
        );
        match input.event {
            Event::Status => {}
            Event::Open => self.board.set_visible(settings.enabled),
            Event::Close => {
                self.board.set_visible(false);
                self.board.cancel_refreshes();
            }
            Event::Calendar {
                authorized,
                events,
                force: refresh,
            } if self.board.is_visible() => {
                self.board.set_calendar(CalendarAccess {
                    authorized,
                    needs_access: false,
                });
                let events = events
                    .into_iter()
                    .map(|event| DayEvent {
                        id: event.id,
                        title: event.title,
                        start_unix: event.start_unix,
                        end_unix: event.end_unix,
                        is_all_day: event.is_all_day,
                    })
                    .collect();
                self.board
                    .set_events(agenda::today_events(events, input.now, start, end));
                force = refresh;
            }
            Event::Weather { place, body } if self.board.is_visible() => self.board.finish_weather(
                &place,
                input.now,
                body.ok_or(Error::Unavailable)
                    .and_then(|body| weather::parse_weather(body.as_bytes())),
            ),
            Event::Quotes { symbols, bodies } if self.board.is_visible() => {
                let results = symbols
                    .iter()
                    .zip(bodies)
                    .map(|(symbol, body)| {
                        (
                            symbol.clone(),
                            body.ok_or(Error::Unavailable)
                                .and_then(|body| quotes::parse_quote(body.as_bytes(), symbol)),
                        )
                    })
                    .collect();
                self.board.finish_quotes(&symbols, input.now, results);
            }
            Event::SearchCity { city } => search = weather::search_url(&city),
            Event::SaveCity { body } => match weather::parse_place(body.as_bytes()) {
                Ok(place) => {
                    settings.place = Some(place.clone());
                    self.board.set_place(Some(place));
                    changed = true;
                }
                Err(problem) => error = Some(problem.to_string()),
            },
            Event::Symbols { text } => {
                self.board.set_symbols(quotes::symbols_from_text(&text));
                settings.symbols = text;
                changed = true;
            }
            Event::Enable { enabled } => {
                settings.enabled = enabled;
                if !enabled {
                    self.board.set_visible(false);
                    self.board.cancel_refreshes();
                }
                changed = true;
            }
            Event::Calendar { .. } | Event::Weather { .. } | Event::Quotes { .. } => {}
        }
        if changed
            && let Some(path) = path
            && super::save(&path, &settings.to_json()).is_err()
        {
            error = Some("Could not save Day settings".to_owned());
        }
        let (events, more) = agenda::shown(self.board.events());
        let events: Vec<_> = events
            .iter()
            .map(|event| {
                json!({
                    "title": event.title, "detail": agenda::countdown(event, input.now, &clock)
                })
            })
            .collect();
        let forecast = self.board.weather().map(|weather| {
            let hours: Vec<_> = std::iter::once(&weather.current).chain(&weather.next).map(|hour| json!({
                "title": clock.hour(hour.unix), "detail": day::weather::degrees_str(hour.celsius, input.fahrenheit),
                "symbol": hour.condition.symbol(hour.is_day), "condition": hour.condition.label()
            })).collect();
            json!(hours)
        });
        let markets: Vec<_> = self.board.symbols().iter().filter_map(|symbol| self.board.quote(symbol))
            .map(|quote| json!({ "title": quote.symbol, "detail": format!("{} · {}", quote.price_str(), quote.change_str()) }))
            .collect();
        let (weather_job, quote_jobs) = if !can_schedule {
            (None, Vec::new())
        } else {
            let weather_job = self
                .board
                .begin_weather(input.now, force)
                .map(|place| json!({ "url": weather::forecast_url(&place), "name": place }));
            let quote_jobs: Vec<_> = self
                .board
                .begin_quotes(input.now, force)
                .into_iter()
                .filter_map(|symbol| {
                    quotes::quote_url(&symbol).map(|url| json!({ "url": url, "name": symbol }))
                })
                .collect();
            (weather_job, quote_jobs)
        };
        json!({
            "enabled": settings.enabled, "city": settings.place.as_ref().map(DayPlace::name),
            "symbols": settings.symbols, "search": search, "error": error, "bounds": [start, end],
            "calendar": if self.board.calendar().authorized { "Calendar" } else { "Calendar access is off" },
            "events": events, "more": more, "weather": forecast, "quotes": markets,
            "weather_stale": self.board.weather_is_stale(input.now), "quotes_stale": self.board.quotes_are_stale(input.now),
            "weather_failed": self.board.weather_failed(), "loading": self.board.is_loading(),
            "weather_job": weather_job, "quote_jobs": quote_jobs,
        })
    }
}

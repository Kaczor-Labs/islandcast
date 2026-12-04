//! Connects the Day page to the launcher, its Settings section and its feeds. While the page is
//! off or out of sight, nothing here runs: the minute tick lives only while the page is shown.

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{App, AppContext, Context, Entity, SharedString, Task};
use islandcast_core::day::agenda;
use islandcast_core::day::board::DayBoard;
use islandcast_core::day::{self, DaySettings, Error, LocalClock, quotes, weather};
use islandcast_core::launcher::index::{Entry, Kind};
use islandcast_core::launcher::palette::Effect;
use islandcast_mac::day as feeds;
use islandcast_mac::downloads_extras::calculator;
use islandcast_ui::day::{DayIntent, DayPage, DaySnapshot};
use islandcast_ui::settings::island::{DayChange, DayValues};

use super::Island;

const ENTRY_PREFIX: &str = "day:";
const CALENDAR_PRIVACY: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars";

struct Day {
    island: Rc<Island>,
    settings: DaySettings,
    board: DayBoard,
    page: Entity<DayPage>,
    clock: LocalClock,
    fahrenheit: bool,
    /// The minute tick, held only while the page is on screen; dropping it stops it.
    ticker: Option<Task<()>>,
    /// Bumped by every city lookup and by turning the page off; a lookup that answers after a
    /// newer one is dropped.
    lookup: u64,
}

fn load() -> DaySettings {
    super::read(day::FILE_NAME)
        .map(|text| DaySettings::from_json(&text))
        .unwrap_or_default()
}

/// What the Settings page starts with. Reading Calendar access never asks for it.
pub(super) fn values() -> DayValues {
    DayValues {
        settings: load(),
        calendar: feeds::calendar_access(),
    }
}

fn now() -> i64 {
    islandcast::now() as i64
}

pub(super) fn setup(island: &Rc<Island>, cx: &mut App) {
    let Ok(page) = island.window.update(cx, |_, window, cx| {
        cx.new(|cx| DayPage::new(islandcast::images(), window, cx))
    }) else {
        return;
    };
    let settings = load();
    let day = cx.new(|_| Day {
        island: island.clone(),
        board: DayBoard::default(),
        page: page.clone(),
        clock: LocalClock::new("UTC", false),
        fahrenheit: false,
        ticker: None,
        lookup: 0,
        settings,
    });
    day.update(cx, |day, cx| {
        day.configure();
        day.update_command(cx);
    });
    cx.subscribe(&island.view, {
        let day = day.clone();
        move |_, effect: &Effect, cx| {
            if matches!(effect, Effect::RunCommand(id) if id == day::ENTRY_ID) {
                day.update(cx, Day::open);
            }
        }
    })
    .detach();
    cx.subscribe(&page, {
        let day = day.clone();
        move |_, intent: &DayIntent, cx| {
            day.update(cx, |day, cx| match intent {
                DayIntent::Refresh => day.refresh(true, cx),
                DayIntent::Close => day.close_page(cx),
            });
        }
    })
    .detach();
    // Another screen, Escape, or the launcher put away: the page is out of sight.
    cx.observe(&island.view, {
        let day = day.downgrade();
        move |_, cx| {
            day.update(cx, Day::follow_visibility).ok();
        }
    })
    .detach();
    cx.observe(&island.morph, {
        let day = day.downgrade();
        move |_, cx| {
            day.update(cx, Day::follow_visibility).ok();
        }
    })
    .detach();
    cx.subscribe(&island.settings.island, move |_, change: &DayChange, cx| {
        let change = change.clone();
        day.update(cx, |day, cx| day.apply(change, cx));
    })
    .detach();
}

impl Day {
    fn configure(&mut self) {
        self.board.set_place(self.settings.place.clone());
        self.board
            .set_symbols(quotes::symbols_from_text(&self.settings.symbols));
    }

    fn update_command(&self, cx: &mut App) {
        let entry = self.settings.enabled.then(|| {
            let mut entry = Entry::new(day::ENTRY_ID, day::TITLE, Kind::Command);
            entry.symbol = Some(day::SYMBOL.into());
            for term in ["Weather", "Markets", "Agenda"] {
                entry.add_alternate_title(term);
            }
            entry
        });
        self.island.view.update(cx, |view, cx| {
            view.palette_mut()
                .index
                .replace_commands(|id| id.starts_with(ENTRY_PREFIX), entry);
            cx.notify();
        });
    }

    fn open(&mut self, cx: &mut Context<Self>) {
        if !self.settings.enabled {
            return;
        }
        let (island, page) = (self.island.clone(), self.page.clone());
        // AppKit frame changes can call back into GPUI, so the page is shown from its own task.
        cx.spawn(async move |_, cx| {
            if !island.launcher.is_visible() {
                island.show(cx);
            }
            island.view.update(cx, |view, cx| {
                view.show_page_closed_by_escape(page.into(), cx);
            });
        })
        .detach();
    }

    fn close_page(&mut self, cx: &mut Context<Self>) {
        let island = self.island.clone();
        cx.spawn(async move |_, cx| {
            let _ = island.window.update(cx, |_, window, cx| {
                island
                    .view
                    .update(cx, |view, cx| view.close_page(window, cx));
            });
        })
        .detach();
    }

    fn follow_visibility(&mut self, cx: &mut Context<Self>) {
        let view = self.island.view.read(cx);
        // The emoji picker drawn over the page hides it too.
        let visible = self.settings.enabled
            && view.shows_page(self.page.entity_id())
            && view.page_on_top()
            && self.island.morph.read(cx).is_opening_or_open();
        if visible == self.board.is_visible() {
            return;
        }
        self.board.set_visible(visible);
        if !visible {
            self.ticker = None;
            // The page hears ⌘R only while its snapshot says it is shown.
            self.publish(cx);
            return;
        }
        let environment = calculator::environment(None);
        self.clock = LocalClock::new(&environment.time_zone, environment.twelve_hour_clock);
        self.fahrenheit = feeds::uses_fahrenheit();
        self.ticker = Some(cx.spawn(async move |day, cx| {
            loop {
                let Ok(wait) = day.update(cx, |day, cx| {
                    day.read_calendar(cx);
                    day.refresh(false, cx);
                    // Wakes on the minute, so the countdowns change with the clock.
                    60 - now().rem_euclid(60)
                }) else {
                    return;
                };
                cx.background_executor()
                    .timer(Duration::from_secs(wait.unsigned_abs()))
                    .await;
            }
        }));
    }

    fn publish(&self, cx: &mut App) {
        let snapshot = DaySnapshot {
            board: self.board.clone(),
            now: now(),
            clock: self.clock,
            fahrenheit: self.fahrenheit,
        };
        self.page.update(cx, |page, cx| page.show(snapshot, cx));
    }

    fn values(&self) -> DayValues {
        DayValues {
            settings: self.settings.clone(),
            calendar: self.board.calendar(),
        }
    }

    fn read_calendar(&mut self, cx: &mut Context<Self>) {
        let access = feeds::calendar_access();
        self.board.set_calendar(access);
        if !access.authorized {
            self.board.set_events(Vec::new());
            return;
        }
        let now = now();
        let (start, end) = self.clock.day_bounds(now);
        cx.spawn(async move |day, cx| {
            let events = cx
                .background_spawn(async move { feeds::events(start, end) })
                .await;
            day.update(cx, |day, cx| {
                day.board
                    .set_events(agenda::today_events(events, now, start, end));
                day.publish(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Asks for what is due, or for everything with `force`; nothing while the page is hidden.
    fn refresh(&mut self, force: bool, cx: &mut Context<Self>) {
        if !self.board.is_visible() {
            return;
        }
        let now = now();
        if force {
            self.read_calendar(cx);
        }
        if let Some(place) = self.board.begin_weather(now, force) {
            let asked = place.clone();
            cx.spawn(async move |day, cx| {
                let result = cx
                    .background_spawn(async move {
                        let body = feeds::fetch(&weather::forecast_url(&asked))
                            .map_err(|_| Error::Unavailable)?;
                        weather::parse_weather(&body)
                    })
                    .await;
                day.update(cx, |day, cx| {
                    day.board.finish_weather(&place, self::now(), result);
                    day.publish(cx);
                })
                .ok();
            })
            .detach();
        }
        let symbols = self.board.begin_quotes(now, force);
        if !symbols.is_empty() {
            cx.spawn(async move |day, cx| {
                let asked = symbols.clone();
                let results = cx
                    .background_spawn(async move {
                        std::thread::scope(|scope| {
                            let requests: Vec<_> = symbols
                                .iter()
                                .map(|symbol| scope.spawn(move || (symbol.clone(), quote(symbol))))
                                .collect();
                            requests
                                .into_iter()
                                .filter_map(|request| request.join().ok())
                                .collect()
                        })
                    })
                    .await;
                day.update(cx, |day, cx| {
                    day.board.finish_quotes(&asked, self::now(), results);
                    day.publish(cx);
                })
                .ok();
            })
            .detach();
        }
        self.publish(cx);
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        super::write(day::FILE_NAME, &self.settings.to_json());
        self.configure();
        let values = self.values();
        self.island
            .settings
            .island
            .update(cx, |page, cx| page.set_day(values, cx));
        self.publish(cx);
    }

    fn apply(&mut self, change: DayChange, cx: &mut Context<Self>) {
        match change {
            DayChange::Enabled(enabled) => {
                self.settings.enabled = enabled;
                self.save(cx);
                self.update_command(cx);
                if !enabled {
                    self.lookup += 1;
                }
                self.follow_visibility(cx);
                if !enabled && self.island.view.read(cx).shows_page(self.page.entity_id()) {
                    self.close_page(cx);
                }
            }
            DayChange::Symbols(text) => {
                self.settings.symbols = text;
                self.save(cx);
                self.refresh(false, cx);
            }
            DayChange::City(text) => self.look_up(text, cx),
            DayChange::GrantCalendarAccess => self.grant_calendar(cx),
        }
    }

    /// A typed city is saved only once Open-Meteo knows it; an empty field clears it.
    fn look_up(&mut self, city: String, cx: &mut Context<Self>) {
        self.lookup += 1;
        let lookup = self.lookup;
        let Some(address) = weather::search_url(&city) else {
            self.settings.place = None;
            self.save(cx);
            return;
        };
        cx.spawn(async move |day, cx| {
            let found = cx
                .background_spawn(async move {
                    let body = feeds::fetch(&address).map_err(|_| Error::Unavailable)?;
                    weather::parse_place(&body)
                })
                .await;
            day.update(cx, |day, cx| match found {
                _ if day.lookup != lookup => {}
                Ok(place) => {
                    day.settings.place = Some(place);
                    day.save(cx);
                    day.refresh(false, cx);
                }
                Err(error) => {
                    let message: SharedString = match error {
                        Error::NotFound => format!("No city named “{}”.", city.trim()).into(),
                        _ => "Could not look up the city. Check the connection.".into(),
                    };
                    day.island.settings.island.update(cx, |page, cx| {
                        page.set_city_error(Some(message), cx);
                    });
                }
            })
            .ok();
        })
        .detach();
    }

    /// Only this click shows macOS's prompt. After a refusal, macOS will not ask again, so the
    /// click opens the Calendars privacy pane instead.
    fn grant_calendar(&mut self, cx: &mut Context<Self>) {
        if !feeds::calendar_access().needs_access {
            islandcast_mac::open_url(CALENDAR_PRIVACY);
            return;
        }
        let answer = feeds::request_calendar_access();
        cx.spawn(async move |day, cx| {
            cx.background_spawn(async move { answer.recv() }).await.ok();
            day.update(cx, |day, cx| {
                day.read_calendar(cx);
                day.save(cx);
            })
            .ok();
        })
        .detach();
    }
}

fn quote(symbol: &str) -> Result<quotes::Quote, Error> {
    let body = feeds::fetch(&quotes::quote_url(symbol).ok_or(Error::NotFound)?)
        .map_err(|_| Error::Unavailable)?;
    quotes::parse_quote(&body, symbol)
}

use super::agenda::{self, CalendarAccess, DayEvent};
use super::board::{DayBoard, FeedClock, QUOTES_INTERVAL, RETRY, WEATHER_INTERVAL};
use super::quotes::{self, Quote};
use super::weather::{self, Condition, DayPlace, Hour, Weather};
use super::{DaySettings, Error, LocalClock};

fn place() -> DayPlace {
    DayPlace::new("Berlin", 52.52, 13.41).unwrap()
}

fn weather(now: i64) -> Weather {
    let hour = |unix| Hour {
        unix,
        celsius: 20.0,
        condition: Condition::Clear,
        is_day: true,
    };
    Weather {
        current: hour(now),
        next: vec![hour(now + 3600)],
    }
}

fn quote(symbol: &str) -> Quote {
    Quote {
        symbol: symbol.into(),
        price: 1.0,
        change_percent: None,
        decimals: 2,
    }
}

#[test]
fn a_place_is_trimmed_bounded_and_on_the_globe() {
    let long = format!("  {}  ", "x".repeat(100));
    assert_eq!(DayPlace::new(&long, 0.0, 0.0).unwrap().name().len(), 80);
    assert_eq!(DayPlace::new(" Oslo ", 59.9, 10.7).unwrap().name(), "Oslo");
    for (name, lat, lon) in [
        ("", 0.0, 0.0),
        ("A", 90.1, 0.0),
        ("A", 0.0, -180.1),
        ("A", f64::NAN, 0.0),
        ("A", 0.0, f64::INFINITY),
    ] {
        assert!(
            DayPlace::new(name, lat, lon).is_none(),
            "{name} {lat} {lon}"
        );
    }
    let saved = serde_json::to_string(&place()).unwrap();
    assert_eq!(serde_json::from_str::<DayPlace>(&saved).unwrap(), place());
    assert!(
        serde_json::from_str::<DayPlace>(r#"{"name":"A","latitude":91,"longitude":0}"#).is_err()
    );
}

#[test]
fn weather_urls_ask_open_meteo_for_one_place_and_seven_hours() {
    assert_eq!(
        weather::search_url("  New York ").unwrap(),
        "https://geocoding-api.open-meteo.com/v1/search?name=New+York&count=1&language=en&format=json"
    );
    assert!(weather::search_url("   ").is_none());
    assert_eq!(
        weather::search_url("a&b=c").unwrap(),
        "https://geocoding-api.open-meteo.com/v1/search?name=a%26b%3Dc&count=1&language=en&format=json"
    );
    assert_eq!(
        weather::forecast_url(&place()),
        "https://api.open-meteo.com/v1/forecast?latitude=52.5200&longitude=13.4100&current=temperature_2m,weather_code,is_day&hourly=temperature_2m,weather_code,is_day&forecast_hours=7&timeformat=unixtime"
    );
}

#[test]
fn a_search_reply_gives_the_first_place_or_not_found() {
    let found = weather::parse_place(
        br#"{"results":[{"name":"Paris","latitude":48.85,"longitude":2.35,"country":"France"}]}"#,
    )
    .unwrap();
    assert_eq!(found, DayPlace::new("Paris", 48.85, 2.35).unwrap());
    assert_eq!(
        weather::parse_place(br#"{"generationtime_ms":0.5}"#),
        Err(Error::NotFound)
    );
    assert_eq!(
        weather::parse_place(br#"{"results":[]}"#),
        Err(Error::NotFound)
    );
    assert_eq!(
        weather::parse_place(br#"{"results":[{"name":"X","latitude":200,"longitude":0}]}"#),
        Err(Error::Malformed)
    );
    assert_eq!(weather::parse_place(b"<html>"), Err(Error::Malformed));
}

#[test]
fn a_forecast_keeps_the_next_five_valid_hours_in_order() {
    let reply = br#"{
        "current": {"time": 1000, "temperature_2m": 12.4, "weather_code": 61, "is_day": 1},
        "hourly": {
            "time": [8200, 1000, 4600, 11800, 15400, 19000, 22600, 26200],
            "temperature_2m": [14, 12, 13, 500, 15, null, 17, 18],
            "weather_code": [3, 61, 2, 3, 95, 3, 71, 0],
            "is_day": [1, 1, 1, 0, 0, 0, 0, 0]
        }
    }"#;
    let parsed = weather::parse_weather(reply).unwrap();
    assert_eq!(parsed.current.unix, 1000);
    assert_eq!(parsed.current.condition, Condition::Rain);
    assert!(parsed.current.is_day);
    let times: Vec<i64> = parsed.next.iter().map(|hour| hour.unix).collect();
    assert_eq!(times, [4600, 8200, 15400, 22600, 26200]);
    assert_eq!(parsed.next[2].condition, Condition::Thunderstorm);
    assert!(!parsed.next[2].is_day);

    let uneven = br#"{"current":{"time":1,"temperature_2m":1,"weather_code":0,"is_day":1},
        "hourly":{"time":[2,3],"temperature_2m":[1],"weather_code":[0,0],"is_day":[1,1]}}"#;
    assert_eq!(weather::parse_weather(uneven), Err(Error::Malformed));
    for current in [
        r#"{"time":0,"temperature_2m":1,"weather_code":0,"is_day":1}"#,
        r#"{"time":1,"temperature_2m":-101,"weather_code":0,"is_day":1}"#,
        r#"{"time":1,"temperature_2m":null,"weather_code":0,"is_day":1}"#,
    ] {
        let reply = format!(
            r#"{{"current":{current},"hourly":{{"time":[],"temperature_2m":[],"weather_code":[],"is_day":[]}}}}"#
        );
        assert_eq!(
            weather::parse_weather(reply.as_bytes()),
            Err(Error::Malformed)
        );
    }
}

#[test]
fn wmo_codes_name_a_condition_and_degrees_follow_the_unit() {
    for (code, condition) in [
        (0, Condition::Clear),
        (1, Condition::MostlyClear),
        (2, Condition::PartlyCloudy),
        (3, Condition::Cloudy),
        (48, Condition::Fog),
        (53, Condition::Drizzle),
        (57, Condition::FreezingRain),
        (65, Condition::Rain),
        (67, Condition::FreezingRain),
        (75, Condition::Snow),
        (86, Condition::Snow),
        (81, Condition::Showers),
        (99, Condition::Thunderstorm),
        (42, Condition::Unknown),
    ] {
        assert_eq!(Condition::from_wmo(code), condition, "{code}");
        assert!(!condition.label().is_empty() && !condition.symbol(true).is_empty());
    }
    assert_eq!(Condition::PartlyCloudy.label(), "Partly Cloudy");
    assert_ne!(
        Condition::Clear.symbol(true),
        Condition::Clear.symbol(false)
    );
    assert_eq!(weather::degrees_str(21.6, false), "22°");
    assert_eq!(weather::degrees_str(21.6, true), "71°");
    assert_eq!(weather::degrees_str(-0.3, false), "0°");
    assert_eq!(weather::degrees_str(-40.0, true), "-40°");
}

#[test]
fn symbols_are_split_upper_cased_unique_valid_and_at_most_eight() {
    assert_eq!(
        quotes::symbols_from_text(" aapl, msft;^gspc  eurusd=X brk.b aapl bad/sym"),
        ["AAPL", "MSFT", "^GSPC", "EURUSD=X", "BRK.B"]
    );
    assert_eq!(
        quotes::symbols_from_text(&format!("{} ok", "A".repeat(17))),
        ["OK"]
    );
    assert_eq!(quotes::symbols_from_text("a b c d e f g h i j").len(), 8);
    assert!(quotes::symbols_from_text("żółw").is_empty());
}

#[test]
fn a_quote_url_escapes_the_symbol() {
    assert_eq!(
        quotes::quote_url("^GSPC").unwrap(),
        "https://query1.finance.yahoo.com/v8/finance/chart/%5EGSPC?interval=1d&range=1d"
    );
    assert_eq!(
        quotes::quote_url("BRK.B").unwrap(),
        "https://query1.finance.yahoo.com/v8/finance/chart/BRK.B?interval=1d&range=1d"
    );
}

#[test]
fn a_chart_reply_gives_price_change_and_decimals() {
    let reply =
        |meta: &str| format!(r#"{{"chart":{{"result":[{{"meta":{meta}}}],"error":null}}}}"#);
    let parsed = quotes::parse_quote(
        reply(
            r#"{"symbol":"aapl","regularMarketPrice":200,"chartPreviousClose":160,"priceHint":9}"#,
        )
        .as_bytes(),
        "AAPL",
    )
    .unwrap();
    assert_eq!(parsed.symbol, "AAPL");
    assert_eq!(parsed.change_percent, Some(25.0));
    assert_eq!(parsed.decimals, 6);
    assert_eq!(parsed.price_str(), "200.000000");
    let direct = quotes::parse_quote(
        reply(r#"{"symbol":"X","regularMarketPrice":1.5,"regularMarketChangePercent":-0.123,"chartPreviousClose":1,"priceHint":2}"#)
            .as_bytes(),
        "X",
    )
    .unwrap();
    assert_eq!(direct.change_percent, Some(-0.123));
    assert_eq!(direct.price_str(), "1.50");
    assert_eq!(direct.change_str(), "▼ 0.12%");
    for meta in [
        r#"{"symbol":"MSFT","regularMarketPrice":1}"#,
        r#"{"symbol":"X","regularMarketPrice":0}"#,
        r#"{"symbol":"X","regularMarketPrice":null}"#,
    ] {
        assert_eq!(
            quotes::parse_quote(reply(meta).as_bytes(), "X"),
            Err(Error::Malformed)
        );
    }
    assert_eq!(
        quotes::parse_quote(
            br#"{"chart":{"result":null,"error":{"code":"Not Found"}}}"#,
            "X"
        ),
        Err(Error::NotFound)
    );
    let flat = quotes::parse_quote(
        reply(r#"{"symbol":"X","regularMarketPrice":2}"#).as_bytes(),
        "X",
    )
    .unwrap();
    assert_eq!((flat.change_percent, flat.decimals), (None, 2));
    assert_eq!(quotes::change_str(Some(0.25)), "▲ 0.25%");
    assert_eq!(quotes::change_str(Some(0.001)), "0.00%");
    assert_eq!(quotes::change_str(None), "–");
}

#[test]
fn todays_events_drop_ended_and_other_days_and_put_all_day_first() {
    let event = |id: &str, start, end, all_day| DayEvent {
        id: id.into(),
        title: id.into(),
        start_unix: start,
        end_unix: end,
        is_all_day: all_day,
    };
    let events = vec![
        event("later", 500, 600, false),
        event("ended", 100, 200, false),
        event("now", 250, 400, false),
        event("all-day", 0, 1000, true),
        event("tomorrow", 1000, 1100, false),
        event("inverted", 600, 500, false),
        event("now", 250, 400, false),
        event("same-start", 500, 550, false),
    ];
    let today = agenda::today_events(events, 300, 0, 1000);
    let ids: Vec<&str> = today.iter().map(|event| event.id.as_str()).collect();
    assert_eq!(ids, ["all-day", "now", "same-start", "later"]);

    let clock = LocalClock::new("UTC", false);
    let label =
        |start, all_day| agenda::countdown(&event("e", start, start + 60, all_day), 1000, &clock);
    assert_eq!(label(0, true), "All day");
    assert_eq!(label(900, false), "Now");
    assert_eq!(label(1001, false), "in 1 min");
    assert_eq!(label(1000 + 59 * 60, false), "in 59 min");
    assert_eq!(label(1000 + 3600, false), "01:16");

    let many: Vec<DayEvent> = (0..7)
        .map(|n| event(&n.to_string(), 2000 + n, 3000, false))
        .collect();
    let (shown, more) = agenda::shown(&many);
    assert_eq!((shown.len(), more), (5, 2));
    assert_eq!(
        CalendarAccess::default(),
        CalendarAccess {
            needs_access: false,
            authorized: false
        }
    );
}

#[test]
fn the_local_clock_formats_in_its_zone_and_bounds_the_day() {
    let warsaw = LocalClock::new("Europe/Warsaw", true);
    // 2026-07-01 12:30 UTC is 14:30 in Warsaw.
    assert_eq!(warsaw.time(1_782_909_000), "2:30 PM");
    assert_eq!(warsaw.hour(1_782_909_000), "2 PM");
    let (start, end) = warsaw.day_bounds(1_782_909_000);
    assert_eq!((start, end - start), (1_782_856_800, 86_400));
    let utc = LocalClock::new("Not/AZone", false);
    assert_eq!(utc.time(1_782_909_000), "12:30");
    assert_eq!(utc.hour(1_782_909_000), "12:00");
}

#[test]
fn a_feed_refreshes_on_interval_retries_soon_and_survives_a_clock_going_back() {
    let mut clock = FeedClock::default();
    assert!(clock.is_due(0, WEATHER_INTERVAL));
    clock.attempted(1000);
    clock.succeeded(1005);
    assert!(!clock.is_due(1005 + WEATHER_INTERVAL - 1, WEATHER_INTERVAL));
    assert!(clock.is_due(1005 + WEATHER_INTERVAL, WEATHER_INTERVAL));
    assert!(
        clock.is_due(900, WEATHER_INTERVAL),
        "a clock set back refreshes"
    );
    assert!(!clock.is_stale(1005 + WEATHER_INTERVAL + 59, WEATHER_INTERVAL));
    assert!(clock.is_stale(1005 + WEATHER_INTERVAL + 60, WEATHER_INTERVAL));
    clock.attempted(2000);
    assert!(
        clock.is_stale(2001, WEATHER_INTERVAL),
        "a failed refresh is offline"
    );
    assert!(!clock.is_due(2000 + RETRY - 1, WEATHER_INTERVAL));
    assert!(clock.is_due(2000 + RETRY, WEATHER_INTERVAL));
    assert!(!FeedClock::default().is_stale(5, QUOTES_INTERVAL));
}

#[test]
fn a_hidden_or_unset_board_never_asks_for_data() {
    let mut board = DayBoard::default();
    assert!(!board.weather_is_due(0) && !board.quotes_are_due(0));
    board.set_place(Some(place()));
    board.set_symbols(vec!["AAPL".into()]);
    assert!(
        !board.weather_is_due(0) && !board.quotes_are_due(0),
        "hidden"
    );
    board.set_visible(true);
    assert!(board.weather_is_due(0) && board.quotes_are_due(0));
    board.set_symbols(Vec::new());
    assert!(!board.quotes_are_due(0));
    board.set_place(None);
    assert!(!board.weather_is_due(0));
    board.set_visible(false);
    assert!(board.begin_weather(0, true).is_none() && board.begin_quotes(0, true).is_empty());
}

#[test]
fn the_board_fetches_once_and_drops_answers_for_what_changed() {
    let mut board = DayBoard::default();
    board.set_visible(true);
    board.set_place(Some(place()));
    let asked = board.begin_weather(10, false).unwrap();
    assert!(!board.weather_is_due(10_000), "one fetch at a time");
    assert!(board.begin_weather(10, true).is_none());
    board.finish_weather(&asked, 12, Ok(weather(12)));
    assert_eq!(board.weather().unwrap().current.unix, 12);
    assert!(!board.weather_is_due(13) && board.begin_weather(13, true).is_some());

    let other = DayPlace::new("Rome", 41.9, 12.5).unwrap();
    board.set_place(Some(other.clone()));
    assert!(
        board.weather().is_none(),
        "a new place clears the old weather"
    );
    board.finish_weather(&asked, 14, Ok(weather(14)));
    assert!(
        board.weather().is_none(),
        "an answer for the old place is dropped"
    );
    let asked = board.begin_weather(15, false).unwrap();
    board.finish_weather(&asked, 16, Err(Error::Malformed));
    assert!(board.weather_failed() && board.weather().is_none());

    board.set_symbols(vec!["AAPL".into(), "MSFT".into()]);
    let symbols = board.begin_quotes(20, false);
    assert_eq!(symbols, ["AAPL", "MSFT"]);
    board.finish_quotes(
        &symbols,
        21,
        vec![
            ("AAPL".into(), Ok(quote("AAPL"))),
            ("MSFT".into(), Err(Error::Malformed)),
        ],
    );
    assert!(board.quote("AAPL").is_some() && board.quote("MSFT").is_none());
    assert!(!board.quotes_are_due(22));
    board.set_symbols(vec!["MSFT".into()]);
    assert!(board.quote("AAPL").is_none(), "a removed symbol is dropped");
    assert!(board.quotes_are_due(22), "new symbols reset the clock");
    let stale = board.begin_quotes(23, false);
    board.set_symbols(vec!["TSLA".into()]);
    board.finish_quotes(&stale, 24, vec![("MSFT".into(), Ok(quote("MSFT")))]);
    assert!(board.quote("MSFT").is_none() && board.quotes_are_due(24));
}

#[test]
fn settings_default_off_and_a_damaged_key_keeps_the_rest() {
    assert!(!DaySettings::default().enabled);
    let settings = DaySettings {
        enabled: true,
        place: Some(place()),
        symbols: "AAPL".into(),
    };
    assert_eq!(DaySettings::from_json(&settings.to_json()), settings);
    let damaged = DaySettings::from_json(
        r#"{"enabled":true,"place":{"name":"X","latitude":999,"longitude":0},"symbols":"MSFT"}"#,
    );
    assert_eq!(
        damaged,
        DaySettings {
            enabled: true,
            place: None,
            symbols: "MSFT".into()
        }
    );
    assert_eq!(DaySettings::from_json("nonsense"), DaySettings::default());
}

#[test]
fn dot_segments_and_symbols_without_letters_never_reach_the_chart_path() {
    assert!(quotes::symbols_from_text(". .. --- === ^ .-=^").is_empty());
    assert_eq!(
        quotes::symbols_from_text("^GSPC .. BRK.B"),
        ["^GSPC", "BRK.B"]
    );
    for symbol in [".", "..", "", "%2E%2E", ".%2e"] {
        let path =
            quotes::quote_url(symbol).map(|url| url::Url::parse(&url).unwrap().path().to_owned());
        assert!(
            path.as_deref()
                .is_none_or(|path| path.starts_with("/v8/finance/chart/") && path.len() > 18),
            "{symbol:?} -> {path:?}"
        );
    }
    assert!(quotes::quote_url("..").is_none() && quotes::quote_url(".").is_none());
}

#[test]
fn an_extreme_change_is_unknown_not_infinite() {
    let body = br#"{"chart":{"result":[{"meta":{"symbol":"X","regularMarketPrice":1e308,"chartPreviousClose":1e-308}}]}}"#;
    assert_eq!(quotes::parse_quote(body, "X").unwrap().change_percent, None);
    for percent in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, f64::MAX] {
        assert_eq!(quotes::change_str(Some(percent)), "–");
    }
}

#[test]
fn a_long_city_is_bounded_before_the_search() {
    let url = weather::search_url(&format!("  {}  ", "ż".repeat(250))).unwrap();
    let url = url::Url::parse(&url).unwrap();
    let name = url.query_pairs().find(|(key, _)| key == "name").unwrap().1;
    assert_eq!(name.chars().count(), 80);
}

#[test]
fn countdowns_switch_to_the_clock_before_sixty_minutes_and_never_overflow() {
    let clock = LocalClock::new("UTC", false);
    let at = |start_unix, now| {
        agenda::countdown(
            &DayEvent {
                id: "e".into(),
                title: "e".into(),
                start_unix,
                end_unix: start_unix,
                is_all_day: false,
            },
            now,
            &clock,
        )
    };
    assert_eq!(at(1000 + 3540, 1000), "in 59 min");
    for wait in 3541..=3600 {
        assert!(!at(1000 + wait, 1000).contains("min"), "{wait}");
    }
    assert_eq!(at(i64::MIN, i64::MAX), "Now");
    let mut feed = FeedClock::default();
    feed.succeeded(i64::MIN);
    assert!(feed.is_due(i64::MAX, WEATHER_INTERVAL) && feed.is_stale(i64::MAX, WEATHER_INTERVAL));
}

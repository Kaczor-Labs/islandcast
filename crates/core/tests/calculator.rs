// Ported from Tinycast, Tests/CalcTests.swift, commit ea30b309809b1337a7716c4239a28a119d831fc5,
// AGPL-3.0-or-later.

use std::{collections::BTreeMap, time::Duration};

use islandcast_core::downloads_extras::inline::{
    Calculation, Environment, NumberFormat, RateSchedule, Rates, Value, WeekRules, calculate,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct FixtureRun {
    instant: i64,
    zone: String,
    twelve: bool,
    region: String,
    cached: bool,
    locale: String,
    decimal: String,
    grouping: String,
    primary: usize,
    secondary: usize,
    cases: Vec<(String, BTreeMap<String, String>)>,
}

impl FixtureRun {
    fn environment(&self) -> Environment {
        let numbers = NumberFormat::from_separators(
            &self.decimal,
            (!self.grouping.is_empty()).then_some(self.grouping.as_str()),
            self.primary,
            self.secondary,
        )
        .expect("source fixture uses supported number separators");
        Environment {
            unix_seconds: self.instant,
            time_zone: self.zone.clone(),
            twelve_hour_clock: self.twelve,
            meridiem: self
                .locale
                .starts_with("en_GB")
                .then(|| ["am".into(), "pm".into()]),
            calendar_names: None,
            week_rules: if self.locale.starts_with("en_GB") {
                WeekRules::new(1, 4).unwrap()
            } else {
                WeekRules::default()
            },
            region: (!self.region.is_empty()).then(|| self.region.clone()),
            numbers,
        }
    }
}

fn rates() -> Rates {
    Rates {
        as_of: 1_785_000_000,
        per_base: [
            ("USD", 1.0),
            ("EUR", 0.92),
            ("GBP", 0.79),
            ("JPY", 157.0),
            ("INR", 83.5),
            ("CAD", 1.36),
            ("KRW", 1330.0),
            ("IDR", 18053.0),
            ("CHF", 0.81),
            ("AED", 3.6725),
            ("SGD", 1.35),
            ("XOF", 603.48),
            ("XRP", 2.0),
            ("BTC", 1.0 / 60000.0),
            ("ETH", 1.0 / 2000.0),
            ("SOL", 1.0 / 100.0),
            ("DOGE", 10.0),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect(),
    }
}

#[test]
fn matches_source_calculator_cases() {
    let rates = rates();
    for line in include_str!("fixtures/calculator.jsonl")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let run: FixtureRun = serde_json::from_str(line).expect("calculator fixture is valid JSON");
        let env = run.environment();
        for (query, expected) in &run.cases {
            let card = calculate(query, &env, run.cached.then_some(&rates));
            if expected.contains_key("nil") {
                assert!(
                    card.is_none(),
                    "unexpected card for {query:?} in {env:?}: {card:?}"
                );
                continue;
            }
            let card = card.unwrap_or_else(|| panic!("missing card for {query:?} in {env:?}"));
            let card = card.localized(env.numbers);
            for (field, expected) in expected {
                assert_eq!(
                    field_value(&card, field).as_deref(),
                    Some(expected.as_str()),
                    "{field} for {query:?} in {env:?}",
                );
            }
        }
    }
}

fn field_value(card: &Calculation, field: &str) -> Option<String> {
    Some(match (field, &card.value) {
        ("copy", Value::Answer { copy, .. }) => copy.clone(),
        ("display", Value::Answer { display, .. }) => display.clone(),
        ("error", Value::Error(error)) => error.clone(),
        ("expression", _) => card.expression.clone(),
        ("source", _) => card.source_badge.as_deref().unwrap_or("nil").to_owned(),
        ("target", _) => card.target_badge.as_deref().unwrap_or("nil").to_owned(),
        ("chain", Value::Answer { chainable, .. }) => chainable.to_string(),
        ("chain", Value::Error(_)) => "true".into(),
        ("currency", _) => card.is_currency.to_string(),
        _ => return None,
    })
}

#[test]
fn normalizes_fiat_and_coin_feeds_and_drives_only_full_cache_refreshes() {
    let fiat =
        br#"{"success":true,"source":"USD","quotes":{"USDEUR":0.9,"EURGBP":0.8,"USDBAD":-1}}"#;
    let crypto = br#"{"success":true,"target":"USD","rates":{"BTC":20000}}"#;
    let wrong_base = br#"{"success":true,"target":"EUR","rates":{"BTC":20000}}"#;
    let wrong_symbols = br#"{"success":true,"target":"USD","rates":{"EUR":2,"UNKNOWN":3}}"#;
    for body in [
        None,
        Some(wrong_base.as_slice()),
        Some(wrong_symbols.as_slice()),
    ] {
        let (partial, complete) = Rates::from_feeds(fiat, body, 50).unwrap();
        assert!(!complete);
        assert_eq!(partial.rate("USD"), Some(1.0));
        assert_eq!(partial.rate("EUR"), Some(0.9));
        assert_eq!(partial.rate("GBP"), None);
        assert_eq!(partial.rate("BAD"), None);
        assert_eq!(partial.rate("BTC"), None);
        assert_eq!(partial.rate("SATS"), None);
        assert_eq!(
            RateSchedule::from_cache(Some(&partial)).delay(50),
            Duration::ZERO
        );
    }
    let (complete, valid) = Rates::from_feeds(fiat, Some(crypto), 50).unwrap();
    assert!(valid);
    assert_eq!(complete.rate("BTC"), Some(0.00005));
    assert!(!Rates::crypto_codes().contains(&"SATS"));
    for input in [
        br#"{"success":true,"source":"USD","quotes":{}}"#.as_slice(),
        br#"{"success":false,"source":"USD","quotes":{"USDEUR":0.9}}"#.as_slice(),
    ] {
        assert!(Rates::from_feeds(input, None, 50).is_none());
    }
    let mut schedule = RateSchedule::from_cache(Some(&complete));
    let day = RateSchedule::REFRESH_SECONDS;
    assert_eq!(schedule.delay(40), Duration::from_secs(day as u64));
    assert_eq!(schedule.delay(50 + day - 1), Duration::from_secs(1));
    assert_eq!(schedule.delay(50 + day), Duration::ZERO);
    schedule.retry_after_attempt(50 + day);
    assert_eq!(schedule.delay(50 + day), Duration::from_secs(1800));
    let (updated, _) = Rates::from_feeds(fiat, Some(crypto), 51 + day).unwrap();
    schedule.completed(&updated);
    assert_eq!(schedule.delay(51 + day), Duration::from_secs(day as u64));
    assert_ne!(
        RateSchedule::from_cache(Some(&rates())).delay(1_785_000_000),
        Duration::ZERO
    );
}

#[test]
fn renders_history_without_rewriting_dates_and_switches_argument_separators() {
    let italian = NumberFormat::DECIMAL_COMMA;
    let swiss = NumberFormat::from_separators(".", Some("’"), 3, 0).unwrap();
    assert_eq!(
        NumberFormat::from_separators(".", Some(","), 3, 0),
        Some(NumberFormat::ENGLISH)
    );
    assert_eq!(NumberFormat::from_separators("٫", Some("٬"), 3, 0), None);
    assert_eq!(
        NumberFormat::from_separators(",", Some(","), 3, 0),
        NumberFormat::from_separators(",", Some(" "), 3, 0),
    );
    assert_eq!(
        NumberFormat::from_separators(".", Some(","), 3, 3),
        Some(NumberFormat::ENGLISH)
    );
    assert_eq!(
        NumberFormat::from_separators(",", Some("."), 3, 2),
        Some(italian)
    );
    assert_eq!(
        NumberFormat::from_separators(".", Some("’"), 3, 2),
        Some(swiss)
    );
    assert_eq!(
        NumberFormat::from_separators(",", Some("\u{a0}"), 2, 0),
        NumberFormat::from_separators(",", Some("\u{a0}"), 3, 0),
    );
    assert_eq!(
        NumberFormat::from_separators(",", None, 3, 2),
        NumberFormat::from_separators(",", None, 3, 0),
    );
    assert_eq!(
        NumberFormat::from_separators(".", Some(","), 2, 0)
            .unwrap()
            .localized("1,234"),
        "12,34"
    );
    for (input, output) in [
        ("1,234.5 kg", "1.234,5 kg"),
        ("19.2.27", "19.2.27"),
        ("00:18:00.123", "00:18:00.123"),
        ("Friday, 24 July 2026", "Friday, 24 July 2026"),
        ("1.524157875e+16", "1,524157875e+16"),
    ] {
        assert_eq!(italian.localized(input), output, "{input}");
    }
    for (input, output) in [
        ("max(1.5, 2)", "max(1,5; 2)"),
        ("max(2,3)", "max(2;3)"),
        ("max(1,234) + 1,234", "max(1;234) + 1.234"),
        ("round(3.14159,2)", "round(3,14159;2)"),
        ("2max(1, min(2,3))", "2max(1; min(2;3))"),
    ] {
        assert_eq!(italian.localized_expression(input), output, "{input}");
    }
    assert_eq!(swiss.localized_expression("max(1,234)"), "max(1,234)");
    assert_eq!(NumberFormat::ENGLISH.localized("1,234.5"), "1,234.5");
    assert_eq!(italian.canonical("3,8").as_deref(), Some("3.8"));
}

#[test]
fn matches_source_calculator_probe_without_timing() {
    #[derive(Deserialize)]
    struct Probe {
        query: [String; 1],
        output: Vec<String>,
    }

    let env = Environment {
        unix_seconds: 1_788_775_200,
        time_zone: "Europe/Vienna".into(),
        region: Some("EUR".into()),
        twelve_hour_clock: true,
        meridiem: None,
        calendar_names: None,
        week_rules: WeekRules::default(),
        numbers: NumberFormat::ENGLISH,
    };
    let rates = Rates {
        as_of: env.unix_seconds,
        per_base: [("EUR", 1.0), ("USD", 1.1), ("GBP", 0.85), ("BTC", 0.00002)]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    };
    let fixtures = include_str!("fixtures/calculator-probe.json")
        .split_once('\n')
        .unwrap()
        .1;
    let probes: Vec<Probe> = serde_json::from_str(fixtures).unwrap();
    let mut failures = Vec::new();
    for Probe {
        query: [query],
        output,
    } in probes
    {
        let Some(card) = calculate(&query, &env, Some(&rates)) else {
            if output != ["nil"] {
                failures.push(format!("{query}: missing card, expected {output:?}"));
            }
            continue;
        };
        let mut fields = vec![
            card.expression,
            card.source_badge.unwrap_or_default(),
            card.target_badge.unwrap_or_default(),
        ];
        match card.value {
            Value::Answer { display, copy, .. } => fields.extend([display, copy]),
            Value::Error(error) => fields.extend(["error".into(), error]),
        }
        if fields != output {
            failures.push(format!("{query}: got {fields:?}, expected {output:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn uses_regional_week_boundaries_at_the_start_of_the_year() {
    // At midday on Friday 1 January 2021, London is in week 53 of 2020.
    let mut env = Environment {
        unix_seconds: 1_609_502_400,
        time_zone: "Europe/London".into(),
        region: None,
        twelve_hour_clock: false,
        meridiem: None,
        calendar_names: None,
        week_rules: WeekRules::new(1, 4).unwrap(),
        numbers: NumberFormat::ENGLISH,
    };
    let card = calculate("week 53", &env, None).unwrap();
    assert_eq!(card.source_badge.as_deref(), Some("2020"));
    assert_eq!(
        field_value(&card, "display").as_deref(),
        Some("Mon, 28 Dec – Sun, 3 Jan, 2021")
    );
    for (query, expected) in [("week number", "53"), ("week of month", "0")] {
        assert_eq!(
            field_value(&calculate(query, &env, None).unwrap(), "display").as_deref(),
            Some(expected)
        );
    }
    env.week_rules = WeekRules::default();
    let card = calculate("week number", &env, None).unwrap();
    assert_eq!(field_value(&card, "display").as_deref(), Some("1"));
}

/// Cases where the port once differed from the source's rules; each group cites the source.
#[test]
fn follows_source_rules_the_port_once_missed() {
    // Friday 24 July 2026, 01:38 in London.
    const FRIDAY: i64 = 1_784_853_480;
    // Wednesday 1 July 2026, 13:00 in London.
    const FIRST_OF_JULY: i64 = 1_782_907_200;
    let rates = rates();
    for (now, query, expected) in [
        // Tinycast/Features/Calculator/Model/CalcRounding.swift:76 multiplies by 10^places.
        (FRIDAY, "1.15 to 1 dp", Some("1.2")),
        (FRIDAY, "2/3 to 3 dp", Some("0.667")),
        (FRIDAY, "pi to 2 decimal places", Some("3.14")),
        (FRIDAY, "1.15 to the nearest tenth", Some("1.1")),
        // CalcDateTime.swift:630 divides days by seven as a fraction.
        (FRIDAY, "weeks until tomorrow", Some("0.1428571429 weeks")),
        (FRIDAY, "weeks till 9april", Some("37 weeks")),
        // CalcDateTime.swift:1028: a bare weekday since that weekday is a week ago.
        (FRIDAY, "days since friday", Some("7 days")),
        (FRIDAY, "days since this friday", Some("0 days")),
        // CalcDateTime.swift:385 takes `in` as well as `to` before a target unit.
        (FRIDAY, "tomorrow - today in hours", Some("24 hr")),
        (FRIDAY, "tomorrow - today to hours", Some("24 hr")),
        // CalcDateTime.swift:960 reads a slash pair as month/day first.
        (FRIDAY, "days until 3/4", Some("223 days")),
        (FRIDAY, "days until 29/10", Some("97 days")),
        // CalcDateTime.swift:1317 lists working days.
        (FRIDAY, "2 working days from today", Some("28 July")),
        (FRIDAY, "today + 2 workingdays", Some("28 July")),
        // CalcDateTime.swift:430 shifts the first moment before the difference.
        (FRIDAY, "tomorrow - today + 2 hours", Some("1 day 2 hr")),
        (FRIDAY, "today - 1.1.2026 + 1 week - 1", Some("210 days")),
        // CalcDateTime.swift:1304: two-digit years up to 68 are 20xx.
        (FRIDAY, "weekday on 31.12.69", Some("Wednesday")),
        (FRIDAY, "weekday on 31.12.68", Some("Monday")),
        // CalcDateTime.swift:938 keeps today for `next` and `last` month names.
        (FIRST_OF_JULY, "next july", Some("1 July")),
        (FIRST_OF_JULY, "last july", Some("1 July")),
        (FIRST_OF_JULY, "next august", Some("1 August")),
        // CalcTimeZone.swift:372 parses the minute as a number.
        (FRIDAY, "5:5 pm london in tokyo", Some("1:05 AM (tomorrow)")),
        (FRIDAY, "5:60 pm london in tokyo", None),
        // CalcUnits.swift:84 rejects named units of different categories, apart from :77 and :80.
        (
            FRIDAY,
            "1 L/100km to cm2",
            Some("Cannot convert Fuel Consumption to Area."),
        ),
        (FRIDAY, "30 mpg to l/100km", Some("7.840486111 L/100km")),
        (FRIDAY, "10 km/h to min/km", Some("6 min/km")),
        // CalcTimestamp.swift:67 accepts these timestamp targets.
        (
            FRIDAY,
            "1970-01-01T00:00:01Z to timestamp ms",
            Some("1,000"),
        ),
        (
            FRIDAY,
            "1970-01-01T00:00:01Z to timestamp milliseconds",
            Some("1,000"),
        ),
        (FRIDAY, "1970-01-01T00:00:01Z to unix timestamp", Some("1")),
        (FRIDAY, "1970-01-01T00:00:01Z to unix s", Some("1")),
        // CalcEngine.swift:124 sends the asked remainder back through the quoted-text branch at :85.
        (FRIDAY, "what is length of \"abcd\"", Some("4")),
        (FRIDAY, "calculate uppercase of \"ab\"?", Some("AB")),
        // CalcText.swift:54 capitalizes in place, so the spacing stays.
        (
            FRIDAY,
            "title case of \"hELLO   wORLD\"",
            Some("Hello   World"),
        ),
        // CalcTokenizer.swift:366 checks the % right after the next number, not the query's end.
        (FRIDAY, "12 % 5 + 10%", Some("2.2")),
        // CalcQuestion.swift:29 strips convert only before a conversion or a currency pair.
        (FRIDAY, "convert 2+2", None),
        (FRIDAY, "convert 5 km into miles", Some("3.106855961 mi")),
        (FRIDAY, "convert 10 usd eur", Some("9.20 EUR")),
        // CalcRatePhrases.swift:76 refuses a duration that is not finite.
        (FRIDAY, "45 min at 1e-320x", None),
        (FRIDAY, "45 min at 2x", Some("22.5 min")),
    ] {
        let env = Environment {
            unix_seconds: now,
            time_zone: "Europe/London".into(),
            region: None,
            twelve_hour_clock: true,
            meridiem: None,
            calendar_names: None,
            week_rules: WeekRules::new(1, 4).unwrap(),
            numbers: NumberFormat::ENGLISH,
        };
        let card = calculate(query, &env, Some(&rates));
        let shown = card
            .as_ref()
            .and_then(|card| field_value(card, "display").or_else(|| field_value(card, "error")));
        assert_eq!(shown.as_deref(), expected, "{query}: {card:?}");
    }
}

#[test]
fn a_currency_per_unit_needs_no_rates() {
    let env = Environment {
        unix_seconds: 1_784_853_480,
        time_zone: "Europe/London".into(),
        region: None,
        twelve_hour_clock: true,
        meridiem: None,
        calendar_names: None,
        week_rules: WeekRules::new(1, 4).unwrap(),
        numbers: NumberFormat::ENGLISH,
    };
    // CalcExpressionParser.swift:401 marks a currency compound usable without a rate.
    for (query, expected) in [
        ("5 usd/gal", "5 USD/gal"),
        (
            "5 usd",
            "Exchange rates unavailable — check your connection.",
        ),
    ] {
        let card = calculate(query, &env, None);
        let shown = card
            .as_ref()
            .and_then(|card| field_value(card, "display").or_else(|| field_value(card, "error")));
        assert_eq!(shown.as_deref(), Some(expected), "{query}: {card:?}");
    }
}

#[test]
fn parenthesized_compound_unit_prefix_does_not_recurse_unboundedly() {
    let env = Environment {
        unix_seconds: 1_784_853_480,
        time_zone: "UTC".into(),
        region: None,
        twelve_hour_clock: false,
        meridiem: None,
        calendar_names: None,
        week_rules: WeekRules::default(),
        numbers: NumberFormat::ENGLISH,
    };
    assert_eq!(calculate("(5 usd/gal) z", &env, None), None);
    assert_eq!(calculate("(-5 usd/gal) z", &env, None), None);
}

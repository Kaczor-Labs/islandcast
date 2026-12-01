// Ported from Tinycast, Tinycast/Features/Calculator/Service/CurrencyRateStore.swift,
// commit 1b238e140be0f1e94072da5cc96119d88c296979, AGPL-3.0-or-later.

//! Current macOS formatting and manual exchange-rate refresh.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use islandcast_core::downloads_extras::Cancellation;
use islandcast_core::downloads_extras::inline::{
    CalendarNames, Environment, NumberFormat, Rates, WeekRules,
};
use objc2_foundation::{
    NSArray, NSCalendar, NSDateFormatter, NSLocale, NSNumberFormatter, NSNumberFormatterStyle,
    NSString, NSTimeZone, ns_string,
};

use super::web;

const FIAT: &str = "https://tinycast.dev/api/v1/currencies";

/// Captures the current macOS time, time zone and regional formatting for a search.
pub fn environment(numbers: Option<NumberFormat>) -> Environment {
    let locale = NSLocale::currentLocale();
    let calendar = NSCalendar::currentCalendar();
    let clock =
        NSDateFormatter::dateFormatFromTemplate_options_locale(ns_string!("j"), 0, Some(&locale));
    let twelve_hour_clock = clock.is_some_and(|format| format.to_string().contains('a'));
    let formatter = NSDateFormatter::new();
    formatter.setLocale(Some(&locale));
    let meridiem = twelve_hour_clock.then(|| {
        [
            formatter.AMSymbol().to_string(),
            formatter.PMSymbol().to_string(),
        ]
    });
    Environment {
        unix_seconds: now(),
        time_zone: NSTimeZone::localTimeZone().name().to_string(),
        region: locale.currencyCode().map(|code| code.to_string()),
        twelve_hour_clock,
        meridiem,
        calendar_names: calendar_names(&formatter).map(Arc::new),
        week_rules: WeekRules::new(
            calendar.firstWeekday().saturating_sub(1) as u32,
            calendar.minimumDaysInFirstWeek() as u32,
        )
        .unwrap_or_default(),
        numbers: numbers.unwrap_or_else(|| {
            let formatter = NSNumberFormatter::new();
            formatter.setLocale(Some(&locale));
            formatter.setNumberStyle(NSNumberFormatterStyle::DecimalStyle);
            NumberFormat::from_separators(
                &locale.decimalSeparator().to_string(),
                Some(&locale.groupingSeparator().to_string()),
                formatter.groupingSize(),
                formatter.secondaryGroupingSize(),
            )
            .unwrap_or(NumberFormat::ENGLISH)
        }),
    }
}

fn calendar_names(formatter: &NSDateFormatter) -> Option<CalendarNames> {
    fn names<const N: usize>(symbols: &NSArray<NSString>) -> Option<[String; N]> {
        symbols
            .iter()
            .map(|symbol| symbol.to_string())
            .collect::<Vec<_>>()
            .try_into()
            .ok()
    }

    Some(CalendarNames {
        months: names(&formatter.monthSymbols())?,
        short_months: names(&formatter.shortMonthSymbols())?,
        weekdays: names(&formatter.weekdaySymbols())?,
        short_weekdays: names(&formatter.shortWeekdaySymbols())?,
    })
}

/// A network or parsing failure while refreshing calculator exchange rates.
#[derive(Clone, Copy, Debug, thiserror::Error, PartialEq, Eq)]
#[error("exchange rates could not be refreshed")]
pub struct RefreshError;

/// Obtains a fresh rate table, whose completeness flag controls whether it should be saved.
pub fn refresh(cancellation: &Cancellation) -> Result<(Rates, bool), RefreshError> {
    let body = |url| {
        web::http(url, Duration::from_secs(20), 1024 * 1024, cancellation, &[])
            .ok()
            .filter(|reply| reply.status == 200)
            .map(|reply| reply.body)
    };
    let coins = format!(
        "https://tinycast.dev/api/v1/currencies/crypto?symbols={}",
        Rates::crypto_codes().join(",")
    );
    let (fiat, crypto) = std::thread::scope(|scope| {
        let coin_request = scope.spawn(|| body(&coins));
        let fiat = body(FIAT);
        (fiat, coin_request.join().ok().flatten())
    });
    let fiat = fiat.ok_or(RefreshError)?;
    if cancellation.is_cancelled() {
        return Err(RefreshError);
    }
    Rates::from_feeds(&fiat, crypto.as_deref(), now()).ok_or(RefreshError)
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
        .unwrap_or_default()
}

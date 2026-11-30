// Ported from Tinycast, Tinycast/Features/Calculator/Service/CurrencyRateStore.swift,
// commit 1b238e140be0f1e94072da5cc96119d88c296979, AGPL-3.0-or-later.

//! Current macOS formatting and manual exchange-rate refresh.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use islandcast_core::downloads_extras::Cancellation;
use islandcast_core::downloads_extras::inline::{Environment, NumberFormat, Rates};
use objc2_foundation::{NSDateFormatter, NSLocale, NSTimeZone, ns_string};

use super::web;

const FIAT: &str = "https://tinycast.dev/api/v1/currencies";
const COINS: &str = "https://tinycast.dev/api/v1/currencies/crypto?symbols=ADA,AVAX,BCH,BNB,BSV,BTC,DASH,DOGE,DOT,EOS,ETC,ETH,LTC,LUNA,NEO,POL,SHIB,SOL,TRX,USDT,XLM,XMR,XRP";

/// Captures the current macOS time, time zone and regional formatting for a search.
pub fn environment(numbers: Option<NumberFormat>) -> Environment {
    let locale = NSLocale::currentLocale();
    let clock =
        NSDateFormatter::dateFormatFromTemplate_options_locale(ns_string!("j"), 0, Some(&locale));
    Environment {
        unix_seconds: now(),
        time_zone: NSTimeZone::localTimeZone().name().to_string(),
        region: locale.regionCode().map(|code| code.to_string()),
        twelve_hour_clock: clock.is_some_and(|format| format.to_string().contains('a')),
        numbers: numbers.unwrap_or_else(|| {
            if locale.decimalSeparator().to_string() == "," {
                NumberFormat::DecimalComma
            } else {
                NumberFormat::English
            }
        }),
    }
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
    let fiat = body(FIAT).ok_or(RefreshError)?;
    let crypto = body(COINS);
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

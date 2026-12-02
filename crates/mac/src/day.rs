//! The Day page's reads: three public feeds over HTTPS and today's Calendar events.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;

use block2::RcBlock;
use islandcast_core::day::agenda::{CalendarAccess, DayEvent};
use objc2::runtime::Bool;
use objc2_event_kit::{EKAuthorizationStatus, EKEntityType, EKEventStore};
use objc2_foundation::{NSDate, NSError, NSLocale, NSUserDefaults, ns_string};
use url::Url;

/// The only hosts the page reads, each over HTTPS on its default port.
const HOSTS: [&str; 3] = [
    "api.open-meteo.com",
    "geocoding-api.open-meteo.com",
    "query1.finance.yahoo.com",
];
const BODY_LIMIT: usize = 512 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("the Day page does not read this address")]
    Refused,
    #[error("the request failed")]
    Failed,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

fn allowed(address: &str) -> Option<Url> {
    Url::parse(address).ok().filter(|url| {
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && url.host_str().is_some_and(|host| HOSTS.contains(&host))
    })
}

/// One bounded GET: 20 seconds, 512 KB, no proxy, no redirect, no cookies and nothing cached.
///
/// # Errors
///
/// Refuses any address off the three feeds before curl runs; fails on any HTTP error.
pub fn fetch(address: &str) -> Result<Vec<u8>, FetchError> {
    let url = allowed(address).ok_or(FetchError::Refused)?;
    let mut curl = Command::new("/usr/bin/curl")
        .args([
            "--disable",
            "--globoff",
            "--silent",
            "--show-error",
            "--fail",
            "--noproxy",
            "*",
            "--proto",
            "=https",
            "--max-time",
            "20",
            "--max-filesize",
            &BODY_LIMIT.to_string(),
            "--",
            url.as_str(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut body = Vec::new();
    let read = match curl.stdout.take() {
        Some(stdout) => stdout.take(BODY_LIMIT as u64 + 1).read_to_end(&mut body),
        None => Ok(0),
    };
    if read.is_err() || body.len() > BODY_LIMIT {
        let _ = curl.kill();
        let _ = curl.wait();
        return Err(read.err().map_or(FetchError::Failed, FetchError::Io));
    }
    if !curl.wait()?.success() {
        return Err(FetchError::Failed);
    }
    Ok(body)
}

/// Language & Region's temperature unit; without one, the region's measurement system.
pub fn uses_fahrenheit() -> bool {
    let unit =
        NSUserDefaults::standardUserDefaults().stringForKey(ns_string!("AppleTemperatureUnit"));
    match unit {
        Some(unit) => unit.to_string() == "Fahrenheit",
        None => !NSLocale::currentLocale().usesMetricSystem(),
    }
}

fn status() -> EKAuthorizationStatus {
    // SAFETY: a class method that reads the stored answer and never prompts.
    unsafe { EKEventStore::authorizationStatusForEntityType(EKEntityType::Event) }
}

/// Reads where Calendar access stands without asking for it.
pub fn calendar_access() -> CalendarAccess {
    let status = status();
    CalendarAccess {
        needs_access: status == EKAuthorizationStatus::NotDetermined,
        authorized: status == EKAuthorizationStatus::FullAccess,
    }
}

/// Shows macOS's Calendar prompt. Call it only from the user's click; the answer arrives once.
pub fn request_calendar_access() -> mpsc::Receiver<bool> {
    let (sender, answer) = mpsc::sync_channel(1);
    // SAFETY: a plain initialiser; the block below keeps the store until macOS answers.
    let store = unsafe { EKEventStore::new() };
    let kept = store.clone();
    let completion = RcBlock::new(move |granted: Bool, _: *mut NSError| {
        let _ = &kept;
        let _ = sender.try_send(granted.as_bool());
    });
    // SAFETY: the block is valid for the call, and EventKit copies it.
    unsafe { store.requestFullAccessToEventsWithCompletion(RcBlock::as_ptr(&completion)) };
    answer
}

/// The events between two Unix times, read only when access was already granted.
pub fn events(start_unix: i64, end_unix: i64) -> Vec<DayEvent> {
    if status() != EKAuthorizationStatus::FullAccess {
        return Vec::new();
    }
    // SAFETY: access is granted, so creating the store and querying it shows no prompt.
    unsafe {
        let store = EKEventStore::new();
        let start = NSDate::dateWithTimeIntervalSince1970(start_unix as f64);
        let end = NSDate::dateWithTimeIntervalSince1970(end_unix as f64);
        let predicate = store.predicateForEventsWithStartDate_endDate_calendars(&start, &end, None);
        store
            .eventsMatchingPredicate(&predicate)
            .iter()
            .map(|event| {
                let start_unix = event.startDate().timeIntervalSince1970() as i64;
                let identifier = event.eventIdentifier().map(|id| id.to_string());
                DayEvent {
                    // A repeating event shares its identifier across occurrences.
                    id: format!("{}@{start_unix}", identifier.unwrap_or_default()),
                    title: event.title().to_string(),
                    start_unix,
                    end_unix: event.endDate().timeIntervalSince1970() as i64,
                    is_all_day: event.isAllDay(),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_three_feeds_are_fetched_and_only_over_https() {
        for address in [
            "https://api.open-meteo.com/v1/forecast?latitude=1",
            "https://geocoding-api.open-meteo.com/v1/search?name=Oslo",
            "https://query1.finance.yahoo.com/v8/finance/chart/AAPL",
        ] {
            assert!(allowed(address).is_some(), "{address}");
        }
        for address in [
            "http://api.open-meteo.com/v1/forecast",
            "https://api.open-meteo.com.example.test/",
            "https://example.test/?host=api.open-meteo.com",
            "https://user@query1.finance.yahoo.com/",
            "https://query1.finance.yahoo.com:8443/",
            "https://query2.finance.yahoo.com/",
            "file:///etc/hosts",
            "not an address",
        ] {
            assert!(
                matches!(fetch(address), Err(FetchError::Refused)),
                "{address}"
            );
        }
    }
}

//! What is left of today's calendar.

use super::LocalClock;

pub const SHOWN: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayEvent {
    pub id: String,
    pub title: String,
    pub start_unix: i64,
    pub end_unix: i64,
    pub is_all_day: bool,
}

/// Where the app stands with Calendar access. Only a click in Settings asks for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CalendarAccess {
    /// macOS has not asked yet, so asking shows its prompt.
    pub needs_access: bool,
    pub authorized: bool,
}

/// The events of the day that have not ended, each once: all-day ones first, then by start,
/// end and id.
pub fn today_events(
    mut events: Vec<DayEvent>,
    now_unix: i64,
    day_start_unix: i64,
    day_end_unix: i64,
) -> Vec<DayEvent> {
    let from = day_start_unix.max(now_unix);
    events.retain(|event| {
        event.end_unix > event.start_unix
            && event.start_unix < day_end_unix
            && event.end_unix > from
    });
    events.sort_by(|a, b| {
        (!a.is_all_day, a.start_unix, a.end_unix, &a.id).cmp(&(
            !b.is_all_day,
            b.start_unix,
            b.end_unix,
            &b.id,
        ))
    });
    let mut seen = std::collections::HashSet::new();
    events.retain(|event| seen.insert(event.id.clone()));
    events
}

/// The rows the page lists and how many more there are.
pub fn shown(events: &[DayEvent]) -> (&[DayEvent], usize) {
    let count = events.len().min(SHOWN);
    (&events[..count], events.len() - count)
}

/// `All day`, `Now`, `in 12 min` up to 59, or the start time when later.
pub fn countdown(event: &DayEvent, now_unix: i64, clock: &LocalClock) -> String {
    let wait = event.start_unix.saturating_sub(now_unix);
    if event.is_all_day {
        "All day".into()
    } else if wait <= 0 {
        "Now".into()
    } else if wait <= 59 * 60 {
        format!("in {} min", (wait + 59) / 60)
    } else {
        clock.time(event.start_unix)
    }
}

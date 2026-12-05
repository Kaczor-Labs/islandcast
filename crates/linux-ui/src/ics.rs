use std::fs;
use std::path::Path;

use islandcast_core::day::agenda::DayEvent;

use crate::ai_usage_model::days_from_civil;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarEntry {
    pub event: DayEvent,
    pub join_url: Option<String>,
    pub location: Option<String>,
}

pub fn is_safe_http_url(url: &str) -> bool {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    let Some(rest) = rest else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && !host.chars().any(char::is_whitespace)
}

pub fn load_calendar_entries(paths: &[String], local_offset_secs: i32) -> Vec<CalendarEntry> {
    let mut entries = Vec::new();
    for raw in paths {
        let path = Path::new(raw);
        if path.is_file() {
            if let Ok(text) = fs::read_to_string(path) {
                entries.extend(parse_ics(&text, local_offset_secs));
            }
        } else if path.is_dir()
            && let Ok(read) = fs::read_dir(path)
        {
            for dir_entry in read.flatten() {
                let p = dir_entry.path();
                if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ics"))
                    && let Ok(text) = fs::read_to_string(&p)
                {
                    entries.extend(parse_ics(&text, local_offset_secs));
                }
            }
        }
    }
    entries
}

pub fn parse_ics(raw: &str, local_offset_secs: i32) -> Vec<CalendarEntry> {
    let unfolded = unfold_lines(raw);
    let mut out = Vec::new();
    let mut in_event = false;
    let mut uid = String::new();
    let mut summary = String::new();
    let mut start: Option<(i64, bool)> = None;
    let mut end: Option<(i64, bool)> = None;
    let mut url: Option<String> = None;
    let mut location: Option<String> = None;
    let mut description: Option<String> = None;
    let mut seq = 0_usize;

    for line in unfolded {
        if line == "BEGIN:VEVENT" {
            in_event = true;
            uid.clear();
            summary.clear();
            start = None;
            end = None;
            url = None;
            location = None;
            description = None;
            continue;
        }
        if line == "END:VEVENT" {
            if in_event && let Some((start_unix, is_all_day)) = start {
                seq += 1;
                let end_unix = end
                    .map(|(e, _)| e)
                    .filter(|&e| e > start_unix)
                    .unwrap_or_else(|| start_unix + if is_all_day { 86_400 } else { 3_600 });
                let title = if summary.trim().is_empty() {
                    "Untitled event".to_owned()
                } else {
                    unescape_ics(&summary)
                };
                let id = if uid.trim().is_empty() {
                    format!("ics-{seq}-{start_unix}")
                } else {
                    uid.clone()
                };
                let join_url = url
                    .as_deref()
                    .and_then(extract_safe_url)
                    .or_else(|| location.as_deref().and_then(extract_safe_url))
                    .or_else(|| description.as_deref().and_then(extract_safe_url));
                out.push(CalendarEntry {
                    event: DayEvent {
                        id,
                        title,
                        start_unix,
                        end_unix,
                        is_all_day,
                    },
                    join_url,
                    location: location
                        .as_deref()
                        .map(unescape_ics)
                        .filter(|s| !s.is_empty()),
                });
            }
            in_event = false;
            continue;
        }
        if !in_event {
            continue;
        }
        let Some((left, value)) = line.split_once(':') else {
            continue;
        };
        let prop = left.split(';').next().unwrap_or("").to_ascii_uppercase();
        let params = left;
        match prop.as_str() {
            "UID" => uid = value.trim().to_owned(),
            "SUMMARY" => summary = value.trim().to_owned(),
            "DTSTART" => start = parse_ics_time(value.trim(), params, local_offset_secs),
            "DTEND" => end = parse_ics_time(value.trim(), params, local_offset_secs),
            "URL" => url = Some(value.trim().to_owned()),
            "LOCATION" => location = Some(value.trim().to_owned()),
            "DESCRIPTION" => description = Some(value.trim().to_owned()),
            _ => {}
        }
    }
    out
}

fn unfold_lines(raw: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for part in raw.split('\n') {
        let line = part.strip_suffix('\r').unwrap_or(part);
        if let Some(rest) = line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')) {
            if let Some(last) = lines.last_mut() {
                last.push_str(rest);
            }
        } else {
            lines.push(line.to_owned());
        }
    }
    lines
}

fn unescape_ics(s: &str) -> String {
    s.replace("\\n", " ")
        .replace("\\,", ",")
        .replace("\\;", ";")
        .replace("\\\\", "\\")
}

fn parse_ics_time(val: &str, params: &str, local_offset_secs: i32) -> Option<(i64, bool)> {
    let is_date = params.to_ascii_uppercase().contains("VALUE=DATE")
        && !params.to_ascii_uppercase().contains("VALUE=DATE-TIME");
    if is_date || val.len() == 8 {
        let year: i64 = val.get(0..4)?.parse().ok()?;
        let month: u32 = val.get(4..6)?.parse().ok()?;
        let day: u32 = val.get(6..8)?.parse().ok()?;
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        let unix = days_from_civil(year, month, day) * 86_400 - i64::from(local_offset_secs);
        return Some((unix, true));
    }
    if val.len() < 15 || val.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    let year: i64 = val.get(0..4)?.parse().ok()?;
    let month: u32 = val.get(4..6)?.parse().ok()?;
    let day: u32 = val.get(6..8)?.parse().ok()?;
    let hour: i64 = val.get(9..11)?.parse().ok()?;
    let min: i64 = val.get(11..13)?.parse().ok()?;
    let sec: i64 = val.get(13..15)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..24).contains(&hour)
        || !(0..60).contains(&min)
        || !(0..=60).contains(&sec)
    {
        return None;
    }
    let base = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + min * 60 + sec;
    let unix = if val.ends_with('Z') || val.ends_with('z') {
        base
    } else {
        base - i64::from(local_offset_secs)
    };
    Some((unix, false))
}

fn extract_safe_url(text: &str) -> Option<String> {
    let unescaped = unescape_ics(text);
    for token in unescaped.split_whitespace() {
        let cleaned = token
            .trim_matches(|c: char| matches!(c, '<' | '>' | '(' | ')' | '"' | '\'' | ',' | ';'));
        if is_safe_http_url(cleaned) {
            return Some(cleaned.to_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_folded_vevents_all_day_and_safe_join_urls() {
        let ics = "\
BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\n\
UID:standup-1\r\n\
SUMMARY:Morning Stand\r\n up\r\n\
DTSTART:20261205T090000Z\r\n\
DTEND:20261205T093000Z\r\n\
DESCRIPTION:Join at https://meet.example.com/abc-def\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:unsafe-link\r\n\
SUMMARY:All Day Offsite\r\n\
DTSTART;VALUE=DATE:20261205\r\n\
URL:javascript:alert(1)\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let entries = parse_ics(ics, 0);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].event.title, "Morning Standup");
        assert!(!entries[0].event.is_all_day);
        assert_eq!(
            entries[0].join_url.as_deref(),
            Some("https://meet.example.com/abc-def")
        );
        assert_eq!(entries[1].event.title, "All Day Offsite");
        assert!(entries[1].event.is_all_day);
        assert_eq!(entries[1].join_url, None);
    }
}

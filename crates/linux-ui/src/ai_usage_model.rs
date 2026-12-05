use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use islandcast_core::ai_usage::{Provider, Report, Window};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct ProviderUsage {
    pub provider: Provider,
    pub label: String,
    pub plan: Option<String>,
    pub status_text: Option<String>,
    pub auth_help: Option<String>,
    pub stale: bool,
    pub report: Option<Report>,
}

impl ProviderUsage {
    pub fn primary_window(&self) -> Option<&Window> {
        self.report.as_ref()?.windows.first()
    }
}

pub fn omarchy_usage_dir() -> Option<PathBuf> {
    if let Some(state) = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(state);
        if p.is_absolute() {
            return Some(p.join("omarchy").join("agents").join("usage"));
        }
    }
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty())?;
    let p = PathBuf::from(home);
    p.is_absolute().then(|| {
        p.join(".local")
            .join("state")
            .join("omarchy")
            .join("agents")
            .join("usage")
    })
}

pub fn provider_file_stem(provider: Provider) -> &'static str {
    match provider {
        Provider::Antigravity => "agy",
        Provider::Claude => "claude",
        Provider::Codex => "codex",
        Provider::Grok => "grok",
    }
}

pub fn omarchy_collector_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Antigravity => "omarchy-agent-usage-agy",
        Provider::Claude => "omarchy-agent-usage-claude",
        Provider::Codex => "omarchy-agent-usage-codex",
        Provider::Grok => "omarchy-agent-usage-grok",
    }
}

pub fn load_cached_omarchy_usage(dir: &Path) -> Vec<ProviderUsage> {
    let mut out = Vec::new();
    for provider in Provider::ALL {
        let path = dir.join(format!("{}.json", provider_file_stem(provider)));
        if let Ok(text) = fs::read_to_string(&path)
            && let Some(parsed) = parse_omarchy_usage_json(provider, &text)
        {
            out.push(parsed);
        }
    }
    out
}

pub fn parse_omarchy_usage_json(provider: Provider, text: &str) -> Option<ProviderUsage> {
    let value = serde_json::from_str::<Value>(text).ok()?;
    let obj = value.as_object()?;
    let label = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| provider.title())
        .to_owned();
    let plan = obj
        .get("tierLabel")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let status_text = obj
        .get("usageStatusText")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let auth_help = obj
        .get("authHelpText")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let stale = obj
        .get("limitsStale")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let fetched_ms = obj
        .get("limitsFetchedAt")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let observed_at = if fetched_ms > 1_000_000_000_000 {
        fetched_ms / 1000
    } else if fetched_ms > 0 {
        fetched_ms
    } else {
        obj.get("updatedAt")
            .and_then(Value::as_str)
            .and_then(parse_iso_utc_unix)
            .unwrap_or(0)
    };

    let mut windows = Vec::new();
    if let Some(limits) = obj.get("limits").and_then(Value::as_array) {
        for entry in limits {
            let Some(item) = entry.as_object() else {
                continue;
            };
            let w_label = item
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("Quota")
                .to_owned();
            let used = item
                .get("percent")
                .or_else(|| item.get("usedPercent"))
                .and_then(Value::as_f64)
                .map(|v| v.clamp(0.0, 100.0))
                .or_else(|| {
                    item.get("remainingPercent")
                        .and_then(Value::as_f64)
                        .map(|rem| (100.0 - rem).clamp(0.0, 100.0))
                });
            let Some(used_percent) = used else {
                continue;
            };
            let resets_at = item
                .get("resetsAt")
                .and_then(Value::as_str)
                .and_then(parse_iso_utc_unix);
            let minutes = item
                .get("windowMinutes")
                .and_then(Value::as_i64)
                .or_else(|| infer_window_minutes(&w_label));
            let remaining_percent = ((100.0 - used_percent) * 100.0).round() / 100.0;
            windows.push(Window {
                period_type: w_label.to_ascii_lowercase(),
                label: w_label,
                used_percent: (used_percent * 100.0).round() / 100.0,
                remaining_percent: remaining_percent.clamp(0.0, 100.0),
                starts_at: None,
                resets_at,
                minutes,
            });
        }
    }

    let ready = obj.get("ready").and_then(Value::as_bool).unwrap_or(false);
    if !ready && windows.is_empty() && status_text.is_none() {
        return None;
    }

    let report = (!windows.is_empty()).then(|| Report {
        binary_path: omarchy_collector_name(provider).to_owned(),
        observed_at,
        plan: plan.clone(),
        windows,
    });

    Some(ProviderUsage {
        provider,
        label,
        plan,
        status_text,
        auth_help,
        stale,
        report,
    })
}

pub fn refresh_command(provider: Provider) -> Option<Command> {
    let path = std::env::var_os("PATH");
    let collector = omarchy_collector_name(provider);
    if let Some(bin) = islandcast_linux::which(std::ffi::OsStr::new(collector), path.as_deref()) {
        let mut cmd = Command::new(bin);
        cmd.arg("--limits-only");
        if std::env::var_os("OMARCHY_PATH").is_none() && Path::new("/usr/share/omarchy").is_dir() {
            cmd.env("OMARCHY_PATH", "/usr/share/omarchy");
        }
        return Some(cmd);
    }
    None
}

fn infer_window_minutes(label: &str) -> Option<i64> {
    let lower = label.to_ascii_lowercase();
    if lower.contains("5-hour") || lower.contains("5h") || lower.contains("session") {
        Some(300)
    } else if lower.contains("7-day") || lower.contains("week") {
        Some(7 * 24 * 60)
    } else if lower.contains("day") || lower.contains("24h") {
        Some(24 * 60)
    } else {
        None
    }
}

/// Parses an ISO-8601 UTC timestamp like `2026-12-05T14:30:00Z` or `+00:00` into Unix seconds.
pub fn parse_iso_utc_unix(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.len() < 19 {
        return None;
    }
    let bytes = trimmed.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' || (bytes[10] != b'T' && bytes[10] != b' ') {
        return None;
    }
    let year: i64 = trimmed.get(0..4)?.parse().ok()?;
    let month: u32 = trimmed.get(5..7)?.parse().ok()?;
    let day: u32 = trimmed.get(8..10)?.parse().ok()?;
    let hour: i64 = trimmed.get(11..13)?.parse().ok()?;
    let min: i64 = trimmed.get(14..16)?.parse().ok()?;
    let sec: i64 = trimmed.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..24).contains(&hour)
        || !(0..60).contains(&min)
        || !(0..=60).contains(&sec)
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let mut unix = days * 86_400 + hour * 3_600 + min * 60 + sec;

    let tail = trimmed.get(19..)?;
    let tz = tail
        .find(['Z', 'z', '+', '-'])
        .map(|i| &tail[i..])
        .unwrap_or("Z");
    if tz.starts_with('+') || tz.starts_with('-') {
        let sign = if tz.starts_with('+') { 1_i64 } else { -1_i64 };
        let clean: String = tz[1..].chars().filter(|c| c.is_ascii_digit()).collect();
        if clean.len() >= 4 {
            let oh: i64 = clean[0..2].parse().ok()?;
            let om: i64 = clean[2..4].parse().ok()?;
            unix -= sign * (oh * 3_600 + om * 60);
        }
    }
    Some(unix)
}

/// Howard Hinnant civil-to-days algorithm (1970-01-01 == 0).
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_omarchy_46_usage_json_with_limits_and_resets() {
        let sample = r#"{
            "schemaVersion": 1,
            "id": "claude",
            "name": "Claude",
            "updatedAt": "2026-12-05T10:00:00Z",
            "ready": true,
            "tierLabel": "Max",
            "usageStatusText": "",
            "limitsStale": false,
            "limitsFetchedAt": 1796464800000,
            "limits": [
                {"label": "Session (5-hour)", "percent": 42.5, "resetsAt": "2026-12-05T15:00:00Z"},
                {"label": "Weekly (7-day)", "percent": 18.0, "resetsAt": "2026-12-10T00:00:00+00:00"}
            ]
        }"#;
        let parsed = parse_omarchy_usage_json(Provider::Claude, sample).unwrap();
        assert_eq!(parsed.label, "Claude");
        assert_eq!(parsed.plan.as_deref(), Some("Max"));
        let report = parsed.report.unwrap();
        assert_eq!(report.windows.len(), 2);
        assert_eq!(report.windows[0].used_percent, 42.5);
        assert_eq!(report.windows[0].remaining_percent, 57.5);
        assert_eq!(report.windows[0].minutes, Some(300));
        assert!(report.windows[0].resets_at.is_some());
        assert_eq!(report.windows[1].minutes, Some(7 * 24 * 60));
    }

    #[test]
    fn iso_utc_epoch_is_exact() {
        assert_eq!(parse_iso_utc_unix("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_iso_utc_unix("1970-01-02T01:00:00+01:00"),
            Some(86_400)
        );
    }
}

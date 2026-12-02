// Ported from rust-llm-quota (https://github.com/conao3/rust-llm-quota), commit
// 4714a5767396ae3120c86722ca0943b1ddebdec7, src/providers/codex.rs and
// window_duration_label in src/providers/mod.rs. Apache-2.0
// (licenses/rust-llm-quota-Apache-2.0.txt).
//
// Changed in the port: the raw result is not kept, the client names itself Islandcast, reset
// times stay Unix seconds and each window carries its length. Extra limits follow in the order
// of their ids, as Islandcast's JSON maps keep no insertion order.

//! Codex: `account/rateLimits/read` over the `app-server` JSON-RPC.

use std::process::Command;

use serde_json::{Value, json};

use super::{Error, Fetched, Window};

pub(super) fn command(command: &mut Command) {
    command.arg("app-server");
}

pub(super) fn requests() -> Vec<String> {
    vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "clientInfo": { "name": "islandcast", "version": env!("CARGO_PKG_VERSION") }
            }
        })
        .to_string(),
        json!({ "jsonrpc": "2.0", "method": "initialized" }).to_string(),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "account/rateLimits/read",
            "params": {}
        })
        .to_string(),
    ]
}

pub(super) fn is_response(value: &Value) -> bool {
    value.get("id").and_then(Value::as_i64) == Some(2)
}

pub(super) fn window_duration_label(window_minutes: i64) -> Option<String> {
    if window_minutes <= 0 {
        return None;
    }
    let label = match window_minutes {
        300 => "5-hour".to_string(),
        1_440 => "Daily".to_string(),
        10_080 => "Weekly".to_string(),
        43_200 => "Monthly".to_string(),
        m if m < 60 => format!("{m}-minute"),
        m if m < 1_440 => format!("{}-hour", m.saturating_add(30) / 60),
        m => format!("{}-day", m.saturating_add(720) / 1_440),
    };
    Some(label)
}

fn parse_window(prefix: Option<&str>, slot: &str, raw: &Value) -> Option<Window> {
    let obj = raw.as_object()?;
    let used_percent = obj
        .get("usedPercent")
        .or_else(|| obj.get("used_percent"))
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)?;
    let window_minutes = obj
        .get("windowDurationMins")
        .or_else(|| obj.get("window_minutes"))
        .and_then(Value::as_i64)?;
    let duration_label = window_duration_label(window_minutes)?;
    let resets_at = obj
        .get("resetsAt")
        .or_else(|| obj.get("resets_at"))
        .and_then(Value::as_i64)
        .filter(|ts| *ts > 0);

    let period_type = match prefix {
        Some(name) => format!("{name}_{slot}_{window_minutes}m"),
        None => format!("{slot}_{window_minutes}m"),
    };
    let label = match prefix {
        Some(name) => format!("{name} · {duration_label}"),
        None => duration_label,
    };
    Some(
        Window::from_used(period_type, label, used_percent, resets_at)
            .lasting(Some(window_minutes)),
    )
}

pub(super) fn parse_rpc_response(envelope: &Value) -> Result<Fetched, Error> {
    if let Some(error) = envelope.get("error") {
        let msg = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("account/rateLimits/read failed");
        return Err(Error::Target(format!("codex CLI error: {msg}")));
    }

    let result = envelope
        .get("result")
        .ok_or_else(|| Error::Target("codex CLI response missing result".into()))?;
    let rate_limits = result
        .get("rateLimits")
        .ok_or_else(|| Error::Target("codex CLI response missing rateLimits".into()))?;
    let plan = rate_limits
        .get("planType")
        .and_then(Value::as_str)
        .map(str::to_string);

    let mut windows = Vec::new();
    for slot in ["primary", "secondary"] {
        if let Some(raw) = rate_limits.get(slot)
            && let Some(window) = parse_window(None, slot, raw)
        {
            windows.push(window);
        }
    }

    if let Some(by_id) = result.get("rateLimitsByLimitId").and_then(Value::as_object) {
        for (limit_id, entry) in by_id {
            if limit_id == "codex" {
                continue;
            }
            let display_prefix = entry
                .get("limitName")
                .and_then(Value::as_str)
                .unwrap_or(limit_id.as_str());
            for slot in ["primary", "secondary"] {
                if let Some(raw) = entry.get(slot)
                    && let Some(window) = parse_window(Some(display_prefix), slot, raw)
                {
                    windows.push(window);
                }
            }
        }
    }

    if windows.is_empty() {
        return Err(Error::Target(
            "codex CLI returned no rate limit windows (not logged in or no active limits)".into(),
        ));
    }

    Ok(Fetched { plan, windows })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_codex_rate_limits_response() {
        let sample = json!({
            "id": 2,
            "result": {
                "rateLimits": {
                    "limitId": "codex",
                    "primary": {
                        "usedPercent": 22,
                        "windowDurationMins": 10080,
                        "resetsAt": 1796345546
                    },
                    "secondary": null,
                    "planType": "prolite"
                },
                "rateLimitsByLimitId": {
                    "codex": {
                        "limitId": "codex",
                        "primary": {
                            "usedPercent": 22,
                            "windowDurationMins": 10080,
                            "resetsAt": 1796345546
                        }
                    }
                }
            }
        });

        assert!(is_response(&sample));
        let parsed = parse_rpc_response(&sample).expect("parses");
        assert_eq!(parsed.plan.as_deref(), Some("prolite"));
        assert_eq!(parsed.windows.len(), 1);
        assert_eq!(parsed.windows[0].period_type, "primary_10080m");
        assert_eq!(parsed.windows[0].label, "Weekly");
        assert_eq!(parsed.windows[0].used_percent, 22.0);
        assert_eq!(parsed.windows[0].remaining_percent, 78.0);
        assert_eq!(parsed.windows[0].resets_at, Some(1_796_345_546));
        assert_eq!(parsed.windows[0].minutes, Some(10_080));
    }

    #[test]
    fn labels_window_lengths_and_rejects_errors() {
        let labels: Vec<_> = [0, 45, 300, 1_440, 4_320, 10_080]
            .map(window_duration_label)
            .into();
        assert_eq!(
            labels,
            [
                None,
                Some("45-minute".into()),
                Some("5-hour".into()),
                Some("Daily".into()),
                Some("3-day".into()),
                Some("Weekly".into())
            ]
        );
        let failed = json!({ "id": 2, "error": { "message": "not signed in" } });
        assert!(
            matches!(parse_rpc_response(&failed), Err(Error::Target(message)) if message.contains("not signed in"))
        );
        assert_eq!(
            window_duration_label(i64::MAX),
            Some("6405119470038038-day".into())
        );
        let negative = json!({ "id": 2, "result": { "rateLimits": {
            "primary": { "usedPercent": -5, "windowDurationMins": 300 }
        } } });
        assert!(matches!(
            parse_rpc_response(&negative),
            Err(Error::Target(_))
        ));
        let empty = json!({ "id": 2, "result": { "rateLimits": {} } });
        assert!(matches!(parse_rpc_response(&empty), Err(Error::Target(_))));
    }
}

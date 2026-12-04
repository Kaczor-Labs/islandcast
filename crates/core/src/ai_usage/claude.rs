// Ported from rust-llm-quota (https://github.com/conao3/rust-llm-quota), commit
// 4714a5767396ae3120c86722ca0943b1ddebdec7, src/providers/claude.rs. Apache-2.0
// (licenses/rust-llm-quota-Apache-2.0.txt).
//
// Changed in the port: the raw payload is not kept, reset times are Unix seconds and each window
// carries its length.

//! Claude Code: a `get_usage` control request over `stream-json`.

use std::process::Command;

use serde_json::{Map, Value, json};

use super::{Error, Fetched, Window, timestamp};

pub(super) fn command(command: &mut Command) {
    command
        .args([
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
            "--setting-sources",
            "",
        ])
        .current_dir(std::env::temp_dir())
        .env_remove("ELECTRON_RUN_AS_NODE");
}

pub(super) fn requests() -> Vec<String> {
    ["initialize", "get_usage"]
        .iter()
        .zip(["1", "2"])
        .map(|(subtype, id)| {
            json!({
                "type": "control_request",
                "request_id": id,
                "request": { "subtype": subtype }
            })
            .to_string()
        })
        .collect()
}

pub(super) fn is_response(value: &Value) -> bool {
    value.get("type").and_then(Value::as_str) == Some("control_response")
        && value
            .pointer("/response/request_id")
            .and_then(Value::as_str)
            == Some("2")
}

fn push_unique(
    windows: &mut Vec<Window>,
    period_type: String,
    label: String,
    minutes: i64,
    limit: &Map<String, Value>,
    used_key: &str,
) {
    let Some(used) = limit
        .get(used_key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
    else {
        return;
    };
    if windows
        .iter()
        .any(|window| window.period_type == period_type)
    {
        return;
    }
    let resets_at = limit
        .get("resets_at")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(timestamp);
    windows.push(Window::from_used(period_type, label, used, resets_at).lasting(Some(minutes)));
}

pub(super) fn parse_control_response(envelope: &Value) -> Result<Fetched, Error> {
    let subtype = envelope
        .pointer("/response/subtype")
        .and_then(Value::as_str)
        .unwrap_or("");
    if subtype != "success" {
        let err_msg = envelope
            .pointer("/response/error")
            .and_then(Value::as_str)
            .unwrap_or("control_request get_usage failed");
        return Err(Error::Target(format!("claude CLI error: {err_msg}")));
    }

    let payload = envelope
        .pointer("/response/response")
        .ok_or_else(|| Error::Target("claude CLI response missing payload".into()))?;

    let available = payload
        .get("rate_limits_available")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !available {
        return Err(Error::Target(
            "claude CLI reported rate_limits_available=false (not logged in to a subscription or rate limits unavailable)".into(),
        ));
    }

    let rate_limits = payload
        .get("rate_limits")
        .and_then(Value::as_object)
        .ok_or_else(|| Error::Target("claude CLI response missing rate_limits".into()))?;

    let plan = payload
        .get("subscription_type")
        .and_then(Value::as_str)
        .map(str::to_string);

    let mut windows = Vec::new();
    let week = 10_080;

    if let Some(five) = rate_limits.get("five_hour").and_then(Value::as_object) {
        push_unique(
            &mut windows,
            "five_hour".into(),
            "5-hour".into(),
            300,
            five,
            "utilization",
        );
    }

    let limits: Vec<&Map<String, Value>> = rate_limits
        .get("limits")
        .and_then(Value::as_array)
        .map(|limits| limits.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default();
    fn kind(limit: &Map<String, Value>) -> Option<&str> {
        limit.get("kind").and_then(Value::as_str)
    }

    for limit in limits
        .iter()
        .filter(|limit| kind(limit) == Some("weekly_all"))
    {
        push_unique(
            &mut windows,
            "seven_day".into(),
            "Weekly".into(),
            week,
            limit,
            "percent",
        );
    }

    if let Some(seven) = rate_limits.get("seven_day").and_then(Value::as_object) {
        push_unique(
            &mut windows,
            "seven_day".into(),
            "Weekly".into(),
            week,
            seven,
            "utilization",
        );
    }

    for limit in limits
        .iter()
        .filter(|limit| kind(limit) == Some("weekly_scoped"))
    {
        let scope = limit.get("scope");
        if scope
            .and_then(|scope| scope.get("surface"))
            .is_some_and(|value| !value.is_null())
        {
            continue;
        }
        let Some(display_name) = scope
            .and_then(|scope| scope.pointer("/model/display_name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        push_unique(
            &mut windows,
            format!("seven_day_model_{}", display_name.to_ascii_lowercase()),
            format!("Weekly · {display_name}"),
            week,
            limit,
            "percent",
        );
    }

    if limits.is_empty() {
        for (key, label) in [
            ("seven_day_opus", "Weekly · Opus"),
            ("seven_day_sonnet", "Weekly · Sonnet"),
        ] {
            if let Some(scoped) = rate_limits.get(key).and_then(Value::as_object) {
                push_unique(
                    &mut windows,
                    key.into(),
                    label.into(),
                    week,
                    scoped,
                    "utilization",
                );
            }
        }
    }

    Ok(Fetched { plan, windows })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_claude_get_usage_response() {
        let sample = json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": "2",
                "response": {
                    "subscription_type": "max",
                    "rate_limits_available": true,
                    "rate_limits": {
                        "five_hour": null,
                        "seven_day": {
                            "utilization": 32,
                            "resets_at": "2026-12-05T20:00:00.383065+00:00"
                        },
                        "limits": [
                            {
                                "kind": "weekly_all",
                                "percent": 32,
                                "resets_at": "2026-12-05T20:00:00.383065+00:00",
                                "scope": null
                            },
                            {
                                "kind": "weekly_scoped",
                                "percent": 11,
                                "resets_at": "2026-12-05T20:00:00.383230+00:00",
                                "scope": {
                                    "model": { "display_name": "Fable" },
                                    "surface": null
                                }
                            }
                        ]
                    }
                }
            }
        });

        assert!(is_response(&sample));
        let parsed = parse_control_response(&sample).expect("parses");
        assert_eq!(parsed.plan.as_deref(), Some("max"));
        assert_eq!(parsed.windows.len(), 2);
        assert_eq!(parsed.windows[0].period_type, "seven_day");
        assert_eq!(parsed.windows[0].used_percent, 32.0);
        assert_eq!(parsed.windows[0].remaining_percent, 68.0);
        assert_eq!(parsed.windows[0].resets_at, Some(1_796_500_800));
        assert_eq!(parsed.windows[1].period_type, "seven_day_model_fable");
        assert_eq!(parsed.windows[1].label, "Weekly · Fable");
        assert_eq!(parsed.windows[1].used_percent, 11.0);
    }

    #[test]
    fn rejects_unavailable_rate_limits_and_errors() {
        let unavailable = json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": "2",
                "response": { "rate_limits_available": false, "rate_limits": null }
            }
        });
        assert!(matches!(
            parse_control_response(&unavailable),
            Err(Error::Target(_))
        ));
        let failed = json!({ "response": { "subtype": "error", "error": "nope" } });
        assert!(
            matches!(parse_control_response(&failed), Err(Error::Target(message)) if message.contains("nope"))
        );
    }
}

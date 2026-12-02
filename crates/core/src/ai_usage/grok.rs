// Ported from rust-llm-quota (https://github.com/conao3/rust-llm-quota), commit
// 4714a5767396ae3120c86722ca0943b1ddebdec7, src/providers/grok.rs. Apache-2.0
// (licenses/rust-llm-quota-Apache-2.0.txt).
//
// Changed in the port: the raw result is not kept, the client names itself Islandcast and the
// period's start and end are Unix seconds.

//! Grok: `_x.ai/billing` over `agent stdio` (ACP).

use std::process::Command;

use serde_json::{Value, json};

use super::{Error, Fetched, Window, timestamp};

pub(super) fn command(command: &mut Command) {
    command.args(["agent", "stdio"]);
}

pub(super) fn requests() -> Vec<String> {
    vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {},
                "clientInfo": { "name": "islandcast", "version": env!("CARGO_PKG_VERSION") }
            }
        })
        .to_string(),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "_x.ai/billing", "params": {} }).to_string(),
    ]
}

pub(super) fn parse_billing_response(envelope: &Value) -> Result<Fetched, Error> {
    let target = |message: &str| Error::Target(message.to_owned());
    if let Some(error) = envelope.get("error") {
        let msg = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("_x.ai/billing failed");
        return Err(Error::Target(format!("grok CLI error: {msg}")));
    }

    let result = envelope
        .get("result")
        .ok_or_else(|| target("grok CLI response missing result"))?;
    let plan = result
        .get("subscription_tier")
        .and_then(Value::as_str)
        .map(str::to_string);
    let config = result
        .get("config")
        .and_then(Value::as_object)
        .ok_or_else(|| target("grok CLI billing response missing config"))?;
    let used_percent = config
        .get("creditUsagePercent")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
        .ok_or_else(|| target("grok CLI billing response missing creditUsagePercent"))?;
    let period = config
        .get("currentPeriod")
        .and_then(Value::as_object)
        .ok_or_else(|| target("grok CLI billing response missing currentPeriod"))?;
    let text = |key: &str| {
        period
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let period_type = text("type")
        .ok_or_else(|| target("grok CLI billing response missing currentPeriod.type"))?;
    let label = match period_type {
        "USAGE_PERIOD_TYPE_WEEKLY" => "Weekly",
        _ => "Current period",
    };

    let mut window = Window::from_used(
        period_type,
        label,
        used_percent,
        text("end").and_then(timestamp),
    );
    window.starts_at = text("start").and_then(timestamp);
    Ok(Fetched {
        plan,
        windows: vec![window],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_grok_billing_response() {
        let sample = json!({
            "id": 2,
            "result": {
                "subscription_tier": "SuperGrok Heavy",
                "config": {
                    "creditUsagePercent": 42.5,
                    "currentPeriod": {
                        "type": "USAGE_PERIOD_TYPE_WEEKLY",
                        "start": "2026-11-25T00:00:00Z",
                        "end": "2026-12-02T00:00:00Z"
                    }
                }
            }
        });

        let parsed = parse_billing_response(&sample).expect("parses");
        assert_eq!(parsed.plan.as_deref(), Some("SuperGrok Heavy"));
        assert_eq!(parsed.windows.len(), 1);
        assert_eq!(parsed.windows[0].label, "Weekly");
        assert_eq!(parsed.windows[0].used_percent, 42.5);
        assert_eq!(parsed.windows[0].remaining_percent, 57.5);
        assert_eq!(parsed.windows[0].starts_at, Some(1_795_564_800));
        assert_eq!(parsed.windows[0].resets_at, Some(1_796_169_600));
    }
}

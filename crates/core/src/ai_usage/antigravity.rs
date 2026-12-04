// Ported from rust-llm-quota (https://github.com/conao3/rust-llm-quota), commit
// 4714a5767396ae3120c86722ca0943b1ddebdec7, src/providers/antigravity.rs. Apache-2.0
// (licenses/rust-llm-quota-Apache-2.0.txt).
//
// Changed in the port: the raw rows are not kept, reset times are Unix seconds and each window
// carries its length.

//! Antigravity: `agy -p /usage` prints one tab-separated row per limit.

use std::process::Command;

use super::{Error, Fetched, Window, timestamp};

pub(super) fn command(command: &mut Command) {
    command
        .args(["-p", "/usage"])
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "1");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().eq_ignore_ascii_case("GOOGLE_API_KEY") {
            command.env_remove(&key);
        }
    }
}

/// How much of an unreadable answer an error quotes.
const PREVIEW_CHARS: usize = 200;

fn slugify(value: &str) -> String {
    let mut out = String::new();
    let mut prev_sep = false;
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if !prev_sep && !out.is_empty() {
            out.push('_');
            prev_sep = true;
        }
    }
    out.trim_end_matches('_').to_string()
}

fn family_info(group: &str) -> (String, String) {
    match group {
        "Gemini Models" => ("gemini".to_string(), "Gemini".to_string()),
        "Claude and GPT models" => ("claude_gpt".to_string(), "Claude & GPT".to_string()),
        other => (slugify(other), other.to_string()),
    }
}

fn window_info(label: &str) -> Option<(&'static str, &'static str, i64)> {
    match label {
        "Weekly Limit Remaining" => Some(("weekly", "Weekly", 10_080)),
        "Five Hour Limit Remaining" => Some(("5h", "5-hour", 300)),
        _ => None,
    }
}

pub(super) fn parse_usage_output(stdout: &str) -> Result<Fetched, Error> {
    let mut windows: Vec<Window> = Vec::new();

    for line in stdout.lines() {
        let line = line.trim_end_matches('\r');
        let cols: Vec<&str> = line.split('\t').collect();
        let [group, window_label, remaining_str, reset_str] = cols[..] else {
            continue;
        };
        let (group, window_label) = (group.trim(), window_label.trim());
        let Some(remaining_num) = remaining_str.trim().strip_suffix('%') else {
            continue;
        };
        let Ok(remaining) = remaining_num.parse::<f64>() else {
            continue;
        };
        if !remaining.is_finite() || !(0.0..=100.0).contains(&remaining) {
            continue;
        }

        let (family_slug, family_label) = family_info(group);
        let (window_slug, window_short, minutes) = match window_info(window_label) {
            Some((slug, short, minutes)) => (slug.to_string(), short.to_string(), Some(minutes)),
            None => (slugify(window_label), window_label.to_string(), None),
        };
        let reset_str = reset_str.trim();
        let resets_at = if reset_str.is_empty() || reset_str == "1970-01-01T00:00:00Z" {
            None
        } else {
            timestamp(reset_str)
        };

        let window = Window::from_remaining(
            format!("{family_slug}_{window_slug}"),
            format!("{family_label} · {window_short}"),
            remaining,
            resets_at,
        )
        .lasting(minutes);
        match windows
            .iter_mut()
            .find(|existing| existing.period_type == window.period_type)
        {
            Some(existing) => *existing = window,
            None => windows.push(window),
        }
    }

    if windows.is_empty() {
        let preview = stdout.trim();
        let preview = match preview.char_indices().nth(PREVIEW_CHARS) {
            Some((cut, _)) => format!("{}…", &preview[..cut]),
            None => preview.to_owned(),
        };
        return Err(Error::Target(if preview.is_empty() {
            "antigravity CLI returned no quota rows".to_string()
        } else {
            format!("antigravity CLI returned no parseable quota rows: {preview}")
        }));
    }

    Ok(Fetched {
        plan: None,
        windows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tab_delimited_usage_output() {
        let sample = "\
Gemini Models\tWeekly Limit Remaining\t92%\t2026-12-06T15:25:30Z\n\
Gemini Models\tFive Hour Limit Remaining\t99%\t2026-12-01T01:31:18Z\n\
Claude and GPT models\tWeekly Limit Remaining\t100%\t1970-01-01T00:00:00Z\n\
Claude and GPT models\tFive Hour Limit Remaining\t100%\t1970-01-01T00:00:00Z\n";

        let windows = parse_usage_output(sample).expect("parses").windows;
        assert_eq!(windows.len(), 4);
        assert_eq!(windows[0].period_type, "gemini_weekly");
        assert_eq!(windows[0].label, "Gemini · Weekly");
        assert_eq!(windows[0].used_percent, 8.0);
        assert_eq!(windows[0].remaining_percent, 92.0);
        assert_eq!(windows[0].resets_at, Some(1_796_570_730));
        assert_eq!(windows[0].minutes, Some(10_080));
        assert_eq!(windows[2].period_type, "claude_gpt_weekly");
        assert_eq!(windows[2].used_percent, 0.0);
        assert_eq!(windows[2].resets_at, None);
    }

    #[test]
    fn a_long_unparseable_answer_is_cut_in_the_error() {
        let noise = "é".repeat(1_000);
        let Err(Error::Target(message)) = parse_usage_output(&noise) else {
            panic!("noise is rejected");
        };
        assert!(
            message.chars().count() < 300,
            "{} chars",
            message.chars().count()
        );
        assert!(message.ends_with('…'), "{message}");
    }

    #[test]
    fn rejects_empty_output() {
        assert!(matches!(parse_usage_output(""), Err(Error::Target(_))));
        assert!(matches!(
            parse_usage_output("Gemini Models\tWeekly\t140%\t\n"),
            Err(Error::Target(_))
        ));
    }
}

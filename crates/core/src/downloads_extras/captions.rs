//! Caption selection, cue normalization, and timestamps.

use std::sync::LazyLock;

use regex::Regex;

static TAGS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<[^>]*>").expect("caption tag pattern is valid"));

/// Converts VTT or SRT cues into spoken text, folding rolling lines.
pub fn plain_text(input: &str, automatic: bool, timestamps: bool) -> String {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();
    let mut timed = Vec::new();
    for cue in normalized.split("\n\n") {
        let mut cue = cue.lines();
        let Some(timing) = cue.find(|line| line.contains(" --> ")) else {
            continue;
        };
        let next: Vec<_> = cue
            .map(|line| {
                html_escape::decode_html_entities(&TAGS.replace_all(line, ""))
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .filter(|line| !line.is_empty())
            .collect();
        let max_overlap = if automatic {
            next.len()
        } else {
            next.len().saturating_sub(1)
        };
        let mut overlap = lines.len().min(max_overlap);
        while overlap > 0 && !lines.ends_with(&next[..overlap]) {
            overlap -= 1;
        }
        let fresh = &next[overlap..];
        if timestamps && !fresh.is_empty() {
            let time = timing
                .split_whitespace()
                .next()
                .unwrap_or("")
                .split(['.', ','])
                .next()
                .unwrap_or("");
            let hours = if time.len() == 5 { "00:" } else { "" };
            timed.push(format!("[{hours}{time}] {}", fresh.join(" ")));
        }
        lines.extend(next.into_iter().skip(overlap));
    }
    if timestamps {
        timed.join("\n")
    } else {
        lines.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_rolling_lines_and_preserves_a_repeated_manual_cue() {
        let cues = "WEBVTT\r\n\r\n00:01.100 --> 00:02.000\r\n<c>Fish &amp; chips</c>\r\n\r\n00:02.000 --> 00:03.000\r\nFish & chips\r\nNow\r\n\r\n00:03.000 --> 00:04.000\r\nNow";
        assert_eq!(
            plain_text(cues, true, true),
            "[00:00:01] Fish & chips\n[00:00:02] Now"
        );
        assert_eq!(plain_text(cues, false, false), "Fish & chips Now Now");
    }
}

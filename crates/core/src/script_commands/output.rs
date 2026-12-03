//! How a finished run is shown, by the script's mode.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::{Card, Mode, OUTPUT_LIMIT, TIMEOUT, Tone};

static ESCAPES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[ -/]*[@-_])")
        .expect("terminal escape pattern is valid")
});

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Exit {
    Code(i32),
    Signal(i32),
    TimedOut,
    /// The script could not be started, with the system's reason.
    Start(String),
}

/// The retained prefix of one output stream.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct OutputCapture {
    bytes: Vec<u8>,
    truncated: bool,
}

impl OutputCapture {
    /// Keeps the part of a chunk that fits. The caller can keep draining after the limit.
    pub fn push(&mut self, bytes: &[u8]) {
        let kept = bytes.len().min(OUTPUT_LIMIT - self.bytes.len());
        self.bytes.extend_from_slice(&bytes[..kept]);
        self.truncated |= kept < bytes.len();
    }
}

/// A run's result. Each stream holds at most [`OUTPUT_LIMIT`] bytes.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Finished {
    pub exit: Exit,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// A stream was longer than the limit and was cut.
    pub truncated: bool,
}

impl Finished {
    /// Combines the bounded stdout and stderr captures with the process exit status.
    #[must_use]
    pub fn from_captures(exit: Exit, stdout: OutputCapture, stderr: OutputCapture) -> Self {
        Self {
            exit,
            stdout: stdout.bytes,
            stderr: stderr.bytes,
            truncated: stdout.truncated || stderr.truncated,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Presentation {
    Nothing,
    /// A scrollable launcher page.
    Page {
        title: String,
        text: String,
    },
    /// A card on the island.
    Card(Card),
}

pub fn presentation(title: &str, mode: Mode, finished: &Finished) -> Presentation {
    let stdout = clean(&finished.stdout);
    let stderr = clean(&finished.stderr);
    let failure = match &finished.exit {
        Exit::Code(0) => None,
        Exit::Code(code) => Some(format!("{title} failed (exit {code})")),
        Exit::Signal(signal) => Some(format!("{title} stopped by signal {signal}")),
        Exit::TimedOut => Some(format!(
            "{title} timed out after {} seconds",
            TIMEOUT.as_secs()
        )),
        Exit::Start(reason) => Some(format!("{title} could not start: {reason}")),
    };
    if mode == Mode::FullOutput {
        let mut text = [stdout.trim_end(), stderr.trim_end()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        for note in [
            finished
                .truncated
                .then(|| format!("Output cut at {} KB.", OUTPUT_LIMIT / 1024)),
            failure,
        ]
        .into_iter()
        .flatten()
        {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&note);
        }
        return Presentation::Page {
            title: title.to_owned(),
            text,
        };
    }
    if let Some(status) = failure {
        let mut card = Card::text(
            last_line(&stderr)
                .or(last_line(&stdout))
                .unwrap_or(&status)
                .to_owned(),
        );
        let subtitle = super::card::line_text(&status);
        if card.title != subtitle {
            card.subtitle = Some(subtitle);
        }
        card.tone = Tone::Danger;
        return Presentation::Card(card);
    }
    match mode {
        Mode::Silent => last_line(&stdout).map_or(Presentation::Nothing, |line| {
            Presentation::Card(Card::text(line.to_owned()))
        }),
        Mode::Compact => {
            Presentation::Card(Card::text(last_line(&stdout).unwrap_or(title).to_owned()))
        }
        Mode::IslandCard => Presentation::Card(Card::from_output(&stdout, title)),
        Mode::FullOutput => Presentation::Nothing,
    }
}

fn clean(bytes: &[u8]) -> String {
    ESCAPES
        .replace_all(&String::from_utf8_lossy(bytes), "")
        .replace("\r\n", "\n")
}

fn last_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).rfind(|line| !line.is_empty())
}

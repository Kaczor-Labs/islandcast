//! Pushes from local tools to the island: the frame on the socket, the command line that
//! writes one, and the board that keeps what is up.
//!
//! A frame is one line of JSON, at most `MAX_FRAME` bytes with its newline:
//! `{"v":1,"event":{"kind":"alert","id":"…","source":"…","title":"…"}}`.

mod board;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

pub use board::{Badge, Board, Entry, Item, MAX_ENTRIES};

/// The frame version this build reads and writes. Any other is refused.
pub const VERSION: u32 = 1;
/// The largest frame, newline included.
pub const MAX_FRAME: usize = 16 * 1024;
pub const MAX_ID: usize = 128;
pub const MAX_SOURCE: usize = 64;
pub const MAX_TITLE: usize = 200;
pub const MAX_DETAIL: usize = 2_000;
pub const MAX_URL: usize = 2_048;
/// A week; longer has to be cleared by hand.
pub const MAX_TTL_SECS: u64 = 7 * 24 * 60 * 60;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    #[default]
    Neutral,
    Success,
    Warning,
    Danger,
}

impl Tone {
    const NAMES: [(&'static str, Self); 4] = [
        ("neutral", Self::Neutral),
        ("success", Self::Success),
        ("warning", Self::Warning),
        ("danger", Self::Danger),
    ];
}

/// What a local tool asks the island to do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PushEvent {
    /// A line that shows on the closed island until its time is up or it is cleared.
    Notice {
        id: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        #[serde(default)]
        tone: Tone,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ttl_secs: Option<u64>,
    },
    /// Work under way; `fraction` is clamped to `0.0..=1.0`.
    Progress {
        id: String,
        title: String,
        fraction: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    /// Something waiting for the user, listed on the island's Waiting page.
    Alert {
        id: String,
        source: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_url: Option<String>,
        #[serde(default)]
        tone: Tone,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ttl_secs: Option<u64>,
    },
    Clear {
        id: String,
    },
    ClearAll,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    v: u32,
    event: PushEvent,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("the frame is larger than {MAX_FRAME} bytes")]
    TooLarge,
    #[error("a frame is one line")]
    NotOneLine,
    #[error("the frame is not a push event: {0}")]
    Malformed(String),
    #[error("frame version {0} is not supported")]
    Version(u32),
    #[error("the frame's {0} is empty, too long or out of range")]
    Invalid(&'static str),
}

/// Reads one frame, with or without its newline, and checks every field.
///
/// # Errors
///
/// Refuses a frame over `MAX_FRAME` bytes, more than one line, JSON that is not a push event
/// (unknown kinds and fields included), another version, and fields out of bounds.
pub fn decode(line: &[u8]) -> Result<PushEvent, FrameError> {
    if line.len() > MAX_FRAME {
        return Err(FrameError::TooLarge);
    }
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.contains(&b'\n') {
        return Err(FrameError::NotOneLine);
    }
    let version = serde_json::from_slice::<serde_json::Value>(line)
        .ok()
        .and_then(|value| value.get("v")?.as_u64());
    if let Some(version) = version
        && version != u64::from(VERSION)
    {
        return Err(FrameError::Version(
            u32::try_from(version).unwrap_or(u32::MAX),
        ));
    }
    let frame: Frame =
        serde_json::from_slice(line).map_err(|error| FrameError::Malformed(error.to_string()))?;
    let mut event = frame.event;
    if let PushEvent::Progress { fraction, .. } = &mut event
        && fraction.is_finite()
    {
        *fraction = fraction.clamp(0.0, 1.0);
    }
    validate(&event)?;
    Ok(event)
}

/// The frame for `event`, newline included.
///
/// # Errors
///
/// Refuses what `decode` would refuse.
pub fn encode(event: &PushEvent) -> Result<String, FrameError> {
    validate(event)?;
    let mut line = serde_json::to_string(&Frame {
        v: VERSION,
        event: event.clone(),
    })
    .map_err(|error| FrameError::Malformed(error.to_string()))?;
    line.push('\n');
    if line.len() > MAX_FRAME {
        return Err(FrameError::TooLarge);
    }
    Ok(line)
}

fn validate(event: &PushEvent) -> Result<(), FrameError> {
    let text = |field, value: &str, max| {
        if value.trim().is_empty() || value.chars().count() > max {
            Err(FrameError::Invalid(field))
        } else {
            Ok(())
        }
    };
    let optional = |field, value: &Option<String>, max| match value {
        Some(value) if value.chars().count() > max => Err(FrameError::Invalid(field)),
        _ => Ok(()),
    };
    let ttl = |value: Option<u64>| match value {
        Some(secs) if secs == 0 || secs > MAX_TTL_SECS => Err(FrameError::Invalid("ttl_secs")),
        _ => Ok(()),
    };
    match event {
        PushEvent::Notice {
            id,
            title,
            detail,
            ttl_secs,
            ..
        } => {
            text("id", id, MAX_ID)?;
            text("title", title, MAX_TITLE)?;
            optional("detail", detail, MAX_DETAIL)?;
            ttl(*ttl_secs)
        }
        PushEvent::Progress {
            id,
            title,
            fraction,
            detail,
        } => {
            text("id", id, MAX_ID)?;
            text("title", title, MAX_TITLE)?;
            optional("detail", detail, MAX_DETAIL)?;
            if fraction.is_finite() {
                Ok(())
            } else {
                Err(FrameError::Invalid("fraction"))
            }
        }
        PushEvent::Alert {
            id,
            source,
            title,
            detail,
            target_url,
            ttl_secs,
            ..
        } => {
            text("id", id, MAX_ID)?;
            text("source", source, MAX_SOURCE)?;
            text("title", title, MAX_TITLE)?;
            optional("detail", detail, MAX_DETAIL)?;
            optional("target_url", target_url, MAX_URL)?;
            ttl(*ttl_secs)
        }
        PushEvent::Clear { id } => text("id", id, MAX_ID),
        PushEvent::ClearAll => Ok(()),
    }
}

/// `url` when it is a web link with a host; every other scheme stays closed.
pub fn openable_url(url: &str) -> Option<&str> {
    let parsed = url::Url::parse(url).ok()?;
    (matches!(parsed.scheme(), "http" | "https") && parsed.host().is_some()).then_some(url)
}

/// Why `islandcast push` could not build an event.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct UsageError(pub String);

/// How to call `islandcast push`.
pub const USAGE: &str = "usage: islandcast push --kind <notice|progress|alert|clear|clear-all> \
[--id ID] [--title TEXT] [--detail TEXT] [--source NAME] [--url URL] \
[--fraction 0..1] [--tone neutral|success|warning|danger] [--ttl SECONDS]";

/// Builds the event the arguments after `push` describe. Each kind takes only its own flags.
///
/// # Errors
///
/// Refuses an unknown or repeated flag, a flag without a value, a flag the kind does not take,
/// a missing required flag, and a value that does not parse.
pub fn parse_push(args: &[String]) -> Result<PushEvent, UsageError> {
    const FLAGS: [&str; 9] = [
        "kind", "id", "title", "detail", "source", "url", "fraction", "tone", "ttl",
    ];
    let usage = |message: String| UsageError(format!("{message}\n{USAGE}"));
    let mut values: [Option<&str>; 9] = [None; 9];
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let slot = flag
            .strip_prefix("--")
            .and_then(|name| FLAGS.iter().position(|known| *known == name))
            .ok_or_else(|| usage(format!("unknown argument {flag}")))?;
        let value = rest
            .next()
            .ok_or_else(|| usage(format!("{flag} needs a value")))?;
        if values[slot].replace(value).is_some() {
            return Err(usage(format!("{flag} is given twice")));
        }
    }
    let [kind, id, title, detail, source, url, fraction, tone, ttl] = values;
    let kind = kind.ok_or_else(|| usage("--kind is required".into()))?;
    let (allowed, required): (&[usize], &[usize]) = match kind {
        "notice" => (&[1, 2, 3, 7, 8], &[1, 2]),
        "progress" => (&[1, 2, 3, 6], &[1, 2, 6]),
        "alert" => (&[1, 2, 3, 4, 5, 7, 8], &[1, 2, 4]),
        "clear" => (&[1], &[1]),
        "clear-all" => (&[], &[]),
        other => return Err(usage(format!("unknown kind {other}"))),
    };
    for (slot, value) in values.iter().enumerate().skip(1) {
        if value.is_some() && !allowed.contains(&slot) {
            return Err(usage(format!("--{} does not go with {kind}", FLAGS[slot])));
        }
        if value.is_none() && required.contains(&slot) {
            return Err(usage(format!("{kind} needs --{}", FLAGS[slot])));
        }
    }
    let owned = |value: Option<&str>| value.map(str::to_owned);
    let id = owned(id).unwrap_or_default();
    let title = owned(title).unwrap_or_default();
    let tone = match tone {
        None => Tone::Neutral,
        Some(name) => Tone::NAMES
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, tone)| *tone)
            .ok_or_else(|| usage(format!("unknown tone {name}")))?,
    };
    let ttl_secs = ttl
        .map(|text| text.parse::<u64>())
        .transpose()
        .map_err(|_| usage("--ttl takes whole seconds".into()))?;
    let event = match kind {
        "notice" => PushEvent::Notice {
            id,
            title,
            detail: owned(detail),
            tone,
            ttl_secs,
        },
        "progress" => PushEvent::Progress {
            id,
            title,
            fraction: fraction
                .and_then(|text| text.parse::<f64>().ok())
                .filter(|fraction| fraction.is_finite())
                .ok_or_else(|| usage("--fraction takes a number from 0 to 1".into()))?
                .clamp(0.0, 1.0),
            detail: owned(detail),
        },
        "alert" => PushEvent::Alert {
            id,
            source: owned(source).unwrap_or_default(),
            title,
            detail: owned(detail),
            target_url: owned(url),
            tone,
            ttl_secs,
        },
        "clear" => PushEvent::Clear { id },
        _ => PushEvent::ClearAll,
    };
    validate(&event).map_err(|error| usage(error.to_string()))?;
    Ok(event)
}

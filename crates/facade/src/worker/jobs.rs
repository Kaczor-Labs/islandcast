use std::ffi::OsStr;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::process::{Command, Stdio};

use core_rules::worker::Kind;
use core_rules::{capture, dictation, file_search, url_cleaner};
use serde::Deserialize;

use super::serve::Control;

pub(super) fn run(kind: Kind, bytes: &[u8], control: &Control) -> io::Result<Vec<u8>> {
    match kind {
        Kind::Index => Ok(file_search::name_mask(text(bytes)?).to_be_bytes().to_vec()),
        Kind::Speech => speech(bytes, control),
        Kind::Web => match url_cleaner::clean(text(bytes)?) {
            url_cleaner::Outcome::Cleaned(url) => Ok(url.into_bytes()),
            url_cleaner::Outcome::AlreadyClean => Ok(text(bytes)?.trim().as_bytes().to_vec()),
            url_cleaner::Outcome::NotUrl => Err(input("expected an HTTP or HTTPS address")),
        },
        Kind::Media => {
            let [w0, w1, w2, w3, h0, h1, h2, h3, pixels @ ..] = bytes else {
                return Err(input("missing RGBA dimensions"));
            };
            let width = u32::from_be_bytes([*w0, *w1, *w2, *w3]);
            let height = u32::from_be_bytes([*h0, *h1, *h2, *h3]);
            capture::Image::new(width, height, 1.0, pixels.to_vec())
                .and_then(|image| image.png())
                .map_err(io::Error::other)
        }
        Kind::Tools => tools(bytes, control),
    }
}

fn speech(bytes: &[u8], control: &Control) -> io::Result<Vec<u8>> {
    let mut pcm = dictation::Audio::default();
    let mut block = bytes.to_vec();
    let mut samples_received = 0_u32;
    loop {
        let (samples, tail) = block.as_chunks::<4>();
        if !tail.is_empty() || block.len() > core_rules::worker::MAX_PAYLOAD {
            return Err(input("expected a Float32 PCM block"));
        }
        if block.is_empty() {
            break;
        }
        let samples: Vec<_> = samples.iter().copied().map(f32::from_le_bytes).collect();
        if samples.iter().any(|sample| !sample.is_finite()) {
            return Err(input("invalid PCM sample"));
        }
        if pcm.push(&samples) {
            break;
        }
        samples_received += u32::try_from(samples.len()).map_err(io::Error::other)?;
        control.progress(samples_received.to_be_bytes().to_vec());
        block = control.ask(b"pcm".to_vec())?;
    }
    let samples = pcm.into_samples();
    let mut ends = Vec::new();
    for range in dictation::chunk_ranges(&samples, 30 * 16_000) {
        ends.extend_from_slice(
            &u32::try_from(range.end)
                .map_err(io::Error::other)?
                .to_be_bytes(),
        );
    }
    Ok(ends)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tool<'a> {
    executable: &'a str,
    arguments: Vec<String>,
}

fn tools(bytes: &[u8], control: &Control) -> io::Result<Vec<u8>> {
    let tool: Tool<'_> = serde_json::from_slice(bytes).map_err(io::Error::other)?;
    if !Path::new(OsStr::new(tool.executable)).is_absolute() {
        return Err(input("expected an absolute tool executable"));
    }
    if control.cancelled() {
        return Err(io::Error::new(ErrorKind::Interrupted, "tool cancelled"));
    }
    // The Rust duplicate is close-on-exec. Swift also marks the original inherited socket.
    // The tool and its descendants inherit the supervisor-owned worker process group.
    let child = Command::new(tool.executable)
        .args(tool.arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let status = control.wait_for_tool(child)?;
    if status.success() {
        Ok(Vec::new())
    } else {
        Err(io::Error::other(format!("tool exited with {status}")))
    }
}

fn text(bytes: &[u8]) -> io::Result<&str> {
    str::from_utf8(bytes).map_err(io::Error::other)
}

fn input(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, message)
}

// Ported from the Tinycast fork, Tinycast/Features/DictationSharing/Model/DictationServerUpload.swift,
// commit fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use std::ops::Range;

use memchr::memmem;

use super::http::{self, MAX_FILE, Response};

const EXTENSIONS: &[&str] = &[
    "flac", "m4a", "mp3", "mp4", "mpeg", "mpga", "oga", "ogg", "wav", "webm",
];
const LANGUAGES: &[&str] = &[
    "ar", "yue", "zh", "cs", "da", "nl", "en", "fil", "fi", "fr", "de", "el", "hi", "hu", "id",
    "it", "ja", "ko", "mk", "ms", "fa", "pl", "pt", "ro", "ru", "es", "sv", "th", "tr", "vi",
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Format {
    #[default]
    Json,
    Text,
}

pub struct Upload {
    body: Vec<u8>,
    audio: Range<usize>,
    extension: Option<&'static str>,
    format: Format,
}

impl std::fmt::Debug for Upload {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Upload")
            .field("audio_bytes", &self.audio.len())
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
}

impl Upload {
    pub(super) fn parse(body: Vec<u8>, boundary: &str) -> Result<Self, Response> {
        let malformed = || Response::error(400, "Malformed multipart/form-data body.");
        let first = format!("--{boundary}");
        let separator = format!("\r\n{first}");
        let finder = memmem::Finder::new(separator.as_bytes());
        if !body.starts_with(first.as_bytes()) {
            return Err(malformed());
        }
        let mut cursor = first.len();
        let mut audio = None;
        let mut extension = None;
        let mut format = Format::Json;
        loop {
            if let Some(end) = body[cursor..].strip_prefix(b"--") {
                if !end.is_empty() && !end.starts_with(b"\r\n") {
                    return Err(malformed());
                }
                break;
            }
            if !body[cursor..].starts_with(b"\r\n") {
                return Err(malformed());
            }
            cursor += 2;
            let header_window = &body[cursor..body.len().min(cursor + http::MAX_HEAD + 4)];
            let head_len = memmem::find(header_window, b"\r\n\r\n").ok_or_else(malformed)?;
            let headers =
                std::str::from_utf8(&header_window[..head_len]).map_err(|_| malformed())?;
            let start = cursor + head_len + 4;
            let mut search = start;
            let end = loop {
                let found = search + finder.find(&body[search..]).ok_or_else(malformed)?;
                let after = found + separator.len();
                let suffix = &body[after..];
                if suffix.starts_with(b"\r\n") || suffix.starts_with(b"--\r\n") || suffix == b"--" {
                    cursor = after;
                    break found;
                }
                search = after;
            };
            let Some(disposition) = headers.split("\r\n").find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-disposition")
                    .then_some(value)
            }) else {
                continue;
            };
            let mut parts = http::parameters(disposition);
            if !parts
                .next()
                .is_some_and(|kind| kind.eq_ignore_ascii_case("form-data"))
            {
                continue;
            }
            let parts: Vec<_> = parts.collect();
            match http::parameter(parts.iter().copied(), "name") {
                Some("file") => {
                    if audio.is_some() {
                        return Err(malformed());
                    }
                    if end - start > MAX_FILE {
                        return Err(Response::too_large());
                    }
                    let bytes = &body[start..end];
                    if bytes.is_empty() {
                        return Err(Response::error(
                            400,
                            "Attach the audio as a non-empty file field.",
                        ));
                    }
                    if !is_audio_container(bytes) {
                        return Err(unsupported());
                    }
                    if let Some((_, suffix)) = http::parameter(parts.iter().copied(), "filename")
                        .and_then(|filename| filename.rsplit_once('.'))
                    {
                        extension = Some(
                            EXTENSIONS
                                .iter()
                                .copied()
                                .find(|known| suffix.eq_ignore_ascii_case(known))
                                .ok_or_else(unsupported)?,
                        );
                    }
                    audio = Some(start..end);
                }
                Some("language") => {
                    let language = std::str::from_utf8(&body[start..end])
                        .map_err(|_| malformed())?
                        .trim();
                    if !language.is_empty()
                        && !LANGUAGES
                            .iter()
                            .any(|code| language.eq_ignore_ascii_case(code))
                    {
                        return Err(Response::error(
                            400,
                            "Unsupported language. Send a language code such as en or pl.",
                        ));
                    }
                }
                Some("response_format") => {
                    let value = std::str::from_utf8(&body[start..end])
                        .map_err(|_| malformed())?
                        .trim();
                    format = if value.is_empty() || value.eq_ignore_ascii_case("json") {
                        Format::Json
                    } else if value.eq_ignore_ascii_case("text") {
                        Format::Text
                    } else {
                        return Err(Response::error(
                            400,
                            "response_format must be json or text.",
                        ));
                    };
                }
                _ => {}
            }
        }
        let audio = audio
            .ok_or_else(|| Response::error(400, "Attach the audio as a non-empty file field."))?;
        Ok(Self {
            body,
            audio,
            extension,
            format,
        })
    }

    pub fn audio(&self) -> &[u8] {
        &self.body[self.audio.clone()]
    }

    pub fn extension(&self) -> Option<&'static str> {
        self.extension
    }

    pub fn format(&self) -> Format {
        self.format
    }
}

fn is_audio_container(bytes: &[u8]) -> bool {
    (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE"))
        || bytes.starts_with(b"fLaC")
        || bytes.starts_with(b"OggS")
        || bytes.starts_with(b"ID3")
        || bytes.get(4..8) == Some(b"ftyp")
        || bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])
        || matches!(bytes, [0xff, second, ..] if second & 0xe0 == 0xe0)
}

fn unsupported() -> Response {
    Response::error(
        400,
        "Unsupported audio format. Send WAV, M4A, MP3, FLAC, Ogg or WebM.",
    )
}

pub fn check_duration(frames: i64, rate: f64) -> Result<(), Response> {
    if frames <= 0 || !rate.is_finite() || rate <= 0.0 {
        return Err(Response::error(
            400,
            "Islandcast could not decode this audio file.",
        ));
    }
    if frames as f64 / rate > 3600.0 {
        return Err(Response::error(413, "The audio is longer than 60 minutes."));
    }
    Ok(())
}

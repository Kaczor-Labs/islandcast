// Ported from the Tinycast fork, Tinycast/Features/DictationSharing/Model/
// DictationServerHTTP.swift and DictationServerUpload.swift (request reader),
// commit fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use std::collections::HashMap;
use std::io::{self, BufRead, Read};

use serde_json::json;
use subtle::ConstantTimeEq;

use super::Upload;

const MODELS: &str = "/v1/models";
const TRANSCRIPTIONS: &str = "/v1/audio/transcriptions";
pub const MAX_HEAD: usize = 16 << 10;
pub const MAX_FILE: usize = 25 << 20;
pub const MAX_BODY: usize = MAX_FILE + (64 << 10);
pub const CONTINUE: &[u8] = b"HTTP/1.1 100 Continue\r\n\r\n";
const SINGLE_FIELDS: &[&str] = &[
    "authorization",
    "content-length",
    "content-type",
    "host",
    "transfer-encoding",
    "expect",
];

#[derive(Debug)]
pub enum Request {
    Reply(Response),
    Transcribe(Upload),
}

enum Route<'a> {
    Models,
    Form {
        length: usize,
        boundary: &'a str,
        expect_continue: bool,
    },
}

/// Reads one request, rejecting headers before requesting any upload bytes.
/// Calls `before_body` once for an accepted upload, with its 100-continue flag.
pub fn read_request(
    input: impl BufRead,
    token: &str,
    port: u16,
    before_body: impl FnOnce(bool) -> io::Result<()>,
) -> io::Result<Request> {
    read_request_with_token(input, || token, port, before_body)
}

/// Reads the current token after receiving the request head.
pub fn read_request_with_token<T: AsRef<str>>(
    mut input: impl BufRead,
    token: impl FnOnce() -> T,
    port: u16,
    before_body: impl FnOnce(bool) -> io::Result<()>,
) -> io::Result<Request> {
    let mut head = Vec::new();
    let mut limited = (&mut input).take((MAX_HEAD + 4) as u64);
    loop {
        let start = head.len();
        let read = limited.read_until(b'\n', &mut head)?;
        if head.len() > MAX_HEAD + 2 && !head.ends_with(b"\r\n\r\n") {
            return Ok(Request::Reply(Response::error(
                431,
                "Request headers are too large.",
            )));
        }
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
        if read == 0 || !head[start..].ends_with(b"\r\n") {
            if head.len() > MAX_HEAD {
                return Ok(Request::Reply(Response::error(
                    431,
                    "Request headers are too large.",
                )));
            }
            return if read == 0 || !head.ends_with(b"\n") {
                Err(io::ErrorKind::UnexpectedEof.into())
            } else {
                Ok(Request::Reply(malformed()))
            };
        }
    }

    let result = (|| {
        let text = std::str::from_utf8(&head[..head.len() - 4]).map_err(|_| malformed())?;
        let mut lines = text.split("\r\n");
        let request = lines.next().ok_or_else(malformed)?;
        let [method, target, version]: [&str; 3] = request
            .split(' ')
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| malformed())?;
        if !token_name(method)
            || !target.starts_with('/')
            || target.bytes().any(|byte| byte.is_ascii_control())
            || !matches!(version, "HTTP/1.0" | "HTTP/1.1")
        {
            return Err(malformed());
        }
        let mut fields = HashMap::new();
        for line in lines {
            let (name, value) = line.split_once(':').ok_or_else(malformed)?;
            if !token_name(name)
                || value
                    .bytes()
                    .any(|byte| byte.is_ascii_control() && byte != b'\t')
            {
                return Err(malformed());
            }
            let name = name.to_ascii_lowercase();
            if SINGLE_FIELDS.contains(&name.as_str()) && fields.insert(name, value.trim()).is_some()
            {
                return Err(malformed());
            }
        }
        route(
            method,
            target.split('?').next().unwrap_or(target),
            &fields,
            token,
            port,
        )
    })();

    let Route::Form {
        length,
        boundary,
        expect_continue,
    } = (match result {
        Ok(route) => route,
        Err(reply) => return Ok(Request::Reply(reply)),
    })
    else {
        return Ok(Request::Reply(Response::models()));
    };
    before_body(expect_continue && length > 0)?;
    let mut body = Vec::new();
    input.take(length as u64).read_to_end(&mut body)?;
    if body.len() != length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(match Upload::parse(body, boundary) {
        Ok(upload) => Request::Transcribe(upload),
        Err(reply) => Request::Reply(reply),
    })
}

fn token_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^`_|~".contains(&byte))
}

fn route<'a, T: AsRef<str>>(
    method: &str,
    path: &str,
    fields: &HashMap<String, &'a str>,
    token: impl FnOnce() -> T,
    port: u16,
) -> Result<Route<'a>, Response> {
    let field = |name| fields.get(name).copied();
    if !field("host").is_some_and(|host| {
        ["127.0.0.1", "localhost"].into_iter().any(|loopback| {
            host.eq_ignore_ascii_case(loopback)
                || host.split_once(':').is_some_and(|(name, suffix)| {
                    name.eq_ignore_ascii_case(loopback) && suffix == port.to_string()
                })
        })
    }) {
        return Err(Response::error(
            403,
            "Only 127.0.0.1 and localhost are served.",
        ));
    }
    let token = token();
    let token = token.as_ref();
    let authorized = field("authorization")
        .and_then(|value| value.split_once(' '))
        .is_some_and(|(scheme, given)| {
            scheme.eq_ignore_ascii_case("bearer")
                && !token.is_empty()
                && bool::from(token.as_bytes().ct_eq(given.trim().as_bytes()))
        });
    if !authorized {
        return Err(Response::error(401, "Missing or wrong bearer token."));
    }

    match (method, path) {
        ("GET", MODELS) => return Ok(Route::Models),
        ("POST", TRANSCRIPTIONS) => {}
        (_, MODELS | TRANSCRIPTIONS) => return Err(Response::error(405, "Method not allowed.")),
        _ => return Err(Response::error(404, "Not found.")),
    }
    let length_required = || Response::error(411, "Send the request with a Content-Length.");
    if field("transfer-encoding").is_some() {
        return Err(length_required());
    }
    let digits = field("content-length")
        .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(length_required)?;
    let length = digits.parse::<usize>().map_err(|_| Response::too_large())?;
    if length > MAX_BODY {
        return Err(Response::too_large());
    }
    let boundary = field("content-type")
        .and_then(|value| {
            let mut parts = parameters(value);
            if !parts.next()?.eq_ignore_ascii_case("multipart/form-data") {
                return None;
            }
            parameter(parts, "boundary").filter(|boundary| {
                (1..=70).contains(&boundary.len())
                    && !boundary.ends_with(' ')
                    && boundary.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || b"'()+_,-./:=? ".contains(&byte)
                    })
            })
        })
        .ok_or_else(|| Response::error(415, "Send the audio as multipart/form-data."))?;
    Ok(Route::Form {
        length,
        boundary,
        expect_continue: field("expect")
            .is_some_and(|value| value.eq_ignore_ascii_case("100-continue")),
    })
}

pub(super) fn parameters(value: &str) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    value
        .split(move |character| {
            if character == '"' {
                quoted = !quoted;
            }
            character == ';' && !quoted
        })
        .map(str::trim)
}

pub(super) fn parameter<'a>(parts: impl Iterator<Item = &'a str>, name: &str) -> Option<&'a str> {
    parts
        .filter_map(|part| part.split_once('='))
        .find_map(|(key, value)| {
            if !key.trim().eq_ignore_ascii_case(name) {
                return None;
            }
            let value = value.trim();
            Some(
                value
                    .strip_prefix('"')
                    .and_then(|value| value.strip_suffix('"'))
                    .unwrap_or(value),
            )
        })
}

fn malformed() -> Response {
    Response::error(400, "Malformed request.")
}

#[derive(Debug)]
pub struct Response {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
    retry: bool,
}

impl Response {
    fn json(status: u16, value: serde_json::Value) -> Self {
        Self {
            status,
            content_type: "application/json",
            body: value.to_string().into_bytes(),
            retry: false,
        }
    }

    pub fn error(status: u16, message: &str) -> Self {
        let kind = if status < 500 {
            "invalid_request_error"
        } else {
            "server_error"
        };
        Self::json(status, json!({"error":{"message":message,"type":kind}}))
    }

    pub fn busy() -> Self {
        Self {
            retry: true,
            ..Self::error(503, "Islandcast is using the speech model. Retry shortly.")
        }
    }

    pub(super) fn too_large() -> Self {
        Self::error(413, "The audio file is larger than 25 MB.")
    }

    fn models() -> Self {
        Self::json(
            200,
            json!({
                "object": "list",
                "data": [{"id": crate::downloads_extras::speech::DIRECTORY, "object": "model", "owned_by": "islandcast"}]
            }),
        )
    }

    pub fn transcript(text: &str, format: super::Format) -> Self {
        match format {
            super::Format::Json => Self::json(200, json!({"text": text})),
            super::Format::Text => Self {
                status: 200,
                content_type: "text/plain; charset=utf-8",
                body: text.as_bytes().to_vec(),
                retry: false,
            },
        }
    }

    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn body(&self) -> &[u8] {
        &self.body
    }

    pub fn encode(&self) -> Vec<u8> {
        let reason = match self.status {
            200 => "OK",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            405 => "Method Not Allowed",
            411 => "Length Required",
            413 => "Content Too Large",
            415 => "Unsupported Media Type",
            431 => "Request Header Fields Too Large",
            500 => "Internal Server Error",
            503 => "Service Unavailable",
            _ => "Error",
        };
        let mut head = format!(
            "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
            self.status,
            self.content_type,
            self.body.len()
        );
        if self.status == 401 {
            head.push_str("WWW-Authenticate: Bearer\r\n");
        }
        if self.retry {
            head.push_str("Retry-After: 5\r\n");
        }
        head.push_str("\r\n");
        let mut bytes = head.into_bytes();
        bytes.extend_from_slice(&self.body);
        bytes
    }
}

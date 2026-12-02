// Ported from the Tinycast fork, Tests/nc-DictationSharing-server-test.swift,
// commit fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use std::io::{BufReader, Cursor};

use crate::downloads_extras::{Cancellation, media, speech_use::SpeechUse};
use crate::transcription_server::{
    Clients, DEFAULT_PORT, MAX_BODY, MAX_CLIENTS, MAX_FILE, MAX_HEAD, Preferences, Queue,
    QueueError, Request, Response, check_duration, read_request,
};

const TOKEN: &str = "local-test-token";
const WAV: &[u8] = b"RIFF\x00\x00\x00\x00WAVE\x00\xff\r\n--form-suffix";
const MODELS: &str = "/v1/models";
const TRANSCRIPTIONS: &str = "/v1/audio/transcriptions";

fn head(method: &str, path: &str, extra: &str) -> String {
    format!(
        "{method} {path} HTTP/1.1\r\nhOsT: 127.0.0.1:8178\r\nAuthorization: bearer {TOKEN}\r\n{extra}\r\n"
    )
}

fn form(fields: &[(&str, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, bytes) in fields {
        body.extend_from_slice(
            format!("--form\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"--form--\r\n");
    body
}

fn post_head(body_len: usize, extra: &str) -> String {
    head(
        "POST",
        TRANSCRIPTIONS,
        &format!(
            "Content-Length: {body_len}\r\nContent-Type: multipart/form-data; boundary=\"form\"\r\n{extra}"
        ),
    )
}

fn request(bytes: &[u8]) -> Request {
    read_request(
        BufReader::with_capacity(1, Cursor::new(bytes)),
        TOKEN,
        DEFAULT_PORT,
        |_| Ok(()),
    )
    .unwrap()
}

fn status(bytes: &[u8]) -> u16 {
    let Request::Reply(reply) = request(bytes) else {
        panic!("expected HTTP refusal")
    };
    reply.status()
}

#[test]
fn reads_one_byte_at_a_time_and_lists_the_model() {
    let Request::Reply(reply) =
        request(head("GET", "/v1/models?client=test", "X-A: 1\r\nX-A: 2\r\n").as_bytes())
    else {
        panic!("expected model list");
    };
    assert_eq!(reply.status(), 200);
    let json: serde_json::Value = serde_json::from_slice(reply.body()).unwrap();
    assert_eq!(
        json,
        serde_json::json!({"object":"list","data":[{"id":"parakeet-ultra","object":"model","owned_by":"islandcast"}]})
    );
}

#[test]
fn refuses_bad_heads_before_an_upload() {
    for (bytes, code) in [
        (b"GET /\r\n\r\n".to_vec(), 400),
        (vec![b'a'; MAX_HEAD + 1], 431),
        (head("GET", MODELS, "no colon\r\n").into_bytes(), 400),
        (
            head(
                "POST",
                TRANSCRIPTIONS,
                "Content-Length: 1\r\nContent-Length: 2\r\n",
            )
            .into_bytes(),
            400,
        ),
        (
            head("GET", MODELS, "").replace(TOKEN, "wrong").into_bytes(),
            401,
        ),
        (
            head("GET", MODELS, "")
                .replace("127.0.0.1:8178", "example.com")
                .replace(TOKEN, "wrong")
                .into_bytes(),
            403,
        ),
        (head("GET", "/v1/unknown", "").into_bytes(), 404),
        (head("PUT", TRANSCRIPTIONS, "").into_bytes(), 405),
        (
            post_head(100, "Transfer-Encoding: chunked\r\n").into_bytes(),
            411,
        ),
        (post_head(MAX_BODY + 1, "").into_bytes(), 413),
        (
            post_head(10, "")
                .replace("multipart/form-data", "application/json")
                .into_bytes(),
            415,
        ),
    ] {
        assert_eq!(status(&bytes), code);
    }
    let reply = Response::busy().encode();
    assert!(
        std::str::from_utf8(&reply)
            .unwrap()
            .contains("\r\nRetry-After: 5\r\n")
    );
}

#[test]
fn preserves_binary_upload_and_returns_both_transcript_formats() {
    for (format, expected) in [("", r#"{"text":"Cześć \"hi\""}"#), ("TEXT", "Cześć \"hi\"")] {
        let body = form(&[
            ("model", b"ignored"),
            ("file", WAV),
            ("language", b"PL"),
            ("response_format", format.as_bytes()),
        ]);
        let mut bytes = post_head(body.len(), "Expect: 100-continue\r\n").into_bytes();
        bytes.extend_from_slice(&body);
        let mut continuations = 0;
        let request = read_request(
            BufReader::with_capacity(1, Cursor::new(bytes)),
            TOKEN,
            DEFAULT_PORT,
            |expect_continue| {
                continuations += usize::from(expect_continue);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(continuations, 1);
        let Request::Transcribe(upload) = request else {
            panic!("expected audio")
        };
        assert_eq!(upload.audio(), WAV);
        let reply = Response::transcript("Cześć \"hi\"", upload.format());
        assert_eq!(reply.status(), 200);
        assert_eq!(reply.body(), expected.as_bytes());
        assert!(
            std::str::from_utf8(&reply.encode())
                .unwrap()
                .contains(if format.is_empty() {
                    "Content-Type: application/json"
                } else {
                    "Content-Type: text/plain; charset=utf-8"
                })
        );
    }
}

#[test]
fn refuses_malformed_or_unbounded_audio() {
    let mut large = b"--form\r\nContent-Disposition: form-data; name=\"file\"\r\n\r\n".to_vec();
    large.resize(large.len() + MAX_FILE + 1, 0);
    large.extend_from_slice(b"\r\n--form--\r\n");
    assert_eq!(
        super::Upload::parse(large, "form").unwrap_err().status(),
        413
    );
    for (body, code) in [
        (form(&[("model", b"ignored")]), 400),
        (form(&[("file", b"")]), 400),
        (form(&[("file", b"RIFF\x00\x00\x00\x00AVI ")]), 400),
        (form(&[("file", WAV), ("language", b"xx")]), 400),
        (form(&[("file", WAV), ("response_format", b"srt")]), 400),
        (form(&[("file", WAV), ("file", WAV)]), 400),
        (form(&[("file", WAV)])[..WAV.len() + 10].to_vec(), 400),
    ] {
        let mut bytes = post_head(body.len(), "").into_bytes();
        bytes.extend_from_slice(&body);
        assert_eq!(status(&bytes), code);
    }
    assert!(
        read_request(
            BufReader::new(Cursor::new(post_head(100, ""))),
            TOKEN,
            DEFAULT_PORT,
            |_| Ok(())
        )
        .is_err()
    );
    assert!(check_duration(16_000 * 3600, 16_000.0).is_ok());
    assert_eq!(
        check_duration(16_000 * 3600 + 1, 16_000.0)
            .unwrap_err()
            .status(),
        413
    );
    assert_eq!(check_duration(0, 16_000.0).unwrap_err().status(), 400);
}

#[test]
fn queues_in_order_and_refuses_work_while_speech_is_busy() {
    let queue = Queue::default();
    for client in 0..MAX_CLIENTS {
        assert!(queue.submit(client).is_ok());
    }
    assert_eq!(queue.submit(MAX_CLIENTS), Err(QueueError::Full));
    queue.remove(|client| *client == 2);
    assert!(queue.submit(MAX_CLIENTS).is_ok());
    for client in (0..=MAX_CLIENTS).filter(|client| *client != 2) {
        assert_eq!(queue.receive(), Some(client));
    }
    assert!(queue.submit(0).is_ok());
    queue.close();
    assert_eq!(queue.receive(), None);
    assert_eq!(queue.submit(0), Err(QueueError::Closed));

    let speech = SpeechUse::default();
    let generation = speech.before_preparing().unwrap();
    let worker = speech.acquire(generation).unwrap();
    let user = speech.yield_to_user().unwrap();
    assert!(!user.ready());
    assert!(matches!(
        worker.check(&Cancellation::default()),
        Err(media::Error::Busy)
    ));
    drop(worker);
    assert!(user.ready());
    assert!(matches!(speech.before_preparing(), Err(media::Error::Busy)));
}

#[test]
fn tracks_connections_until_released_and_closes_only_live_clients() {
    let clients = Clients::default();
    let mut active: Vec<_> = (0..MAX_CLIENTS)
        .map(|id| clients.admit(id).unwrap())
        .collect();
    assert!(clients.admit(MAX_CLIENTS).is_none());
    drop(active.remove(0));
    let replacement = clients.admit(MAX_CLIENTS).unwrap();
    let mut closed = Vec::new();
    clients.close(|id| closed.push(*id));
    closed.sort_unstable();
    assert_eq!(closed, (1..=MAX_CLIENTS).collect::<Vec<_>>());
    drop(replacement);
    assert!(clients.admit(0).is_none());
}

#[test]
fn settings_default_off_and_validate_the_port() {
    let folder = tempfile::tempdir().unwrap();
    let default = Preferences::load(folder.path());
    assert!(!default.enabled);
    assert_eq!(default.port, 8178);
    assert!(Preferences::parse_port("1023").is_none());
    assert_eq!(Preferences::parse_port("65535"), Some(65535));
    assert!(Preferences::parse_port("65536").is_none());

    let settings = Preferences {
        enabled: true,
        port: 9000,
    };
    settings.save(folder.path()).unwrap();
    assert_eq!(Preferences::load(folder.path()), settings);
    std::fs::write(
        folder.path().join(Preferences::FILE_NAME),
        br#"{"enabled":true,"port":0}"#,
    )
    .unwrap();
    assert_eq!(Preferences::load(folder.path()), default);
}

#[cfg(feature = "storage")]
#[test]
fn backups_cannot_supply_sharing_settings() {
    use crate::backup::{allows, compose, prepare_install, validate};
    use std::path::Path;

    let data = tempfile::tempdir().unwrap();
    let bundle = tempfile::tempdir().unwrap();
    let install = tempfile::tempdir().unwrap();
    let settings = Preferences {
        enabled: true,
        port: 9000,
    };
    settings.save(data.path()).unwrap();
    let file = Path::new(Preferences::FILE_NAME);
    assert!(!allows(file, false));
    assert!(!allows(file, true));
    compose(data.path(), bundle.path(), "0.0.0").unwrap();
    assert!(!bundle.path().join(file).exists());
    validate(bundle.path()).unwrap();
    prepare_install(bundle.path(), data.path(), install.path()).unwrap();
    assert_eq!(Preferences::load(install.path()), settings);
    settings.save(bundle.path()).unwrap();
    assert!(validate(bundle.path()).is_err());
}

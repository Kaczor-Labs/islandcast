// Ported from the Tinycast fork, Tests/nc-DictationSharing-bind-test.swift,
// commit fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use std::sync::Mutex;

use super::*;

#[test]
fn accepts_ipv4_loopback_and_replies_to_a_half_closed_upload() {
    let listener = bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let address = listener.local_addr().unwrap();
    assert_eq!(address.ip(), Ipv4Addr::LOCALHOST);
    assert!(TcpStream::connect((std::net::Ipv6Addr::LOCALHOST, address.port())).is_err());

    let mut client = TcpStream::connect(address).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    // Bound the underlying socket calls in case the TCP half-close contract fails.
    client.set_read_timeout(Some(REPLY_DEADLINE)).unwrap();
    server.set_read_timeout(Some(REPLY_DEADLINE)).unwrap();
    client.write_all(b"request").unwrap();
    client.shutdown(Shutdown::Write).unwrap();

    let mut request = Vec::new();
    server.read_to_end(&mut request).unwrap();
    assert_eq!(request, b"request");

    let (finish, watch) = UnixStream::pair().unwrap();
    thread::scope(|scope| {
        let (result, state) = mpsc::channel();
        let socket = server.as_raw_fd();
        scope.spawn(move || {
            result.send(disconnected(socket, &watch)).unwrap();
        });

        server.write_all(b"reply").unwrap();
        let mut reply = [0; 5];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"reply");

        drop(finish);
        assert!(!state.recv_timeout(REPLY_DEADLINE).unwrap());
    });
}

#[test]
fn detects_reset_even_after_the_client_finishes_sending() {
    let listener = bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    server.set_read_timeout(Some(REPLY_DEADLINE)).unwrap();
    socket2::SockRef::from(&client)
        .set_linger(Some(Duration::ZERO))
        .unwrap();
    client.shutdown(Shutdown::Write).unwrap();
    assert_eq!(server.read(&mut [0; 1]).unwrap(), 0);

    let (finish, watch) = UnixStream::pair().unwrap();
    thread::scope(|scope| {
        let (result, state) = mpsc::channel();
        let socket = server.as_raw_fd();
        scope.spawn(move || {
            result.send(disconnected(socket, &watch)).unwrap();
        });

        drop(client);
        // Bound the test of the kernel notification. Closing finish also frees the watcher.
        let reset = state.recv_timeout(REPLY_DEADLINE);
        drop(finish);
        assert_eq!(reset, Ok(true));
    });
}

#[test]
fn a_spent_deadline_times_out_without_reading() {
    let listener = bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (server, _) = listener.accept().unwrap();
    client.write_all(b"x").unwrap();
    let deadline = Cell::new(Duration::ZERO);
    let mut reader = DeadlineReader {
        stream: &server,
        accepted: Instant::now(),
        deadline: &deadline,
    };
    let error = reader.read(&mut [0; 1]).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
}

type Start = (Cancellation, mpsc::SyncSender<String>);

struct FakeSpeech {
    started: mpsc::SyncSender<Start>,
    cancelled: mpsc::Sender<Cancellation>,
    decoding: Mutex<Option<mpsc::SyncSender<String>>>,
}

impl SpeechDispatch for FakeSpeech {
    fn transcribe(&self, _: &Path, cancellation: &Cancellation) -> Result<String, Response> {
        let (reply, result) = mpsc::sync_channel(1);
        *self.decoding.lock().unwrap() = Some(reply.clone());
        self.started.send((cancellation.clone(), reply)).unwrap();
        if cancellation.is_cancelled() {
            return Err(stopped_sharing());
        }
        result
            .recv_timeout(REPLY_DEADLINE)
            .map_err(|_| stopped_sharing())
    }

    fn cancel(&self, cancellation: &Cancellation) {
        if let Some(reply) = self.decoding.lock().unwrap().take() {
            let _ = reply.try_send(String::new());
        }
        let _ = self.cancelled.send(cancellation.clone());
    }
}

fn loopback() -> (Server, mpsc::Receiver<Start>, mpsc::Receiver<Cancellation>) {
    let (started, active) = mpsc::sync_channel(1);
    let (cancelled, cancellations) = mpsc::channel();
    let speech = Arc::new(FakeSpeech {
        started,
        cancelled,
        decoding: Mutex::default(),
    });
    let server =
        Server::start_bound(0, "test-first".into(), Dispatch::Coordinated(speech), || {}).unwrap();
    (server, active, cancellations)
}

fn client(server: &Server) -> TcpStream {
    let stream = TcpStream::connect(server.address).unwrap();
    stream.set_read_timeout(Some(REPLY_DEADLINE)).unwrap();
    stream
}

fn upload(stream: &mut TcpStream) {
    let mut body = b"--fixture\r\nContent-Disposition: form-data; name=\"file\"; filename=\"test.wav\"\r\n\r\n".to_vec();
    body.extend(audio::tests::stereo_wav());
    body.extend_from_slice(b"\r\n--fixture--\r\n");
    write!(
        stream,
        "POST /v1/audio/transcriptions HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test-first\r\nContent-Type: multipart/form-data; boundary=fixture\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .unwrap();
    stream.write_all(&body).unwrap();
}

fn reply_status(stream: &mut TcpStream) -> String {
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply
}

#[test]
fn coordinated_listener_delivers_after_upload_half_close() {
    let (server, active, _) = loopback();
    let mut stream = client(&server);
    upload(&mut stream);
    stream.shutdown(Shutdown::Write).unwrap();
    let (_, reply) = active.recv_timeout(REPLY_DEADLINE).unwrap();
    reply.send("two words".into()).unwrap();
    let response = reply_status(&mut stream);
    assert!(response.starts_with("HTTP/1.1 200 "));
    assert!(response.ends_with(r#"{"text":"two words"}"#));
}

#[test]
fn coordinated_listener_cancels_decode_on_reset_and_disable() {
    for disable in [false, true] {
        let (server, active, cancellations) = loopback();
        let mut stream = client(&server);
        upload(&mut stream);
        let (decoding, _reply) = active.recv_timeout(REPLY_DEADLINE).unwrap();
        if disable {
            drop(server);
            assert!(reply_status(&mut stream).is_empty());
        } else {
            socket2::SockRef::from(&stream)
                .set_linger(Some(Duration::ZERO))
                .unwrap();
            drop(stream);
            let cancelled = cancellations.recv_timeout(REPLY_DEADLINE).unwrap();
            assert!(cancelled.same(&decoding) && decoding.is_cancelled());
            continue;
        }
        let cancelled = cancellations.recv_timeout(REPLY_DEADLINE).unwrap();
        assert!(cancelled.same(&decoding) && decoding.is_cancelled());
    }
}

#[test]
fn token_rotation_applies_at_header_validation_and_requires_a_successful_save() {
    let (server, _, _) = loopback();
    let mut open = client(&server);
    open.write_all(b"GET /v1/models HTTP/1.1\r\nHost: localhost\r\n")
        .unwrap();
    assert!(server.replace_token(|| Err(StartError::Token)).is_err());

    let request = |stream: &mut TcpStream, token: &str| {
        write!(stream, "Authorization: Bearer {token}\r\n\r\n").unwrap();
        reply_status(stream)
    };
    let mut existing = client(&server);
    existing
        .write_all(b"GET /v1/models HTTP/1.1\r\nHost: localhost\r\n")
        .unwrap();
    assert!(request(&mut existing, "test-first").starts_with("HTTP/1.1 200 "));
    server.replace_token(|| Ok("test-second".into())).unwrap();
    assert!(request(&mut open, "test-first").starts_with("HTTP/1.1 401 "));
    let mut fresh = client(&server);
    fresh
        .write_all(b"GET /v1/models HTTP/1.1\r\nHost: localhost\r\n")
        .unwrap();
    assert!(request(&mut fresh, "test-second").starts_with("HTTP/1.1 200 "));
}

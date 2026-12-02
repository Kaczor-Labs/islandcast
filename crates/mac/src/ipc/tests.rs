use std::sync::mpsc;

use islandcast_core::ipc::Tone;

use super::*;

fn notice() -> PushEvent {
    PushEvent::Notice {
        id: "build".into(),
        title: "Build finished".into(),
        detail: None,
        tone: Tone::Success,
        ttl_secs: Some(5),
    }
}

#[test]
fn a_push_reaches_the_listener_through_a_private_socket() {
    let home = tempfile::tempdir().expect("a temporary folder");
    let path = home.path().join("state/islandcast/island.sock");
    let (sent, received) = mpsc::channel();
    let listener = listen(&path, move |event| {
        let _ = sent.send(event);
    })
    .expect("the socket binds");
    let mode = |path: &Path| fs::metadata(path).expect("metadata").permissions().mode() & 0o777;
    assert_eq!(mode(path.parent().expect("a folder")), 0o700);
    assert_eq!(mode(&path), 0o600);
    send(&path, &notice()).expect("the island takes the push");
    assert_eq!(received.recv_timeout(CLIENT_DEADLINE), Ok(notice()));
    // A frame the island refuses comes back as an error.
    let mut raw = UnixStream::connect(&path).expect("connects");
    raw.write_all(b"{\"v\":9,\"event\":{\"kind\":\"clear_all\"}}\n")
        .expect("writes");
    let mut answer = String::new();
    raw.read_to_string(&mut answer).expect("reads");
    assert!(answer.starts_with("error: frame version 9"), "{answer}");
    drop(listener);
    assert!(!path.exists(), "a clean shutdown removes the socket");
    assert!(send(&path, &notice()).is_err());
}

#[test]
fn a_stale_socket_is_replaced_and_a_live_one_or_a_file_is_kept() {
    let home = tempfile::tempdir().expect("a temporary folder");
    let path = home.path().join("island.sock");
    drop(UnixListener::bind(&path).expect("a socket nobody listens on"));
    assert!(path.exists());
    let first = listen(&path, |_| {}).expect("the stale socket is replaced");
    let second = listen(&path, |_| {}).expect_err("a live island keeps its socket");
    assert_eq!(second.kind(), ErrorKind::AddrInUse);
    drop(first);
    fs::write(&path, "not a socket").expect("writes");
    assert!(listen(&path, |_| {}).is_err());
    assert_eq!(fs::read_to_string(&path).expect("kept"), "not a socket");
}

#[test]
fn a_slow_or_oversized_writer_is_cut_off() {
    let (mut client, mut server) = UnixStream::pair().expect("a pair");
    client.write_all(b"{\"v\":1,").expect("writes");
    let started = Instant::now();
    let slow = read_frame(&mut server, Duration::from_millis(50));
    assert!(slow.is_err());
    assert!(started.elapsed() < Duration::from_secs(1));

    let (mut client, mut server) = UnixStream::pair().expect("a pair");
    let writer = thread::spawn(move || {
        let _ = client.write_all(&vec![b'x'; MAX_FRAME + 10]);
    });
    assert_eq!(
        read_frame(&mut server, CLIENT_DEADLINE),
        Err(ipc::FrameError::TooLarge.to_string())
    );
    drop(server);
    let _ = writer.join();
}

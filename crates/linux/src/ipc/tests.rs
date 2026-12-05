use super::*;
use crate::tests::wait_readable;
use std::cell::RefCell;

fn socket() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("islandcast/island.sock");
    (dir, path)
}

/// Writes `line` as a raw client, serves it, and returns the answer line. The client runs on a
/// thread because a long line can exceed the socket buffer.
fn exchange(server: &Server, path: &Path, line: &[u8], seen: &RefCell<Vec<Request>>) -> String {
    let mut client = UnixStream::connect(path).unwrap();
    let line = line.to_vec();
    let writer = std::thread::spawn(move || {
        // The server may stop reading a refused line early; its answer still arrives.
        let _ = client.write_all(&line);
        let mut answer = String::new();
        client.read_to_string(&mut answer).unwrap();
        answer
    });
    let served = server
        .handle_pending(|request| {
            let answer = match request {
                Request::Command(Command::Status) => Ok(Some("open\nlauncher".to_owned())),
                Request::Command(Command::OpenSettings) => Err("no settings yet".to_owned()),
                _ => Ok(None),
            };
            seen.borrow_mut().push(request);
            answer
        })
        .unwrap();
    assert_eq!(served, 1);
    writer.join().unwrap()
}

#[test]
fn server_answers_commands_and_core_push_frames() {
    let (_dir, path) = socket();
    let server = Server::bind(&path).unwrap();
    let seen = RefCell::new(Vec::new());
    let push = br#"{"v":1,"event":{"kind":"clear","id":"pr-7"}}"#;
    assert_eq!(
        exchange(&server, &path, &[push, &b"\n"[..]].concat(), &seen),
        "ok\n"
    );
    let toggle = b"{\"v\":1,\"command\":\"toggle-launcher\"}\n";
    assert_eq!(exchange(&server, &path, toggle, &seen), "ok\n");
    let status = b"{\"v\":1,\"command\":\"status\"}\n";
    assert_eq!(
        exchange(&server, &path, status, &seen),
        "ok open launcher\n"
    );
    let settings = b"{\"v\":1,\"command\":\"open-settings\"}\n";
    assert_eq!(
        exchange(&server, &path, settings, &seen),
        "error: no settings yet\n"
    );
    assert_eq!(
        seen.into_inner(),
        [
            Request::Push(PushEvent::Clear { id: "pr-7".into() }),
            Request::Command(Command::ToggleLauncher),
            Request::Command(Command::Status),
            Request::Command(Command::OpenSettings),
        ]
    );
}

#[test]
fn server_refuses_bad_lines_without_calling_the_handler() {
    let (_dir, path) = socket();
    let server = Server::bind(&path).unwrap();
    let seen = RefCell::new(Vec::new());
    for line in [
        &b"{\"v\":2,\"command\":\"status\"}\n"[..],
        b"{\"v\":1,\"command\":\"reboot\"}\n",
        b"{\"v\":1,\"command\":\"status\",\"extra\":1}\n",
        b"{\"v\":1,\n\"command\":\"status\"}\n",
        b"not json\n",
    ] {
        assert!(
            exchange(&server, &path, line, &seen).starts_with("error: "),
            "{line:?}"
        );
    }
    let mut long = vec![b' '; MAX_FRAME];
    long.push(b'\n');
    assert_eq!(
        exchange(&server, &path, &long, &seen),
        format!("error: {}\n", FrameError::TooLarge)
    );
    assert!(seen.borrow().is_empty());
}

#[test]
fn handle_pending_returns_at_once_with_nobody_waiting() {
    let (_dir, path) = socket();
    let server = Server::bind(&path).unwrap();
    assert_eq!(server.handle_pending(|_| unreachable!()).unwrap(), 0);
}

#[test]
fn send_reaches_the_server_through_its_descriptor() {
    let (_dir, path) = socket();
    let server = Server::bind(&path).unwrap();
    let client_path = path.clone();
    let client = std::thread::spawn(move || send(&client_path, &Request::Command(Command::Status)));
    wait_readable(&server);
    server.handle_pending(|_| Ok(Some("idle".into()))).unwrap();
    assert_eq!(client.join().unwrap().unwrap(), Some("idle".to_owned()));
}

#[test]
fn bind_makes_private_modes_and_drop_removes_only_its_socket() {
    let (_dir, path) = socket();
    let server = Server::bind(&path).unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(path.parent().unwrap()), 0o700);
    assert_eq!(mode(&path), 0o600);
    drop(server);
    assert!(!path.exists());
    let server = Server::bind(&path).unwrap();
    fs::remove_file(&path).unwrap();
    let _other = UnixListener::bind(&path).unwrap();
    drop(server);
    assert!(path.exists(), "a socket another process bound stays");
}

#[test]
fn bind_replaces_a_stale_socket_but_never_a_live_one_or_a_file() {
    let (_dir, path) = socket();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    drop(UnixListener::bind(&path).unwrap());
    assert!(path.exists(), "the standard library leaves the file behind");
    let server = Server::bind(&path).unwrap();
    let error = Server::bind(&path).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AddrInUse);
    assert!(
        UnixStream::connect(&path).is_ok(),
        "the live listener keeps its socket"
    );
    drop(server);
    fs::write(&path, "data").unwrap();
    assert_eq!(
        Server::bind(&path).unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "data");
}

#[test]
fn encode_and_decode_round_trip_both_kinds() {
    for request in [
        Request::Command(Command::ToggleOverview),
        Request::Push(PushEvent::ClearAll),
    ] {
        let line = encode(&request).unwrap();
        assert!(
            line.ends_with('\n') && line.starts_with("{\"v\":1,"),
            "{line}"
        );
        assert_eq!(decode(line.as_bytes()).unwrap(), request);
    }
    assert_eq!(
        Command::parse("toggle-overview"),
        Some(Command::ToggleOverview)
    );
    assert_eq!(Command::parse("toggle_overview"), None);
}

#[test]
fn socket_path_needs_an_absolute_runtime_dir() {
    assert_eq!(
        socket_path(Some(OsStr::new("/run/user/1000"))),
        Some(PathBuf::from("/run/user/1000/islandcast/island.sock"))
    );
    assert_eq!(socket_path(Some(OsStr::new("run"))), None);
    assert_eq!(socket_path(None), None);
}

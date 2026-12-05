use super::*;
use crate::tests::wait_readable;
use rustix::event::{PollFd, PollFlags, poll};
use std::cell::RefCell;

fn socket() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("islandcast/island.sock");
    (dir, path)
}

/// Serves the waiting connections until each has its answer, as the host's event loop would.
fn serve(
    server: &mut Server,
    mut handler: impl FnMut(Request) -> Result<Option<String>, String>,
) -> usize {
    wait_readable(server);
    let clients = server.accept().unwrap();
    for &fd in &clients {
        let mut interest = Interest::Read;
        loop {
            let flags = match interest {
                Interest::Read => PollFlags::IN,
                Interest::Write => PollFlags::OUT,
            };
            poll(
                &mut [PollFd::new(&server.client_fd(fd).unwrap(), flags)],
                None,
            )
            .unwrap();
            match server.step(fd, &mut handler) {
                Some(next) => interest = next,
                None => break,
            }
        }
    }
    clients.len()
}

/// Writes `line` as a raw client, serves it, and returns the answer line. The client runs on a
/// thread because a long line can exceed the socket buffer.
fn exchange(server: &mut Server, path: &Path, line: &[u8], seen: &RefCell<Vec<Request>>) -> String {
    let mut client = UnixStream::connect(path).unwrap();
    let line = line.to_vec();
    let writer = std::thread::spawn(move || {
        // The server may stop reading a refused line early; its answer still arrives. The
        // write side closes so a line without a newline ends.
        let _ = client.write_all(&line);
        let _ = client.shutdown(std::net::Shutdown::Write);
        let mut answer = String::new();
        client.read_to_string(&mut answer).unwrap();
        answer
    });
    let served = serve(server, |request| {
        let answer = match request {
            Request::Control(Control::Status {}) => Ok(Some("open\nlauncher".to_owned())),
            Request::Control(Control::Open {
                view: View::Settings,
            }) => Err("no settings yet".to_owned()),
            _ => Ok(None),
        };
        seen.borrow_mut().push(request);
        answer
    });
    assert_eq!(served, 1);
    writer.join().unwrap()
}

#[test]
fn server_answers_control_and_core_push_frames() {
    let (_dir, path) = socket();
    let mut server = Server::bind(&path).unwrap();
    let seen = RefCell::new(Vec::new());
    let mut ask = |line: &str| exchange(&mut server, &path, line.as_bytes(), &seen);
    assert_eq!(
        ask("{\"v\":1,\"event\":{\"kind\":\"clear\",\"id\":\"pr-7\"}}\n"),
        "ok\n"
    );
    let toggle = "{\"v\":1,\"control\":{\"kind\":\"toggle\",\"view\":\"ai-usage\"}}\n";
    assert_eq!(ask(toggle), "ok\n");
    assert_eq!(
        ask("{\"v\":1,\"control\":{\"kind\":\"status\"}}\n"),
        "ok open launcher\n"
    );
    let settings = "{\"v\":1,\"control\":{\"kind\":\"open\",\"view\":\"settings\"}}\n";
    assert_eq!(ask(settings), "error: no settings yet\n");
    assert_eq!(ask("{\"v\":1,\"control\":{\"kind\":\"close\"}}"), "ok\n");
    assert_eq!(
        seen.into_inner(),
        [
            Request::Push(PushEvent::Clear { id: "pr-7".into() }),
            Request::Control(Control::Toggle {
                view: View::AiUsage
            }),
            Request::Control(Control::Status {}),
            Request::Control(Control::Open {
                view: View::Settings
            }),
            Request::Control(Control::Close {}),
        ]
    );
}

#[test]
fn server_refuses_bad_lines_without_calling_the_handler() {
    let (_dir, path) = socket();
    let mut server = Server::bind(&path).unwrap();
    let seen = RefCell::new(Vec::new());
    for line in [
        "{\"v\":2,\"control\":{\"kind\":\"status\"}}\n",
        "{\"v\":1,\"control\":{\"kind\":\"reboot\"}}\n",
        "{\"v\":1,\"control\":{\"kind\":\"open\",\"view\":\"desktop\"}}\n",
        "{\"v\":1,\"control\":{\"kind\":\"open\"}}\n",
        "{\"v\":1,\"control\":{\"kind\":\"close\",\"view\":\"launcher\"}}\n",
        "{\"v\":1,\"control\":{\"kind\":\"status\"},\"extra\":1}\n",
        "{\"v\":1,\n\"control\":{\"kind\":\"status\"}}\n",
        "not json\n",
        "",
    ] {
        let answer = exchange(&mut server, &path, line.as_bytes(), &seen);
        assert!(answer.starts_with("error: "), "{line:?} -> {answer:?}");
    }
    let mut long = vec![b' '; MAX_FRAME];
    long.push(b'\n');
    assert_eq!(
        exchange(&mut server, &path, &long, &seen),
        format!("error: {}\n", FrameError::TooLarge)
    );
    assert!(seen.borrow().is_empty());
}

#[test]
fn accept_returns_at_once_with_nobody_waiting() {
    let (_dir, path) = socket();
    let mut server = Server::bind(&path).unwrap();
    assert_eq!(server.accept().unwrap(), Vec::<RawFd>::new());
    assert_eq!(server.next_deadline(), None);
}

#[test]
fn a_silent_client_gets_no_answer_while_the_server_serves_others() {
    let (_dir, path) = socket();
    let mut server = Server::bind(&path).unwrap();
    let silent = UnixStream::connect(&path).unwrap();
    let fds = server.accept().unwrap();
    assert_eq!(
        server.step(fds[0], |_| unreachable!()),
        Some(Interest::Read)
    );
    silent.set_nonblocking(true).unwrap();
    let mut buffer = [0_u8; 64];
    let read = (&silent).read(&mut buffer);
    assert_eq!(read.map_err(|e| e.kind()), Err(ErrorKind::WouldBlock));
    let seen = RefCell::new(Vec::new());
    let status = b"{\"v\":1,\"control\":{\"kind\":\"status\"}}\n";
    assert_eq!(
        exchange(&mut server, &path, status, &seen),
        "ok open launcher\n"
    );
    let deadline = server.next_deadline().unwrap();
    assert_eq!(
        server.expire(deadline - Duration::from_millis(1)),
        Vec::<RawFd>::new()
    );
    assert_eq!(server.expire(deadline), fds);
    assert_eq!(server.next_deadline(), None);
    silent.set_nonblocking(false).unwrap();
    assert_eq!((&silent).read(&mut buffer).unwrap(), 0, "closed unanswered");
}

#[test]
fn accept_closes_connections_beyond_the_limit() {
    let (_dir, path) = socket();
    let mut server = Server::bind(&path).unwrap();
    let clients: Vec<UnixStream> = (0..=MAX_CLIENTS)
        .map(|_| UnixStream::connect(&path).unwrap())
        .collect();
    assert_eq!(server.accept().unwrap().len(), MAX_CLIENTS);
    let mut buffer = [0_u8; 1];
    assert_eq!((&clients[MAX_CLIENTS]).read(&mut buffer).unwrap(), 0);
}

#[test]
fn send_reaches_the_server_through_its_descriptor() {
    let (_dir, path) = socket();
    let mut server = Server::bind(&path).unwrap();
    let client_path = path.clone();
    let client =
        std::thread::spawn(move || send(&client_path, &Request::Control(Control::Status {})));
    serve(&mut server, |_| Ok(Some("idle".into())));
    assert_eq!(client.join().unwrap().unwrap(), Some("idle".to_owned()));
}

#[test]
fn send_refuses_an_answer_over_the_cap() {
    let (_dir, path) = socket();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let listener = UnixListener::bind(&path).unwrap();
    let island = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut byte = [0_u8; 1];
        while stream.read(&mut byte).unwrap() == 1 && byte[0] != b'\n' {}
        let answer = format!("ok {}\n", "x".repeat(MAX_ANSWER));
        let _ = stream.write_all(answer.as_bytes());
    });
    let error = send(&path, &Request::Control(Control::Status {})).unwrap_err();
    island.join().unwrap();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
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
fn bind_refuses_symlinks_for_the_folder_and_the_socket() {
    let root = tempfile::tempdir().unwrap();
    let elsewhere = root.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let linked = root.path().join("islandcast");
    std::os::unix::fs::symlink(&elsewhere, &linked).unwrap();
    let error = Server::bind(&linked.join("island.sock")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    assert!(fs::read_dir(&elsewhere).unwrap().next().is_none());

    let (_dir, path) = socket();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let target = root.path().join("target.sock");
    let _live = UnixListener::bind(&target).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert_eq!(
        Server::bind(&path).unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    assert!(
        fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn decode_reports_a_future_version_before_the_payload() {
    assert_eq!(
        decode(br#"{"v":2,"control":{"kind":"future"}}"#),
        Err(FrameError::Version(2))
    );
    assert_eq!(
        decode(br#"{"v":2,"event":{"kind":"future"}}"#),
        Err(FrameError::Version(2))
    );
}

#[test]
fn encode_and_decode_round_trip_both_kinds() {
    for request in [
        Request::Control(Control::Open {
            view: View::NowPlaying,
        }),
        Request::Control(Control::Close {}),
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
        encode(&Request::Control(Control::Toggle {
            view: View::AiUsage
        }))
        .unwrap(),
        "{\"v\":1,\"control\":{\"kind\":\"toggle\",\"view\":\"ai-usage\"}}\n"
    );
    assert_eq!("now-playing".parse(), Ok(View::NowPlaying));
    assert_eq!(
        "now_playing".parse::<View>(),
        Err(UnknownView("now_playing".into()))
    );
}

#[test]
fn socket_path_prefers_the_runtime_dir_then_state_home_then_home() {
    let os = |text| Some(OsStr::new(text));
    assert_eq!(
        socket_path(os("/run/user/1000"), os("/state"), os("/users-home/sam")),
        Some(PathBuf::from("/run/user/1000/islandcast/island.sock"))
    );
    assert_eq!(
        socket_path(os(""), os("/state"), os("/users-home/sam")),
        Some(PathBuf::from("/state/islandcast/island.sock"))
    );
    assert_eq!(
        socket_path(None, os("relative"), os("/users-home/sam")),
        Some(PathBuf::from(
            "/users-home/sam/.local/state/islandcast/island.sock"
        ))
    );
    assert_eq!(socket_path(os("run"), None, None), None);
}

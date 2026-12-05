//! The `islandcast` command against a real server bound in a temporary runtime folder.

use std::path::Path;
use std::process::{Child, Command, Output, Stdio};

use islandcast_core::ipc::PushEvent;
use islandcast_linux::ipc::{self, Control, Interest, Request, Server, View};
use rustix::event::{PollFd, PollFlags, poll};

fn islandcast(runtime: &Path, args: &[&str]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_islandcast"))
        .args(args)
        .env("XDG_RUNTIME_DIR", runtime)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Serves one client as the host's event loop would and returns its request.
fn serve(server: &mut Server, answer: Result<Option<String>, String>) -> Request {
    poll(&mut [PollFd::new(server, PollFlags::IN)], None).unwrap();
    let fd = server.accept().unwrap()[0];
    let mut seen = None;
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
        let next = server.step(fd, |request| {
            seen = Some(request);
            answer.clone()
        });
        match next {
            Some(next) => interest = next,
            None => return seen.unwrap(),
        }
    }
}

fn finish(child: Child) -> (i32, String, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = child.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (status.code().unwrap(), text(stdout), text(stderr))
}

#[test]
fn islandcast_sends_controls_and_pushes_and_prints_the_answer() {
    let runtime = tempfile::tempdir().unwrap();
    let path = ipc::socket_path(Some(runtime.path().as_os_str()), None, None).unwrap();
    let mut server = Server::bind(&path).unwrap();
    let child = islandcast(runtime.path(), &["status"]);
    let request = serve(&mut server, Ok(Some("launcher open".into())));
    assert_eq!(request, Request::Control(Control::Status {}));
    assert_eq!(finish(child), (0, "launcher open\n".into(), String::new()));
    let child = islandcast(
        runtime.path(),
        &["push", "--kind", "clear", "--id", "build"],
    );
    let request = serve(&mut server, Ok(None));
    assert_eq!(
        request,
        Request::Push(PushEvent::Clear { id: "build".into() })
    );
    assert_eq!(finish(child).0, 0);
    let child = islandcast(runtime.path(), &["open", "clipboard"]);
    let request = serve(&mut server, Ok(None));
    assert_eq!(
        request,
        Request::Control(Control::Open {
            view: View::Clipboard
        })
    );
    assert_eq!(finish(child).0, 0);
    let child = islandcast(runtime.path(), &["toggle", "overview"]);
    serve(&mut server, Err("overview is not built".into()));
    let (code, _, stderr) = finish(child);
    assert_eq!(
        (code, stderr.as_str()),
        (1, "islandcast: overview is not built\n")
    );
}

#[test]
fn islandcast_reports_bad_arguments_and_a_missing_island() {
    let runtime = tempfile::tempdir().unwrap();
    for args in [
        &[][..],
        &["reboot"],
        &["status", "extra"],
        &["toggle"],
        &["open", "desktop"],
        &["close", "launcher"],
        &["push", "--kind", "nope"],
    ] {
        assert_eq!(finish(islandcast(runtime.path(), args)).0, 2, "{args:?}");
    }
    assert_eq!(finish(islandcast(runtime.path(), &["close"])).0, 1);
}

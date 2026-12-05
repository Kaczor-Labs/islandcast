//! `islandcast-ctl` against a real server bound in a temporary runtime folder.

use std::process::{Command, Output};

use islandcast_core::ipc::PushEvent;
use islandcast_linux::ipc::{self, Request, Server};
use rustix::event::{PollFd, PollFlags, poll};

fn ctl(runtime: &std::path::Path, args: &[&str]) -> std::process::Child {
    Command::new(env!("CARGO_BIN_EXE_islandcast-ctl"))
        .args(args)
        .env("XDG_RUNTIME_DIR", runtime)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

fn serve(server: &Server, answer: Result<Option<String>, String>) -> Request {
    poll(&mut [PollFd::new(server, PollFlags::IN)], None).unwrap();
    let mut seen = None;
    server
        .handle_pending(|request| {
            seen = Some(request);
            answer.clone()
        })
        .unwrap();
    seen.unwrap()
}

fn finish(child: std::process::Child) -> (i32, String, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = child.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (status.code().unwrap(), text(stdout), text(stderr))
}

#[test]
fn ctl_sends_commands_and_pushes_and_prints_the_answer() {
    let runtime = tempfile::tempdir().unwrap();
    let server =
        Server::bind(&ipc::socket_path(Some(runtime.path().as_os_str())).unwrap()).unwrap();
    let child = ctl(runtime.path(), &["status"]);
    assert_eq!(
        serve(&server, Ok(Some("launcher open".into()))),
        Request::Command(ipc::Command::Status)
    );
    assert_eq!(finish(child), (0, "launcher open\n".into(), String::new()));
    let child = ctl(
        runtime.path(),
        &["push", "--kind", "clear", "--id", "build"],
    );
    assert_eq!(
        serve(&server, Ok(None)),
        Request::Push(PushEvent::Clear { id: "build".into() })
    );
    assert_eq!(finish(child).0, 0);
    let child = ctl(runtime.path(), &["toggle-overview"]);
    serve(&server, Err("overview is not built".into()));
    let (code, _, stderr) = finish(child);
    assert_eq!(
        (code, stderr.as_str()),
        (1, "islandcast-ctl: overview is not built\n")
    );
}

#[test]
fn ctl_reports_bad_arguments_and_a_missing_island() {
    let runtime = tempfile::tempdir().unwrap();
    for args in [
        &[][..],
        &["reboot"],
        &["status", "extra"],
        &["push", "--kind", "nope"],
    ] {
        assert_eq!(finish(ctl(runtime.path(), args)).0, 2, "{args:?}");
    }
    assert_eq!(finish(ctl(runtime.path(), &["toggle-launcher"])).0, 1);
}

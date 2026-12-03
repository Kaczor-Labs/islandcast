use std::fs::{self, Permissions};
use std::io::{BufRead, BufReader, Read};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use core_rules::{
    script_commands,
    worker::{Frame, Kind, Message},
};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{Mode, OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::{FdFlags, fcntl_setfd};
use rustix::process::Pid;
use serde_json::{Value, json};

use super::{OK, ic_worker_run, lock_spawn, sockets};

const REPLY_LIMIT: Duration = Duration::from_secs(45);
const CANCEL_LIMIT: Duration = Duration::from_secs(3);

#[test]
fn tools_worker_entry() {
    let Some(fd) = std::env::var_os("ISLANDCAST_WORKER_TEST_FD") else {
        return;
    };
    // SAFETY: The launcher leaves this socket descriptor open for the entry point.
    let fd = unsafe { BorrowedFd::borrow_raw(fd.to_str().unwrap().parse().unwrap()) };
    fcntl_setfd(fd, FdFlags::CLOEXEC).unwrap();
    let mut tool_group = 0;
    // SAFETY: The socket remains live and the flag is writable for the full call.
    assert_eq!(
        unsafe { ic_worker_run(fd.as_raw_fd(), &raw mut tool_group) },
        OK
    );
    assert_eq!(tool_group, 1);
}

struct Worker {
    socket: UnixStream,
    child: Child,
}

impl Worker {
    fn start(request: &Value) -> Self {
        let (host, worker) = sockets();
        host.set_read_timeout(Some(REPLY_LIMIT)).unwrap();
        let fd = worker.as_raw_fd();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "worker_tests::process::tools_worker_entry"])
            .env("ISLANDCAST_WORKER_TEST_FD", fd.to_string())
            .stdout(Stdio::null())
            .process_group(0);
        // SAFETY: The callback only changes the inherited socket's flags in the forked child.
        unsafe {
            command.pre_exec(move || {
                fcntl_setfd(BorrowedFd::borrow_raw(fd), FdFlags::empty())?;
                Ok(())
            });
        }
        let child = {
            let _spawn = lock_spawn();
            let child = command.spawn().unwrap();
            drop(worker);
            child
        };
        let mut worker = Self {
            socket: host,
            child,
        };
        let mut payload = vec![Kind::Tools as u8];
        payload.extend_from_slice(b"ICJ1\n");
        payload.extend_from_slice(&serde_json::to_vec(request).unwrap());
        worker.send(Message::Start, 1, payload);
        assert_eq!(worker.read().message, Message::Hello);
        worker
    }

    fn send(&mut self, message: Message, sequence: u64, payload: Vec<u8>) {
        Frame {
            job: 41,
            sequence,
            message,
            payload,
        }
        .write(&mut self.socket)
        .unwrap();
    }

    fn read(&mut self) -> Frame {
        Frame::read(&mut self.socket)
            .unwrap()
            .expect("worker reply")
    }

    fn finish(mut self, message: Message) -> Vec<u8> {
        let frame = self.read();
        assert_eq!(
            frame.message,
            message,
            "{}",
            String::from_utf8_lossy(&frame.payload)
        );
        assert!(Frame::read(&mut self.socket).unwrap().is_none());
        assert!(self.child.wait().unwrap().success());
        frame.payload
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn executable(folder: &Path, name: &str, script: &str) -> PathBuf {
    let path = folder.join(name);
    fs::write(&path, format!("#!/bin/sh\n{script}")).unwrap();
    fs::set_permissions(&path, Permissions::from_mode(0o700)).unwrap();
    path
}

fn script_job(program: &Path, stage: &Path, arguments: &[&str]) -> Value {
    json!({"op":"script_command", "program":program, "directory":program.parent().unwrap(), "arguments":arguments, "stage":stage})
}

fn ai_job(binary: &Path) -> Value {
    json!({"op":"ai_usage", "account":{"id":"00000000-0000-0000-0000-000000000001", "provider":"antigravity", "label":"Fixture", "binary":binary}, "now":123})
}

#[test]
fn tools_worker_script_rejects_invalid_headers() {
    let folder = tempfile::tempdir().unwrap();
    let program = executable(folder.path(), "script", "touch executed\n");
    let stage = tempfile::tempdir().unwrap();
    let reply = Worker::start(&script_job(&program, stage.path(), &[])).finish(Message::Error);
    assert!(String::from_utf8_lossy(&reply).contains("@raycast.title"));
    assert!(!folder.path().join("executed").exists());
}

#[test]
fn tools_worker_script_preserves_arguments_and_caps_each_stream() {
    let folder = tempfile::tempdir().unwrap();
    let program = executable(
        &folder.path().canonicalize().unwrap(),
        "script",
        r#"# @raycast.title Fixture
# @raycast.mode fullOutput
# @raycast.argument1 {"type":"text","placeholder":"Value"}
# @raycast.argument2 {"type":"text","placeholder":"Optional","optional":true}
test "$ISLANDCAST" = 1 && test "$PWD" = "$(dirname "$0")" || exit 99
test "$#" = 2 && test -z "$2" && ! read -r unused || exit 98
printf '%s\n' "$1"
head -c 300000 /dev/zero
head -c 310000 /dev/zero >&2
exit 4
"#,
    );
    let stage = tempfile::tempdir().unwrap();
    let arg = "a; touch shell-expanded";
    let reply =
        Worker::start(&script_job(&program, stage.path(), &[arg, ""])).finish(Message::Done);
    let result: Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(result, json!({"exit":{"code":4},"truncated":true}));
    let out = fs::read(stage.path().join("stdout")).unwrap();
    let err = fs::read(stage.path().join("stderr")).unwrap();
    assert_eq!(out.len(), script_commands::OUTPUT_LIMIT);
    assert_eq!(err.len(), script_commands::OUTPUT_LIMIT);
    assert!(out.starts_with(format!("{arg}\n").as_bytes()));
    assert!(!folder.path().join("shell-expanded").exists());
}

#[test]
fn tools_worker_script_reports_a_spawn_failure_with_the_reason() {
    let folder = tempfile::tempdir().unwrap();
    let program = folder.path().join("script");
    fs::write(&program, "#!/nonexistent/islandcast-test-interpreter\n# @raycast.title Fixture\n# @raycast.mode compact\n").unwrap();
    fs::set_permissions(&program, Permissions::from_mode(0o700)).unwrap();
    let stage = tempfile::tempdir().unwrap();
    let reply = Worker::start(&script_job(&program, stage.path(), &[])).finish(Message::Done);
    let result: Value = serde_json::from_slice(&reply).unwrap();
    assert!(
        result["exit"]["start"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty())
    );
    assert_eq!(fs::read(stage.path().join("stdout")).unwrap(), b"");
    assert_eq!(fs::read(stage.path().join("stderr")).unwrap(), b"");
}

#[test]
fn tools_worker_script_times_out_when_the_group_ignores_term() {
    let folder = tempfile::tempdir().unwrap();
    let program = executable(
        folder.path(),
        "script",
        r"# @raycast.title Fixture
# @raycast.mode compact
trap '' TERM
sleep 90 &
wait
",
    );
    let stage = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let reply = Worker::start(&script_job(&program, stage.path(), &[])).finish(Message::Done);
    let result: Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(result["exit"], "timed_out");
    assert!(start.elapsed() >= script_commands::TIMEOUT + script_commands::GRACE);
    assert!(start.elapsed() < REPLY_LIMIT);
}

#[test]
fn tools_worker_script_cancel_kills_descendants_and_reaps_the_child() {
    let folder = tempfile::tempdir().unwrap();
    let program = executable(
        folder.path(),
        "script",
        r#"# @raycast.title Fixture
# @raycast.mode compact
# @raycast.argument1 {"type":"text","placeholder":"Ready pipe"}
(printf '%s\n' "$$"; exec sleep 90) > "$1" &
wait
"#,
    );
    let fifo = folder.path().join("ready");
    let mut pipe = ready_pipe(&fifo);
    let stage = tempfile::tempdir().unwrap();
    let worker = Worker::start(&script_job(
        &program,
        stage.path(),
        &[fifo.to_str().unwrap()],
    ));
    let pid = wait_for_pid(&mut pipe);
    cancel_promptly(worker);
    assert_reaped(pid);

    let file = pipe.get_ref();
    fcntl_setfl(file, fcntl_getfl(file).unwrap() - OFlags::NONBLOCK).unwrap();
    let (result, eof) = mpsc::channel();
    let reader = thread::spawn(move || {
        let _ = result.send(pipe.read(&mut [0]));
    });
    let read = eof
        .recv_timeout(CANCEL_LIMIT)
        .expect("descendant holds its pipe open");
    assert!(matches!(read, Ok(0)), "{read:?}");
    reader.join().unwrap();
    assert!(!stage.path().join("stdout").exists());
}

fn ready_pipe(path: &Path) -> BufReader<fs::File> {
    {
        let _spawn = lock_spawn();
        assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
    }
    let fd = rustix::fs::open(path, OFlags::RDONLY | OFlags::NONBLOCK, Mode::empty()).unwrap();
    BufReader::new(fs::File::from(fd))
}

fn wait_for_pid(pipe: &mut BufReader<fs::File>) -> Pid {
    let timeout = Timespec::try_from(CANCEL_LIMIT).unwrap();
    let ready = &mut [PollFd::new(pipe.get_ref(), PollFlags::IN)];
    assert_eq!(
        poll(ready, Some(&timeout)).unwrap(),
        1,
        "child did not start"
    );
    assert!(ready[0].revents().contains(PollFlags::IN));
    let mut pid = String::new();
    pipe.read_line(&mut pid).unwrap();
    Pid::from_raw(pid.trim().parse().unwrap()).unwrap()
}

fn cancel_promptly(mut worker: Worker) {
    let start = Instant::now();
    worker.send(Message::Cancel, 2, vec![]);
    assert_eq!(worker.finish(Message::Error), b"cancelled");
    let elapsed = start.elapsed();
    assert!(elapsed < CANCEL_LIMIT, "cancellation took {elapsed:?}");
}

fn assert_reaped(pid: Pid) {
    assert_eq!(
        rustix::process::test_kill_process(pid),
        Err(rustix::io::Errno::SRCH)
    );
}

#[test]
fn tools_worker_ai_usage_cancel_kills_the_cli() {
    let folder = tempfile::tempdir().unwrap();
    let binary = executable(
        folder.path(),
        "agy",
        r#"exec 3>"$(dirname "$0")/ready"
printf '%s\n' "$$" >&3
exec sleep 90
"#,
    );
    let mut pipe = ready_pipe(&folder.path().join("ready"));
    let worker = Worker::start(&ai_job(&binary));
    let pid = wait_for_pid(&mut pipe);
    cancel_promptly(worker);
    assert_reaped(pid);
}

#[test]
fn tools_worker_ai_usage_drains_but_caps_cli_output() {
    let folder = tempfile::tempdir().unwrap();
    let binary = executable(
        folder.path(),
        "agy",
        r#"
test "$*" = '-p /usage' || exit 2
printf 'Gemini Models\tWeekly Limit Remaining\t92%%\t2026-12-06T15:25:30Z\n'
head -c 1100000 /dev/zero
printf '\nGemini Models\tFive Hour Limit Remaining\t1%%\t2026-12-06T15:25:30Z\n'
head -c 1100000 /dev/zero >&2
"#,
    );
    let reply = Worker::start(&ai_job(&binary)).finish(Message::Done);
    let report: Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(report["observed_at"], 123);
    assert_eq!(report["windows"].as_array().unwrap().len(), 1);
    assert_eq!(report["windows"][0]["remaining_percent"], 92.0);
}

#[test]
fn tools_worker_ai_usage_deadline_covers_a_cli_that_closed_stdout() {
    let folder = tempfile::tempdir().unwrap();
    let binary = executable(folder.path(), "agy", "exec 1>&-\nexec sleep 90\n");
    let start = Instant::now();
    let reply = Worker::start(&ai_job(&binary)).finish(Message::Error);
    assert!(String::from_utf8_lossy(&reply).contains("timed out after 30s"));
    assert!(start.elapsed() >= core_rules::ai_usage::TIMEOUT);
    assert!(start.elapsed() < REPLY_LIMIT);
}

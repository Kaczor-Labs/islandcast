//! Runs one script command: its own process group, a hard timeout, and capped output. Only
//! the standard library and libc, so the tests run on any Unix.

use std::io::{self, Read};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use islandcast_core::script_commands::{Exit, Finished, GRACE, OUTPUT_LIMIT, Plan, TIMEOUT};

#[derive(Default)]
struct Capture {
    bytes: Vec<u8>,
    truncated: bool,
}

enum Event {
    Closed,
    Exited(io::Result<ExitStatus>),
}

/// Blocks until the script and every process holding its output have finished, or until the
/// timeout has ended them. Call it off the main thread.
pub fn run(plan: &Plan) -> Finished {
    run_within(plan, TIMEOUT, GRACE, OUTPUT_LIMIT)
}

pub(super) fn run_within(
    plan: &Plan,
    timeout: Duration,
    grace: Duration,
    limit: usize,
) -> Finished {
    let mut command = Command::new(&plan.program);
    // The values go to the script as separate arguments; no shell ever reads them.
    command
        .args(&plan.arguments)
        .current_dir(&plan.directory)
        .env("ISLANDCAST", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return Finished {
                exit: Exit::Start(error.to_string()),
                stdout: Vec::new(),
                stderr: Vec::new(),
                truncated: false,
            };
        }
    };
    let group = i32::try_from(child.id()).ok().filter(|&id| id > 0);
    let (send, receive) = mpsc::channel();
    let stdout = drain(child.stdout.take(), limit, send.clone());
    let stderr = drain(child.stderr.take(), limit, send.clone());
    thread::spawn(move || {
        let _ = send.send(Event::Exited(child.wait()));
    });

    let mut status = None;
    let mut open = 2;
    let mut timed_out = false;
    let mut signals = [libc::SIGTERM, libc::SIGKILL].into_iter();
    let mut deadline = Instant::now() + timeout;
    while status.is_none() || open > 0 {
        match receive.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Event::Closed) => open -= 1,
            Ok(Event::Exited(result)) => status = Some(result),
            Err(RecvTimeoutError::Timeout) => {
                timed_out |= status.is_none();
                // While a pipe is open some member of the group is alive, so its id is not reused.
                let Some(signal) = signals.next() else { break };
                if let Some(group) = group {
                    // SAFETY: kill only sends a signal; the negative id names the script's own group.
                    unsafe { libc::kill(-group, signal) };
                }
                deadline = Instant::now() + grace;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let exit = match status {
        _ if timed_out => Exit::TimedOut,
        Some(Ok(status)) => status
            .code()
            .map(Exit::Code)
            .or_else(|| status.signal().map(Exit::Signal))
            .unwrap_or(Exit::Code(1)),
        Some(Err(error)) => Exit::Start(error.to_string()),
        None => Exit::TimedOut,
    };
    let take = |capture: Arc<Mutex<Capture>>| {
        let mut capture = capture.lock().unwrap_or_else(|poison| poison.into_inner());
        (std::mem::take(&mut capture.bytes), capture.truncated)
    };
    let (stdout, cut_out) = take(stdout);
    let (stderr, cut_err) = take(stderr);
    Finished {
        exit,
        stdout,
        stderr,
        truncated: cut_out || cut_err,
    }
}

/// Keeps the first `limit` bytes and reads on to the end, so a chatty script never blocks on a
/// full pipe.
fn drain(
    pipe: Option<impl Read + Send + 'static>,
    limit: usize,
    done: Sender<Event>,
) -> Arc<Mutex<Capture>> {
    let capture = Arc::new(Mutex::new(Capture::default()));
    let shared = capture.clone();
    thread::spawn(move || {
        if let Some(mut pipe) = pipe {
            let mut chunk = [0; 8192];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(count) => {
                        let mut capture =
                            shared.lock().unwrap_or_else(|poison| poison.into_inner());
                        let room = limit.saturating_sub(capture.bytes.len());
                        capture.bytes.extend_from_slice(&chunk[..count.min(room)]);
                        capture.truncated |= count > room;
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        }
        let _ = done.send(Event::Closed);
    });
    capture
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use super::*;

    fn script(folder: &Path, body: &str) -> Plan {
        let path = folder.join("script.sh");
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("the script is written");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("the mode is set");
        Plan {
            program: path,
            arguments: Vec::new(),
            directory: folder.to_path_buf(),
        }
    }

    const SHORT: Duration = Duration::from_millis(300);

    #[test]
    fn arguments_arrive_literally_and_streams_are_kept_apart() {
        let folder = tempfile::tempdir().expect("a scratch folder");
        let mut plan = script(folder.path(), r#"printf '%s|' "$@"; echo oops >&2; exit 4"#);
        plan.arguments = vec!["$(touch pwned)".into(), "a b".into(), String::new()];
        let finished = run_within(&plan, Duration::from_secs(10), SHORT, 1024);
        assert_eq!(finished.exit, Exit::Code(4));
        assert_eq!(finished.stdout, b"$(touch pwned)|a b||");
        assert_eq!(finished.stderr, b"oops\n");
        assert!(!folder.path().join("pwned").exists());
    }

    #[test]
    fn output_past_the_limit_is_cut_and_the_script_still_finishes() {
        let folder = tempfile::tempdir().expect("a scratch folder");
        let plan = script(folder.path(), "head -c 100000 /dev/zero");
        let finished = run_within(&plan, Duration::from_secs(10), SHORT, 1000);
        assert_eq!(finished.exit, Exit::Code(0));
        assert_eq!(finished.stdout.len(), 1000);
        assert!(finished.truncated);
    }

    #[test]
    fn a_timeout_ends_the_whole_group_even_when_it_ignores_sigterm() {
        let folder = tempfile::tempdir().expect("a scratch folder");
        let plan = script(folder.path(), "trap '' TERM; sleep 30 & sleep 30; wait");
        let started = Instant::now();
        let finished = run_within(&plan, SHORT, SHORT, 1024);
        assert_eq!(finished.exit, Exit::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_file_that_cannot_run_reports_why() {
        let folder = tempfile::tempdir().expect("a scratch folder");
        let plan = Plan {
            program: folder.path().join("missing"),
            arguments: Vec::new(),
            directory: folder.path().to_path_buf(),
        };
        let finished = run_within(&plan, SHORT, SHORT, 1024);
        assert!(matches!(finished.exit, Exit::Start(_)));
    }
}

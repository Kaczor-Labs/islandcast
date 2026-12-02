// Ported from rust-llm-quota (https://github.com/conao3/rust-llm-quota), commit
// 4714a5767396ae3120c86722ca0943b1ddebdec7, src/process.rs. Apache-2.0
// (licenses/rust-llm-quota-Apache-2.0.txt).
//
// Changed in the port: Tokio tasks become plain threads and channels, so no async runtime is
// needed; debug printing and the Linux parent-death signal are left out; captured output is
// capped.

//! Runs a provider's CLI once, with a deadline, and kills it when the deadline passes.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use super::Error;

/// The most of a CLI's stdout or stderr kept; more is read and dropped.
const OUTPUT_LIMIT: usize = 1 << 20;
const STDERR_LIMIT: usize = 16_384;
/// How long stderr may stay open after the CLI has finished or been killed.
const STDERR_GRACE: Duration = Duration::from_millis(500);

/// How often a CLI that closed stdout is checked for its exit until the deadline.
const EXIT_CHECK: Duration = Duration::from_millis(10);

fn spawn(command: &mut Command, label: &str) -> Result<Child, Error> {
    // Its own process group, so `finish` also ends what a wrapper script started.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            Error::Missing(format!("{label}: {error}"))
        } else {
            Error::Other(format!("failed to spawn {label}: {error}"))
        }
    })
}

fn read_capped(mut reader: impl Read, limit: usize) -> String {
    let mut kept = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                let room = limit.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..read.min(room)]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&kept).into_owned()
}

fn collect(reader: impl Read + Send + 'static, limit: usize) -> Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(read_capped(reader, limit));
    });
    receiver
}

/// Ends what the CLI left in its process group, such as a helper still holding stderr. A group
/// that is already gone is fine.
fn end_group(child: &Child) {
    #[cfg(unix)]
    if let Some(group) = i32::try_from(child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
}

fn finish(child: &mut Child) {
    end_group(child);
    let _ = child.kill();
    let _ = child.wait();
}

/// Runs `command` with no input and returns its stdout once it exits successfully.
pub(super) fn run_command_stdout(
    mut command: Command,
    timeout: Duration,
    label: &str,
) -> Result<String, Error> {
    let deadline = Instant::now() + timeout;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = spawn(&mut command, label)?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        finish(&mut child);
        return Err(Error::Other(format!("missing pipes for {label}")));
    };
    let stderr = collect(stderr, STDERR_LIMIT);
    // Stdout closes when the CLI exits. One that closes it early is still held to the deadline.
    let stdout = match collect(stdout, OUTPUT_LIMIT).recv_timeout(timeout) {
        Ok(stdout) => stdout,
        Err(_) => {
            finish(&mut child);
            return Err(Error::Timeout(format!(
                "{label} timed out after {}s",
                timeout.as_secs()
            )));
        }
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(EXIT_CHECK),
            Ok(None) => {
                finish(&mut child);
                return Err(Error::Timeout(format!(
                    "{label} timed out after {}s",
                    timeout.as_secs()
                )));
            }
            Err(error) => {
                finish(&mut child);
                return Err(Error::Other(format!("failed waiting for {label}: {error}")));
            }
        }
    };
    end_group(&child);
    if !status.success() {
        let stderr = stderr.recv_timeout(STDERR_GRACE).unwrap_or_default();
        let detail = match stderr.trim() {
            "" => stdout.trim(),
            detail => detail,
        };
        return Err(Error::Target(if detail.is_empty() {
            format!("{label} exited with {status}")
        } else {
            format!("{label} exited with {status}: {detail}")
        }));
    }
    Ok(stdout)
}

/// Writes one JSON request per line to `command`'s stdin and returns the first line of stdout
/// that parses as JSON and satisfies `matcher`. The CLI is killed afterwards either way.
pub(super) fn run_json_line_exchange(
    mut command: Command,
    requests: &[String],
    timeout: Duration,
    label: &str,
    mut matcher: impl FnMut(&serde_json::Value) -> bool,
) -> Result<serde_json::Value, Error> {
    let deadline = Instant::now() + timeout;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = spawn(&mut command, label)?;
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        finish(&mut child);
        return Err(Error::Other(format!("missing pipes for {label}")));
    };
    let stderr = collect(stderr, STDERR_LIMIT);
    let (sender, lines) = mpsc::channel();
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout).take(OUTPUT_LIMIT as u64);
        let mut line = String::new();
        while matches!(reader.read_line(&mut line), Ok(read) if read > 0) {
            if sender.send(std::mem::take(&mut line)).is_err() {
                break;
            }
        }
    });

    for request in requests {
        if let Err(error) = writeln!(stdin, "{request}") {
            finish(&mut child);
            return Err(Error::Target(format!(
                "failed writing to {label} stdin: {error}"
            )));
        }
    }
    let _ = stdin.flush();

    let read = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match lines.recv_timeout(left) {
            Ok(line) => {
                let trimmed = line.trim();
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed)
                    && matcher(&value)
                {
                    break Ok(value);
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                break Err(Error::Target(format!(
                    "{label} closed stdout before returning a response"
                )));
            }
            Err(RecvTimeoutError::Timeout) => {
                break Err(Error::Timeout(format!(
                    "{label} timed out after {}s",
                    timeout.as_secs()
                )));
            }
        }
    };

    drop(stdin);
    finish(&mut child);
    read.map_err(|error| {
        let detail = stderr.recv_timeout(STDERR_GRACE).unwrap_or_default();
        match (error, detail.trim()) {
            (error, "") => error,
            (Error::Timeout(message), detail) => Error::Timeout(format!("{message}: {detail}")),
            (error, detail) => Error::Target(format!("{error}: {detail}")),
        }
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn returns_stdout_and_reports_failures_with_stderr() {
        let out = run_command_stdout(shell("printf 'a\\tb'"), Duration::from_secs(5), "sh");
        assert_eq!(out.expect("succeeds"), "a\tb");
        let failed = run_command_stdout(
            shell("echo broken >&2; exit 3"),
            Duration::from_secs(5),
            "sh",
        );
        assert!(
            matches!(&failed, Err(Error::Target(message)) if message.contains("broken")),
            "{failed:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_successful_cli_leaves_no_helper_behind() {
        use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};

        let out = run_command_stdout(
            shell("sleep 30 >/dev/null & echo $$"),
            Duration::from_secs(5),
            "sh",
        );
        let group = Pid::from_raw(out.expect("succeeds").trim().parse().expect("a pid"))
            .expect("a positive pid");
        // The kill is sent at once; leaving the process table waits on the reaper, so it is
        // polled with a hard cap.
        let deadline = Instant::now() + Duration::from_secs(2);
        while test_kill_process_group(group).is_ok() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let left = test_kill_process_group(group).is_ok();
        if left {
            let _ = kill_process_group(group, Signal::KILL);
        }
        assert!(!left, "the helper outlived its CLI");
    }

    #[test]
    fn a_missing_binary_is_its_own_error() {
        let missing = run_command_stdout(
            Command::new("/nonexistent/islandcast-test-cli"),
            Duration::from_secs(1),
            "cli",
        );
        assert!(matches!(missing, Err(Error::Missing(_))), "{missing:?}");
    }

    #[test]
    fn a_cli_that_closes_stdout_but_keeps_running_times_out() {
        let started = Instant::now();
        let lingering = run_command_stdout(
            shell("exec >&-; exec sleep 5"),
            Duration::from_millis(300),
            "sh",
        );
        assert!(matches!(lingering, Err(Error::Timeout(_))), "{lingering:?}");
        // A wrapper that leaves a child holding the pipes still ends within the budget.
        let wrapped = run_json_line_exchange(
            shell("sleep 5 & exec sleep 5"),
            &[],
            Duration::from_millis(300),
            "sh",
            |_| true,
        );
        assert!(matches!(wrapped, Err(Error::Timeout(_))), "{wrapped:?}");
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_silent_cli_times_out_and_is_killed() {
        let started = Instant::now();
        let slow = run_command_stdout(shell("exec sleep 30"), Duration::from_millis(200), "sh");
        assert!(matches!(slow, Err(Error::Timeout(_))), "{slow:?}");
        let exchange = run_json_line_exchange(
            shell("exec sleep 30"),
            &["{}".to_owned()],
            Duration::from_millis(200),
            "sh",
            |_| true,
        );
        assert!(matches!(exchange, Err(Error::Timeout(_))), "{exchange:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn the_exchange_skips_noise_until_the_matching_line() {
        let script = "read first; echo 'not json'; echo '{\"id\":1}'; echo '{\"id\":2}'";
        let value = run_json_line_exchange(
            shell(script),
            &["{}".to_owned()],
            Duration::from_secs(5),
            "sh",
            |value| value.get("id").and_then(serde_json::Value::as_i64) == Some(2),
        );
        assert_eq!(value.expect("matches"), serde_json::json!({ "id": 2 }));
        let closed =
            run_json_line_exchange(shell("echo 'x'"), &[], Duration::from_secs(5), "sh", |_| {
                true
            });
        assert!(matches!(closed, Err(Error::Target(_))), "{closed:?}");
    }
}

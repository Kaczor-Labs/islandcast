// Ported from rust-llm-quota (https://github.com/conao3/rust-llm-quota), commit
// 4714a5767396ae3120c86722ca0943b1ddebdec7, src/process.rs. Apache-2.0
// (licenses/rust-llm-quota-Apache-2.0.txt).

//! Runs one provider CLI with bounded output and a single deadline.

use std::io::{self, ErrorKind};
use std::process::Command;
use std::time::Duration;

use crate::child_group::{Output, Run};

use super::Error;

const OUTPUT_LIMIT: usize = 1 << 20;
const STDERR_LIMIT: usize = 16_384;

fn retain(kept: &mut Vec<u8>, bytes: &[u8], limit: usize) {
    let room = limit - kept.len();
    kept.extend_from_slice(&bytes[..bytes.len().min(room)]);
}

fn run_error(error: &io::Error, label: &str, timeout: Duration) -> Error {
    match error.kind() {
        ErrorKind::NotFound => Error::Missing(format!("{label}: {error}")),
        ErrorKind::TimedOut => {
            Error::Timeout(format!("{label} timed out after {}s", timeout.as_secs()))
        }
        _ => Error::Other(format!("{label}: {error}")),
    }
}

fn with_detail(error: Error, bytes: &[u8]) -> Error {
    let text = String::from_utf8_lossy(bytes);
    let detail = text.trim();
    if detail.is_empty() {
        return error;
    }
    match error {
        Error::Timeout(message) => Error::Timeout(format!("{message}: {detail}")),
        error => Error::Target(format!("{error}: {detail}")),
    }
}

pub(super) fn run_command_stdout(
    command: Command,
    run: Run<'_>,
    label: &str,
) -> Result<String, Error> {
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let timeout = run.timeout;
    let status = run
        .execute(command, None, |output| {
            match output {
                Output::Stdout(bytes) => retain(&mut stdout, bytes, OUTPUT_LIMIT),
                Output::Stderr(bytes) => retain(&mut stderr, bytes, STDERR_LIMIT),
                Output::StdoutClosed => {}
            }
            false
        })
        .map_err(|error| run_error(&error, label, timeout))?;
    if !status.success() {
        let detail = if String::from_utf8_lossy(&stderr).trim().is_empty() {
            &stdout[..stdout.len().min(STDERR_LIMIT)]
        } else {
            &stderr
        };
        return Err(with_detail(
            Error::Target(format!("{label} exited with {status}")),
            detail,
        ));
    }
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

pub(super) fn run_json_line_exchange(
    command: Command,
    requests: &[String],
    run: Run<'_>,
    label: &str,
    mut matcher: impl FnMut(&serde_json::Value) -> bool,
) -> Result<serde_json::Value, Error> {
    let mut input = String::new();
    for request in requests {
        input.push_str(request);
        input.push('\n');
    }
    let mut stderr = Vec::new();
    let mut line = Vec::new();
    let mut response = None;
    let mut remaining = OUTPUT_LIMIT;
    let timeout = run.timeout;
    let mut parse = |line: &[u8]| {
        if let Ok(value) = serde_json::from_slice(line)
            && matcher(&value)
        {
            response = Some(value);
            return true;
        }
        false
    };
    run.execute(command, Some(input.as_bytes()), |output| {
        match output {
            Output::Stderr(bytes) => retain(&mut stderr, bytes, STDERR_LIMIT),
            Output::StdoutClosed => {
                parse(&line);
                return true;
            }
            Output::Stdout(bytes) => {
                let bytes = &bytes[..bytes.len().min(remaining)];
                remaining -= bytes.len();
                for part in bytes.split_inclusive(|&byte| byte == b'\n') {
                    line.extend_from_slice(part);
                    if part.ends_with(b"\n") {
                        if parse(&line) {
                            return true;
                        }
                        line.clear();
                    }
                }
                if remaining == 0 {
                    parse(&line);
                    return true;
                }
            }
        }
        false
    })
    .map_err(|error| with_detail(run_error(&error, label, timeout), &stderr))?;
    response.ok_or_else(|| {
        let reason = if remaining == 0 {
            "exceeded the stdout limit before returning a response"
        } else {
            "closed stdout before returning a response"
        };
        with_detail(Error::Target(format!("{label} {reason}")), &stderr)
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{thread, time::Instant};

    fn within(timeout: Duration) -> Run<'static> {
        Run {
            timeout,
            cancel: None,
            completion: crate::child_group::Completion::Cli,
        }
    }

    fn shell(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn returns_stdout_and_reports_failures_with_stderr() {
        let out = run_command_stdout(
            shell("printf 'a\\tb'"),
            within(Duration::from_secs(5)),
            "sh",
        );
        assert_eq!(out.expect("succeeds"), "a\tb");
        let failed = run_command_stdout(
            shell("echo broken >&2; exit 3"),
            within(Duration::from_secs(5)),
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
            within(Duration::from_secs(5)),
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
            within(Duration::from_secs(1)),
            "cli",
        );
        assert!(matches!(missing, Err(Error::Missing(_))), "{missing:?}");
    }

    #[test]
    fn a_cli_that_closes_stdout_but_keeps_running_times_out() {
        let started = Instant::now();
        let lingering = run_command_stdout(
            shell("exec >&-; exec sleep 5"),
            within(Duration::from_millis(300)),
            "sh",
        );
        assert!(matches!(lingering, Err(Error::Timeout(_))), "{lingering:?}");
        // A wrapper that leaves a child holding the pipes still ends within the budget.
        let wrapped = run_json_line_exchange(
            shell("sleep 5 & exec sleep 5"),
            &[],
            within(Duration::from_millis(300)),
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
        let slow = run_command_stdout(
            shell("exec sleep 30"),
            within(Duration::from_millis(200)),
            "sh",
        );
        assert!(matches!(slow, Err(Error::Timeout(_))), "{slow:?}");
        let exchange = run_json_line_exchange(
            shell("exec sleep 30"),
            &["{}".to_owned()],
            within(Duration::from_millis(200)),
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
            within(Duration::from_secs(5)),
            "sh",
            |value| value.get("id").and_then(serde_json::Value::as_i64) == Some(2),
        );
        assert_eq!(value.expect("matches"), serde_json::json!({ "id": 2 }));
        let closed = run_json_line_exchange(
            shell("echo 'x'"),
            &[],
            within(Duration::from_secs(5)),
            "sh",
            |_| true,
        );
        assert!(matches!(closed, Err(Error::Target(_))), "{closed:?}");
    }
}

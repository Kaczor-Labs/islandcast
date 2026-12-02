//! Runs a tool with a hard time limit, so no Mac Tools call can hang.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use islandcast_core::mac_tools::BackendError;

/// How long a `defaults`, `chflags` or `killall` run may take.
pub(super) const LIMIT: Duration = Duration::from_secs(10);
/// From SIGTERM to SIGKILL.
const GRACE: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(20);

pub(super) struct Output {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    /// The tool's own message, or its exit status.
    pub fn failure(&self, program: &str) -> BackendError {
        let detail = self.stderr.trim();
        BackendError::Failed(if detail.is_empty() {
            format!("{program} exited with {}.", self.status)
        } else {
            detail.to_owned()
        })
    }
}

/// Runs `program` in its own process group. Past `limit` the group gets SIGTERM, then SIGKILL
/// two seconds later. Both pipes drain on their own threads, and a pipe a leftover grandchild
/// holds open is given up on after the grace period instead of blocking.
pub(super) fn run(program: &str, args: &[&str], limit: Duration) -> Result<Output, BackendError> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|error| BackendError::Failed(format!("{program} could not start: {error}")))?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(POLL),
            Ok(None) => {
                stop(&mut child);
                return Err(BackendError::Failed(format!(
                    "{program} took longer than {} seconds and was stopped.",
                    limit.as_secs()
                )));
            }
            Err(error) => {
                stop(&mut child);
                return Err(BackendError::Failed(format!("{program} failed: {error}")));
            }
        }
    };
    Ok(Output {
        status,
        stdout: stdout.recv_timeout(GRACE).unwrap_or_default(),
        stderr: stderr.recv_timeout(GRACE).unwrap_or_default(),
    })
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    if let Some(mut pipe) = pipe {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            let _ = sender.send(String::from_utf8_lossy(&bytes).into_owned());
        });
    }
    receiver
}

fn stop(child: &mut Child) {
    let Some(group) = i32::try_from(child.id()).ok().filter(|&pid| pid > 0) else {
        let _ = child.kill();
        let _ = child.wait();
        return;
    };
    // SAFETY: the child is not reaped yet, so its PID still names the group it leads.
    unsafe { libc::kill(-group, libc::SIGTERM) };
    let deadline = Instant::now() + GRACE;
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        thread::sleep(POLL);
    }
    // SAFETY: as above; the group leader is still unreaped.
    unsafe { libc::kill(-group, libc::SIGKILL) };
    let _ = child.wait();
}

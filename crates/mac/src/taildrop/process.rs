// Ported from Tinycast fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b (AGPL-3.0-or-later).
// Taildrop/Service/TaildropSystem+Live.swift (TaildropProcess).

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{self, PipeReader, PipeWriter, Read};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use islandcast_core::taildrop::{Failure, Output};

const STOP_GRACE: Duration = Duration::from_millis(200);
const MAX_DIAGNOSTIC: usize = 64 << 10;
const MAX_REPLY: usize = 8 << 20;

/// Cancels a Taildrop job and wakes its active tool worker.
#[derive(Debug, Default)]
pub struct Cancellation {
    state: Mutex<CancelState>,
    inherited_group: bool,
}

#[derive(Debug, Default)]
struct CancelState {
    cancelled: bool,
    wake: Option<PipeWriter>,
}

impl Cancellation {
    /// Leaves the CLI in the worker's supervised process group.
    pub fn in_worker() -> Self {
        Self {
            inherited_group: true,
            ..Self::default()
        }
    }

    /// Requests cancellation and closes the active tool's wake pipe.
    pub fn cancel(&self) {
        let wake = {
            let mut state = self.state.lock().expect("Taildrop cancellation lock");
            state.cancelled = true;
            state.wake.take()
        };
        drop(wake);
    }

    /// Returns whether this job has received a cancellation request.
    pub fn is_cancelled(&self) -> bool {
        self.state
            .lock()
            .expect("Taildrop cancellation lock")
            .cancelled
    }

    pub(super) fn check(&self) -> Result<(), Failure> {
        if self.is_cancelled() {
            Err(Failure::Cancelled)
        } else {
            Ok(())
        }
    }

    fn subscribe(&self) -> Result<(PipeReader, Subscription<'_>), Failure> {
        let (reader, writer) = io::pipe().map_err(|_| Failure::Tool)?;
        let mut state = self.state.lock().expect("Taildrop cancellation lock");
        if state.cancelled {
            return Err(Failure::Cancelled);
        }
        if state.wake.is_some() {
            return Err(Failure::Tool);
        }
        state.wake = Some(writer);
        Ok((reader, Subscription { cancel: self }))
    }
}

struct Subscription<'a> {
    cancel: &'a Cancellation,
}

impl Drop for Subscription<'_> {
    fn drop(&mut self) {
        let wake = self
            .cancel
            .state
            .lock()
            .expect("Taildrop cancellation lock")
            .wake
            .take();
        drop(wake);
    }
}

pub(super) fn run(
    program: &str,
    args: &[OsString],
    cancel: &Cancellation,
) -> Result<Output, Failure> {
    let (stopping, _subscription) = cancel.subscribe()?;
    let (exited, notify_exit) = io::pipe().map_err(|_| Failure::Tool)?;
    let mut command = Command::new(program);
    if !cancel.inherited_group {
        command.process_group(0);
    }
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| Failure::Tool)?;
    let Some(pid) = libc::pid_t::try_from(child.id())
        .ok()
        .filter(|&pid| pid > 0)
    else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Failure::Tool);
    };
    let target = if cancel.inherited_group { pid } else { -pid };
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");

    let capture = thread::scope(|scope| {
        let waiter = match thread::Builder::new().spawn_scoped(scope, move || {
            let _notify_exit = notify_exit;
            wait_for_exit(pid)
        }) {
            Ok(waiter) => waiter,
            Err(_) => {
                signal(target, libc::SIGKILL);
                let _ = child.kill();
                return Err(Failure::Tool);
            }
        };
        let output = collect(
            &stopping,
            &exited,
            target,
            stdout,
            stderr,
            Capture::stdout(args),
        );
        if output.is_err() {
            signal(target, libc::SIGKILL);
            let _ = child.kill();
        }
        waiter
            .join()
            .map_err(|_| Failure::Tool)?
            .map_err(|_| Failure::Tool)?;
        output
    });
    let status = child.wait().map_err(|_| Failure::Tool);
    cancel.check()?;
    let (text, errors) = capture?;
    Ok(Output {
        success: status?.success(),
        text: text.into_text(),
        errors: errors.into_text(),
    })
}

fn wait_for_exit(pid: libc::pid_t) -> io::Result<()> {
    let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::uninit();
    loop {
        // SAFETY: waitid writes into valid storage. WNOWAIT keeps the PID reserved
        // until the worker has finished signalling the group and reaps the child.
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if result == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn signal(target: libc::pid_t, signal: libc::c_int) {
    // SAFETY: the child started as group leader and its PID is still reserved.
    unsafe { libc::kill(target, signal) };
}

fn poll_fd(fd: RawFd) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }
}

fn wait_ready(fds: &mut [libc::pollfd], deadline: Option<Instant>) -> io::Result<bool> {
    loop {
        let timeout = if let Some(end) = deadline {
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(false);
            }
            remaining.as_millis().max(1) as libc::c_int
        } else {
            -1
        };
        // SAFETY: the slice contains one writable pollfd for each descriptor passed.
        let result = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
        if result >= 0 {
            return Ok(result > 0);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn collect(
    stopping: &PipeReader,
    exited: &PipeReader,
    target: libc::pid_t,
    mut stdout: impl Read + AsRawFd,
    mut stderr: impl Read + AsRawFd,
    mut text: Capture,
) -> Result<(Capture, Capture), Failure> {
    let mut errors = Capture::Diagnostic(VecDeque::new());
    let mut fds = [
        poll_fd(stopping.as_raw_fd()),
        poll_fd(exited.as_raw_fd()),
        poll_fd(stdout.as_raw_fd()),
        poll_fd(stderr.as_raw_fd()),
    ];
    let mut deadline = None;
    while fds[1..].iter().any(|fd| fd.fd >= 0) {
        if !wait_ready(&mut fds, deadline).map_err(|_| Failure::Tool)? {
            return Err(Failure::Cancelled);
        }
        let [stopping, exited, output, diagnostic] = &mut fds;
        if stopping.revents != 0 {
            signal(target, libc::SIGTERM);
            deadline = Some(Instant::now() + STOP_GRACE);
            stopping.fd = -1;
        }
        if exited.revents != 0 {
            exited.fd = -1;
        }
        if deadline.is_some() && exited.fd == -1 {
            return Err(Failure::Cancelled);
        }
        if output.revents != 0 && !text.read(&mut stdout)? {
            output.fd = -1;
        }
        if diagnostic.revents != 0 && !errors.read(&mut stderr)? {
            diagnostic.fd = -1;
        }
    }
    Ok((text, errors))
}

enum Capture {
    Reply(Vec<u8>),
    Diagnostic(VecDeque<u8>),
}

impl Capture {
    fn stdout(args: &[OsString]) -> Self {
        let listing = matches!(args, [file, cp, targets] if file == "file" && cp == "cp" && targets == "--targets");
        let status = matches!(args, [status, json] if status == "status" && json == "--json");
        if listing || status {
            Self::Reply(Vec::new())
        } else {
            Self::Diagnostic(VecDeque::new())
        }
    }

    fn read(&mut self, pipe: &mut impl Read) -> Result<bool, Failure> {
        let mut chunk = [0; 8192];
        let count = match pipe.read(&mut chunk) {
            Ok(0) => return Ok(false),
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => return Ok(true),
            Err(_) => return Err(Failure::Tool),
        };
        let chunk = &chunk[..count];
        match self {
            Self::Reply(bytes) => {
                if bytes.len() + count > MAX_REPLY {
                    return Err(Failure::Tool);
                }
                bytes.extend_from_slice(chunk);
            }
            Self::Diagnostic(bytes) => {
                let overflow = (bytes.len() + count).saturating_sub(MAX_DIAGNOSTIC);
                bytes.drain(..overflow);
                bytes.extend(chunk);
            }
        }
        Ok(true)
    }

    fn into_text(self) -> String {
        let bytes = match self {
            Self::Reply(bytes) => bytes,
            Self::Diagnostic(bytes) => bytes.into(),
        };
        String::from_utf8(bytes)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
    }
}

#[cfg(test)]
mod tests {
    // Ported from Tests/nc-Taildrop-process-test.swift.
    use std::ffi::CString;
    use std::fs::OpenOptions;
    use std::io::{BufRead, BufReader};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn captures_output_and_errors_without_joining_arguments() {
        let cancel = Cancellation::default();
        let output = run("/bin/echo", &["hi".into(), "a b".into()], &cancel).unwrap();
        assert!(output.success);
        assert_eq!(output.text, "hi a b\n");
        assert!(output.errors.is_empty());

        let args = ["-c", "printf '%70000s' '' >&2; echo error >&2; exit 3"].map(OsString::from);
        let output = run("/bin/sh", &args, &cancel).unwrap();
        assert!(!output.success);
        assert_eq!(output.errors.len(), MAX_DIAGNOSTIC);
        assert!(output.errors.ends_with("error\n"));
        assert!(output.text.is_empty());
    }

    #[test]
    fn cancelling_wakes_the_worker_when_a_descendant_holds_the_pipes_open() {
        let scratch = tempfile::tempdir().unwrap();
        let pid_fifo = scratch.path().join("pid");
        let fifo = CString::new(pid_fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: the name is a NUL-terminated path in the private test directory.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let reader = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&pid_fifo)
            .unwrap();
        let _writer = OpenOptions::new().write(true).open(&pid_fifo).unwrap();
        let cancel = Cancellation::default();
        let args = [
            "-c".into(),
            "/bin/sleep 4 & echo $$ > \"$0\"; exec /bin/sleep 4".into(),
            pid_fifo.into_os_string(),
        ];
        thread::scope(|scope| {
            let (done, result) = mpsc::channel();
            let worker_cancel = &cancel;
            scope.spawn(move || {
                let _ = done.send(run("/bin/sh", &args, worker_cancel));
            });
            let mut fds = [poll_fd(reader.as_raw_fd())];
            wait_ready(&mut fds, Some(Instant::now() + Duration::from_secs(5))).unwrap();
            assert_ne!(
                fds[0].revents & libc::POLLIN,
                0,
                "the tool announced its PID"
            );
            let mut pid = String::new();
            BufReader::new(reader).read_line(&mut pid).unwrap();
            let pid: libc::pid_t = pid.trim().parse().unwrap();

            cancel.cancel();
            assert!(matches!(
                result.recv_timeout(Duration::from_secs(2)),
                Ok(Err(Failure::Cancelled))
            ));
            // SAFETY: signal 0 checks the PID without sending a signal.
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
            assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
        });
    }
}

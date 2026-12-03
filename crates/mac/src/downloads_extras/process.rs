//! Process-group lifetime, capped output, and cancellation for tool invocations.

use std::io::{self, PipeReader, Read};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use islandcast_core::downloads_extras::{CancelWake, Cancellation};

const POLL: Duration = Duration::from_millis(25);
const GRACE: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("the operation timed out")]
    Timeout,
    #[error("the operation was cancelled")]
    Cancelled,
    #[error("the output limit was exceeded")]
    Limit,
}

pub(super) struct Result {
    pub status: std::result::Result<ExitStatus, Error>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Clone, Copy)]
pub(super) enum Capture {
    CombinedTail(usize),
    Tail(usize),
    Limited(usize),
    Prefix(usize),
}

pub(super) struct Group {
    child: Child,
    reaped: bool,
    inherited_group: bool,
}

impl Group {
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        Self::spawn_with_group(command, false)
    }

    fn spawn_with_group(command: &mut Command, inherited_group: bool) -> io::Result<Self> {
        if !inherited_group {
            command.process_group(0);
        }
        command.stdin(Stdio::null()).spawn().map(|child| Self {
            child,
            reaped: false,
            inherited_group,
        })
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    pub fn status(&mut self) -> io::Result<Option<ExitStatus>> {
        let status = self.child.try_wait()?;
        self.reaped = status.is_some();
        Ok(status)
    }

    fn signal(&self, signal: libc::c_int) {
        if !self.reaped
            && let Ok(pid) = i32::try_from(self.child.id())
        {
            let target = if self.inherited_group { pid } else { -pid };
            // SAFETY: the target is our unreaped child or its dedicated process group.
            unsafe { libc::kill(target, signal) };
        }
    }

    fn reap(&mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait()?;
        self.reaped = true;
        Ok(status)
    }

    pub fn stop(&mut self) {
        self.terminate();
    }

    fn terminate(&mut self) {
        if !self.reaped {
            self.stop_signal();
            let _ = self.reap();
        }
    }

    fn stop_signal(&self) {
        if self.inherited_group {
            self.signal(libc::SIGKILL);
            return;
        }
        self.signal(libc::SIGTERM);
        let deadline = Instant::now() + GRACE;
        while Instant::now() < deadline {
            let Ok(pid) = i32::try_from(self.child.id()) else {
                break;
            };
            // SAFETY: a zero signal only checks whether this child process group still exists.
            if unsafe { libc::kill(-pid, 0) } != 0 {
                return;
            }
            thread::sleep(POLL);
        }
        self.signal(libc::SIGKILL);
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        if !self.reaped {
            self.signal(libc::SIGKILL);
            let _ = self.reap();
        }
    }
}

pub(super) fn wait(
    duration: Duration,
    cancellation: &Cancellation,
) -> std::result::Result<(), Error> {
    let (wake, wait) = std::sync::mpsc::channel::<()>();
    let _subscription = cancellation.on_cancel(move || drop(wake));
    let _ = wait.recv_timeout(duration);
    if cancellation.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

pub(super) fn cancel_pipe(cancellation: &Cancellation) -> io::Result<(PipeReader, CancelWake)> {
    let (reader, writer) = io::pipe()?;
    Ok((reader, cancellation.on_cancel(move || drop(writer))))
}

pub(super) fn readable(fd: RawFd) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }
}

pub(super) fn wait_ready(fds: &mut [libc::pollfd], deadline: Option<Instant>) -> io::Result<bool> {
    loop {
        let timeout = if let Some(deadline) = deadline {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Ok(false);
            };
            i32::try_from(remaining.as_millis() + 1).unwrap_or(i32::MAX)
        } else {
            -1
        };
        // SAFETY: fds is writable for the supplied descriptor count.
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

fn observe_exit(pid: libc::id_t) -> io::Result<()> {
    // SAFETY: zero is a valid initial signal information record.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: the caller keeps the child PID reserved, and info points to writable memory.
        if unsafe { libc::waitid(libc::P_PID, pid, &mut info, libc::WEXITED | libc::WNOWAIT) } == 0
        {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

pub(super) fn run(
    command: &mut Command,
    timeout: Duration,
    cancellation: &Cancellation,
    capture: Capture,
    mut line: impl FnMut(&str),
) -> Result {
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let status = (|| {
        if cancellation.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let (mut output, writer) = io::pipe()?;
        nonblocking(&output)?;
        let mut errors = None;
        if matches!(capture, Capture::CombinedTail(_)) {
            command.stderr(writer.try_clone()?);
        } else {
            let (reader, writer) = io::pipe()?;
            nonblocking(&reader)?;
            command.stderr(writer);
            errors = Some(reader);
        }
        command.stdout(writer);
        let group = Group::spawn_with_group(command, cancellation.inherits_group());
        // Release Command's copies so that EOF follows the last child writer.
        command.stdout(Stdio::null()).stderr(Stdio::null());
        let mut group = group?;
        let deadline = Instant::now().checked_add(timeout);
        let mut pending = Vec::new();
        let mut output_line = |bytes: &[u8]| {
            for part in bytes.split_inclusive(|&byte| byte == b'\n' || byte == b'\r') {
                if pending.len() + part.len() > 64 * 1024 {
                    pending.clear();
                }
                pending.extend_from_slice(part);
                if matches!(part.last(), Some(b'\n' | b'\r')) {
                    line(String::from_utf8_lossy(&pending).trim_end_matches(['\n', '\r']));
                    pending.clear();
                }
            }
        };
        let stderr_capture = match capture {
            Capture::Prefix(_) => Capture::Tail(8192),
            capture => capture,
        };
        let (stopping, _subscription) = cancel_pipe(cancellation)?;
        let (exited, notify) = io::pipe()?;
        let pid = libc::id_t::try_from(group.id()).map_err(io::Error::other)?;
        let status = thread::scope(|scope| {
            let observer = thread::Builder::new().spawn_scoped(scope, move || {
                let _notify = notify;
                observe_exit(pid)
            })?;
            let mut fds = [
                readable(stopping.as_raw_fd()),
                readable(exited.as_raw_fd()),
                readable(output.as_raw_fd()),
                readable(errors.as_ref().map_or(-1, AsRawFd::as_raw_fd)),
            ];
            let result = (|| {
                loop {
                    if !wait_ready(&mut fds, deadline)? {
                        return Err(Error::Timeout);
                    }
                    if cancellation.is_cancelled() {
                        return Err(Error::Cancelled);
                    }
                    let [_, exit, out, err] = &mut fds;
                    let done = exit.revents != 0;
                    if (done || out.revents != 0)
                        && !drain(&mut output, &mut stdout, capture, &mut output_line)?
                    {
                        out.fd = -1;
                    }
                    if let Some(errors) = &mut errors
                        && (done || err.revents != 0)
                        && !drain(errors, &mut stderr, stderr_capture, |_| {})?
                    {
                        err.fd = -1;
                    }
                    if done {
                        if !group.inherited_group {
                            group.signal(libc::SIGKILL);
                        }
                        return Ok(());
                    }
                }
            })();
            if result.is_err() {
                if matches!((capture, &result), (Capture::Prefix(_), Err(Error::Limit))) {
                    group.signal(libc::SIGKILL);
                } else {
                    group.stop_signal();
                }
            }
            observer
                .join()
                .map_err(|_| io::Error::other("tool exit observer panicked"))??;
            let exit = group.reap();
            result.and_then(|()| exit.map_err(Into::into))
        });
        if !pending.is_empty() {
            line(&String::from_utf8_lossy(&pending));
        }
        status
    })();
    Result {
        status,
        stdout,
        stderr,
    }
}

fn nonblocking(reader: &PipeReader) -> io::Result<()> {
    // SAFETY: the descriptor belongs to this pipe reader and F_SETFL takes an integer bitmask.
    let result = unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn drain(
    reader: &mut PipeReader,
    output: &mut Vec<u8>,
    capture: Capture,
    mut bytes_read: impl FnMut(&[u8]),
) -> std::result::Result<bool, Error> {
    let mut chunk = [0; 8192];
    let limit = match capture {
        Capture::CombinedTail(limit)
        | Capture::Tail(limit)
        | Capture::Limited(limit)
        | Capture::Prefix(limit) => limit,
    };
    for _ in 0..128 {
        match reader.read(&mut chunk) {
            Ok(0) => return Ok(false),
            Ok(count) => {
                let bytes = &chunk[..count];
                if matches!(capture, Capture::Prefix(_)) {
                    let take = count.min(limit - output.len());
                    output.extend_from_slice(&bytes[..take]);
                    if output.len() == limit {
                        return Err(Error::Limit);
                    }
                    continue;
                }
                bytes_read(bytes);
                let overflow = (output.len() + bytes.len()).saturating_sub(limit);
                if overflow > 0 && matches!(capture, Capture::Limited(_)) {
                    return Err(Error::Limit);
                }
                let from_output = overflow.min(output.len());
                output.drain(..from_output);
                output.extend_from_slice(&bytes[overflow - from_output..]);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(true)
}

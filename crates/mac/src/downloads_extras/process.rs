//! Process-group lifetime, capped output, and cancellation for tool invocations.

use std::io::{self, PipeReader, Read};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use islandcast_core::downloads_extras::Cancellation;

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
}

impl Group {
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        command
            .stdin(Stdio::null())
            .process_group(0)
            .spawn()
            .map(|child| Self {
                child,
                reaped: false,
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

    fn finished(&mut self) -> io::Result<Option<ExitStatus>> {
        let pid = libc::id_t::try_from(self.child.id()).map_err(io::Error::other)?;
        // SAFETY: the child PID belongs to this Group, and the zeroed storage is valid for waitid.
        // WNOWAIT keeps the PID reserved until the group has been signaled and the child reaped.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: info points to writable siginfo_t storage and P_PID selects this child.
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                pid,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result != 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::Interrupted {
                Ok(None)
            } else {
                Err(error)
            };
        }
        // SAFETY: waitid either populated siginfo or left the zeroed storage unchanged.
        if unsafe { info.si_pid() } == 0 {
            return Ok(None);
        }
        self.signal(libc::SIGKILL);
        self.reap().map(Some)
    }

    fn signal(&self, signal: libc::c_int) {
        if !self.reaped
            && let Ok(pid) = i32::try_from(self.child.id())
        {
            // SAFETY: the child owns the new process group identified by its positive PID.
            unsafe { libc::kill(-pid, signal) };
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
        if self.reaped {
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
                let _ = self.reap();
                return;
            }
            thread::sleep(POLL);
        }
        self.signal(libc::SIGKILL);
        let _ = self.reap();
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
    let start = Instant::now();
    loop {
        if cancellation.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let remaining = duration.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Ok(());
        }
        thread::sleep(remaining.min(POLL));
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
        let group = Group::spawn(command);
        // Release Command's copies so that EOF follows the last child writer.
        command.stdout(Stdio::null()).stderr(Stdio::null());
        let mut group = group?;
        let start = Instant::now();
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
        let status = loop {
            let result =
                drain(&mut output, &mut stdout, capture, &mut output_line).and_then(|()| {
                    errors.as_mut().map_or(Ok(()), |errors| {
                        drain(errors, &mut stderr, stderr_capture, |_| {})
                    })
                });
            if let Err(error) = result {
                if !matches!((capture, &error), (Capture::Prefix(_), Error::Limit)) {
                    group.terminate();
                }
                break Err(error);
            }
            if cancellation.is_cancelled() || start.elapsed() >= timeout {
                group.terminate();
                let _ = drain(&mut output, &mut stdout, capture, &mut output_line);
                if let Some(errors) = &mut errors {
                    let _ = drain(errors, &mut stderr, stderr_capture, |_| {});
                }
                break Err(if cancellation.is_cancelled() {
                    Error::Cancelled
                } else {
                    Error::Timeout
                });
            }
            if let Some(status) = group.finished()? {
                drain(&mut output, &mut stdout, capture, &mut output_line)?;
                if let Some(errors) = &mut errors {
                    drain(errors, &mut stderr, stderr_capture, |_| {})?;
                }
                break Ok(status);
            }
            thread::sleep(POLL);
        };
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
) -> std::result::Result<(), Error> {
    let mut chunk = [0; 8192];
    let limit = match capture {
        Capture::CombinedTail(limit)
        | Capture::Tail(limit)
        | Capture::Limited(limit)
        | Capture::Prefix(limit) => limit,
    };
    for _ in 0..128 {
        match reader.read(&mut chunk) {
            Ok(0) => break,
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
    Ok(())
}

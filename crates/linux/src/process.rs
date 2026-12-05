//! One-shot child processes for the `ai-usage` worker, script commands and Omarchy's helpers,
//! driven from the host's event loop. The child leads its own process group, its stdout and
//! stderr are read without blocking up to a cap, and its exit, a kill or a drop ends the whole
//! group, so nothing it started outlives the job.
//!
//! One `epoll` descriptor stands for the two pipes and the child's pidfd, so the host watches a
//! single descriptor and arms one timeout at `deadline`, where it calls `kill`.

use std::io::{self, ErrorKind, Read};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use rustix::event::epoll::{self, EventData, EventFlags};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::Errno;
use rustix::process::{
    Pid, PidfdFlags, Signal, WaitId, WaitIdOptions, kill_process_group, pidfd_open, waitid,
};

/// The most bytes one `drain` reads per pipe, so a flood cannot hold the host. The descriptor
/// stays readable and the loop calls again.
const DRAIN_BUDGET: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// From spawn to `deadline`.
    pub timeout: Duration,
    /// Bytes kept per stream; the rest is read and dropped so the child never stalls.
    pub max_output: usize,
}

#[derive(Debug)]
pub struct Finished {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Output went past `max_output` on either stream.
    pub truncated: bool,
    /// Ended by `kill`, not by its own exit.
    pub killed: bool,
}

#[derive(Debug)]
struct Stream<P> {
    pipe: Option<P>,
    kept: Vec<u8>,
}

impl<P: Read> Stream<P> {
    /// Reads what is there. True when bytes past `cap` were dropped.
    fn read(&mut self, cap: usize) -> io::Result<bool> {
        let mut truncated = false;
        let mut chunk = [0_u8; 8192];
        let mut budget = DRAIN_BUDGET;
        while budget > 0 {
            let Some(pipe) = self.pipe.as_mut() else {
                break;
            };
            match pipe.read(&mut chunk) {
                Ok(0) => self.pipe = None,
                Ok(read) => {
                    budget = budget.saturating_sub(read);
                    let room = cap.saturating_sub(self.kept.len()).min(read);
                    self.kept.extend_from_slice(&chunk[..room]);
                    truncated |= room < read;
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) => return Err(error),
            }
        }
        Ok(truncated)
    }
}

/// A running child. Its descriptor is readable when output or the exit is waiting.
#[derive(Debug)]
pub struct Job {
    child: Child,
    pidfd: OwnedFd,
    epoll: OwnedFd,
    stdout: Stream<ChildStdout>,
    stderr: Stream<ChildStderr>,
    max_output: usize,
    truncated: bool,
    deadline: Instant,
    done: bool,
}

fn nonblocking(fd: impl AsFd) -> io::Result<()> {
    let flags = fcntl_getfl(&fd)?;
    Ok(fcntl_setfl(&fd, flags | OFlags::NONBLOCK)?)
}

impl Job {
    /// Starts `command` with stdin from `/dev/null`, as the leader of a new process group.
    ///
    /// # Errors
    ///
    /// A timeout past what `Instant` can hold, the program cannot start, or the kernel refuses a pidfd or `epoll` descriptor.
    pub fn spawn(mut command: Command, limits: Limits) -> io::Result<Self> {
        let deadline = Instant::now()
            .checked_add(limits.timeout)
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "timeout too long"))?;
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()?;
        let pid = Pid::from_child(&child);
        let setup = || -> io::Result<(OwnedFd, OwnedFd)> {
            let pidfd = pidfd_open(pid, PidfdFlags::empty())?;
            let epoll = epoll::create(epoll::CreateFlags::CLOEXEC)?;
            for fd in [
                child.stdout.as_ref().map(AsFd::as_fd),
                child.stderr.as_ref().map(AsFd::as_fd),
                Some(pidfd.as_fd()),
            ]
            .into_iter()
            .flatten()
            {
                nonblocking(fd)?;
                epoll::add(&epoll, fd, EventData::new_u64(0), EventFlags::IN)?;
            }
            Ok((pidfd, epoll))
        };
        let (pidfd, epoll) = match setup() {
            Ok(fds) => fds,
            Err(error) => {
                let _ = kill_process_group(pid, Signal::KILL);
                let _ = child.wait();
                return Err(error);
            }
        };
        Ok(Self {
            stdout: Stream {
                pipe: child.stdout.take(),
                kept: Vec::new(),
            },
            stderr: Stream {
                pipe: child.stderr.take(),
                kept: Vec::new(),
            },
            child,
            pidfd,
            epoll,
            max_output: limits.max_output,
            truncated: false,
            deadline,
            done: false,
        })
    }

    /// Spawn time plus the timeout. The host calls `kill` at this instant.
    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    /// The stdout kept so far.
    pub fn stdout(&self) -> &[u8] {
        &self.stdout.kept
    }

    fn read(&mut self) -> io::Result<()> {
        self.truncated |= self.stdout.read(self.max_output)?;
        self.truncated |= self.stderr.read(self.max_output)?;
        Ok(())
    }

    /// Reads waiting output without blocking. Once the leader has exited it ends the rest of
    /// its group and returns the result; until then `None`. After `Some`, the job is spent and
    /// the host stops watching it.
    ///
    /// # Errors
    ///
    /// Read and wait errors.
    pub fn drain(&mut self) -> io::Result<Option<Finished>> {
        if self.done {
            return Ok(None);
        }
        self.read()?;
        let exited = loop {
            match waitid(
                WaitId::PidFd(self.pidfd.as_fd()),
                WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
            ) {
                Err(Errno::INTR) => {}
                result => break result?.is_some(),
            }
        };
        if !exited {
            return Ok(None);
        }
        self.finish(false).map(Some)
    }

    /// Ends the whole group now and returns what it wrote.
    ///
    /// # Errors
    ///
    /// Read and wait errors.
    pub fn kill(mut self) -> io::Result<Finished> {
        self.finish(true)
    }

    /// The leader is not reaped yet, so its pid still names the group when it is signalled.
    fn finish(&mut self, killed: bool) -> io::Result<Finished> {
        self.done = true;
        let read = self.read();
        let signalled = match kill_process_group(Pid::from_child(&self.child), Signal::KILL) {
            Ok(()) | Err(Errno::SRCH) => Ok(()),
            Err(error) => Err(io::Error::from(error)),
        };
        let status = self.child.wait()?;
        read?;
        signalled?;
        Ok(Finished {
            status,
            stdout: std::mem::take(&mut self.stdout.kept),
            stderr: std::mem::take(&mut self.stderr.kept),
            truncated: self.truncated,
            killed,
        })
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if !self.done {
            let _ = kill_process_group(Pid::from_child(&self.child), Signal::KILL);
            let _ = self.child.wait();
        }
    }
}

impl AsFd for Job {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.epoll.as_fd()
    }
}

impl AsRawFd for Job {
    fn as_raw_fd(&self) -> RawFd {
        self.epoll.as_raw_fd()
    }
}

#[cfg(test)]
mod tests;

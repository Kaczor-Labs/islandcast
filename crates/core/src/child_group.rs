use std::io::{self, ErrorKind, PipeWriter, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::{net::UnixStream, process::CommandExt};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};

pub(crate) enum Output<'a> {
    Stdout(&'a [u8]),
    Stderr(&'a [u8]),
    StdoutClosed,
}

pub(crate) enum Completion {
    Script { grace: Duration },
    Cli,
}

pub(crate) struct Run<'a> {
    pub timeout: Duration,
    pub cancel: Option<&'a UnixStream>,
    pub completion: Completion,
}

impl Run<'_> {
    pub(crate) fn execute(
        self,
        mut command: Command,
        input: Option<&[u8]>,
        read: impl FnMut(Output<'_>) -> bool,
    ) -> io::Result<ExitStatus> {
        let deadline = Instant::now() + self.timeout;
        let (stdin, _reader) = if let Some(input) = input {
            let (read, write) = io::pipe()?;
            fcntl_setfl(&write, fcntl_getfl(&write)? | OFlags::NONBLOCK)?;
            // A peer held by the worker prevents SIGPIPE if the CLI closes stdin early.
            let reader = read.try_clone()?;
            command.stdin(Stdio::from(read));
            (Some((write, input)), Some(reader))
        } else {
            command.stdin(Stdio::null());
            (None, None)
        };
        command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        let (exit, notify) = UnixStream::pair()?;
        let child = command.spawn()?;
        let mut group = ChildGroup::new(child);
        thread::scope(move |scope| {
            let pid = group.pid;
            let waiter = thread::Builder::new().spawn_scoped(scope, move || {
                let result = loop {
                    // Keep the leader's PID reserved until after the last group signal.
                    match waitid(
                        WaitId::Pid(pid),
                        WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
                    ) {
                        Err(Errno::INTR) => {}
                        result => break result.map(|_| ()),
                    }
                };
                drop(notify);
                result
            })?;
            let result = self.drive(&mut group, &exit, deadline, stdin, read);
            group.signal(Signal::KILL);
            let observed = waiter
                .join()
                .map_err(|_| io::Error::other("child waiter panicked"));
            let status = group.reap();
            result?;
            observed??;
            status
        })
    }

    fn drive(
        self,
        group: &mut ChildGroup,
        exit: &UnixStream,
        mut deadline: Instant,
        mut stdin: Option<(PipeWriter, &[u8])>,
        mut read: impl FnMut(Output<'_>) -> bool,
    ) -> io::Result<()> {
        let child = &mut group.child;
        for fd in [
            child.stdout.as_ref().map(AsFd::as_fd),
            child.stderr.as_ref().map(AsFd::as_fd),
        ]
        .into_iter()
        .flatten()
        {
            fcntl_setfl(fd, fcntl_getfl(fd)? | OFlags::NONBLOCK)?;
        }
        let mut grace = match self.completion {
            Completion::Script { grace } => Some(grace),
            Completion::Cli => None,
        };
        let mut exited = false;
        let mut timed_out = false;
        let mut chunk = [0; 16_384];
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let [cancel, child_exit, can_write, stdout, stderr] = match ready(
                exit,
                [
                    (self.cancel.map(AsFd::as_fd), PollFlags::IN),
                    ((!exited).then(|| exit.as_fd()), PollFlags::IN),
                    (
                        stdin
                            .as_ref()
                            .filter(|(_, pending)| !pending.is_empty())
                            .map(|(pipe, _)| pipe.as_fd()),
                        PollFlags::OUT,
                    ),
                    (child.stdout.as_ref().map(AsFd::as_fd), PollFlags::IN),
                    (child.stderr.as_ref().map(AsFd::as_fd), PollFlags::IN),
                ],
                left,
            ) {
                Err(Errno::INTR) => continue,
                result => result?,
            };
            if cancel {
                return Err(io::Error::new(ErrorKind::Interrupted, "child cancelled"));
            }
            exited |= child_exit;
            if can_write && let Some((pipe, pending)) = &mut stdin {
                match pipe.write(pending) {
                    Ok(count) => *pending = &pending[count..],
                    Err(error) if transient(&error) => {}
                    Err(error) => return Err(error),
                }
            }
            if stderr {
                read_pipe(&mut child.stderr, &mut chunk, |bytes| {
                    if !bytes.is_empty() {
                        read(Output::Stderr(bytes));
                    }
                    false
                })?;
            }
            if stdout
                && read_pipe(&mut child.stdout, &mut chunk, |bytes| {
                    read(if bytes.is_empty() {
                        Output::StdoutClosed
                    } else {
                        Output::Stdout(bytes)
                    })
                })?
            {
                return Ok(());
            }
            let drained = child.stdout.is_none()
                && (matches!(self.completion, Completion::Cli) || child.stderr.is_none());
            if exited && drained {
                return deadline_result(timed_out);
            }
            if Instant::now() >= deadline {
                if let Some(grace) = grace.take() {
                    timed_out = !exited;
                    let _ = kill_process_group(group.pid, Signal::TERM);
                    deadline = Instant::now() + grace;
                } else {
                    return deadline_result(
                        timed_out || !exited || matches!(self.completion, Completion::Cli),
                    );
                }
            }
        }
    }
}

struct ChildGroup {
    pid: Pid,
    child: Child,
    reaped: bool,
}

impl ChildGroup {
    fn new(child: Child) -> Self {
        Self {
            pid: Pid::from_child(&child),
            child,
            reaped: false,
        }
    }

    fn signal(&self, signal: Signal) {
        let _ = kill_process_group(self.pid, signal);
    }

    fn reap(&mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait()?;
        self.reaped = true;
        Ok(status)
    }
}

impl Drop for ChildGroup {
    fn drop(&mut self) {
        if !self.reaped {
            self.signal(Signal::KILL);
            let _ = self.reap();
        }
    }
}

fn transient(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock)
}

fn read_pipe(
    pipe: &mut Option<impl Read>,
    buffer: &mut [u8],
    read: impl FnOnce(&[u8]) -> bool,
) -> io::Result<bool> {
    let Some(open) = pipe else { return Ok(false) };
    match open.read(buffer) {
        Ok(count) => {
            if count == 0 {
                *pipe = None;
            }
            Ok(read(&buffer[..count]))
        }
        Err(error) if transient(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

fn deadline_result(timed_out: bool) -> io::Result<()> {
    if timed_out {
        Err(io::Error::from(ErrorKind::TimedOut))
    } else {
        Ok(())
    }
}

fn ready<const N: usize>(
    idle: &UnixStream,
    sources: [(Option<std::os::fd::BorrowedFd<'_>>, PollFlags); N],
    left: Duration,
) -> rustix::io::Result<[bool; N]> {
    let mut fds: [PollFd<'_>; N] = std::array::from_fn(|_| PollFd::new(idle, PollFlags::empty()));
    let mut count = 0;
    for (fd, events) in sources {
        if let Some(fd) = fd {
            fds[count] = PollFd::from_borrowed_fd(fd, events);
            count += 1;
        }
    }
    let timeout = Timespec::try_from(left).map_err(|_| Errno::OVERFLOW)?;
    poll(&mut fds[..count], Some(&timeout))?;
    let mut used = fds.into_iter();
    Ok(sources
        .map(|(fd, _)| fd.is_some_and(|_| used.next().is_some_and(|fd| !fd.revents().is_empty()))))
}

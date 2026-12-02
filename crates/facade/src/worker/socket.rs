use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::BorrowedFd;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use core_rules::worker::Frame;
use rustix::event::{PollFd, PollFlags, Timespec, poll};

const FRAME_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) fn configure(socket: &UnixStream) -> io::Result<()> {
    if rustix::net::sockopt::socket_type(socket)? != rustix::net::SocketType::STREAM
        || !socket.local_addr()?.is_unnamed()
        || !socket.peer_addr()?.is_unnamed()
    {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "expected private socketpair",
        ));
    }
    #[cfg(target_os = "macos")]
    rustix::net::sockopt::set_socket_nosigpipe(socket, true)?;
    socket.set_nonblocking(true)
}

pub(super) fn duplicate(fd: BorrowedFd<'_>) -> io::Result<UnixStream> {
    let socket = UnixStream::from(fd.try_clone_to_owned()?);
    configure(&socket)?;
    Ok(socket)
}

pub(super) fn read(socket: &UnixStream, first_frame: bool) -> io::Result<Option<Frame>> {
    Frame::read(&mut Deadline {
        socket,
        until: first_frame.then(|| Instant::now() + FRAME_TIMEOUT),
    })
}

pub(super) fn write(socket: &UnixStream, frame: &Frame) -> io::Result<()> {
    write_with_timeout(socket, frame, FRAME_TIMEOUT)
}

pub(crate) fn write_with_timeout(
    socket: &UnixStream,
    frame: &Frame,
    timeout: Duration,
) -> io::Result<()> {
    frame.write(&mut Deadline {
        socket,
        until: Some(Instant::now() + timeout),
    })
}

struct Deadline<'socket> {
    socket: &'socket UnixStream,
    until: Option<Instant>,
}

impl Deadline<'_> {
    fn wait(&self, events: PollFlags) -> io::Result<()> {
        let mut fds = [PollFd::new(self.socket, events)];
        let timeout = self.until.map(|until| {
            let remaining = until.saturating_duration_since(Instant::now());
            Timespec {
                tv_sec: remaining.as_secs() as _,
                tv_nsec: remaining.subsec_nanos().into(),
            }
        });
        if timeout
            .as_ref()
            .is_some_and(|time| time.tv_sec == 0 && time.tv_nsec == 0)
            || poll(&mut fds, timeout.as_ref())? == 0
        {
            return Err(io::Error::new(
                ErrorKind::TimedOut,
                "worker frame deadline expired",
            ));
        }
        Ok(())
    }
}

impl Read for Deadline<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        loop {
            self.wait(PollFlags::IN)?;
            match self.socket.read(bytes) {
                Err(error) if error.kind() == ErrorKind::WouldBlock => continue,
                Ok(count) if count > 0 => {
                    self.until
                        .get_or_insert_with(|| Instant::now() + FRAME_TIMEOUT);
                    return Ok(count);
                }
                result => return result,
            }
        }
    }
}

impl Write for Deadline<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        loop {
            self.wait(PollFlags::OUT)?;
            match self.socket.write(bytes) {
                Err(error) if error.kind() == ErrorKind::WouldBlock => continue,
                result => return result,
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

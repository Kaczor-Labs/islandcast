//! Versioned C entry points for an inherited worker socket.

mod ai_usage;
#[cfg(target_os = "macos")]
mod archives;
#[cfg(target_os = "macos")]
mod downloads;
#[cfg(target_os = "macos")]
mod file_search;
mod files;
mod jobs;
pub(crate) mod media;
mod script_commands;
pub(crate) mod serve;
pub(crate) mod socket;
#[cfg(target_os = "macos")]
mod taildrop;

use std::io::{ErrorKind, Write};
use std::net::Shutdown;
use std::os::fd::BorrowedFd;
use std::os::unix::net::UnixStream;
use std::ptr;
use std::sync::Mutex;

use core_rules::worker::{Flow, Frame, Kind, Message, StagedFile};

use crate::{
    FRAME_TOO_LARGE, INTERNAL, INVALID_ARGUMENT, INVALID_ENVELOPE, IcBuf, Status, boundary, frame,
    path_from_bytes,
};

#[cfg(test)]
pub(super) use serve::{serve, serve_with_writer};
#[cfg(test)]
pub(super) use socket::write_with_timeout;

pub(crate) const CLOSED: Status = -10;
pub(super) const DESTINATION_EXISTS: Status = -11;
pub(super) const ARCHIVE_CANCEL_SECONDS: u32 = 30;
#[cfg(any(target_os = "macos", test))]
pub(super) const ACCESS_DENIED: Status = -12;
#[cfg(any(target_os = "macos", test))]
pub(super) const CANCELLED: Status = -13;

pub(crate) struct IcWorker {
    socket: UnixStream,
    job: u64,
    state: Mutex<Host>,
}

struct Host {
    flow: Flow,
    sequence: u64,
    received_hello: bool,
    terminal_received: bool,
}

impl IcWorker {
    pub(crate) fn open(
        socket: UnixStream,
        job: u64,
        kind: Kind,
        bytes: &[u8],
    ) -> Result<Self, Status> {
        let start = Frame {
            job,
            sequence: 1,
            message: Message::Start,
            payload: [&[kind as u8], bytes].concat(),
        };
        let mut flow = Flow::new(job);
        flow.host(&start).map_err(|_| INVALID_ARGUMENT)?;
        socket::write(&socket, &start).map_err(|_| INTERNAL)?;
        Ok(Self {
            socket,
            job,
            state: Mutex::new(Host {
                flow,
                sequence: 1,
                received_hello: false,
                terminal_received: false,
            }),
        })
    }

    pub(crate) fn send(&self, message: Message, payload: Vec<u8>) -> Result<(), Status> {
        let mut state = self.state.lock().map_err(|_| INTERNAL)?;
        if state.terminal_received {
            return Err(CLOSED);
        }
        let sequence = state.sequence.checked_add(1).ok_or(INTERNAL)?;
        let frame = Frame {
            job: self.job,
            sequence,
            message,
            payload,
        };
        state.flow.host(&frame).map_err(|_| INVALID_ENVELOPE)?;
        state.sequence = sequence;
        if socket::write(&self.socket, &frame).is_err() {
            let _ = self.socket.shutdown(Shutdown::Write);
            return Err(INTERNAL);
        }
        Ok(())
    }

    pub(crate) fn read(&self) -> Result<Frame, Status> {
        let state = self.state.lock().map_err(|_| INTERNAL)?;
        if state.terminal_received {
            return Err(CLOSED);
        }
        let first = !state.received_hello;
        drop(state);
        let frame = socket::read(&self.socket, first);
        let mut state = self.state.lock().map_err(|_| INTERNAL)?;
        let frame = match frame {
            Ok(Some(frame)) if state.flow.worker(&frame).is_ok() => frame,
            _ => {
                let _ = self.socket.shutdown(Shutdown::Both);
                return Err(INVALID_ENVELOPE);
            }
        };
        state.received_hello = true;
        state.terminal_received = matches!(frame.message, Message::Done | Message::Error);
        Ok(frame)
    }
}

/// # Safety
/// The descriptor and input must stay live for the call. The output must be writable and disjoint.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_worker_open(
    fd: i32,
    job: u64,
    kind: u8,
    data: *const u8,
    len: u32,
    out: *mut *mut IcWorker,
) -> Status {
    boundary(|| {
        if out.is_null() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: The caller provides writable output and a borrowed input range.
        unsafe { out.write(ptr::null_mut()) };
        if fd < 0 || job == 0 {
            return Err(INVALID_ARGUMENT);
        }
        if len >= crate::MAX_FRAME_BYTES {
            return Err(FRAME_TOO_LARGE);
        }
        let kind = Kind::try_from(kind).map_err(|_| INVALID_ARGUMENT)?;
        // SAFETY: The caller keeps the socket and input live for this call.
        let (socket, bytes) = unsafe {
            (
                socket::duplicate(BorrowedFd::borrow_raw(fd)).map_err(|_| INVALID_ARGUMENT)?,
                frame(data, len)?,
            )
        };
        let worker = IcWorker::open(socket, job, kind, bytes)?;
        // SAFETY: The non-null output was initialized above and is still borrowed exclusively.
        unsafe { out.write(Box::into_raw(Box::new(worker))) };
        Ok(())
    })
}

/// # Safety
/// The worker must be live. Only one reader may call this function at a time.
/// Outputs must be writable and disjoint, and the buffer output may not hold a live allocation.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_worker_read(
    worker: *const IcWorker,
    message: *mut u8,
    sequence: *mut u64,
    out: *mut IcBuf,
) -> Status {
    boundary(|| {
        if message.is_null() || sequence.is_null() || out.is_null() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: The caller guarantees writable, disjoint outputs and a live handle when non-null.
        let worker = unsafe {
            message.write(0);
            sequence.write(0);
            out.write(IcBuf::default());
            worker.as_ref().ok_or(INVALID_ARGUMENT)?
        };
        let frame = worker.read()?;
        let buffer = if frame.payload.is_empty() {
            IcBuf::default()
        } else {
            IcBuf::from_bytes(frame.payload)?
        };
        // SAFETY: The same output slots remain exclusively borrowed.
        unsafe {
            message.write(frame.message as u8);
            sequence.write(frame.sequence);
            out.write(buffer);
        }
        Ok(())
    })
}

/// # Safety
/// The worker and borrowed data must remain live for the call. May overlap one reader.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_worker_send(
    worker: *const IcWorker,
    message: u8,
    question: u64,
    data: *const u8,
    len: u32,
) -> Status {
    boundary(|| {
        // SAFETY: The caller keeps non-null input and the handle live.
        let worker = unsafe { worker.as_ref() }.ok_or(INVALID_ARGUMENT)?;
        let (message, payload) = match Message::try_from(message) {
            Ok(Message::Cancel) if question == 0 && len == 0 => (Message::Cancel, vec![]),
            Ok(Message::Answer) if question != 0 => {
                if len > crate::MAX_FRAME_BYTES - 8 {
                    return Err(FRAME_TOO_LARGE);
                }
                // SAFETY: The caller provides a readable range for this call.
                let bytes = unsafe { frame(data, len) }?;
                (
                    Message::Answer,
                    [&question.to_be_bytes()[..], bytes].concat(),
                )
            }
            _ => return Err(INVALID_ARGUMENT),
        };
        worker.send(message, payload)
    })
}

/// # Safety
/// A non-null handle must come from open and be closed exactly once with no overlapping calls.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_worker_close(worker: *mut IcWorker) -> Status {
    boundary(|| {
        if !worker.is_null() {
            // SAFETY: The caller transfers the exclusive allocation returned by open.
            drop(unsafe { Box::from_raw(worker) });
        }
        Ok(())
    })
}

/// # Safety
/// The inherited descriptor must remain live. The tool-group flag must be writable when non-null.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_worker_run(fd: i32, tool_group: *mut u8) -> Status {
    // SAFETY: Both arguments have the same requirements as the extended entry point.
    unsafe { ic_worker_run_media(fd, tool_group, None) }
}

/// # Safety
/// The descriptor and tool-group flag follow the same rules as `ic_worker_run`.
/// The optional callback may read the borrowed paths only for its duration and may not unwind.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_worker_run_media(
    fd: i32,
    tool_group: *mut u8,
    codec: Option<media::MovieCodec>,
) -> Status {
    boundary(|| {
        if tool_group.is_null() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: The caller supplies writable exclusive storage.
        unsafe { tool_group.write(0) };
        if fd < 0 {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: The inherited descriptor stays live across this synchronous function.
        let socket = socket::duplicate(unsafe { BorrowedFd::borrow_raw(fd) })
            .map_err(|_| INVALID_ARGUMENT)?;
        serve::serve(&socket, |kind, bytes, control| {
            // SAFETY: The flag is still exclusively borrowed and written only by this thread.
            unsafe { tool_group.write(u8::from(matches!(kind, Kind::Tools | Kind::Web))) };
            if kind == Kind::Media
                && let Some(request) = bytes.strip_prefix(media::PREFIX)
            {
                return media::run(request, control, codec);
            }
            jobs::run(kind, bytes, control)
        })
        .map_err(|_| INTERNAL)
    })
}

/// # Safety
/// Nonempty input slices must be readable for the supplied lengths until the call returns.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_worker_publish(
    path: *const u8,
    path_len: u32,
    data: *const u8,
    len: u32,
) -> Status {
    boundary(|| {
        // SAFETY: The caller provides the input ranges for this call.
        let (path, data) = unsafe { (path_from_bytes(frame(path, path_len)?)?, frame(data, len)?) };
        let mut stage = StagedFile::new(path).map_err(|_| INTERNAL)?;
        stage.write_all(data).map_err(|_| INTERNAL)?;
        stage.publish().map_err(|error| {
            if error.kind() == ErrorKind::AlreadyExists {
                DESTINATION_EXISTS
            } else {
                INTERNAL
            }
        })
    })
}

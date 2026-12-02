use std::io::{self, ErrorKind};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::process::{Child, ExitStatus};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread;

use core_rules::worker::{Flow, Frame, Kind, MAX_PAYLOAD, Message, Replies};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process, waitid};

use super::socket;

#[cfg(test)]
pub(crate) fn serve(
    stream: &UnixStream,
    handle: impl FnOnce(Kind, &[u8], &Control) -> io::Result<Vec<u8>>,
) -> io::Result<()> {
    serve_with_writer(stream, socket::write, handle)
}

#[cfg(test)]
pub(crate) fn serve_with_writer(
    stream: &UnixStream,
    write: impl Fn(&UnixStream, &Frame) -> io::Result<()> + Sync,
    handle: impl FnOnce(Kind, &[u8], &Control) -> io::Result<Vec<u8>>,
) -> io::Result<()> {
    serve_with(stream, write, handle, false)
}

pub(crate) fn serve_process(
    stream: &UnixStream,
    handle: impl FnOnce(Kind, &[u8], &Control) -> io::Result<Vec<u8>>,
) -> io::Result<()> {
    serve_with(stream, socket::write, handle, true)
}

fn serve_with(
    stream: &UnixStream,
    write: impl Fn(&UnixStream, &Frame) -> io::Result<()> + Sync,
    handle: impl FnOnce(Kind, &[u8], &Control) -> io::Result<Vec<u8>>,
    dedicated_process: bool,
) -> io::Result<()> {
    socket::configure(stream)?;
    let start = socket::read(stream, true)?
        .ok_or_else(|| io::Error::new(ErrorKind::UnexpectedEof, "host left before start"))?;
    let mut flow = Flow::new(start.job);
    flow.host(&start)?;
    let [kind, input @ ..] = start.payload.as_slice() else {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "missing worker kind",
        ));
    };
    let kind = Kind::try_from(*kind)?;
    let hello = Frame {
        job: start.job,
        sequence: 1,
        message: Message::Hello,
        payload: vec![],
    };
    flow.worker(&hello)?;
    write(stream, &hello)?;

    let control = Control {
        state: Mutex::new(State {
            flow,
            replies: Replies::default(),
            question: None,
            answer: None,
            stop: None,
            finished: false,
            tool: None,
        }),
        changed: Condvar::new(),
        exit_on_disconnect: dedicated_process && kind == Kind::Speech,
        #[cfg(target_os = "macos")]
        speech_cancellation: Default::default(),
    };
    thread::scope(|scope| {
        let ingress = thread::Builder::new().spawn_scoped(scope, || control.receive(stream))?;
        let egress = match thread::Builder::new().spawn_scoped(scope, || {
            let result = control.send(start.job, |frame| write(stream, frame));
            if result.is_err() {
                control.stop(Stop::Disconnected);
            }
            let _ = stream.shutdown(Shutdown::Both);
            result
        }) {
            Ok(egress) => egress,
            Err(error) => {
                let _ = stream.shutdown(Shutdown::Both);
                return Err(error);
            }
        };
        let finish = FinishOnUnwind(&control);
        control.finish(handle(kind, input, &control));
        drop(finish);
        let sent = egress
            .join()
            .map_err(|_| io::Error::other("worker sender panicked"))?;
        ingress
            .join()
            .map_err(|_| io::Error::other("worker receiver panicked"))?;
        sent
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Cancelled,
    Disconnected,
}

struct State {
    flow: Flow,
    replies: Replies,
    question: Option<Vec<u8>>,
    answer: Option<Vec<u8>>,
    stop: Option<Stop>,
    finished: bool,
    tool: Option<Pid>,
}

impl State {
    fn stop(&mut self, reason: Stop) {
        self.stop = Some(reason);
        if let Some(pid) = self.tool {
            let _ = kill_process(pid, Signal::KILL);
        }
    }
}

pub(crate) struct Control {
    state: Mutex<State>,
    changed: Condvar,
    exit_on_disconnect: bool,
    #[cfg(target_os = "macos")]
    speech_cancellation: core_rules::downloads_extras::Cancellation,
}

impl Control {
    pub(crate) fn progress(&self, bytes: Vec<u8>) {
        let mut state = self.lock();
        if state.stop.is_none() && state.replies.progress(bytes) {
            self.changed.notify_all();
        }
    }

    pub(crate) fn ask(&self, bytes: Vec<u8>) -> io::Result<Vec<u8>> {
        if bytes.len() > MAX_PAYLOAD {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "worker question is too large",
            ));
        }
        let mut state = self.lock();
        if state.stop.is_none() {
            state.question = Some(bytes);
            self.changed.notify_all();
            state = self
                .changed
                .wait_while(state, |state| {
                    state.answer.is_none() && state.stop.is_none()
                })
                .expect("worker state lock poisoned");
            if let Some(answer) = state.answer.take() {
                return Ok(answer);
            }
        }
        Err(io::Error::new(
            ErrorKind::Interrupted,
            "worker question cancelled",
        ))
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.lock().stop.is_some()
    }

    #[cfg(test)]
    pub(crate) fn wait_until_cancelled(&self) {
        drop(
            self.changed
                .wait_while(self.lock(), |state| state.stop.is_none())
                .expect("worker state lock poisoned"),
        );
    }

    pub(super) fn wait_for_tool(&self, mut child: Child) -> io::Result<ExitStatus> {
        let pid = Pid::from_child(&child);
        {
            let mut state = self.lock();
            state.tool = Some(pid);
            if let Some(reason) = state.stop {
                state.stop(reason);
            }
        }
        let exited = loop {
            match waitid(
                WaitId::Pid(pid),
                WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
            ) {
                Err(Errno::INTR) => continue,
                result => break result,
            }
        };
        // Remove the signal target before wait can release the PID for reuse.
        self.lock().tool = None;
        if exited.is_err() {
            let _ = child.kill();
        }
        let status = child.wait();
        exited?;
        status
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("worker state lock poisoned")
    }

    fn finish(&self, result: io::Result<Vec<u8>>) {
        let mut state = self.lock();
        let reply = if state.stop == Some(Stop::Cancelled) {
            Err(b"cancelled".to_vec())
        } else {
            result.map_err(|error| error.to_string().into_bytes())
        };
        state.finished = true;
        state.replies.finish(reply);
        self.changed.notify_all();
    }

    fn stop(&self, reason: Stop) {
        let mut state = self.lock();
        if self.exit_on_disconnect && reason == Stop::Disconnected && !state.finished {
            // Core ML can be inside an uninterruptible prediction when the app dies.
            // SAFETY: This process owns only the worker. Exit immediately without waiting
            // for inference or running cleanup callbacks in the worker.
            unsafe { libc::_exit(1) };
        }
        self.stop_locked(&mut state, reason);
    }

    fn stop_locked(&self, state: &mut State, reason: Stop) {
        state.stop(reason);
        #[cfg(target_os = "macos")]
        self.speech_cancellation.cancel();
        self.changed.notify_all();
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn speech_cancellation(&self) -> &core_rules::downloads_extras::Cancellation {
        &self.speech_cancellation
    }

    fn receive(&self, stream: &UnixStream) {
        while let Ok(Some(frame)) = socket::read(stream, false) {
            let mut state = self.lock();
            if state.flow.host(&frame).is_err() {
                break;
            }
            match frame.message {
                Message::Answer => {
                    state.answer = Some(frame.payload.into_iter().skip(8).collect());
                    self.changed.notify_all();
                }
                Message::Cancel => {
                    self.stop_locked(&mut state, Stop::Cancelled);
                    if !self.exit_on_disconnect {
                        return;
                    }
                }
                _ => break,
            }
        }
        self.stop(Stop::Disconnected);
    }

    fn send(&self, job: u64, write: impl Fn(&Frame) -> io::Result<()>) -> io::Result<()> {
        for sequence in 2.. {
            let mut state = self.lock();
            let (message, payload) = loop {
                if state.stop == Some(Stop::Disconnected) {
                    return Err(io::Error::new(
                        ErrorKind::BrokenPipe,
                        "worker lost its host",
                    ));
                }
                if let Some(bytes) = state.question.take().filter(|_| state.stop.is_none()) {
                    break (Message::Question, bytes);
                }
                if let Some(reply) = state.replies.take() {
                    break reply;
                }
                state = self
                    .changed
                    .wait(state)
                    .expect("worker state lock poisoned");
            };
            let frame = Frame {
                job,
                sequence,
                message,
                payload,
            };
            state.flow.worker(&frame)?;
            drop(state);
            write(&frame)?;
            if matches!(message, Message::Done | Message::Error) {
                return Ok(());
            }
        }
        unreachable!("worker sequence exhausted")
    }
}

struct FinishOnUnwind<'a>(&'a Control);

impl Drop for FinishOnUnwind<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0
                .finish(Err(io::Error::other("worker handler panicked")));
        }
    }
}

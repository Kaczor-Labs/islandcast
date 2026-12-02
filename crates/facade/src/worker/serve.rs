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

pub(crate) fn serve(
    stream: &UnixStream,
    handle: impl FnOnce(Kind, &[u8], &Control) -> io::Result<Vec<u8>>,
) -> io::Result<()> {
    serve_with_writer(stream, socket::write, handle)
}

pub(crate) fn serve_with_writer(
    stream: &UnixStream,
    write: impl Fn(&UnixStream, &Frame) -> io::Result<()> + Sync,
    handle: impl FnOnce(Kind, &[u8], &Control) -> io::Result<Vec<u8>>,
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

    let control = Control::new(flow);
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
    tool: Option<Pid>,
    committed: bool,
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
}

impl Control {
    fn new(flow: Flow) -> Self {
        Self {
            state: Mutex::new(State {
                flow,
                replies: Replies::default(),
                question: None,
                answer: None,
                stop: None,
                tool: None,
                committed: false,
            }),
            changed: Condvar::new(),
        }
    }

    #[cfg(test)]
    pub(super) fn for_test() -> Self {
        Self::new(Flow::new(1))
    }

    #[cfg(test)]
    pub(super) fn cancel_for_test(&self) {
        self.stop(Stop::Cancelled);
    }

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

    pub(super) fn begin_publish(&self) -> io::Result<()> {
        let mut state = self.lock();
        if state.stop.is_some() {
            return Err(io::Error::new(ErrorKind::Interrupted, "worker cancelled"));
        }
        state.committed = true;
        Ok(())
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
        let reply = if state.stop == Some(Stop::Cancelled) && !state.committed {
            Err(b"cancelled".to_vec())
        } else {
            result.map_err(|error| error.to_string().into_bytes())
        };
        state.replies.finish(reply);
        self.changed.notify_all();
    }

    fn stop(&self, reason: Stop) {
        self.lock().stop(reason);
        self.changed.notify_all();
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
                    state.stop(Stop::Cancelled);
                    self.changed.notify_all();
                    return;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_before_publish_rejects_the_commit() {
        let control = Control::for_test();
        control.cancel_for_test();
        assert_eq!(
            control.begin_publish().unwrap_err().kind(),
            ErrorKind::Interrupted
        );
    }

    #[test]
    fn cancellation_after_commit_preserves_done() {
        let control = Control::for_test();
        control.begin_publish().unwrap();
        control.cancel_for_test();
        control.finish(Ok(b"saved.png".to_vec()));
        assert_eq!(
            control.lock().replies.take(),
            Some((Message::Done, b"saved.png".to_vec()))
        );
    }
}

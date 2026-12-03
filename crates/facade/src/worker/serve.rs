use std::io::{self, ErrorKind};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::process::{Child, ExitStatus};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use core_rules::worker::{Flow, Frame, Kind, MAX_PAYLOAD, Message, Replies};
use rustix::io::Errno;
use rustix::process::{
    Pid, Signal, WaitId, WaitIdOptions, getpgrp, getpid, kill_process, kill_process_group, waitid,
};

use super::socket;

const DEFAULT_DISCONNECT_GRACE: Duration = Duration::from_secs(1);

pub(crate) fn serve(
    stream: &UnixStream,
    handle: impl FnOnce(Kind, &[u8], &Control) -> io::Result<Vec<u8>>,
) -> io::Result<()> {
    serve_with_disconnect_deadline(
        stream,
        socket::write,
        Duration::from_secs(super::ARCHIVE_CANCEL_SECONDS.into()),
        || {
            let group = getpgrp();
            if group == getpid() {
                let _ = kill_process_group(group, Signal::KILL);
            }
        },
        handle,
    )
}

#[cfg(test)]
pub(crate) fn serve_with_writer(
    stream: &UnixStream,
    write: impl Fn(&UnixStream, &Frame) -> io::Result<()> + Sync,
    handle: impl FnOnce(Kind, &[u8], &Control) -> io::Result<Vec<u8>>,
) -> io::Result<()> {
    serve_with_disconnect_deadline(stream, write, Duration::ZERO, || {}, handle)
}

fn serve_with_disconnect_deadline(
    stream: &UnixStream,
    write: impl Fn(&UnixStream, &Frame) -> io::Result<()> + Sync,
    extraction_grace: Duration,
    expire: impl FnOnce() + Send,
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
    let extraction = kind == Kind::Tools
        && input
            .strip_prefix(b"ICJ1\n")
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
            .is_some_and(|request| request["op"] == "extract");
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
            if result.is_err() {
                let grace = if extraction {
                    extraction_grace
                } else if kind == Kind::Speech {
                    Duration::ZERO
                } else {
                    DEFAULT_DISCONNECT_GRACE
                };
                control.finish_or_expire(grace, expire);
            }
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
    committed: bool,
    on_stop: Option<Box<dyn FnOnce() + Send>>,
    cancelled_reply: Option<Vec<u8>>,
}

impl State {
    fn stop(&mut self, reason: Stop) -> Option<Box<dyn FnOnce() + Send>> {
        if self.stop == Some(Stop::Disconnected) {
            return None;
        }
        self.stop = Some(reason);
        if let Some(pid) = self.tool {
            let _ = kill_process(pid, Signal::KILL);
        }
        self.on_stop.take()
    }
}

pub(crate) struct Control {
    state: Mutex<State>,
    changed: Condvar,
    #[cfg(target_os = "macos")]
    speech_cancellation: core_rules::downloads_extras::Cancellation,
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
                finished: false,
                tool: None,
                committed: false,
                on_stop: None,
                cancelled_reply: None,
            }),
            changed: Condvar::new(),
            #[cfg(target_os = "macos")]
            speech_cancellation: Default::default(),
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

    pub(super) fn on_stop(&self, callback: impl FnOnce() + Send + 'static) {
        let mut state = self.lock();
        if state.stop.is_none() {
            state.on_stop = Some(Box::new(callback));
        } else {
            drop(state);
            callback();
        }
    }

    pub(super) fn cancellation_socket(&self) -> io::Result<UnixStream> {
        let (read, write) = UnixStream::pair()?;
        self.on_stop(move || drop(write));
        if self.cancelled() {
            Err(io::Error::new(
                ErrorKind::Interrupted,
                "worker job cancelled",
            ))
        } else {
            Ok(read)
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn cancelled_reply(&self, bytes: Vec<u8>) {
        self.lock().cancelled_reply = Some(bytes);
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
            if state.stop.is_some() {
                debug_assert!(
                    state.on_stop.is_none(),
                    "raw tools have no cancellation callback"
                );
                let _ = kill_process(pid, Signal::KILL);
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
            Err(state
                .cancelled_reply
                .take()
                .unwrap_or_else(|| b"cancelled".to_vec()))
        } else {
            result.map_err(|error| {
                if error.kind() == ErrorKind::PermissionDenied {
                    return b"permission_denied".to_vec();
                }
                error.to_string().into_bytes()
            })
        };
        state.replies.finish(reply);
        state.finished = true;
        self.changed.notify_all();
    }

    fn finish_or_expire(&self, grace: Duration, expire: impl FnOnce()) {
        let (state, timeout) = self
            .changed
            .wait_timeout_while(self.lock(), grace, |state| !state.finished)
            .expect("worker state lock poisoned");
        let expired = !state.finished && timeout.timed_out();
        drop(state);
        if expired {
            expire();
        }
    }

    fn stop(&self, reason: Stop) {
        let callback = self.stop_locked(&mut self.lock(), reason);
        if let Some(callback) = callback {
            callback();
        }
        self.changed.notify_all();
    }

    fn stop_locked(&self, state: &mut State, reason: Stop) -> Option<Box<dyn FnOnce() + Send>> {
        let callback = state.stop(reason);
        #[cfg(target_os = "macos")]
        self.speech_cancellation.cancel();
        callback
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
                    let callback = self.stop_locked(&mut state, Stop::Cancelled);
                    drop(state);
                    if let Some(callback) = callback {
                        callback();
                    }
                    self.changed.notify_all();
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
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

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

    #[test]
    fn host_loss_before_tool_registration_kills_the_tool() {
        let control = Control::for_test();
        control.stop(Stop::Disconnected);
        let mut child = {
            let _spawn = crate::worker_tests::lock_spawn();
            Command::new("/bin/cat")
                .stdin(Stdio::piped())
                .spawn()
                .unwrap()
        };
        let stdin = child.stdin.take().unwrap();
        let (finished, observed_finish) = mpsc::channel::<()>();
        let watchdog = thread::spawn(move || {
            let _ = observed_finish.recv_timeout(Duration::from_secs(2));
            let _spawn = crate::worker_tests::lock_spawn();
            drop(stdin);
        });
        let status = control.wait_for_tool(child);
        drop(finished);
        watchdog.join().unwrap();
        assert_eq!(
            status.unwrap().signal(),
            Some(Signal::KILL.as_raw()),
            "the tool should be killed before the watchdog closes stdin"
        );
    }

    #[test]
    fn host_loss_after_cancel_bounds_the_remaining_extraction() {
        assert_host_loss_deadline(b"ICJ1\n{\"op\":\"extract\"}", Duration::from_millis(20));
    }

    #[test]
    fn host_loss_after_cancel_bounds_the_remaining_compression() {
        assert_host_loss_deadline(b"ICJ1\n{\"op\":\"compress\"}", Duration::from_secs(1));
    }

    fn assert_host_loss_deadline(request: &[u8], grace: Duration) {
        let (host, worker) = crate::worker_tests::sockets();
        let (cancelled, observed_cancel) = mpsc::channel();
        let (expired, observed_expiry) = mpsc::channel();
        let runner = thread::spawn(move || {
            serve_with_disconnect_deadline(
                &worker,
                socket::write,
                Duration::from_millis(20),
                || expired.send(Instant::now()).unwrap(),
                |_, _, control| {
                    control.wait_until_cancelled();
                    let cancellation_time = Instant::now();
                    cancelled.send(()).unwrap();
                    let when = observed_expiry
                        .recv_timeout(Duration::from_secs(3))
                        .expect("the disconnected worker did not enforce its deadline");
                    assert!(when >= cancellation_time + grace);
                    Ok(vec![])
                },
            )
        });
        socket::configure(&host).unwrap();
        socket::write(
            &host,
            &Frame {
                job: 1,
                sequence: 1,
                message: Message::Start,
                payload: [&[Kind::Tools as u8][..], request].concat(),
            },
        )
        .unwrap();
        let hello = socket::read(&host, true).unwrap().unwrap();
        assert_eq!(hello.message, Message::Hello);
        socket::write(
            &host,
            &Frame {
                job: 1,
                sequence: 2,
                message: Message::Cancel,
                payload: vec![],
            },
        )
        .unwrap();
        observed_cancel
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        crate::worker_tests::close_socket(host);
        assert_eq!(
            runner.join().unwrap().unwrap_err().kind(),
            ErrorKind::BrokenPipe
        );
    }
}

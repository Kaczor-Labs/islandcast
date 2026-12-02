use std::io;
use std::num::NonZeroU32;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use core_rules::downloads_extras::Cancellation;
use core_rules::speech::{Client, Lease};
use core_rules::worker::{Kind, Message};
use rustix::io::Errno;
use rustix::process::{
    Pid, Signal, WaitId, WaitIdOptions, WaitOptions, kill_process, waitid, waitpid,
};

use super::infer::{MAX_TRANSCRIPT, PCM, PCM_PER_FRAME, TEXT};
use crate::worker::{IcWorker, socket};

const CANCELLATION_GRACE: Duration = Duration::from_secs(1);

pub(super) struct ChildWorker {
    pid: Pid,
    life: Arc<Life>,
}

struct Life {
    pid: Mutex<Option<Pid>>,
    exited: Condvar,
}

impl Life {
    fn kill(&self) {
        if let Some(pid) = *self.pid.lock().expect("speech PID lock") {
            let _ = kill_process(pid, Signal::KILL);
        }
    }
}

impl ChildWorker {
    pub(super) fn spawn(command: &mut Command) -> io::Result<(Self, UnixStream)> {
        let (host, child_socket) = UnixStream::pair()?;
        socket::configure(&host)?;
        let pid = spawn_worker(command, &child_socket)?;
        let life = Arc::new(Life {
            pid: Mutex::new(Some(pid)),
            exited: Condvar::new(),
        });
        Ok((Self { pid, life }, host))
    }

    pub(super) fn pid(&self) -> NonZeroU32 {
        self.pid.as_raw_nonzero().cast_unsigned()
    }

    pub(super) fn start(
        &self,
        socket: UnixStream,
        lease: Lease,
        model: &Path,
    ) -> io::Result<Arc<Job>> {
        let client = match lease.client() {
            Client::Dictation(_) => 1,
            Client::Http => 2,
            Client::Download => 3,
        };
        let request = [
            &[client][..],
            &lease.worker_pid().get().to_be_bytes(),
            &lease.generation().wire().to_be_bytes(),
            model.as_os_str().as_bytes(),
        ]
        .concat();
        let connection =
            IcWorker::open(socket, lease.id().wire(), Kind::Speech, &request).map_err(protocol)?;
        Ok(Arc::new(Job {
            connection,
            life: self.life.clone(),
            cancellation: Cancellation::default(),
        }))
    }

    pub(super) fn reap(&mut self, kill: bool) -> io::Result<()> {
        if kill {
            self.life.kill();
        }
        let pid = self.pid;
        let observed = loop {
            match waitid(
                WaitId::Pid(pid),
                WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
            ) {
                Err(Errno::INTR) => continue,
                result => break result,
            }
        };
        let mut live = self.life.pid.lock().expect("speech PID lock");
        if live.take().is_none() {
            return Ok(());
        }
        if observed.is_err() {
            let _ = kill_process(pid, Signal::KILL);
        }
        let status = loop {
            match waitpid(Some(pid), WaitOptions::empty()) {
                Err(Errno::INTR) => continue,
                result => break result,
            }
        };
        self.life.exited.notify_all();
        status.map(|_| ()).map_err(Into::into)
    }
}

impl Drop for ChildWorker {
    fn drop(&mut self) {
        if self.life.pid.lock().expect("speech PID lock").is_some() {
            let _ = self.reap(true);
        }
    }
}

#[cfg(target_os = "macos")]
fn spawn_worker(command: &mut Command, socket: &UnixStream) -> io::Result<Pid> {
    let pid = islandcast_mac::speech::spawn_worker(command, socket)?;
    Pid::from_raw(pid).ok_or_else(|| io::Error::other("missing speech worker PID"))
}

#[cfg(not(target_os = "macos"))]
fn spawn_worker(command: &mut Command, socket: &UnixStream) -> io::Result<Pid> {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    const FD: i32 = 3;
    let inherited = socket.as_raw_fd();
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    // SAFETY: The child only calls async-signal-safe descriptor operations before exec.
    // The socket stays live through spawn.
    unsafe {
        command.pre_exec(move || {
            let status = if inherited == FD {
                libc::fcntl(FD, libc::F_SETFD, 0)
            } else {
                libc::dup2(inherited, FD)
            };
            if status < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn().map(|child| Pid::from_child(&child))
}

pub(super) struct Job {
    cancellation: Cancellation,
    connection: IcWorker,
    life: Arc<Life>,
}

pub(super) enum Terminal {
    Done(String),
    Error(String),
}

impl Job {
    pub(super) fn cancel(self: &Arc<Self>) {
        self.cancellation.cancel();
        let job = self.clone();
        let started = thread::Builder::new().spawn(move || {
            let result = job.connection.send(Message::Cancel, Vec::new());
            if result.is_err() && result != Err(crate::worker::CLOSED) {
                job.life.kill();
                return;
            }
            let live = job.life.pid.lock().expect("speech PID lock");
            let (live, _) = job
                .life
                .exited
                .wait_timeout_while(live, CANCELLATION_GRACE, |pid| pid.is_some())
                .expect("speech PID lock");
            if let Some(pid) = *live {
                let _ = kill_process(pid, Signal::KILL);
            }
        });
        if started.is_err() {
            self.life.kill();
        }
    }

    #[cfg(test)]
    pub(super) fn wait_for_reap(&self) {
        let live = self.life.pid.lock().unwrap();
        let (live, _) = self
            .life
            .exited
            .wait_timeout_while(live, Duration::from_secs(8), |pid| pid.is_some())
            .unwrap();
        assert!(live.is_none());
    }

    pub(super) fn cancelled(&self) -> bool {
        self.cancellation.is_cancelled()
    }

    pub(super) fn exchange<E: From<io::Error>>(
        &self,
        mut fill: impl FnMut(&mut [f32], &Cancellation) -> Result<usize, E>,
    ) -> Result<Terminal, E> {
        let result = self.exchange_frames(&mut fill);
        if result.is_err() {
            self.life.kill();
        }
        result
    }

    fn exchange_frames<E: From<io::Error>>(
        &self,
        fill: &mut impl FnMut(&mut [f32], &Cancellation) -> Result<usize, E>,
    ) -> Result<Terminal, E> {
        let mut samples = vec![0.0; PCM_PER_FRAME];
        let mut eof = false;
        let mut transcript = Vec::new();
        loop {
            let frame = self.connection.read().map_err(protocol)?;
            match frame.message {
                Message::Hello | Message::Progress => {}
                Message::Question if frame.payload == PCM && !eof => {
                    let count = if self.cancelled() {
                        0
                    } else {
                        fill(&mut samples, &self.cancellation)?
                    };
                    let pcm = samples
                        .get(..count)
                        .ok_or_else(|| io::Error::other("PCM source exceeded frame"))?;
                    eof = pcm.is_empty();
                    let mut answer = Vec::with_capacity(8 + size_of_val(pcm));
                    answer.extend_from_slice(&frame.sequence.to_be_bytes());
                    answer.extend(pcm.iter().flat_map(|sample| sample.to_le_bytes()));
                    if self.connection.send(Message::Answer, answer).is_err() {
                        // A concurrent Cancel invalidates an outstanding Answer.
                        // Drain the worker's terminal acknowledgement or EOF.
                        eof = true;
                    }
                }
                Message::Question if eof && frame.payload.first() == Some(&TEXT) => {
                    append_text(&mut transcript, &frame.payload[1..])?;
                    let reply = frame.sequence.to_be_bytes().to_vec();
                    let _ = self.connection.send(Message::Answer, reply);
                }
                Message::Done => {
                    append_text(&mut transcript, &frame.payload)?;
                    let text = String::from_utf8(transcript).map_err(io::Error::other)?;
                    return Ok(Terminal::Done(text));
                }
                Message::Error => {
                    let text = String::from_utf8_lossy(&frame.payload).into_owned();
                    return Ok(Terminal::Error(text));
                }
                _ => return Err(io::Error::other("unexpected speech worker frame").into()),
            }
        }
    }
}

fn append_text(output: &mut Vec<u8>, part: &[u8]) -> io::Result<()> {
    if output.len() + part.len() > MAX_TRANSCRIPT {
        return Err(io::Error::other(
            "speech reply exceeds the transcript limit",
        ));
    }
    output.extend_from_slice(part);
    Ok(())
}

fn protocol(status: i32) -> io::Error {
    io::Error::other(format!("speech worker protocol status {status}"))
}

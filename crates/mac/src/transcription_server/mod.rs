// Ported from the Tinycast fork, Tinycast/Features/DictationSharing/Service/
// DictationServer.swift and DictationServerListener.swift, commit
// fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

mod audio;
mod token;

use std::cell::Cell;
use std::io::{self, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use islandcast_core::downloads_extras::{Cancellation, speech_use::SpeechUse};
use islandcast_core::transcription_server::{
    CONTINUE, Clients, Format, HEAD_DEADLINE, Queue, QueueError, READ_DEADLINE, Request, Response,
    Upload, read_request,
};
use socket2::{Domain, Protocol, Socket, Type};

use crate::downloads_extras::parakeet::ManagedParakeet;

pub use audio::sweep as sweep_uploads;

const REPLY_DEADLINE: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("Could not read or save the token in the Keychain.")]
    Token,
    #[error("Could not listen on port {port}. Another app may be using it.")]
    Listen {
        port: u16,
        #[source]
        source: io::Error,
    },
    #[error("Could not start the transcription server.")]
    Thread(#[source] io::Error),
}

struct Connection {
    stream: TcpStream,
    cancellation: Cancellation,
    peer: UnixStream,
}

impl Connection {
    fn close(&self) {
        self.cancellation.cancel();
        let _ = self.peer.shutdown(Shutdown::Both);
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

type Token = Arc<RwLock<String>>;

struct Job {
    file: tempfile::NamedTempFile,
    format: Format,
    cancellation: Cancellation,
    reply: mpsc::SyncSender<Option<Response>>,
}

pub struct Server {
    address: SocketAddr,
    stopped: Arc<AtomicBool>,
    accept: Option<thread::JoinHandle<()>>,
    clients: Clients<Arc<Connection>>,
    jobs: Arc<Queue<Job>>,
    token: Token,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Server")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl Server {
    /// `failed` runs on the accept thread if the listener dies while the server is still wanted.
    pub fn start(
        port: u16,
        model: PathBuf,
        access: SpeechUse,
        failed: impl FnOnce() + Send + 'static,
    ) -> Result<Self, StartError> {
        let token = Arc::new(RwLock::new(token::load()?));
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let listener = bind(address).map_err(|source| StartError::Listen { port, source })?;
        let address = listener
            .local_addr()
            .map_err(|source| StartError::Listen { port, source })?;
        let jobs = Arc::new(Queue::<Job>::default());
        let worker_jobs = jobs.clone();
        thread::Builder::new()
            .name("islandcast-transcription-model".into())
            .spawn(move || {
                let mut model = ManagedParakeet::new(model, access, |_| {});
                while let Some(job) = worker_jobs.receive() {
                    if job.cancellation.is_cancelled() {
                        continue;
                    }
                    let response =
                        audio::transcribe(job.file.path(), &mut model, &job.cancellation)
                            .map_or_else(
                                |error| error,
                                |text| Response::transcript(&text, job.format),
                            );
                    let _ = job.reply.try_send(Some(response));
                }
            })
            .map_err(StartError::Thread)?;

        let stopped = Arc::new(AtomicBool::new(false));
        let clients = Clients::default();
        let accept = thread::Builder::new()
            .name("islandcast-transcription-http".into())
            .spawn({
                let running = stopped.clone();
                let clients = clients.clone();
                let token = token.clone();
                let jobs = jobs.clone();
                move || {
                    let mut died = false;
                    for result in listener.incoming() {
                        if running.load(Ordering::Acquire) {
                            break;
                        }
                        let stream = match result {
                            Ok(stream) => stream,
                            Err(error)
                                if matches!(
                                    error.kind(),
                                    io::ErrorKind::Interrupted | io::ErrorKind::ConnectionAborted
                                ) =>
                            {
                                continue;
                            }
                            Err(_) => {
                                died = true;
                                break;
                            }
                        };
                        let accepted = Instant::now();
                        let Ok(control) = stream.try_clone() else {
                            continue;
                        };
                        let Ok((peer, watcher)) = UnixStream::pair() else {
                            continue;
                        };
                        let connection = Arc::new(Connection {
                            stream: control,
                            cancellation: Cancellation::default(),
                            peer,
                        });
                        let Some(client) = clients.admit(connection.clone()) else {
                            continue;
                        };
                        let token = token
                            .read()
                            .expect("transcription token lock poisoned")
                            .clone();
                        let submit = jobs.clone();
                        let _ = thread::Builder::new()
                            .name("islandcast-transcription-client".into())
                            .spawn(move || {
                                let _client = client;
                                let _ = serve(
                                    stream,
                                    &token,
                                    address.port(),
                                    accepted,
                                    &connection,
                                    &submit,
                                    watcher,
                                );
                            });
                    }
                    clients.close(|connection| connection.close());
                    jobs.close();
                    if died && !running.load(Ordering::Acquire) {
                        failed();
                    }
                }
            })
            .map_err(|error| {
                jobs.close();
                StartError::Thread(error)
            })?;
        Ok(Self {
            address,
            stopped,
            accept: Some(accept),
            clients,
            jobs,
            token,
        })
    }

    pub fn copy_token(&self) -> bool {
        token::copy(
            &self
                .token
                .read()
                .expect("transcription token lock poisoned"),
        )
    }

    pub fn regenerate_token(&self) -> Result<(), StartError> {
        let fresh = token::generate()?;
        *self
            .token
            .write()
            .expect("transcription token lock poisoned") = fresh;
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        self.clients.close(|connection| connection.close());
        self.jobs.close();
        // Wake the blocked accept as the IPC listener does.
        let _ = TcpStream::connect(self.address);
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

fn bind(address: SocketAddr) -> io::Result<TcpListener> {
    let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    socket.set_reuse_address(true)?;
    socket.bind(&address.into())?;
    socket.listen(islandcast_core::transcription_server::MAX_CLIENTS as i32)?;
    Ok(socket.into())
}

struct DeadlineReader<'a> {
    stream: &'a TcpStream,
    accepted: Instant,
    deadline: &'a Cell<Duration>,
}

impl Read for DeadlineReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let remaining = self
            .deadline
            .get()
            .checked_sub(self.accepted.elapsed())
            .filter(|remaining| !remaining.is_zero())
            .ok_or(io::ErrorKind::TimedOut)?;
        let Err(error) = self.stream.set_read_timeout(Some(remaining)) else {
            return self.stream.read(buffer);
        };
        if error.raw_os_error() != Some(libc::EINVAL) {
            return Err(error);
        }
        // As in IPC, macOS can refuse a timeout after the peer has finished writing.
        self.stream.set_nonblocking(true)?;
        let read = self.stream.read(buffer);
        self.stream.set_nonblocking(false)?;
        read
    }
}

fn serve(
    mut stream: TcpStream,
    token: &str,
    port: u16,
    accepted: Instant,
    connection: &Connection,
    jobs: &Queue<Job>,
    watcher: UnixStream,
) -> io::Result<()> {
    stream.set_write_timeout(Some(REPLY_DEADLINE))?;
    let deadline = Cell::new(HEAD_DEADLINE);
    let mut writer = &stream;
    let reader = BufReader::new(DeadlineReader {
        stream: &stream,
        accepted,
        deadline: &deadline,
    });
    match read_request(reader, token, port, |expect_continue| {
        deadline.set(READ_DEADLINE);
        if expect_continue {
            writer.write_all(CONTINUE)?;
        }
        Ok(())
    })? {
        Request::Reply(reply) => stream.write_all(&reply.encode()),
        Request::Transcribe(upload) => {
            reply_to_upload(&mut stream, upload, connection, jobs, watcher)
        }
    }
}

fn reply_to_upload(
    stream: &mut TcpStream,
    upload: Upload,
    connection: &Connection,
    jobs: &Queue<Job>,
    watcher: UnixStream,
) -> io::Result<()> {
    let cancellation = &connection.cancellation;
    let socket = stream.as_raw_fd();
    let (reply, receive) = mpsc::sync_channel(1);
    thread::scope(|scope| {
        let on_disconnect = reply.clone();
        let monitor = thread::Builder::new()
            .name("islandcast-transcription-peer".into())
            .spawn_scoped(scope, move || {
                if disconnected(socket, &watcher) || cancellation.is_cancelled() {
                    cancellation.cancel();
                    jobs.remove(|job| job.cancellation.same(cancellation));
                    let _ = on_disconnect.try_send(None);
                }
            })?;
        let response = match audio::prepare(&upload) {
            Err(response) => Some(response),
            Ok(file) if !cancellation.is_cancelled() => {
                let format = upload.format();
                drop(upload);
                let job = Job {
                    file,
                    format,
                    cancellation: cancellation.clone(),
                    reply,
                };
                match jobs.submit(job) {
                    Ok(()) => {
                        // A disconnect can race with submission after the watcher withdrew its job.
                        if cancellation.is_cancelled() {
                            jobs.remove(|job| job.cancellation.same(cancellation));
                        }
                        receive.recv().unwrap_or_else(|_| Some(stopped_sharing()))
                    }
                    Err(QueueError::Full) => Some(Response::busy()),
                    Err(QueueError::Closed) => Some(stopped_sharing()),
                }
            }
            Ok(_) => None,
        };
        // Keep watching the client through the reply, including a failed write.
        let result = match response {
            Some(response) if !cancellation.is_cancelled() => stream.write_all(&response.encode()),
            _ => Ok(()),
        };
        let _ = connection.peer.shutdown(Shutdown::Both);
        let _ = monitor.join();
        result
    })
}

fn stopped_sharing() -> Response {
    Response::error(503, "Islandcast stopped sharing the model.")
}

fn disconnected(socket: RawFd, finish: &UnixStream) -> bool {
    // SAFETY: kqueue creates a new descriptor for this thread to own.
    let queue = unsafe { libc::kqueue() };
    if queue < 0 {
        return true;
    }
    // SAFETY: a successful kqueue returns a fresh, owned descriptor.
    let queue = unsafe { OwnedFd::from_raw_fd(queue) };
    let watch = |fd| libc::kevent {
        ident: fd as _,
        filter: libc::EVFILT_READ,
        flags: libc::EV_ADD | libc::EV_CLEAR,
        fflags: 0,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    let changes = [watch(socket), watch(finish.as_raw_fd())];
    // SAFETY: both watched descriptors stay open and changes contains two valid entries.
    let registered = unsafe {
        libc::kevent(
            queue.as_raw_fd(),
            changes.as_ptr(),
            2,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    };
    if registered < 0 {
        return true;
    }
    loop {
        let mut event = watch(socket);
        // SAFETY: event can hold one result. A null timespec blocks until a descriptor changes.
        let received = unsafe {
            libc::kevent(
                queue.as_raw_fd(),
                std::ptr::null(),
                0,
                &mut event,
                1,
                std::ptr::null(),
            )
        };
        if received < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return true;
        }
        if event.ident == finish.as_raw_fd() as usize {
            return false;
        }
        // A clean TCP FIN leaves the write side open. EV_CLEAR can still report a later reset.
        if event.flags & libc::EV_ERROR != 0 || event.flags & libc::EV_EOF != 0 && event.fflags != 0
        {
            return true;
        }
    }
}

#[cfg(test)]
mod tests;

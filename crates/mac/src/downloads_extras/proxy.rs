//! An authenticated loopback SOCKS proxy that only connects to validated public addresses.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use islandcast_core::downloads_extras::Cancellation;
use islandcast_core::downloads_extras::web::{Error, public_url};

use super::{process, web};

const CONNECTIONS: usize = 32;
const MAX_BYTES: usize = 200 * 1024 * 1024;

pub(super) struct Proxy {
    pub port: u16,
    pub username: String,
    pub password: String,
    state: Arc<State>,
}

struct State {
    cancellation: Cancellation,
    deadline: Instant,
    connections: AtomicUsize,
    bytes: AtomicUsize,
    refusal: Mutex<Option<Error>>,
}

impl Proxy {
    pub fn start(deadline: Instant) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let username = credential()?;
        let password = credential()?;
        let state = Arc::new(State {
            cancellation: Cancellation::default(),
            deadline,
            connections: AtomicUsize::new(0),
            bytes: AtomicUsize::new(MAX_BYTES),
            refusal: Mutex::new(None),
        });
        let proxy = Self {
            port,
            username,
            password,
            state,
        };
        let state = Arc::clone(&proxy.state);
        let username = Arc::<str>::from(proxy.username.as_str());
        let password = Arc::<str>::from(proxy.password.as_str());
        let (stopping, subscription) = process::cancel_pipe(&state.cancellation)?;
        thread::Builder::new().spawn(move || {
            let _subscription = subscription;
            let mut fds = [
                process::readable(stopping.as_raw_fd()),
                process::readable(listener.as_raw_fd()),
            ];
            while process::wait_ready(&mut fds, Some(deadline)).unwrap_or(false) && !state.stopped()
            {
                match listener.accept() {
                    Ok((socket, _)) => {
                        if state.connections.fetch_add(1, Ordering::Relaxed) >= CONNECTIONS {
                            state.connections.fetch_sub(1, Ordering::Relaxed);
                            continue;
                        }
                        let connection = Arc::clone(&state);
                        let username = Arc::clone(&username);
                        let password = Arc::clone(&password);
                        if thread::Builder::new()
                            .spawn(move || {
                                let _ = tunnel(socket, &username, &password, &connection);
                                connection.connections.fetch_sub(1, Ordering::Relaxed);
                            })
                            .is_err()
                        {
                            state.connections.fetch_sub(1, Ordering::Relaxed);
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(_) => break,
                }
            }
        })?;
        Ok(proxy)
    }

    pub fn refusal(&self) -> Option<Error> {
        self.state.refusal.lock().ok()?.clone()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.state.cancellation.cancel();
    }
}

impl State {
    fn stopped(&self) -> bool {
        self.cancellation.is_cancelled() || Instant::now() >= self.deadline
    }

    fn refuse(&self, error: Error) {
        if let Ok(mut refusal) = self.refusal.lock()
            && refusal.is_none()
        {
            *refusal = Some(error);
        }
    }
}

fn credential() -> io::Result<String> {
    let mut random = [0; 24];
    getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random))
}

fn tunnel(mut socket: TcpStream, username: &str, password: &str, state: &State) -> io::Result<()> {
    socket.set_nonblocking(false)?;
    let client = socket.try_clone()?;
    let _client_wake = state.cancellation.on_cancel(move || {
        let _ = client.shutdown(Shutdown::Both);
    });
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    let upstream = handshake(&mut socket, username, password, state);
    let mut upstream = match upstream {
        Ok(stream) => stream,
        Err(error) => {
            let _ = socket.write_all(&[5, 2, 0, 1, 0, 0, 0, 0, 0, 0]);
            return Err(error);
        }
    };
    socket.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])?;
    let remote = upstream.try_clone()?;
    let _remote_wake = state.cancellation.on_cancel(move || {
        let _ = remote.shutdown(Shutdown::Both);
    });
    upstream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut upstream_reader = upstream.try_clone()?;
    let mut client_writer = socket.try_clone()?;
    thread::scope(|scope| {
        let reverse = scope.spawn(|| copy(&mut upstream_reader, &mut client_writer, state));
        copy(&mut socket, &mut upstream, state);
        let _ = reverse.join();
    });
    Ok(())
}

fn handshake(
    socket: &mut TcpStream,
    username: &str,
    password: &str,
    state: &State,
) -> io::Result<TcpStream> {
    let [version, methods] = read::<2>(socket, state)?;
    if version != 5 || !read_vec(socket, methods, state)?.contains(&2) {
        let _ = socket.write_all(&[5, 255]);
        return Err(io::Error::other("SOCKS authentication required"));
    }
    socket.write_all(&[5, 2])?;
    let [version, length] = read::<2>(socket, state)?;
    let user = read_vec(socket, length, state)?;
    let [length] = read::<1>(socket, state)?;
    let pass = read_vec(socket, length, state)?;
    if version != 1 || user != username.as_bytes() || pass != password.as_bytes() {
        let _ = socket.write_all(&[1, 1]);
        return Err(io::Error::other("invalid SOCKS credentials"));
    }
    socket.write_all(&[1, 0])?;
    if read::<4>(socket, state)? != [5, 1, 0, 3] {
        state.refuse(Error::Private);
        return Err(io::Error::other("SOCKS request must use a public DNS name"));
    }
    let [length] = read::<1>(socket, state)?;
    let host = read_vec(socket, length, state)?;
    let host = std::str::from_utf8(&host).map_err(io::Error::other)?;
    let port = u16::from_be_bytes(read::<2>(socket, state)?);
    if host.contains(['/', ':', '?', '#', '@', '%', '\\'])
        || public_url(&format!("http://{host}:{port}/")).is_err()
    {
        state.refuse(Error::Private);
        return Err(io::Error::other(
            "SOCKS request must use an allowed public host and port",
        ));
    }
    let addresses =
        web::resolve(host, port, state.deadline, &state.cancellation).map_err(|error| {
            if let web::Error::Web(refusal) = &error {
                state.refuse(refusal.clone());
            }
            io::Error::other(error)
        })?;
    for address in addresses {
        let left = state.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || state.stopped() {
            break;
        }
        if let Ok(stream) = TcpStream::connect_timeout(
            &SocketAddr::new(address, port),
            left.min(Duration::from_secs(3)),
        ) {
            return Ok(stream);
        }
    }
    Err(io::Error::other("could not connect to the public host"))
}

fn read<const N: usize>(socket: &mut TcpStream, state: &State) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    read_into(socket, &mut bytes, state)?;
    Ok(bytes)
}

fn read_vec(socket: &mut TcpStream, size: u8, state: &State) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; usize::from(size)];
    read_into(socket, &mut bytes, state)?;
    Ok(bytes)
}

fn read_into(socket: &mut TcpStream, mut bytes: &mut [u8], state: &State) -> io::Result<()> {
    while !bytes.is_empty() && !state.stopped() {
        socket.set_read_timeout(Some(remaining(state)?))?;
        match socket.read(bytes) {
            Ok(0) => break,
            Ok(count) => bytes = &mut bytes[count..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    if bytes.is_empty() {
        Ok(())
    } else {
        Err(io::Error::from(io::ErrorKind::UnexpectedEof))
    }
}

fn remaining(state: &State) -> io::Result<Duration> {
    state
        .deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))
}

fn copy(from: &mut TcpStream, to: &mut TcpStream, state: &State) {
    let mut buffer = [0; 16 * 1024];
    while !state.stopped() {
        if remaining(state)
            .and_then(|left| from.set_read_timeout(Some(left)))
            .is_err()
        {
            break;
        }
        match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                if state
                    .bytes
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                        left.checked_sub(count)
                    })
                    .is_err()
                {
                    state.refuse(Error::Size);
                    state.cancellation.cancel();
                    break;
                }
                if to.write_all(&buffer[..count]).is_err() {
                    break;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let _ = to.shutdown(Shutdown::Write);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tunnel_restores_blocking_mode_before_waiting_for_the_client() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let _client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut fds = [process::readable(listener.as_raw_fd())];
        assert!(process::wait_ready(&mut fds, Some(deadline)).unwrap());
        let (socket, _) = listener.accept().unwrap();
        let accepted = socket.try_clone().unwrap();
        let state = State {
            cancellation: Cancellation::default(),
            deadline: Instant::now() + Duration::from_millis(50),
            connections: AtomicUsize::new(1),
            bytes: AtomicUsize::new(MAX_BYTES),
            refusal: Mutex::new(None),
        };
        assert!(tunnel(socket, "user", "password", &state).is_err());
        // SAFETY: the clone keeps the descriptor open while fcntl reads its flags.
        let flags = unsafe { libc::fcntl(accepted.as_raw_fd(), libc::F_GETFL) };
        assert!(flags >= 0);
        assert_eq!(flags & libc::O_NONBLOCK, 0, "the SOCKS tunnel must block");
    }
}

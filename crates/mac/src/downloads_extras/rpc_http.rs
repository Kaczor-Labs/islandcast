//! Loopback HTTP for an aria2 child.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

const REQUEST_LIMIT: usize = 32 * 1024 * 1024;
const REPLY_LIMIT: usize = 2 * 1024 * 1024;
const HEADER_LIMIT: u64 = 8192;
const TIMEOUT: Duration = Duration::from_secs(1);

pub(super) struct Connection {
    port: u16,
    socket: BufReader<DeadlineSocket>,
}

impl Connection {
    pub(super) fn open(
        port: u16,
        verify: impl FnOnce(SocketAddr, SocketAddr) -> io::Result<()>,
    ) -> io::Result<Self> {
        let socket = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), TIMEOUT)?;
        verify(socket.local_addr()?, socket.peer_addr()?)?;
        Ok(Self {
            port,
            socket: BufReader::new(DeadlineSocket {
                socket,
                deadline: Instant::now(),
            }),
        })
    }

    pub(super) fn post(&mut self, body: &[u8]) -> io::Result<(Vec<u8>, bool)> {
        if body.len() > REQUEST_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "aria2 RPC request too large",
            ));
        }
        let socket = self.socket.get_mut();
        socket.deadline = Instant::now() + TIMEOUT;
        write!(
            socket,
            "POST /jsonrpc HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            self.port,
            body.len()
        )?;
        socket.write_all(body)?;

        let mut headers = (&mut self.socket).take(HEADER_LIMIT);
        let mut line = String::new();
        headers.read_line(&mut line)?;
        let mut parts = line.split_ascii_whitespace();
        let version = parts.next().unwrap_or_default();
        let status = parts.next().and_then(|status| status.parse::<u16>().ok());
        if !matches!(version, "HTTP/1.0" | "HTTP/1.1") || !matches!(status, Some(200..=599)) {
            return Err(invalid_response());
        }
        let mut keep_alive = version == "HTTP/1.1";
        let mut length = None;
        loop {
            line.clear();
            headers.read_line(&mut line)?;
            if line == "\r\n" {
                break;
            }
            let (name, value) = line.split_once(':').ok_or_else(invalid_response)?;
            if name.eq_ignore_ascii_case("Content-Length") {
                if length.is_some() {
                    return Err(invalid_response());
                }
                length = Some(
                    value
                        .trim()
                        .parse::<usize>()
                        .map_err(|_| invalid_response())?,
                );
            } else if name.eq_ignore_ascii_case("Transfer-Encoding") {
                return Err(invalid_response());
            } else if name.eq_ignore_ascii_case("Connection")
                && value.trim().eq_ignore_ascii_case("close")
            {
                keep_alive = false;
            }
        }
        let length = length
            .filter(|length| *length <= REPLY_LIMIT)
            .ok_or_else(invalid_response)?;
        let mut response = vec![0; length];
        self.socket.read_exact(&mut response)?;
        Ok((response, keep_alive))
    }
}

fn invalid_response() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid aria2 HTTP response")
}

struct DeadlineSocket {
    socket: TcpStream,
    deadline: Instant,
}

impl DeadlineSocket {
    fn remaining(&self) -> io::Result<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|remaining| !remaining.is_zero())
            .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))
    }
}

impl Read for DeadlineSocket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.socket.set_read_timeout(Some(self.remaining()?))?;
        self.socket.read(buf)
    }
}

impl Write for DeadlineSocket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.socket.set_write_timeout(Some(self.remaining()?))?;
        self.socket.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn rejects_the_connection_before_writing_if_ownership_cannot_be_verified() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let opened = Connection::open(address.port(), |local, peer| {
            assert!(local.ip().is_loopback());
            assert_eq!(peer, address);
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        });
        assert!(matches!(opened, Err(error) if error.kind() == io::ErrorKind::PermissionDenied));
    }

    #[test]
    fn sends_two_ordinary_rpc_requests_over_one_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let mut session = Connection::open(address.port(), |_, _| Ok(())).unwrap();
        std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let (socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut socket = BufReader::new(socket);
                for request in [b"one", b"two"] {
                    let mut line = String::new();
                    socket.read_line(&mut line).unwrap();
                    assert_eq!(line, "POST /jsonrpc HTTP/1.1\r\n");
                    loop {
                        line.clear();
                        assert_ne!(socket.read_line(&mut line).unwrap(), 0);
                        if line == "\r\n" {
                            break;
                        }
                    }
                    let mut body = [0; 3];
                    socket.read_exact(&mut body).unwrap();
                    assert_eq!(&body, request);
                    socket
                        .get_mut()
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
                        .unwrap();
                }
            });
            assert_eq!(session.post(b"one").unwrap(), (b"{}".to_vec(), true));
            assert_eq!(session.post(b"two").unwrap(), (b"{}".to_vec(), true));
            server.join().unwrap();
        });
    }
}

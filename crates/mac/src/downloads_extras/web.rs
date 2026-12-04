//! Bounded HTTP and local provider calls for webpage downloads.

use std::io::{self, Read};
use std::net::ToSocketAddrs;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use islandcast_core::downloads_extras::Cancellation;
use islandcast_core::downloads_extras::media::Tool;
use islandcast_core::downloads_extras::web::{self, Article, TOOL_OUTPUT_LIMIT};
use tempfile::NamedTempFile;
use url::Url;

use super::process;

const HEADER_DUMP_LIMIT: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error(transparent)]
    Process(#[from] process::Error),
    #[error(transparent)]
    Web(#[from] web::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl Error {
    pub fn article(self) -> islandcast_core::downloads_extras::media::Error {
        match self {
            Self::Process(process::Error::Cancelled) => {
                islandcast_core::downloads_extras::media::Error::Cancelled
            }
            Self::Process(process::Error::Timeout) => web::Error::Timeout.into(),
            Self::Process(process::Error::Limit) => web::Error::Size.into(),
            Self::Web(error) => error.into(),
            error => web::Error::Rendering(error.to_string()).into(),
        }
    }
}

pub(super) struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

pub(super) fn http(
    url: &str,
    timeout: Duration,
    cap: usize,
    cancel: &Cancellation,
    extra: &[&str],
) -> Result<Response, Error> {
    http_captured(url, timeout, Body::Full(cap), cancel, extra)
}

#[derive(Clone, Copy)]
pub(super) enum Body {
    Full(usize),
    PdfSignature,
}

fn http_captured(
    url: &str,
    timeout: Duration,
    body: Body,
    cancel: &Cancellation,
    extra: &[&str],
) -> Result<Response, Error> {
    let headers = NamedTempFile::new()?;
    let mut command = Command::new("/usr/bin/curl");
    command
        .args([
            "--disable",
            "--globoff",
            "--silent",
            "--show-error",
            "--noproxy",
            "*",
            "--proto",
            "=http,https",
            "--max-time",
            &format!("{:.3}", timeout.as_secs_f64()),
            "--dump-header",
        ])
        .arg(headers.path());
    let capture = match body {
        Body::Full(cap) => {
            command.args(["--max-filesize", &cap.to_string()]);
            process::Capture::Limited(cap)
        }
        Body::PdfSignature => {
            command.args(["--no-buffer", "--range", "0-4"]);
            process::Capture::Prefix(5)
        }
    };
    let result = process::run(
        command.args(extra).args(["--", url]),
        timeout,
        cancel,
        capture,
        |_| {},
    );
    match result.status {
        Err(process::Error::Limit) if matches!(body, Body::PdfSignature) => {
            if cancel.is_cancelled() {
                return Err(process::Error::Cancelled.into());
            }
        }
        status => {
            let status = status?;
            if !status.success() {
                return Err(match status.code() {
                    Some(28) => process::Error::Timeout.into(),
                    Some(63) => process::Error::Limit.into(),
                    _ => web::Error::Rendering(
                        String::from_utf8_lossy(&result.stderr).trim().to_owned(),
                    )
                    .into(),
                });
            }
        }
    }
    let mut raw = Vec::new();
    headers
        .as_file()
        .take((HEADER_DUMP_LIMIT + 1) as u64)
        .read_to_end(&mut raw)?;
    if raw.len() > HEADER_DUMP_LIMIT {
        return Err(web::Error::Size.into());
    }
    let mut response = Response {
        status: 0,
        body: result.stdout,
    };
    for line in String::from_utf8_lossy(&raw).lines() {
        if line.starts_with("HTTP/") {
            response.status = line
                .split_whitespace()
                .nth(1)
                .and_then(|code| code.parse().ok())
                .unwrap_or(0);
        }
    }
    if response.status == 0 {
        return Err(web::Error::Rendering("missing HTTP status".into()).into());
    }
    Ok(response)
}

pub(super) fn pinned(
    url: &Url,
    deadline: Instant,
    body: Body,
    cancel: &Cancellation,
) -> Result<Response, Error> {
    let host = url.host_str().ok_or(web::Error::Address)?;
    let port = url.port_or_known_default().ok_or(web::Error::Address)?;
    let addresses = resolve(host, port, deadline, cancel)?;
    let addresses = addresses
        .iter()
        .map(|ip| {
            if ip.is_ipv6() {
                format!("[{ip}]")
            } else {
                ip.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    let pin = format!("{host}:{port}:{addresses}");
    let timeout = deadline
        .checked_duration_since(Instant::now())
        .ok_or(web::Error::Timeout)?;
    http_captured(
        url.as_str(),
        timeout,
        body,
        cancel,
        &["--resolve", &pin, "--compressed"],
    )
}

#[derive(Default)]
struct LookupSlots(AtomicUsize);

struct LookupSlot<'a>(&'a LookupSlots);

impl LookupSlots {
    fn reserve(&self, limit: usize) -> Option<LookupSlot<'_>> {
        self.0
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |active| {
                (active < limit).then_some(active + 1)
            })
            .ok()?;
        Some(LookupSlot(self))
    }
}

impl Drop for LookupSlot<'_> {
    fn drop(&mut self) {
        self.0.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(super) struct Reply<T>(std::sync::Arc<std::sync::mpsc::SyncSender<Option<T>>>);

impl<T> Clone for Reply<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Send + 'static> Reply<T> {
    pub fn channel(
        cancel: &Cancellation,
    ) -> (
        Self,
        std::sync::mpsc::Receiver<Option<T>>,
        islandcast_core::downloads_extras::CancelWake,
    ) {
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let send = std::sync::Arc::new(send);
        let wake = std::sync::Arc::downgrade(&send);
        let subscription = cancel.on_cancel(move || {
            if let Some(send) = wake.upgrade() {
                let _ = send.try_send(None);
            }
        });
        (Self(send), receive, subscription)
    }

    pub fn send(&self, value: T) {
        let _ = self.0.try_send(Some(value));
    }
}

pub(super) fn receive<T>(
    events: &std::sync::mpsc::Receiver<Option<T>>,
    deadline: Instant,
    cancel: &Cancellation,
) -> Result<Option<T>, Error> {
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .ok_or(web::Error::Timeout)?;
    let result = events.recv_timeout(remaining);
    if cancel.is_cancelled() {
        return Err(process::Error::Cancelled.into());
    }
    match result {
        Ok(event) => Ok(event),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Ok(None),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(web::Error::Timeout.into()),
    }
}

pub(super) fn resolve(
    host: &str,
    port: u16,
    deadline: Instant,
    cancel: &Cancellation,
) -> Result<Vec<std::net::IpAddr>, Error> {
    static LOOKUPS: LookupSlots = LookupSlots(AtomicUsize::new(0));

    if cancel.is_cancelled() {
        return Err(process::Error::Cancelled.into());
    }
    if Instant::now() >= deadline {
        return Err(web::Error::Timeout.into());
    }
    let slot = LOOKUPS.reserve(32).ok_or(web::Error::Unresolved)?;
    let (sender, receiver, _subscription) = Reply::channel(cancel);
    let name = host.to_owned();
    std::thread::Builder::new().spawn(move || {
        let _slot = slot;
        let result = (name.as_str(), port)
            .to_socket_addrs()
            .map(|addresses| addresses.map(|address| address.ip()).collect::<Vec<_>>());
        sender.send(result);
    })?;
    let addresses = receive(&receiver, deadline, cancel)?
        .and_then(std::result::Result::ok)
        .ok_or(web::Error::Unresolved)?;
    web::validate_resolution(&addresses)?;
    Ok(addresses)
}

pub(super) fn article(
    source: &str,
    cancel: &Cancellation,
    find_tool: impl Fn(Tool) -> Option<std::path::PathBuf>,
) -> Result<Article, Error> {
    let source = web::public_url(source)?;
    if let Some((site, args)) = web::social(&source)
        && let Some(tool) = find_tool(Tool::Rsrc)
    {
        let result = process::run(
            super::tool_command(&tool).args(args),
            Duration::from_secs(60),
            cancel,
            process::Capture::Limited(TOOL_OUTPUT_LIMIT),
            |_| {},
        );
        if matches!(result.status, Err(process::Error::Cancelled)) {
            return Err(process::Error::Cancelled.into());
        }
        if result.status.is_ok_and(|status| status.success())
            && let Some(article) = web::social_reply(&result.stdout, site, &source)
        {
            return Ok(article);
        }
    }
    if let Some(endpoint) = web::x_endpoint(&source) {
        let deadline = Instant::now() + Duration::from_secs(20);
        let url = web::public_url(&endpoint)?;
        let reply = pinned(&url, deadline, Body::Full(TOOL_OUTPUT_LIMIT), cancel)?;
        if reply.status == 404 {
            return Err(web::Error::EmptyPost.into());
        }
        if reply.status != 200 {
            return Err(web::Error::Http(reply.status).into());
        }
        return web::x_reply(&reply.body, &source).map_err(Into::into);
    }
    let (loaded, pdf_mime) = match super::renderer::render(&source, cancel)? {
        super::renderer::Page::Article(article) => return Ok(article),
        super::renderer::Page::Other { loaded, pdf_mime } => (loaded, pdf_mime),
    };
    let is_pdf = pdf_mime || {
        let probe = pinned(
            &loaded,
            Instant::now() + Duration::from_secs(10),
            Body::PdfSignature,
            cancel,
        );
        match probe {
            Ok(probe) => (200..300).contains(&probe.status) && probe.body.starts_with(b"%PDF-"),
            Err(Error::Process(process::Error::Cancelled)) => {
                return Err(process::Error::Cancelled.into());
            }
            Err(error @ Error::Web(web::Error::Private)) => return Err(error),
            _ => false,
        }
    };
    if !is_pdf {
        return Err(web::Error::Unsupported.into());
    }
    let tool = find_tool(Tool::Firecrawl).ok_or(web::Error::Unsupported)?;
    let result = process::run(
        super::tool_command(&tool)
            .env_remove("FIRECRAWL_API_KEY")
            .args([
                "scrape",
                loaded.as_str(),
                "--public-only",
                "--browser",
                "never",
                "--timeout",
                "60000",
            ]),
        Duration::from_secs(60),
        cancel,
        process::Capture::Limited(TOOL_OUTPUT_LIMIT),
        |_| {},
    );
    match result.status {
        Err(process::Error::Cancelled) => Err(process::Error::Cancelled.into()),
        Err(process::Error::Timeout) => Err(web::Error::Timeout.into()),
        Err(process::Error::Limit) => Err(web::Error::Size.into()),
        Err(_) => Err(web::Error::Unsupported.into()),
        Ok(status) => web::pdf_reply(&result.stdout, &source, status.success()).map_err(Into::into),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};

    fn accept_request(listener: &TcpListener) -> TcpStream {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut headers = BufReader::new(&stream);
        loop {
            let mut line = String::new();
            headers.read_line(&mut line).unwrap();
            assert!(
                !line.is_empty(),
                "request ended before the header terminator"
            );
            if line == "\r\n" {
                break;
            }
        }
        stream
    }

    fn request_with_headers(headers: &[u8]) -> Result<Response, Error> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut stream = accept_request(&listener);
                stream
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                stream.write_all(headers).unwrap();
            });
            http(
                &format!("http://{address}/"),
                Duration::from_secs(5),
                1024,
                &Cancellation::default(),
                &[],
            )
        })
    }

    #[test]
    fn curl_headers_accept_non_utf8_bytes() {
        let response = request_with_headers(
            b"HTTP/1.1 200 OK\r\nX-Test: \xff\r\nContent-Length: 4\r\n\r\ndata",
        )
        .expect("a non-UTF-8 header value must not fail the request");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"data");
    }

    #[test]
    fn curl_headers_reject_oversized_dump() {
        let mut headers = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n".to_vec();
        let header = format!("X-Test: {}\r\n", "a".repeat(1024));
        headers.extend_from_slice(&header.as_bytes().repeat(64));
        headers.extend_from_slice(b"\r\n");

        let result = request_with_headers(&headers).map(|response| response.status);
        assert!(
            matches!(result, Err(Error::Web(web::Error::Size))),
            "{result:?}"
        );
    }

    #[test]
    fn pdf_probe_reads_only_the_signature_when_the_server_ignores_range() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let mut stream = accept_request(&listener);
                stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 1048576\r\nConnection: close\r\n\r\n%PDF-"
                ).unwrap();
                let mut remaining = [0; 1];
                assert_eq!(stream.read(&mut remaining).unwrap(), 0);
            });
            let response = http_captured(
                &format!("http://{address}/article"),
                Duration::from_secs(5),
                Body::PdfSignature,
                &Cancellation::default(),
                &[],
            )
            .unwrap();
            assert_eq!(response.status, 200);
            assert_eq!(response.body, b"%PDF-");
            server.join().unwrap();
        });
    }

    #[test]
    fn dns_lookup_slots_remain_charged_until_the_worker_releases_them() {
        let slots = LookupSlots::default();
        let running = slots.reserve(1).unwrap();
        assert!(slots.reserve(1).is_none());
        drop(running);
        assert!(slots.reserve(1).is_some());
    }

    #[test]
    fn curl_requests_a_literal_url_with_brackets() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let cancel = Cancellation::default();
        std::thread::scope(|scope| {
            let request = scope.spawn(|| {
                http(
                    &format!("http://{address}/file[1].torrent"),
                    Duration::from_secs(5),
                    1024,
                    &cancel,
                    &[],
                )
            });
            listener.set_nonblocking(true).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "curl did not request the file");
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("could not read curl request: {error}"),
                }
            };
            // The accepted stream can inherit the listener's nonblocking mode.
            stream.set_nonblocking(false).unwrap();
            use std::os::fd::AsRawFd;

            // SAFETY: the stream stays open while fcntl reads its flags.
            let flags = unsafe { libc::fcntl(stream.as_raw_fd(), libc::F_GETFL) };
            assert!(flags >= 0);
            assert_eq!(
                flags & libc::O_NONBLOCK,
                0,
                "curl's server stream must block"
            );
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), "GET /file[1].torrent HTTP/1.1");
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndata")
                .unwrap();
            let reply = request.join().unwrap().unwrap();
            assert_eq!(reply.status, 200);
            assert_eq!(reply.body, b"data");
        });
    }
}

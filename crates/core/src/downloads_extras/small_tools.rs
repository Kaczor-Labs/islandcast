//! Password, URL and dispatch rules for the Small Tools commands.

use std::path::PathBuf;

use thiserror::Error;
use url::Host;

use super::queue::{http_url, links};
use super::{Cancellation, Notice};
use crate::clipboard::LinkRules;
use crate::url_cleaner::{self, Outcome};

const LETTERS: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ";
const DIGITS: &[u8] = b"23456789";
const SIGNS: &[u8] = b"!@#$*^&%";
const LENGTH: usize = 24;

/// A Small Tools failure the launcher can present independently from other errors.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("No link in the clipboard or the browser.")]
    NoLink,
    #[error("No link in the clipboard.")]
    NoClipboardLink,
    #[error("TinyURL did not return a short link.")]
    InvalidReply,
    #[error("Could not shorten the link with TinyURL.")]
    ShortenFailed,
    #[error("Could not copy to the clipboard.")]
    Clipboard,
    #[error("Allow Automation access to read the browser's address.")]
    BrowserAutomation,
    #[error("Allow Automation access to read the Finder selection.")]
    FinderAutomation,
    #[error("The app did not respond in time.")]
    Timeout,
    #[error("Select files in Finder first.")]
    EmptySelection,
    #[error("AirDrop is unavailable.")]
    AirDrop,
    #[error("AirDrop was cancelled.")]
    AirDropCancelled,
    #[error("Cancelled")]
    Cancelled,
    #[error("Unavailable")]
    Unavailable,
}

/// Fills a password using unbiased samples from the system random generator.
pub fn password(random: impl FnMut(&mut [u8]) -> Result<(), Error>) -> Result<String, Error> {
    let mut random = random;
    let alphabet = [LETTERS, DIGITS, SIGNS].concat();
    let limit = 256 - 256 % alphabet.len();
    let mut picked = Vec::with_capacity(LENGTH);
    for _ in 0..128 {
        let mut buffer = [0; LENGTH * 2];
        random(&mut buffer)?;
        for byte in buffer
            .into_iter()
            .map(usize::from)
            .filter(|byte| *byte < limit)
        {
            picked.push(alphabet[byte % alphabet.len()]);
            if picked.len() == LENGTH {
                if picked.iter().any(|byte| DIGITS.contains(byte))
                    && picked.iter().any(|byte| SIGNS.contains(byte))
                {
                    return String::from_utf8(picked).map_err(|_| Error::Unavailable);
                }
                picked.clear();
            }
        }
    }
    Err(Error::Unavailable)
}

/// Returns the first public-looking link, with known tracking parameters removed.
pub fn first_link(text: &str) -> Option<String> {
    links(text).iter().find_map(|link| clean_link(link))
}

/// Removes tracking keys while preserving the original encoded query values.
pub fn clean_link(link: &str) -> Option<String> {
    let url = http_url(link)?;
    let allowed = match url.host()? {
        Host::Domain(host) => super::web::public_domain(host),
        Host::Ipv4(ip) => super::web::public_ip(ip.into()),
        Host::Ipv6(ip) => super::web::public_ip(ip.into()),
    };
    if !allowed {
        return None;
    }
    Some(crate::clipboard::clean_web_link(link).unwrap_or_else(|| link.to_owned()))
}

/// Forms a TinyURL request for an eligible link.
pub fn tinyurl_request(link: &str) -> Option<String> {
    use std::fmt::Write as _;
    let link = clean_link(link)?;
    if link.contains(char::is_whitespace) {
        return None;
    }
    let mut request = String::from("https://tinyurl.com/api-create.php?url=");
    for byte in link.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            request.push(char::from(byte));
        } else {
            let _ = write!(request, "%{byte:02X}");
        }
    }
    Some(request)
}

/// Accepts the success reply only if it is a single HTTPS TinyURL link.
pub fn tinyurl_reply(status: u16, bytes: &[u8]) -> Result<&str, Error> {
    let parse = || {
        let text = std::str::from_utf8(bytes).ok()?.trim();
        if status != 200 || text.contains(char::is_whitespace) {
            return None;
        }
        let authority = text.strip_prefix("https://")?.split('/').next()?;
        let url = http_url(text)?;
        (authority.eq_ignore_ascii_case("tinyurl.com") && url.path() != "/").then_some(text)
    };
    parse().ok_or(Error::InvalidReply)
}

/// Platform actions used by the synchronous password and link workers.
pub trait System {
    /// Reads text from the current clipboard.
    fn clipboard(&mut self) -> Option<String>;
    /// Copies text with the selected history visibility.
    fn copy(&mut self, value: &str, visibility: ClipboardVisibility) -> Result<(), Error>;
    /// Reads a supported frontmost browser's active tab.
    fn browser_url(&mut self, cancellation: &Cancellation) -> Result<Option<String>, Error>;
    /// Sends the vetted TinyURL request and returns its status and body.
    fn shorten(
        &mut self,
        request: &str,
        cancellation: &Cancellation,
    ) -> Result<(u16, Vec<u8>), Error>;
}

/// Whether the clipboard entry may enter normal clipboard history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardVisibility {
    Ordinary,
    Concealed,
}

/// The token shared with a running Small Tools worker.
#[derive(Clone, Debug, Default)]
pub struct Operation {
    generation: u64,
    pub cancellation: Cancellation,
}

/// A single current Small Tools operation and its result ownership.
#[derive(Debug)]
pub struct Operations<T = ()> {
    current: Operation,
    attachment: Option<T>,
}

impl<T> Default for Operations<T> {
    fn default() -> Self {
        Self {
            current: Operation::default(),
            attachment: None,
        }
    }
}

impl<T> Operations<T> {
    /// Keeps a platform resource with its current operation.
    pub fn attach(&mut self, operation: &Operation, resource: T) {
        if self.is_current(operation) {
            self.attachment = Some(resource);
        }
    }

    /// Releases the native resource after the current operation completes.
    pub fn detach(&mut self, operation: &Operation) {
        if self.is_current(operation) {
            self.attachment = None;
        }
    }

    /// Cancels the previous operation and reserves the current worker token.
    pub fn start(&mut self) -> Operation {
        self.stop();
        self.current = Operation {
            generation: self.current.generation.wrapping_add(1),
            cancellation: Cancellation::default(),
        };
        self.current.clone()
    }

    /// Cancels the operation and invalidates its eventual result.
    pub fn stop(&mut self) {
        self.current.cancellation.cancel();
        self.attachment = None;
    }

    /// Copies the vetted link only while this operation still owns the foreground result.
    pub fn complete_short_link(
        &self,
        operation: &Operation,
        result: Result<String, Error>,
        system: &mut impl System,
    ) -> Option<Notice> {
        if !self.is_current(operation) {
            return None;
        }
        let result = result.and_then(|link| {
            system.copy(&link, ClipboardVisibility::Ordinary)?;
            Ok("Short Link Copied".into())
        });
        self.complete(operation, result)
    }

    fn is_current(&self, operation: &Operation) -> bool {
        self.current.generation == operation.generation && !operation.cancellation.is_cancelled()
    }

    /// Returns the notice only while the result still belongs to the current operation.
    pub fn complete(&self, operation: &Operation, result: Result<String, Error>) -> Option<Notice> {
        if !self.is_current(operation) {
            return None;
        }
        Some(match result {
            Ok(text) => Notice {
                text,
                failure: false,
            },
            Err(error) => Notice {
                text: error.to_string(),
                failure: !matches!(error, Error::Cancelled | Error::AirDropCancelled),
            },
        })
    }
}

impl<T> Drop for Operations<T> {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Operation {
    fn check(&self) -> Result<(), Error> {
        if self.cancellation.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Generates and copies a concealed password without retaining its value.
    pub fn copy_password(&self, system: &mut impl System) -> Result<String, Error> {
        let value = password(|bytes| getrandom::fill(bytes).map_err(|_| Error::Unavailable))?;
        self.check()?;
        system.copy(&value, ClipboardVisibility::Concealed)?;
        Ok("Password Copied".into())
    }

    /// Cleans the clipboard's address and writes it back only when something was removed.
    pub fn clean_url(&self, system: &mut impl System, rules: &LinkRules) -> Result<String, Error> {
        match url_cleaner::clean_with(&system.clipboard().unwrap_or_default(), rules) {
            Outcome::Cleaned(url) => {
                self.check()?;
                system.copy(&url, ClipboardVisibility::Ordinary)?;
                Ok("Clean URL Copied".into())
            }
            Outcome::AlreadyClean => Ok("URL Already Clean".into()),
            Outcome::NotUrl => Err(Error::NoClipboardLink),
        }
    }

    /// Finds, cleans and shortens the first eligible link for foreground completion.
    pub fn shorten_link(&self, system: &mut impl System) -> Result<String, Error> {
        self.check()?;
        let link = match system.clipboard().as_deref().and_then(first_link) {
            Some(link) => Some(link),
            None => system
                .browser_url(&self.cancellation)?
                .as_deref()
                .and_then(first_link),
        }
        .ok_or(Error::NoLink)?;
        let request = tinyurl_request(&link).ok_or(Error::NoLink)?;
        self.check()?;
        let (status, body) = system
            .shorten(&request, &self.cancellation)
            .map_err(|error| match error {
                Error::Cancelled | Error::NoLink => error,
                _ => Error::ShortenFailed,
            })?;
        self.check()?;
        tinyurl_reply(status, &body).map(str::to_owned)
    }
}

/// Creates the AirDrop result message from the selection sent by the share sheet.
pub fn air_drop_sent(selection: &[PathBuf]) -> Result<String, Error> {
    if selection.is_empty() {
        return Err(Error::EmptySelection);
    }
    Ok(format!("Sent {} files", selection.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_alphabet_and_entropy_fail_closed() {
        assert_eq!([LETTERS, DIGITS, SIGNS].concat().len(), 64);
        let output = password(|bytes| {
            bytes.fill(0);
            bytes[0] = u8::try_from(LETTERS.len()).unwrap();
            bytes[1] = u8::try_from(LETTERS.len() + DIGITS.len()).unwrap();
            Ok(())
        })
        .unwrap();
        assert_eq!(output.len(), 24);
        assert!(output.starts_with("2!"));
        assert!(!output.contains(['l', 'o', 'I', 'O', '0', '1']));
        assert_eq!(
            password(|bytes| {
                bytes.fill(0);
                Ok(())
            }),
            Err(Error::Unavailable)
        );
    }

    #[test]
    fn cleans_encoded_tracking_names_and_rejects_encoded_private_hosts() {
        assert_eq!(
            clean_link("https://example.com/a?%75TM_source=x&q=two%20words#top").as_deref(),
            Some("https://example.com/a?q=two%20words#top")
        );
        assert_eq!(
            clean_link("https://x.com/a/status/1?s=20&q=1").as_deref(),
            Some("https://x.com/a/status/1?q=1")
        );
        for link in [
            "http://localhost:3000",
            "http://%31%32%37.0.0.1/a",
            "http://printer.%EF%BD%8C%EF%BD%8F%EF%BD%83%EF%BD%81%EF%BD%8C/",
            "http://[::ffff:100.64.1.1]/",
            "http://wiki.%69nternal/x",
            "http://payroll./x",
        ] {
            assert!(tinyurl_request(link).is_none(), "{link}");
        }
        assert_eq!(
            first_link("http://printer.local then https://example.com").as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            tinyurl_reply(200, b" https://tinyurl.com/abc\n").unwrap(),
            "https://tinyurl.com/abc"
        );
        for bad in [
            "https://tinyurl.com:443/a",
            "https://tinyurl.com/",
            "http://tinyurl.com/a",
            "https://tinyurl.com.evil.example/a",
            "https://x@tinyurl.com/a",
            "https://tinyurl.com/a\nnext",
        ] {
            assert_eq!(tinyurl_reply(200, bad.as_bytes()), Err(Error::InvalidReply));
        }
    }

    #[derive(Default)]
    struct Board {
        text: Option<String>,
        written: Option<String>,
        broken: bool,
    }

    impl System for Board {
        fn clipboard(&mut self) -> Option<String> {
            self.text.clone()
        }
        fn copy(&mut self, value: &str, _: ClipboardVisibility) -> Result<(), Error> {
            if self.broken {
                return Err(Error::Clipboard);
            }
            self.written = Some(value.to_owned());
            Ok(())
        }
        fn browser_url(&mut self, _: &Cancellation) -> Result<Option<String>, Error> {
            unreachable!()
        }
        fn shorten(&mut self, _: &str, _: &Cancellation) -> Result<(u16, Vec<u8>), Error> {
            unreachable!()
        }
    }

    #[derive(Default)]
    struct Shortener {
        error: Option<Error>,
        copied: Vec<String>,
    }

    impl System for Shortener {
        fn clipboard(&mut self) -> Option<String> {
            Some("https://example.com".into())
        }
        fn copy(&mut self, value: &str, _visibility: ClipboardVisibility) -> Result<(), Error> {
            self.copied.push(value.into());
            Ok(())
        }
        fn browser_url(&mut self, _cancellation: &Cancellation) -> Result<Option<String>, Error> {
            panic!("the clipboard contains a link")
        }
        fn shorten(
            &mut self,
            _request: &str,
            _cancellation: &Cancellation,
        ) -> Result<(u16, Vec<u8>), Error> {
            self.error
                .map_or_else(|| Ok((200, b"https://tinyurl.com/example".to_vec())), Err)
        }
    }

    #[test]
    fn clean_url_writes_only_a_changed_address() {
        let operation = Operation::default();
        let rules = LinkRules::default();
        let mut board = Board {
            text: Some("https://example.com/?q=1&utm_source=x".into()),
            ..Board::default()
        };
        assert_eq!(
            operation.clean_url(&mut board, &rules).as_deref(),
            Ok("Clean URL Copied")
        );
        assert_eq!(board.written.as_deref(), Some("https://example.com/?q=1"));
        let keep = LinkRules {
            keep: "fbclid".into(),
            ..LinkRules::default()
        };
        for (text, rules, result) in [
            (
                Some("https://example.com/"),
                &rules,
                Ok("URL Already Clean"),
            ),
            (
                Some("https://example.com/?fbclid=1"),
                &keep,
                Ok("URL Already Clean"),
            ),
            (Some("hello"), &rules, Err(&Error::NoClipboardLink)),
            (None, &rules, Err(&Error::NoClipboardLink)),
        ] {
            let mut board = Board {
                text: text.map(Into::into),
                ..Board::default()
            };
            assert_eq!(operation.clean_url(&mut board, rules).as_deref(), result);
            assert_eq!(board.written, None);
        }
        let mut board = Board {
            text: Some("https://example.com/?fbclid=1".into()),
            broken: true,
            ..Board::default()
        };
        assert_eq!(
            operation.clean_url(&mut board, &rules),
            Err(Error::Clipboard)
        );
    }

    #[test]
    fn stopping_small_tools_releases_the_attached_resource() {
        let mut operations = Operations::default();
        let retained = std::rc::Rc::new(());
        let live = std::rc::Rc::downgrade(&retained);
        let operation = operations.start();
        operations.attach(&operation, retained);
        assert!(live.upgrade().is_some());
        operations.stop();
        assert!(operation.cancellation.is_cancelled());
        assert!(live.upgrade().is_none());
    }

    #[test]
    fn shortening_leaves_clipboard_writes_to_the_current_operation() {
        let mut operations = Operations::<()>::default();
        let mut system = Shortener::default();
        let old = operations.start();
        let result = old.shorten_link(&mut system).unwrap();
        assert!(system.copied.is_empty());
        let current = operations.start();
        assert!(
            operations
                .complete_short_link(&old, Ok(result), &mut system)
                .is_none()
        );
        assert!(system.copied.is_empty());

        let result = current.shorten_link(&mut system);
        let notice = operations
            .complete_short_link(&current, result, &mut system)
            .unwrap();
        assert_eq!(notice.text, "Short Link Copied");
        assert_eq!(system.copied, ["https://tinyurl.com/example"]);
    }

    #[test]
    fn tinyurl_network_errors_name_the_service_and_preserve_cancellation() {
        let operation = Operation::default();
        for error in [Error::Timeout, Error::Unavailable, Error::Cancelled] {
            let mut system = Shortener {
                error: Some(error),
                ..Shortener::default()
            };
            let result = operation.shorten_link(&mut system).unwrap_err();
            if error == Error::Cancelled {
                assert_eq!(result, Error::Cancelled);
            } else {
                assert!(result.to_string().contains("TinyURL"), "{result}");
            }
        }
    }

    #[test]
    fn superseded_and_cancelled_workers_do_not_post() {
        let mut operations = Operations::<()>::default();
        let old = operations.start();
        let new = operations.start();
        assert!(old.cancellation.is_cancelled());
        assert!(operations.complete(&old, Ok("stale".into())).is_none());
        assert_eq!(
            operations.complete(&new, Err(Error::Timeout)).unwrap().text,
            "The app did not respond in time."
        );
        operations.stop();
        assert!(operations.complete(&new, Ok("stale".into())).is_none());
    }
}

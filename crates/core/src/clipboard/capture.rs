// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/Service/ClipboardManager.swift and Tinycast/Platform/PasteboardFiles.swift.
// URL flavor policy from Vorssaint Utils 89d2626 (GPL-3.0-or-later).
// Sources/Vorssaint/Core/URLCleaning.swift and Sources/Vorssaint/Services/URLCleanerService.swift.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use thiserror::Error;

use super::entry::valid_text;
use super::{LinkRules, local_path};

/// Nominal interval between version checks while capture is active.
pub const HISTORY_INTERVAL: Duration = Duration::from_millis(500);
/// Timer tolerance for version checks.
pub const HISTORY_TOLERANCE: Duration = Duration::from_millis(100);
/// How long the Mac may go without keyboard or pointer input before History stops its timer.
pub const HISTORY_REST_AFTER: Duration = Duration::from_secs(30);

/// What History's timer does after a check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// Keep checking every [`HISTORY_INTERVAL`].
    Poll,
    /// Stop the timer until someone is back: the next input, a wake or a session switch.
    Rest,
}

/// Whether work other than capture still needs the timer's ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backlog {
    Clear,
    /// Text recognition or a privacy purge is still waiting for a tick.
    Pending,
}

/// Chooses History's pace from the time since the last input and the work still waiting.
///
/// Nobody copies without input, so the timer may stop once the Mac has been left alone; what
/// arrives meanwhile without input (another device, a script) is read at the next input.
#[must_use]
pub fn history_pace(since_input: Duration, backlog: Backlog) -> Pace {
    if backlog == Backlog::Clear && since_input >= HISTORY_REST_AFTER {
        Pace::Rest
    } else {
        Pace::Poll
    }
}

/// How many failed retries of a privacy purge's checkpoint may keep History's timer awake.
pub const SECRET_CHECKPOINT_RETRIES: u32 = 20;

/// The backlog a pending checkpoint leaves after `failures` failed retries. Past the limit it
/// stops holding the timer; the next poll after input still retries it.
#[must_use]
pub fn checkpoint_backlog(failures: u32) -> Backlog {
    if failures < SECRET_CHECKPOINT_RETRIES {
        Backlog::Pending
    } else {
        Backlog::Clear
    }
}

const MAX_FILES: usize = 32;
const MAX_CAPTURE_HTML: usize = 256 * 1_024;

/// The meaning of an advertised pasteboard format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    PlainText,
    FileUrl,
    FilePromise,
    Url,
    UrlTitle,
    Png,
    Tiff,
    Image,
    Media,
    Pdf,
    Rtf,
    Rtfd,
    Html,
    Internal,
    Sensitive,
    OtherDeclared,
    OtherUndeclared,
}

/// An exact native pasteboard type identifier and its classification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flavor {
    pub name: String,
    pub format: Format,
}

/// Types advertised for one item, before any potentially expensive data reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BoardItem {
    pub flavors: Vec<Flavor>,
}

/// One consistent version and its associated type list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub version: i64,
    pub items: Vec<BoardItem>,
}

impl Frame {
    /// Returns whether any item advertises a format.
    pub fn has(&self, format: Format) -> bool {
        self.items
            .iter()
            .flat_map(|item| &item.flavors)
            .any(|flavor| flavor.format == format)
    }

    /// Reads the first available value of a format in pasteboard order.
    pub fn first_text(&self, board: &impl Board, format: Format) -> Option<String> {
        self.flavors(format)
            .find_map(|(index, flavor)| board.text(index, flavor))
    }

    pub(super) fn flavors(&self, format: Format) -> impl Iterator<Item = (usize, &Flavor)> {
        self.items
            .iter()
            .enumerate()
            .flat_map(move |(index, item)| {
                item.flavors
                    .iter()
                    .filter(move |flavor| flavor.format == format)
                    .map(move |flavor| (index, flavor))
            })
    }

    /// Takes a full transient snapshot, failing if any advertised representation is unreadable.
    pub fn snapshot(&self, board: &impl Board) -> Result<Snapshot, BoardError> {
        let snapshot = self
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                item.flavors
                    .iter()
                    .map(|flavor| {
                        board
                            .data(index, flavor)
                            .map(|data| (flavor.name.clone(), data))
                            .ok_or(BoardError::Read)
                    })
                    .collect::<Result<SnapshotItem, _>>()
            })
            .collect::<Result<Snapshot, _>>()?;
        if board.version() == self.version {
            Ok(snapshot)
        } else {
            Err(BoardError::Changed)
        }
    }
}

/// Exact native representations preserved while another command borrows the clipboard.
pub type SnapshotItem = Vec<(String, Vec<u8>)>;
/// All items in their original order.
pub type Snapshot = Vec<SnapshotItem>;

/// Values which can replace the clipboard as a single operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BoardWrite {
    Text(String),
    File(PathBuf),
    Image {
        path: PathBuf,
        png: Vec<u8>,
    },
    Link {
        url: String,
        url_flavor: bool,
        title: Option<String>,
    },
    Restore(Snapshot),
}

/// How clipboard access failed.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum BoardError {
    #[error("clipboard contents changed")]
    Changed,
    #[error("clipboard contents could not be read")]
    Read,
    #[error("clipboard contents could not be written")]
    Write,
    #[error("clipboard write failed after changing the clipboard")]
    WriteChanged(i64),
}

/// An injected clipboard. Implementations serialize operations on their owning thread.
pub trait Board {
    /// Returns the version without reading any payload.
    fn version(&self) -> i64;
    /// Checks privacy markers declared on the board as a whole.
    fn privacy_marked(&self) -> bool {
        false
    }
    /// Lists advertised formats without decoding their contents.
    fn items(&self) -> Vec<BoardItem>;
    /// Reads one representation as a string.
    fn text(&self, index: usize, flavor: &Flavor) -> Option<String>;
    /// Reads one representation byte for byte.
    fn data(&self, index: usize, flavor: &Flavor) -> Option<Vec<u8>>;
    /// Flattens an advertised rich-text format to text, optionally bounding input bytes.
    fn rich_text(&self, index: usize, flavor: &Flavor, limit: Option<usize>) -> Option<String>;
    /// Writes and returns the version owned by this write, marking internal writes to omit them from history.
    fn write(&mut self, value: &BoardWrite, origin: WriteOrigin) -> Result<i64, BoardError>;
    /// Builds a replacement and checks the expected version again before clearing.
    fn replace(
        &mut self,
        version: i64,
        value: &BoardWrite,
        origin: WriteOrigin,
    ) -> Result<i64, BoardError> {
        if self.version() != version {
            return Err(BoardError::Changed);
        }
        self.write(value, origin)
    }
    /// Converts the capture's TIFF to PNG when a synchronous history drain is needed.
    fn capture_png(&self, format: Format, bytes: Vec<u8>) -> Option<Vec<u8>> {
        (format == Format::Png).then_some(bytes)
    }
    /// Reads the foreground bundle ID, if available.
    fn source(&self) -> Option<String>;
    /// Whether a filename advertises a media or PDF extension.
    fn media_filename(&self, name: &str) -> bool;
}

/// Whether the write should be visible to history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteOrigin {
    Ordinary,
    Internal,
}

impl Frame {
    /// Reads clipboard types and abandons the read if the owner changed in the meantime.
    pub fn read(board: &impl Board, version: i64) -> Result<Self, BoardError> {
        let items = board.items();
        if board.version() != version {
            return Err(BoardError::Changed);
        }
        Ok(Self { version, items })
    }
}

/// Replaces the clipboard only if it still has the expected version.
pub fn write_if_current(
    board: &mut impl Board,
    version: i64,
    value: &BoardWrite,
    origin: WriteOrigin,
) -> Result<i64, BoardError> {
    board.replace(version, value, origin)
}

/// Filesystem locations supplied by the platform for capture eligibility.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaptureEnvironment {
    pub volatile_roots: Vec<PathBuf>,
    pub containers: Option<PathBuf>,
}

/// A new copy ready for the history store or for PNG decoding off the polling thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Captured {
    Text(String),
    Files(Vec<PathBuf>),
    Image { bytes: Vec<u8>, format: Format },
}

/// A newly observed payload and its foreground attribution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copy {
    pub content: Captured,
    pub source: Option<String>,
}

/// Encoding work detached from the capture tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageCapture {
    pub bytes: Vec<u8>,
    pub format: Format,
    pub source: Option<String>,
    pub ticket: u64,
    pub copied_at: i64,
}

/// Version bookkeeping shared by polling, session changes and clipboard borrowing.
#[derive(Clone, Debug, Default)]
pub struct Capture {
    last_version: Option<i64>,
    suspended: bool,
    borrowed: bool,
    secret_prompt: bool,
    epoch: u64,
}

impl Capture {
    /// Starts a capture session at the current version, ignoring any existing payload.
    pub fn start(&mut self, board: &impl Board) {
        self.last_version = Some(board.version());
    }

    /// Stops checks and invalidates outstanding image work.
    pub fn stop(&mut self) {
        self.last_version = None;
        self.suspended = false;
        self.invalidate_images();
    }

    /// Pauses capture in an inactive GUI session while keeping its last observed version.
    pub fn suspend(&mut self) {
        self.suspended = true;
        self.invalidate_images();
    }

    /// Resumes capture and returns the version observed before suspension.
    #[must_use]
    pub fn resume(&mut self) -> Option<i64> {
        self.suspended = false;
        self.last_version
    }

    /// Acknowledges an internal write without hiding any newer clipboard change.
    pub fn acknowledge(&mut self, board: &impl Board, version: i64) {
        if self.last_version.is_some() && board.version() == version {
            self.last_version = Some(version);
        }
    }

    /// Mutes capture during a temporary board borrow; drain first via `poll`.
    pub fn begin_borrow(&mut self) {
        self.borrowed = true;
    }

    /// Resumes capture, ignoring the restore only if the caller still owns it.
    pub fn end_borrow(&mut self, board: &impl Board, restored_version: Option<i64>) {
        self.borrowed = false;
        if restored_version == Some(board.version()) && self.last_version.is_some() {
            self.last_version = restored_version;
        }
    }

    /// Invalidates pending image captures immediately.
    pub fn invalidate_images(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
    }

    /// Mutes capture and discards pending image captures before a secret prompt opens.
    pub fn open_secret_prompt(&mut self) {
        self.secret_prompt = true;
        self.epoch = self.epoch.wrapping_add(1);
    }

    /// Resumes capture at the current version, discarding changes made inside the prompt.
    pub fn close_secret_prompt(&mut self, board: &impl Board) {
        if self.last_version.is_some() {
            self.start(board);
        }
        self.secret_prompt = false;
    }

    #[cfg(feature = "storage")]
    pub(super) fn secret_prompt_is_open(&self) -> bool {
        self.secret_prompt
    }

    /// Returns a ticket that becomes stale when capture or a secret prompt interrupts work.
    pub fn image_ticket(&self) -> u64 {
        self.epoch
    }

    /// Checks an image ticket immediately before committing asynchronously decoded bytes.
    pub fn accepts_image(&self, ticket: u64) -> bool {
        self.last_version.is_some()
            && !self.suspended
            && !self.secret_prompt
            && self.epoch == ticket
    }

    /// Reads a changed, eligible clipboard and optionally rewrites a lone tracking URL.
    pub fn poll(
        &mut self,
        board: &mut impl Board,
        environment: &CaptureEnvironment,
        settings: &super::Settings,
    ) -> Option<Copy> {
        let old_version = self.last_version?;
        let clean_links = settings.switches.contains(&super::Switch::CleanCopiedLinks);
        if (!settings.history_enabled && !clean_links)
            || self.suspended
            || self.borrowed
            || self.secret_prompt
        {
            return None;
        }
        let version = board.version();
        if version == old_version {
            return None;
        }
        self.last_version = Some(version);
        if board.privacy_marked() {
            return None;
        }
        let frame = Frame::read(board, version).ok()?;
        if frame.has(Format::Internal) || frame.has(Format::Sensitive) {
            return None;
        }
        let source = board.source();
        if source
            .as_ref()
            .is_some_and(|id| settings.excluded_apps.contains(id))
        {
            return None;
        }
        if clean_links && let Some(write) = link_rewrite(&frame, board, &settings.links) {
            match write_if_current(board, frame.version, &write, WriteOrigin::Internal) {
                Ok(written) => {
                    self.last_version = Some(written);
                    if let BoardWrite::Link { url, .. } = write {
                        return (settings.history_enabled && valid_text(&url)).then_some(Copy {
                            content: Captured::Text(url),
                            source,
                        });
                    }
                }
                Err(BoardError::Write) => {}
                Err(_) => return None,
            }
        }
        if !settings.history_enabled {
            return None;
        }
        let content = payload(&frame, board, environment, source.as_deref())?;
        (board.version() == version).then_some(Copy { content, source })
    }
}

fn link_rewrite(frame: &Frame, board: &impl Board, rules: &LinkRules) -> Option<BoardWrite> {
    let [item] = frame.items.as_slice() else {
        return None;
    };
    if !item.flavors.iter().all(|flavor| {
        matches!(
            flavor.format,
            Format::PlainText | Format::Url | Format::UrlTitle | Format::OtherUndeclared
        )
    }) {
        return None;
    }
    let plain = frame.first_text(board, Format::PlainText);
    let url_flavor = frame.has(Format::Url);
    let raw = plain.or_else(|| frame.first_text(board, Format::Url))?;
    Some(BoardWrite::Link {
        url: rules.clean(&raw)?,
        url_flavor,
        title: frame.first_text(board, Format::UrlTitle),
    })
}

fn payload(
    frame: &Frame,
    board: &impl Board,
    environment: &CaptureEnvironment,
    source: Option<&str>,
) -> Option<Captured> {
    let source_container = source
        .filter(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
        })
        .and(environment.containers.as_ref().zip(source))
        .filter(|_| frame.has(Format::Png) || frame.has(Format::Tiff))
        .map(|(containers, id)| containers.join(id));
    let roots = environment
        .volatile_roots
        .iter()
        .chain(source_container.iter());
    let files: Vec<_> = frame
        .flavors(Format::FileUrl)
        .filter_map(|(index, flavor)| local_path(&board.text(index, flavor)?))
        .filter_map(|file| {
            let file = PathBuf::from(file);
            let resolved = file.canonicalize().ok()?;
            if roots
                .clone()
                .any(|root| normalized_root(&resolved).starts_with(normalized_root(root)))
            {
                return None;
            }
            Some(standard_path(&file))
        })
        .take(MAX_FILES)
        .collect();
    if !files.is_empty() {
        return Some(Captured::Files(files));
    }
    if let Some(text) = frame
        .first_text(board, Format::PlainText)
        .filter(|text| !text.trim().is_empty())
    {
        return valid_text(&text).then_some(Captured::Text(text));
    }
    if let Some((index, flavor)) = frame
        .flavors(Format::Png)
        .next()
        .or_else(|| frame.flavors(Format::Tiff).next())
        && let Some(bytes) = board.data(index, flavor)
    {
        return Some(Captured::Image {
            bytes,
            format: flavor.format,
        });
    }
    for (index, flavor) in frame.flavors(Format::Rtf) {
        if let Some(text) = board.rich_text(index, flavor, None) {
            return (valid_text(&text) && !text.trim().is_empty()).then_some(Captured::Text(text));
        }
        if board.data(index, flavor).is_some() {
            return None;
        }
    }
    let text = frame
        .flavors(Format::Html)
        .find_map(|(index, flavor)| board.rich_text(index, flavor, Some(MAX_CAPTURE_HTML)))?;
    (valid_text(&text) && !text.trim().is_empty()).then_some(Captured::Text(text))
}

fn normalized_root(path: &Path) -> PathBuf {
    path.strip_prefix("/private")
        .map_or_else(|_| path.to_owned(), |path| Path::new("/").join(path))
}

fn standard_path(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                result.pop();
            }
            other => result.push(other),
        }
    }
    result
}

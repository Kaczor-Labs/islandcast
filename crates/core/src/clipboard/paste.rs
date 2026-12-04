// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/Service/Paster.swift, Tinycast/Features/Clipboard/UI/ClipboardCoordinator.swift
// and Tinycast/Features/Clipboard/Model/PasteSequence.swift.
// Plain text rules from Vorssaint Utils 89d2626 (GPL-3.0-or-later).
// Sources/Vorssaint/Services/QuickTools/{PastePlainService,QuickToolsSupport}.swift.

#[cfg(feature = "storage")]
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use thiserror::Error;

use super::{
    Board, BoardError, BoardWrite, EntryId, Format, Frame, PasteAction, Snapshot, Switch,
    WriteOrigin, write_if_current,
};
#[cfg(feature = "storage")]
use super::{CaptureEnvironment, Content, Entry, History, HistoryError};

const FOCUS_DELAY: i64 = 80;
#[cfg(feature = "storage")]
const BACKGROUND_DELAY: u64 = 50;
const MODIFIER_POLL: i64 = 15;
const MAX_RELEASE_POLLS: u8 = 100;
const RELEASE_SETTLE: i64 = 60;
const RESTORE_DELAY: i64 = 500;
const STALE_KEYSTROKE: i64 = 1_000;

/// Reuse or file operation available for a selected history item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryAction {
    Reuse(PasteAction),
    PasteKeepingOpen,
    Reveal,
    Open,
    CopyPath,
    Drag,
}

/// A walk from the newest copy to the oldest, frozen when it begins.
pub struct PasteSequence {
    remaining: std::vec::IntoIter<EntryId>,
    version: i64,
    last_paste: i64,
}

impl PasteSequence {
    pub fn new(ids: Vec<EntryId>, version: i64, now: i64) -> Self {
        Self {
            remaining: ids.into_iter(),
            version,
            last_paste: now,
        }
    }

    pub fn continues(&self, version: i64, now: i64) -> bool {
        self.version == version && now - self.last_paste < 60_000
    }

    pub fn is_settling(&self, now: i64) -> bool {
        now - self.last_paste < 250
    }

    pub fn next_id(&mut self) -> Option<EntryId> {
        self.remaining.next()
    }

    pub fn record_paste(&mut self, version: i64, now: i64) {
        self.version = version;
        self.last_paste = now;
    }
}

/// The launcher-supplied previous application, if any.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HistoryTarget {
    App(i32),
    #[default]
    Session,
}

/// When and where the launcher should ask macOS to send Paste.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryDelivery {
    ActivateAndPaste {
        target: HistoryTarget,
        delay: Duration,
    },
    PasteWithoutActivation {
        pid: i32,
        delay: Duration,
    },
}

/// The result of performing the clipboard part of a history action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryEffect {
    Close,
    KeepOpen,
    Edited(EntryId),
    Paste(HistoryDelivery),
    Reveal(PathBuf),
    Open(PathBuf),
    Drag(DragPayload),
    Unavailable,
    MissingFile,
    MissingImage,
    Clipboard(BoardError),
}

/// Native drag formats, including both the parsed URL and original text for a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DragPayload {
    Text(String),
    File(PathBuf),
    Link { url: String, text: String },
}

#[cfg(feature = "storage")]
impl History {
    /// Writes and promotes a selected entry or returns the platform action for it.
    pub fn run(
        &mut self,
        id: EntryId,
        action: HistoryAction,
        target: HistoryTarget,
        clipboard: (&mut impl Board, &CaptureEnvironment),
        now: i64,
    ) -> Result<HistoryEffect, HistoryError> {
        let Some(entry) = self.entry(id)? else {
            return Ok(HistoryEffect::Unavailable);
        };
        let (board, environment) = clipboard;
        match action {
            HistoryAction::Reveal | HistoryAction::Open => {
                return Ok(path_action(entry.content, action));
            }
            HistoryAction::Drag => return Ok(drag(&entry)),
            _ => {}
        }
        let plain = matches!(
            action,
            HistoryAction::Reuse(PasteAction::PlainText) | HistoryAction::CopyPath
        );
        let write = match payload(entry.content, plain, action == HistoryAction::CopyPath) {
            Ok(write) => write,
            Err(effect) => return Ok(effect),
        };
        self.prepare_write(board, environment, now)?;
        let origin = if action == HistoryAction::CopyPath {
            WriteOrigin::Ordinary
        } else {
            WriteOrigin::Internal
        };
        if let Err(error) = board.write(&write, origin) {
            return Ok(HistoryEffect::Clipboard(error));
        }
        if matches!(action, HistoryAction::Reuse(_)) {
            self.promote(id, now)?;
        }
        Ok(match action {
            HistoryAction::Reuse(PasteAction::Paste | PasteAction::PlainText) => {
                HistoryEffect::Paste(HistoryDelivery::ActivateAndPaste {
                    target,
                    delay: Duration::from_millis(80),
                })
            }
            HistoryAction::PasteKeepingOpen => match target {
                HistoryTarget::App(pid) => {
                    HistoryEffect::Paste(HistoryDelivery::PasteWithoutActivation {
                        pid,
                        delay: Duration::from_millis(BACKGROUND_DELAY),
                    })
                }
                HistoryTarget::Session => HistoryEffect::KeepOpen,
            },
            _ => HistoryEffect::Close,
        })
    }

    /// Drains the current copy before a command or selection read changes the clipboard.
    pub fn prepare_write(
        &mut self,
        board: &mut impl Board,
        environment: &CaptureEnvironment,
        now: i64,
    ) -> Result<(), HistoryError> {
        if let Some(mut image) = self.poll(board, environment, now)? {
            if let Some(enqueue) = self.defer_image {
                enqueue(image);
            } else if let Some(png) =
                board.capture_png(image.format, std::mem::take(&mut image.bytes))
            {
                self.finish_image(image, png, now)?;
            }
        }
        Ok(())
    }

    /// Saves an edit and copies it, promoting the retained row or letting a vanished row be recaptured.
    pub fn edit_and_copy(
        &mut self,
        id: EntryId,
        text: &str,
        clipboard: (&mut impl Board, &CaptureEnvironment),
        now: i64,
    ) -> Result<HistoryEffect, HistoryError> {
        if text.is_empty() {
            return Ok(HistoryEffect::KeepOpen);
        }
        if !super::entry::valid_text(text) {
            return Err(HistoryError::TooLong(super::MAX_TEXT_LENGTH));
        }
        let (board, environment) = clipboard;
        self.prepare_write(board, environment, now)?;
        let edited = self.edit(id, text)?;
        let origin = if edited.is_some() {
            WriteOrigin::Internal
        } else {
            WriteOrigin::Ordinary
        };
        if let Err(error) = board.write(&BoardWrite::Text(text.to_owned()), origin) {
            return Ok(HistoryEffect::Clipboard(error));
        }
        if edited.is_some() {
            self.promote(id, now)?;
            Ok(HistoryEffect::Edited(id))
        } else {
            Ok(HistoryEffect::KeepOpen)
        }
    }
}

#[cfg(feature = "storage")]
fn path_action(content: Content, action: HistoryAction) -> HistoryEffect {
    match content {
        Content::File(path) if path.exists() => {
            if action == HistoryAction::Open {
                HistoryEffect::Open(path)
            } else {
                HistoryEffect::Reveal(path)
            }
        }
        Content::File(_) => HistoryEffect::MissingFile,
        Content::Image(_) if action == HistoryAction::Open => HistoryEffect::Unavailable,
        Content::Image(path) if path.is_file() => HistoryEffect::Reveal(path),
        Content::Image(_) => HistoryEffect::MissingImage,
        Content::Text(_) => HistoryEffect::Unavailable,
    }
}

#[cfg(feature = "storage")]
fn drag(entry: &Entry) -> HistoryEffect {
    match &entry.content {
        Content::Text(text) => HistoryEffect::Drag(entry.link().map_or_else(
            || DragPayload::Text(text.clone()),
            |url| DragPayload::Link {
                url,
                text: text.clone(),
            },
        )),
        Content::File(path) if path.exists() => {
            HistoryEffect::Drag(DragPayload::File(path.clone()))
        }
        Content::Image(path) if path.is_file() => {
            HistoryEffect::Drag(DragPayload::File(path.clone()))
        }
        Content::File(_) => HistoryEffect::MissingFile,
        Content::Image(_) => HistoryEffect::MissingImage,
    }
}

#[cfg(feature = "storage")]
fn payload(content: Content, plain: bool, file_only: bool) -> Result<BoardWrite, HistoryEffect> {
    match content {
        Content::Text(text) if !file_only => Ok(BoardWrite::Text(text)),
        Content::File(path) if plain => Ok(BoardWrite::Text(path.to_string_lossy().into())),
        Content::File(path) if path.exists() => Ok(BoardWrite::File(path)),
        Content::File(_) => Err(HistoryEffect::MissingFile),
        Content::Image(path) if !plain => {
            let png = fs::read(&path).map_err(|_| HistoryEffect::MissingImage)?;
            Ok(BoardWrite::Image { path, png })
        }
        _ => Err(HistoryEffect::Unavailable),
    }
}

/// Whether an enabled native match-style paste menu item accepted the action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativePaste {
    Unavailable,
    Pressed,
    TimedOut,
}

/// The system operations used by the plain-text paste state machine.
pub trait PlainPasteHost {
    type Clipboard: Board;

    /// Borrows the active clipboard.
    fn board(&mut self) -> &mut Self::Clipboard;
    /// Refreshes the grant before issuing a paste.
    fn accessibility(&mut self) -> bool;
    /// Drains pending history before changing the board.
    fn prepare_write(&mut self);
    /// Synchronizes history if the write still owns the board.
    fn did_write(&mut self, version: i64);
    /// Tries the enabled Command-Shift-Option-V menu item outside Finder.
    fn native_paste(&mut self) -> NativePaste;
    /// Returns whether any relevant keyboard modifier is held.
    fn modifiers_held(&self) -> bool;
    /// Posts a plain native paste keystroke.
    fn post_paste(&mut self);
}

/// Why a plain-text paste did not proceed.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum PlainPasteError {
    #[error("paste plain text is off")]
    Disabled,
    #[error("allow accessibility access to paste")]
    Accessibility,
    #[error("could not read the clipboard, so nothing was pasted")]
    Clipboard,
}

/// Immediate or final outcome of a plain-text paste request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlainPasteResult {
    Native,
    Posted,
    Restored,
    Superseded,
    Refused(PlainPasteError),
}

/// A wake-up in monotonic milliseconds or a completed plain-text paste step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlainPasteEffect {
    Idle,
    At(i64),
    Complete(PlainPasteResult),
}

/// Timed clipboard borrowing, modifier release and restoration for Paste Plain Text.
#[derive(Debug, Default)]
pub struct PlainPaste {
    step: Option<Step>,
    pending: Option<(Snapshot, i64)>,
}

#[derive(Debug)]
struct Step {
    started: i64,
    at: i64,
    phase: Phase,
}

#[derive(Debug)]
enum Phase {
    Begin,
    Focus { version: i64, text: Option<String> },
    Release { version: i64, polls: u8 },
    Post { version: i64 },
    Restore,
}

impl PlainPaste {
    /// Runs the command, deferring until a previous receiver has finished reading its temporary text.
    pub fn run(
        &mut self,
        settings: &super::Settings,
        host: &mut impl PlainPasteHost,
        now: i64,
    ) -> PlainPasteEffect {
        if !settings.switches.contains(&Switch::PastePlainText) {
            return PlainPasteEffect::Complete(PlainPasteResult::Refused(
                PlainPasteError::Disabled,
            ));
        }
        if !host.accessibility() {
            return PlainPasteEffect::Complete(PlainPasteResult::Refused(
                PlainPasteError::Accessibility,
            ));
        }
        if let Some(step) = &mut self.step
            && matches!(step.phase, Phase::Restore | Phase::Begin)
            && now < step.at
        {
            step.phase = Phase::Begin;
            return PlainPasteEffect::At(step.at);
        }
        self.begin(host, now)
    }

    /// Cancels pending delivery and restores the original board only if the temporary write still owns it.
    pub fn stop(&mut self, host: &mut impl PlainPasteHost) {
        self.step = None;
        self.restore(host);
    }

    /// Advances one scheduled step using the caller's monotonic clock. Switched off since the
    /// run, it pastes nothing more and gives a lent board back.
    pub fn advance(
        &mut self,
        settings: &super::Settings,
        host: &mut impl PlainPasteHost,
        now: i64,
    ) -> PlainPasteEffect {
        if !settings.switches.contains(&Switch::PastePlainText) {
            self.stop(host);
            return PlainPasteEffect::Idle;
        }
        let Some(step) = self.step.take() else {
            return PlainPasteEffect::Idle;
        };
        if now < step.at {
            let at = step.at;
            self.step = Some(step);
            return PlainPasteEffect::At(at);
        }
        if !matches!(step.phase, Phase::Restore | Phase::Begin)
            && now.saturating_sub(step.started) >= STALE_KEYSTROKE
        {
            self.restore(host);
            return PlainPasteEffect::Complete(PlainPasteResult::Superseded);
        }
        match step.phase {
            Phase::Begin => self.begin(host, now),
            Phase::Focus { version, text } => self.deliver(host, version, text, now),
            Phase::Release { version, polls } => self.release(host, version, polls, now),
            Phase::Post { version } => {
                if host.board().version() != version {
                    self.restore(host);
                    return PlainPasteEffect::Complete(PlainPasteResult::Superseded);
                }
                host.post_paste();
                if self.pending.is_some() {
                    self.schedule(Phase::Restore, now, RESTORE_DELAY)
                } else {
                    PlainPasteEffect::Complete(PlainPasteResult::Posted)
                }
            }
            Phase::Restore => {
                self.restore(host);
                PlainPasteEffect::Complete(PlainPasteResult::Restored)
            }
        }
    }

    fn begin(&mut self, host: &mut impl PlainPasteHost, now: i64) -> PlainPasteEffect {
        self.step = None;
        self.restore(host);
        let board = host.board();
        let version = board.version();
        let Ok(frame) = Frame::read(board, version) else {
            return PlainPasteEffect::Complete(PlainPasteResult::Superseded);
        };
        let text = plain_text(&frame, board);
        self.schedule(Phase::Focus { version, text }, now, FOCUS_DELAY)
    }

    fn deliver(
        &mut self,
        host: &mut impl PlainPasteHost,
        version: i64,
        text: Option<String>,
        now: i64,
    ) -> PlainPasteEffect {
        if host.board().version() != version {
            return PlainPasteEffect::Complete(PlainPasteResult::Superseded);
        }
        let Some(text) = text else {
            return self.release(host, version, 0, now);
        };
        if !matches!(host.native_paste(), NativePaste::Unavailable) {
            return PlainPasteEffect::Complete(PlainPasteResult::Native);
        }
        host.prepare_write();
        let board = host.board();
        let snapshot = Frame::read(board, version).and_then(|frame| {
            if frame.items.is_empty() {
                Err(BoardError::Read)
            } else {
                frame.snapshot(board)
            }
        });
        let Ok(snapshot) = snapshot else {
            return PlainPasteEffect::Complete(PlainPasteResult::Refused(
                PlainPasteError::Clipboard,
            ));
        };
        match write_if_current(
            board,
            version,
            &BoardWrite::Text(text),
            WriteOrigin::Internal,
        ) {
            Ok(lent) => {
                self.pending = Some((snapshot, lent));
                host.did_write(lent);
                self.release(host, lent, 0, now)
            }
            Err(error) => {
                if let BoardError::WriteChanged(lent) = error {
                    self.pending = Some((snapshot, lent));
                    self.restore(host);
                }
                PlainPasteEffect::Complete(PlainPasteResult::Refused(PlainPasteError::Clipboard))
            }
        }
    }

    fn release(
        &mut self,
        host: &impl PlainPasteHost,
        version: i64,
        polls: u8,
        now: i64,
    ) -> PlainPasteEffect {
        if polls < MAX_RELEASE_POLLS && host.modifiers_held() {
            self.schedule(
                Phase::Release {
                    version,
                    polls: polls + 1,
                },
                now,
                MODIFIER_POLL,
            )
        } else {
            self.schedule(Phase::Post { version }, now, RELEASE_SETTLE)
        }
    }

    fn schedule(&mut self, phase: Phase, now: i64, delay: i64) -> PlainPasteEffect {
        let at = now.saturating_add(delay);
        self.step = Some(Step {
            started: now,
            at,
            phase,
        });
        PlainPasteEffect::At(at)
    }

    fn restore(&mut self, host: &mut impl PlainPasteHost) {
        let Some((items, mut version)) = self.pending.take() else {
            return;
        };
        let write = BoardWrite::Restore(items);
        for _ in 0..2 {
            match write_if_current(host.board(), version, &write, WriteOrigin::Ordinary) {
                Ok(restored) => {
                    host.did_write(restored);
                    break;
                }
                Err(BoardError::Changed) => break,
                Err(BoardError::WriteChanged(changed)) => {
                    version = changed;
                }
                Err(_) => {}
            }
        }
    }
}

fn plain_text(frame: &Frame, board: &impl Board) -> Option<String> {
    if frame.has(Format::FileUrl) || frame.has(Format::FilePromise) {
        return None;
    }
    let plain = frame.first_text(board, Format::PlainText);
    if [
        Format::Png,
        Format::Tiff,
        Format::Image,
        Format::Media,
        Format::Pdf,
    ]
    .iter()
    .any(|format| frame.has(*format))
    {
        let text = plain?;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        let rich = frame.has(Format::Rtf) || frame.has(Format::Rtfd);
        return (rich || !incidental_media_text(trimmed, board)).then_some(text);
    }
    plain
        .or_else(|| {
            [Format::Rtf, Format::Rtfd, Format::Html]
                .into_iter()
                .find_map(|format| {
                    frame
                        .flavors(format)
                        .find_map(|(index, flavor)| board.rich_text(index, flavor, None))
                })
        })
        .filter(|text| !text.is_empty())
}

fn incidental_media_text(text: &str, board: &impl Board) -> bool {
    if text.chars().any(char::is_whitespace) {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    lower.starts_with("data:")
        || lower.starts_with("blob:")
        || text.contains("://") && url::Url::parse(text).is_ok()
        || board.media_filename(text)
}

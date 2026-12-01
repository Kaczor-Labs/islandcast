// Ported from Tinycast, Tinycast/Features/TextInjection/Service/TextInjector.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::{cell::Cell, time::Duration};

use islandcast_core::text_items::{
    placeholders::Expansion,
    snippets::{DeliveryError, DeliveryStep, Editor, Insertion, try_native_delivery},
};
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardTypeString};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID,
};
use objc2_foundation::{NSArray, NSData, NSString};
use unicode_segmentation::UnicodeSegmentation as _;

use super::{TextTarget, keyword::SYNTHETIC_EVENT_TAG};

const GROUP: Duration = Duration::from_millis(8);
const AFTER_DELETE: Duration = Duration::from_millis(40);
const POLL: Duration = Duration::from_millis(25);

thread_local! {
    static TRANSFERRING: Cell<bool> = const { Cell::new(false) };
    static CLIPBOARD_OBSERVER: Cell<Option<fn(ClipboardTransfer)>> = const { Cell::new(None) };
}

/// Changes made to the pasteboard while reading selection or delivering a snippet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClipboardTransfer {
    Prepare,
    Begin,
    End(Option<i64>),
}

/// Registers the main-thread clipboard history owner's clipboard transfer callback.
pub fn on_clipboard_transfer(callback: fn(ClipboardTransfer)) {
    CLIPBOARD_OBSERVER.set(Some(callback));
}

struct Exclusive;

impl Exclusive {
    fn enter() -> Result<Self, DeliveryError> {
        if TRANSFERRING.with(|busy| busy.replace(true)) {
            Err(DeliveryError::Refused)
        } else {
            Ok(Self)
        }
    }
}

impl Drop for Exclusive {
    fn drop(&mut self) {
        TRANSFERRING.with(|busy| busy.set(false));
    }
}

impl TextTarget {
    /// Read Accessibility selection, then borrow the clipboard for a targeted copy if needed.
    ///
    /// The caller yields focus before invoking this method and supplies an async timer.
    /// Returning false from the timer cancels the operation.
    pub async fn selection_with_copy(
        &self,
        mut wait: impl AsyncFnMut(Duration) -> bool,
    ) -> Result<Option<String>, DeliveryError> {
        let _exclusive = Exclusive::enter()?;
        capture_selection(self, &mut wait).await
    }

    /// Deliver through Accessibility, then fall back to targeted typing or a temporary paste.
    ///
    /// On automatic expansion, `current` must check the captured keyword generation.
    /// The timer runs on the main thread and returns false when cancelled.
    pub async fn deliver(
        &self,
        expansion: &Expansion,
        insertion: Insertion<'_>,
        current: impl Fn() -> bool,
        mut wait: impl AsyncFnMut(Duration) -> bool,
    ) -> Result<(), DeliveryError> {
        let _exclusive = Exclusive::enter()?;
        deliver_to(self, expansion, insertion, &current, &mut wait).await
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Key {
    Delete,
    Copy,
    Paste,
    Left,
    Unicode(Vec<u16>),
}

trait Platform: Editor {
    type Events;
    type Board;

    fn select(&self) -> Result<Option<String>, DeliveryError>;
    fn activate_target(&self) -> Result<(), DeliveryError>;
    fn frontmost(&self) -> bool;
    fn check(&self) -> Result<(), DeliveryError>;
    fn prepare(&self, key: Key) -> Result<Self::Events, DeliveryError>;
    fn post(&self, events: &Self::Events);
    fn change_count(&self) -> isize;
    fn snapshot(&self) -> Option<(isize, Self::Board)>;
    fn copied_text(&self, change_count: isize) -> Option<String>;
    // A failed write can still own the cleared clipboard and need a restore.
    fn lend(&self, text: &str, count: isize) -> Result<isize, Option<isize>>;
    fn restore(&self, expected: isize, original: &Self::Board) -> Option<isize>;
    fn clipboard_transfer(&self, event: ClipboardTransfer);
}

async fn activate(
    target: &impl Platform,
    wait: &mut impl AsyncFnMut(Duration) -> bool,
) -> Result<(), DeliveryError> {
    target.activate_target()?;
    for _ in 0..50 {
        if target.frontmost() {
            return target.check();
        }
        nap(wait, Duration::from_millis(20)).await?;
    }
    Err(DeliveryError::Changed)
}

async fn capture_selection(
    target: &impl Platform,
    wait: &mut impl AsyncFnMut(Duration) -> bool,
) -> Result<Option<String>, DeliveryError> {
    if let Some(selected) = target.select()? {
        return Ok(Some(selected));
    }
    activate(target, wait).await?;
    target.clipboard_transfer(ClipboardTransfer::Prepare);
    let Some((count, original)) = target.snapshot() else {
        return Ok(None);
    };
    let copy = target.prepare(Key::Copy)?;
    target.check()?;
    let mut restore = Restore::begin(target, original);
    target.post(&copy);
    for _ in 0..40 {
        nap(wait, POLL).await?;
        target.check()?;
        let changed = target.change_count();
        if changed != count {
            restore.owned = Some(changed);
            return Ok(target.copied_text(changed).filter(|text| !text.is_empty()));
        }
    }
    Ok(None)
}

async fn deliver_to(
    target: &impl Platform,
    expansion: &Expansion,
    insertion: Insertion<'_>,
    current: &impl Fn() -> bool,
    wait: &mut impl AsyncFnMut(Duration) -> bool,
) -> Result<(), DeliveryError> {
    if !current() {
        return Err(DeliveryError::Changed);
    }
    if insertion == Insertion::Explicit {
        activate(target, wait).await?;
    }
    for check in 0..8 {
        allowed(target, current)?;
        match try_native_delivery(target, expansion, insertion) {
            Ok(DeliveryStep::Inserted) => return Ok(()),
            Ok(DeliveryStep::Wait(delay)) if check < 7 => nap(wait, delay).await?,
            Ok(DeliveryStep::Wait(_)) | Err(DeliveryError::Refused) => break,
            Err(error) => return Err(error),
        }
    }

    let text = &expansion.text;
    let length = text.graphemes(true).count();
    let deletions = match insertion {
        Insertion::Keyword(typed) => typed.graphemes(true).count(),
        Insertion::Explicit => 0,
    };
    let deletion = target.prepare(Key::Delete)?;
    let left = target.prepare(Key::Left)?;
    let lease = if length <= 100 && !text.contains(['\n', '\r']) {
        None
    } else {
        allowed(target, current)?;
        target.clipboard_transfer(ClipboardTransfer::Prepare);
        target.snapshot().and_then(|(count, original)| {
            let mut restore = Restore::begin(target, original);
            match target.lend(text, count) {
                Ok(version) => {
                    restore.owned = Some(version);
                    Some(restore)
                }
                Err(version) => {
                    restore.owned = version;
                    None
                }
            }
        })
    };
    if let Some(lease) = lease {
        let paste = target.prepare(Key::Paste)?;
        nap(wait, Duration::from_millis(80)).await?;
        let permitted = || current() && lease.owned();
        delete(target, &deletion, deletions, &permitted, wait).await?;
        allowed(target, &permitted)?;
        let before = target.read().ok();
        allowed(target, &permitted)?;
        target.post(&paste);
        let mut readable = false;
        let mut confirmed = false;
        for attempt in 0..80 {
            allowed(target, &permitted)?;
            if let Some(before) = &before
                && let Ok(after) = target.read()
            {
                readable = true;
                if before != &after {
                    confirmed = true;
                    break;
                }
            }
            if attempt >= 15 && !readable {
                confirmed = true;
                break;
            }
            nap(wait, POLL).await?;
        }
        if !confirmed {
            return Err(DeliveryError::Unverified);
        }
    } else {
        let groups = unicode_chunks(text)
            .into_iter()
            .map(|chunk| target.prepare(Key::Unicode(chunk)))
            .collect::<Result<Vec<_>, _>>()?;
        delete(target, &deletion, deletions, current, wait).await?;
        post_groups(target, groups.iter(), current, wait).await?;
        nap(wait, Duration::from_millis(100)).await?;
    }
    let left_count = expansion
        .cursor
        .map_or(0, |cursor| length.saturating_sub(cursor));
    post_groups(
        target,
        std::iter::repeat_n(&left, left_count),
        current,
        wait,
    )
    .await
}

async fn delete<P: Platform>(
    target: &P,
    key: &P::Events,
    count: usize,
    current: &impl Fn() -> bool,
    wait: &mut impl AsyncFnMut(Duration) -> bool,
) -> Result<(), DeliveryError> {
    post_groups(target, std::iter::repeat_n(key, count), current, wait).await?;
    if count > 0 {
        nap(wait, AFTER_DELETE).await?;
    }
    Ok(())
}

async fn post_groups<'a, P: Platform>(
    target: &P,
    events: impl Iterator<Item = &'a P::Events>,
    current: &impl Fn() -> bool,
    wait: &mut impl AsyncFnMut(Duration) -> bool,
) -> Result<(), DeliveryError>
where
    P::Events: 'a,
{
    let mut groups = events.peekable();
    while let Some(group) = groups.next() {
        allowed(target, current)?;
        target.post(group);
        if groups.peek().is_some() {
            nap(wait, GROUP).await?;
        }
    }
    Ok(())
}

fn allowed(target: &impl Platform, current: &impl Fn() -> bool) -> Result<(), DeliveryError> {
    if current() {
        target.check()
    } else {
        Err(DeliveryError::Changed)
    }
}

async fn nap(
    wait: &mut impl AsyncFnMut(Duration) -> bool,
    duration: Duration,
) -> Result<(), DeliveryError> {
    if wait(duration).await {
        Ok(())
    } else {
        Err(DeliveryError::Changed)
    }
}

struct Restore<'a, P: Platform> {
    target: &'a P,
    original: P::Board,
    owned: Option<isize>,
}

impl<'a, P: Platform> Restore<'a, P> {
    fn begin(target: &'a P, original: P::Board) -> Self {
        target.clipboard_transfer(ClipboardTransfer::Begin);
        Self {
            target,
            original,
            owned: None,
        }
    }

    fn owned(&self) -> bool {
        Some(self.target.change_count()) == self.owned
    }
}

impl<P: Platform> Drop for Restore<'_, P> {
    fn drop(&mut self) {
        let restored = self
            .owned
            .and_then(|version| self.target.restore(version, &self.original));
        self.target.clipboard_transfer(ClipboardTransfer::End(
            restored.map(|version| version as i64),
        ));
    }
}

fn unicode_chunks(text: &str) -> Vec<Vec<u16>> {
    let mut chunks = Vec::new();
    let mut chunk = Vec::new();
    for ch in text.chars() {
        let mut units = [0; 2];
        let units = ch.encode_utf16(&mut units);
        if chunk.len() + units.len() > 4 {
            chunks.push(std::mem::take(&mut chunk));
        }
        chunk.extend_from_slice(units);
    }
    if !chunk.is_empty() {
        chunks.push(chunk);
    }
    chunks
}

type Items = Vec<Retained<NSPasteboardItem>>;

impl Platform for TextTarget {
    type Events = [CFRetained<CGEvent>; 2];
    type Board = Items;

    fn select(&self) -> Result<Option<String>, DeliveryError> {
        self.selection()
    }
    fn activate_target(&self) -> Result<(), DeliveryError> {
        self.activate()
    }
    fn frontmost(&self) -> bool {
        super::accessibility::frontmost_pid() == Some(self.pid())
    }
    fn check(&self) -> Result<(), DeliveryError> {
        self.check_frontmost()
    }

    fn prepare(&self, key: Key) -> Result<Self::Events, DeliveryError> {
        let (code, flags) = match &key {
            Key::Delete => (51, CGEventFlags::empty()),
            Key::Copy => (8, CGEventFlags::MaskCommand),
            Key::Paste => (9, CGEventFlags::MaskCommand),
            Key::Left => (123, CGEventFlags::empty()),
            Key::Unicode(_) => (0, CGEventFlags::empty()),
        };
        let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState);
        let event = |down| {
            let event = CGEvent::new_keyboard_event(source.as_deref(), code, down)
                .ok_or(DeliveryError::Refused)?;
            CGEvent::set_flags(Some(&event), flags);
            CGEvent::set_integer_value_field(
                Some(&event),
                CGEventField::EventSourceUserData,
                SYNTHETIC_EVENT_TAG,
            );
            if let Key::Unicode(units) = &key {
                // SAFETY: the live slice has exactly the advertised number of UTF-16 units.
                unsafe {
                    CGEvent::keyboard_set_unicode_string(
                        Some(&event),
                        units.len() as _,
                        units.as_ptr(),
                    )
                };
            }
            Ok(event)
        };
        Ok([event(true)?, event(false)?])
    }

    fn post(&self, events: &Self::Events) {
        for event in events {
            CGEvent::post_to_pid(self.pid(), Some(event));
        }
    }

    fn change_count(&self) -> isize {
        NSPasteboard::generalPasteboard().changeCount()
    }

    fn snapshot(&self) -> Option<(isize, Self::Board)> {
        let board = NSPasteboard::generalPasteboard();
        let count = board.changeCount();
        let mut items = Vec::new();
        if let Some(source) = board.pasteboardItems() {
            for source in source.iter() {
                let item = NSPasteboardItem::new();
                for kind in source.types().iter() {
                    let data = source.dataForType(&kind)?;
                    if !item.setData_forType(&data, &kind) {
                        return None;
                    }
                }
                items.push(item);
            }
        }
        (board.changeCount() == count).then_some((count, items))
    }

    fn copied_text(&self, count: isize) -> Option<String> {
        let board = NSPasteboard::generalPasteboard();
        let item = board.pasteboardItems()?.firstObject()?;
        // SAFETY: this is AppKit's immutable plain-text type identifier.
        let text = item
            .stringForType(unsafe { NSPasteboardTypeString })?
            .to_string();
        (board.changeCount() == count).then_some(text)
    }

    fn lend(&self, text: &str, count: isize) -> Result<isize, Option<isize>> {
        let board = NSPasteboard::generalPasteboard();
        let item = NSPasteboardItem::new();
        // SAFETY: this is AppKit's immutable plain-text type identifier.
        let kind = unsafe { NSPasteboardTypeString };
        if !item.setString_forType(&NSString::from_str(text), kind)
            || !item.setData_forType(
                &NSData::new(),
                &NSString::from_str("com.islandcast.clipboard.internal"),
            )
            || board.changeCount() != count
        {
            return Err(None);
        }
        let cleared = board.clearContents();
        if write_items(&board, &[item]) {
            Ok(board.changeCount())
        } else {
            Err(Some(cleared))
        }
    }

    fn restore(&self, expected: isize, original: &Items) -> Option<isize> {
        let board = NSPasteboard::generalPasteboard();
        if board.changeCount() != expected {
            return None;
        }
        board.clearContents();
        write_items(&board, original).then(|| board.changeCount())
    }

    fn clipboard_transfer(&self, event: ClipboardTransfer) {
        if let Some(callback) = CLIPBOARD_OBSERVER.get() {
            callback(event);
        }
    }
}

fn write_items(board: &NSPasteboard, items: &[Retained<NSPasteboardItem>]) -> bool {
    if items.is_empty() {
        return true;
    }
    let objects: Vec<_> = items
        .iter()
        .map(|item| ProtocolObject::from_ref(&**item))
        .collect();
    board.writeObjects(&NSArray::from_slice(&objects))
}

#[cfg(test)]
mod tests {
    // Ported from Tinycast, Tests/SnippetsTests.swift, public revision listed above.
    use std::{
        cell::RefCell,
        future::Future,
        task::{Context, Poll, Waker},
    };

    use islandcast_core::text_items::snippets::{Field, Replacement};

    use super::*;

    struct Fake {
        state: RefCell<Result<Field, DeliveryError>>,
        permitted: Cell<bool>,
        snapshot_available: bool,
        count: Cell<isize>,
        text: RefCell<String>,
        selection: Option<String>,
        posts: RefCell<Vec<Key>>,
        transfers: RefCell<Vec<ClipboardTransfer>>,
    }

    impl Default for Fake {
        fn default() -> Self {
            Self {
                state: RefCell::new(Err(DeliveryError::Refused)),
                permitted: Cell::new(true),
                snapshot_available: true,
                count: Cell::new(0),
                text: RefCell::new("original clipboard".into()),
                selection: None,
                posts: RefCell::default(),
                transfers: RefCell::default(),
            }
        }
    }

    impl Fake {
        fn change(&self, text: &str) {
            self.text.replace(text.into());
            self.count.set(self.count.get() + 1);
        }
    }

    impl Editor for Fake {
        fn read(&self) -> Result<Field, DeliveryError> {
            self.state.borrow().clone()
        }
        fn replace(&self, replacement: &Replacement) -> Result<(), DeliveryError> {
            *self.state.borrow_mut() = Ok(replacement.after.clone());
            Ok(())
        }
    }

    impl Platform for Fake {
        type Events = Key;
        type Board = String;

        fn select(&self) -> Result<Option<String>, DeliveryError> {
            Ok(self.selection.clone())
        }
        fn activate_target(&self) -> Result<(), DeliveryError> {
            self.check()
        }
        fn frontmost(&self) -> bool {
            self.permitted.get()
        }
        fn check(&self) -> Result<(), DeliveryError> {
            if self.permitted.get() {
                Ok(())
            } else {
                Err(DeliveryError::Changed)
            }
        }
        fn prepare(&self, key: Key) -> Result<Key, DeliveryError> {
            Ok(key)
        }
        fn post(&self, events: &Key) {
            self.posts.borrow_mut().push(events.clone());
        }
        fn change_count(&self) -> isize {
            self.count.get()
        }
        fn snapshot(&self) -> Option<(isize, String)> {
            self.snapshot_available
                .then(|| (self.count.get(), self.text.borrow().clone()))
        }
        fn copied_text(&self, count: isize) -> Option<String> {
            (self.count.get() == count).then(|| self.text.borrow().clone())
        }
        fn lend(&self, text: &str, _: isize) -> Result<isize, Option<isize>> {
            self.change(text);
            Ok(self.count.get())
        }
        fn restore(&self, count: isize, original: &String) -> Option<isize> {
            if self.count.get() != count {
                return None;
            }
            self.change(original);
            Some(self.count.get())
        }
        fn clipboard_transfer(&self, event: ClipboardTransfer) {
            self.transfers.borrow_mut().push(event);
        }
    }

    fn complete<F: Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        match future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("a fake timer must finish without waiting"),
        }
    }

    fn expansion(text: &str) -> Expansion {
        Expansion {
            text: text.into(),
            cursor: None,
        }
    }

    #[test]
    fn native_selection_precedes_copy_and_unchanged_board_is_not_selection() {
        let direct = Fake {
            selection: Some("selected".into()),
            ..Fake::default()
        };
        assert_eq!(
            complete(capture_selection(&direct, &mut async |_| panic!(
                "unexpected timer"
            ))),
            Ok(Some("selected".into()))
        );
        assert!(direct.posts.borrow().is_empty());

        let fake = Fake::default();
        let polls = Cell::new(0);
        assert_eq!(
            complete(capture_selection(&fake, &mut async |delay| {
                assert_eq!(delay, POLL);
                polls.set(polls.get() + 1);
                true
            })),
            Ok(None)
        );
        assert_eq!(polls.get(), 40);
        assert_eq!(*fake.posts.borrow(), [Key::Copy]);
        assert_eq!(*fake.text.borrow(), "original clipboard");
    }

    #[test]
    fn changed_count_returns_selection_and_restores_board() {
        let fake = Fake::default();
        assert_eq!(
            complete(capture_selection(&fake, &mut async |_| {
                assert_eq!(
                    *fake.transfers.borrow(),
                    [ClipboardTransfer::Prepare, ClipboardTransfer::Begin]
                );
                fake.change("selected");
                true
            })),
            Ok(Some("selected".into()))
        );
        assert_eq!(
            *fake.transfers.borrow(),
            [
                ClipboardTransfer::Prepare,
                ClipboardTransfer::Begin,
                ClipboardTransfer::End(Some(2))
            ]
        );
        assert_eq!(*fake.text.borrow(), "original clipboard");
    }

    #[test]
    fn unicode_events_keep_surrogates_together_and_wait_between_groups() {
        let fake = Fake::default();
        let delays = RefCell::new(Vec::new());
        assert_eq!(
            complete(deliver_to(
                &fake,
                &expansion("abc😀d"),
                Insertion::Keyword("zz"),
                &|| true,
                &mut async |delay| {
                    delays.borrow_mut().push(delay);
                    true
                }
            )),
            Ok(())
        );
        assert_eq!(
            *fake.posts.borrow(),
            [
                Key::Delete,
                Key::Delete,
                Key::Unicode(vec![97, 98, 99]),
                Key::Unicode("😀d".encode_utf16().collect())
            ]
        );
        assert_eq!(
            *delays.borrow(),
            [GROUP, AFTER_DELETE, GROUP, Duration::from_millis(100)]
        );
    }

    #[test]
    fn mismatched_keyword_stops_before_events_and_native_write_precedes_fallback() {
        let fake = Fake::default();
        *fake.state.borrow_mut() = Ok(Field {
            text: "other".into(),
            selected: 5..5,
        });
        let run = |keyword| {
            complete(deliver_to(
                &fake,
                &expansion("new"),
                Insertion::Keyword(keyword),
                &|| true,
                &mut async |_| panic!("unexpected delay"),
            ))
        };
        assert_eq!(run("bad"), Err(DeliveryError::Changed));
        assert_eq!(run("her"), Ok(()));
        assert!(fake.posts.borrow().is_empty());
    }

    #[test]
    fn multiline_paste_restores_when_unreadable_confirmation_finishes() {
        let fake = Fake::default();
        let polls = Cell::new(0);
        assert_eq!(
            complete(deliver_to(
                &fake,
                &expansion("first\nsecond"),
                Insertion::Keyword("z"),
                &|| true,
                &mut async |delay| {
                    if delay == POLL {
                        polls.set(polls.get() + 1);
                    }
                    assert_eq!(*fake.text.borrow(), "first\nsecond");
                    true
                }
            )),
            Ok(())
        );
        assert_eq!(polls.get(), 15);
        assert_eq!(*fake.posts.borrow(), [Key::Delete, Key::Paste]);
        assert_eq!(*fake.text.borrow(), "original clipboard");
    }

    #[test]
    fn ownership_loss_and_focus_change_stop_before_posting() {
        let fake = Fake::default();
        assert_eq!(
            complete(deliver_to(
                &fake,
                &expansion("first\nsecond"),
                Insertion::Keyword("z"),
                &|| true,
                &mut async |_| {
                    fake.change("new user copy");
                    true
                }
            )),
            Err(DeliveryError::Changed)
        );
        assert!(fake.posts.borrow().is_empty());
        assert_eq!(*fake.text.borrow(), "new user copy");
        assert_eq!(
            fake.transfers.borrow().last(),
            Some(&ClipboardTransfer::End(None))
        );

        assert_eq!(
            complete(deliver_to(
                &fake,
                &expansion("new"),
                Insertion::Keyword("z"),
                &|| true,
                &mut async |_| {
                    fake.permitted.set(false);
                    true
                }
            )),
            Err(DeliveryError::Changed)
        );
        assert_eq!(*fake.posts.borrow(), [Key::Delete]);
    }

    #[test]
    fn unavailable_pasteboard_uses_unicode_for_multiline_text() {
        let fake = Fake {
            snapshot_available: false,
            ..Fake::default()
        };
        assert_eq!(
            complete(deliver_to(
                &fake,
                &expansion("a\nb"),
                Insertion::Keyword("z"),
                &|| true,
                &mut async |_| true
            )),
            Ok(())
        );
        assert_eq!(
            *fake.posts.borrow(),
            [Key::Delete, Key::Unicode("a\nb".encode_utf16().collect())]
        );
        assert_eq!(*fake.text.borrow(), "original clipboard");
    }

    #[test]
    fn cancelled_paste_restores_snapshot_before_posting() {
        let fake = Fake::default();
        assert_eq!(
            complete(deliver_to(
                &fake,
                &expansion("a\nb"),
                Insertion::Keyword("z"),
                &|| true,
                &mut async |_| false
            )),
            Err(DeliveryError::Changed)
        );
        assert!(fake.posts.borrow().is_empty());
        assert_eq!(*fake.text.borrow(), "original clipboard");
    }

    #[test]
    fn preflight_refuses_overlapping_transfers() {
        let guard = Exclusive::enter().unwrap();
        assert!(matches!(Exclusive::enter(), Err(DeliveryError::Refused)));
        drop(guard);
        assert!(Exclusive::enter().is_ok());
    }
}

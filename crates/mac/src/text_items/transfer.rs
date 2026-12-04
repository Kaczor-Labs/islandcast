// Ported from Tinycast, Tinycast/Features/TextInjection/Service/TextInjector.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::{cell::Cell, time::Duration};

use islandcast_core::text_items::{
    placeholders::Expansion,
    snippets::{DeliveryError, Insertion},
    transfer::{Key, Platform, capture_selection, deliver_to},
};
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardTypeString};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID,
};
use objc2_foundation::{NSArray, NSData, NSString};

use super::{TextTarget, keyword::SYNTHETIC_EVENT_TAG};

pub use islandcast_core::text_items::transfer::ClipboardTransfer;

thread_local! {
    static CLIPBOARD_OBSERVER: Cell<Option<fn(ClipboardTransfer)>> = const { Cell::new(None) };
}

/// Registers the main-thread clipboard history owner's clipboard transfer callback.
pub fn on_clipboard_transfer(callback: fn(ClipboardTransfer)) {
    CLIPBOARD_OBSERVER.set(Some(callback));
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
        deliver_to(self, expansion, insertion, &current, &mut wait).await
    }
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

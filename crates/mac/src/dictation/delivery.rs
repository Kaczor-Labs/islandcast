use islandcast_core::dictation::format_text;
use islandcast_core::text_items::{
    placeholders::Expansion,
    snippets::{DeliveryError, Editor, Insertion, deliver},
    transfer::{Key, Platform, unicode_chunks},
};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

use crate::text_items::TextTarget;

/// Inserts Dictation into the captured field without activating another app.
///
/// # Errors
/// Returns an error if focus changes or the captured field refuses insertion.
pub fn paste_transcript(target: &TextTarget, plain: &str) -> Result<(), DeliveryError> {
    let field = target.read().ok();
    let expansion = Expansion {
        text: format_text(
            plain,
            field.as_ref().and_then(|field| field.caret_context()),
        ),
        cursor: None,
    };
    match deliver(target, &expansion, Insertion::Explicit) {
        Ok(()) => return Ok(()),
        Err(DeliveryError::Refused) if field.is_none() => {}
        Err(error) => return Err(error),
    }
    let events = unicode_chunks(&expansion.text)
        .into_iter()
        .map(|chunk| target.prepare(Key::Unicode(chunk)))
        .collect::<Result<Vec<_>, _>>()?;
    for group in events {
        target.check()?;
        target.post(&group);
    }
    Ok(())
}

/// Copies the plain Dictation transcript from the main thread.
pub fn copy_transcript(plain: &str) -> bool {
    if MainThreadMarker::new().is_none() {
        return false;
    }
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    // SAFETY: AppKit exports this immutable pasteboard type identifier.
    board.setString_forType(&NSString::from_str(plain), unsafe {
        NSPasteboardTypeString
    })
}

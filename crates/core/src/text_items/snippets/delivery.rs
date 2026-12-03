// Ported from Tinycast, Tinycast/Features/TextInjection/Service/TextInjector.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::ops::Range;
use std::time::Duration;

use thiserror::Error;
use unicode_segmentation::UnicodeSegmentation as _;

use super::super::{fold, placeholders::Expansion};
use super::{KeywordBuffer, KeywordMatch};

/// Readable text and selection from the same focused editor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Field {
    /// Full plain text.
    pub text: String,
    /// Selection as UTF-16 offsets from the start of the field.
    pub selected: Range<usize>,
}

impl Field {
    /// Returns the text on both sides of the selection when its UTF-16 offsets are valid.
    pub fn caret_context(&self) -> Option<(&str, &str)> {
        let start = byte_at_utf16(&self.text, self.selected.start)?;
        let end = byte_at_utf16(&self.text, self.selected.end)?;
        (start <= end).then(|| (&self.text[..start], &self.text[end..]))
    }
}

/// Why the editor was asked to insert expanded text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Insertion<'a> {
    /// Replace the known trigger immediately before the caret.
    Keyword(&'a str),
    /// Insert at the caret or replace the current selection.
    Explicit,
}

/// An atomic edit with the exact field state it was calculated against.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Replacement {
    /// Field the editor must revalidate immediately before writing.
    pub before: Field,
    /// UTF-16 span being replaced.
    pub range: Range<usize>,
    /// Text inserted in that span.
    pub inserted: String,
    /// Full field expected after the write.
    pub after: Field,
}

/// A focused editor that can conditionally replace a span with one write.
pub trait Editor {
    /// Read the target text and selection only while this editor is eligible.
    fn read(&self) -> Result<Field, DeliveryError>;

    /// Write only if the expected field and target are still current.
    fn replace(&self, replacement: &Replacement) -> Result<(), DeliveryError>;
}

/// Failure to verify or complete snippet insertion.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
#[non_exhaustive]
pub enum DeliveryError {
    /// Accessibility is not available for the external editor.
    #[error("keyword expansion needs accessibility access")]
    Accessibility,
    /// No eligible focused field remains.
    #[error("click into a text field first")]
    MissingTarget,
    /// The user changed the focus, selection or text.
    #[error("the target changed before snippet insertion")]
    Changed,
    /// The target cannot perform the replacement as one write.
    #[error("the text field refused the replacement")]
    Refused,
    /// A write succeeded but the target did not confirm the intended result.
    #[error("could not verify snippet insertion")]
    Unverified,
}

/// Read, plan and verify one replacement while keeping a canceled keyword intact.
///
/// # Errors
/// Returns permission, target, conflict, or verification errors from the editor.
pub fn deliver(
    editor: &impl Editor,
    expansion: &Expansion,
    insertion: Insertion<'_>,
) -> Result<(), DeliveryError> {
    let replacement = plan(editor.read()?, expansion, insertion)?.ok_or(DeliveryError::Changed)?;
    verify(editor, &replacement)
}

/// Try native replacement once, allowing a caller to wait for a pending trigger.
///
/// # Errors
/// Returns editor errors and rejects a mismatched selection or trigger.
pub fn try_native_delivery(
    editor: &impl Editor,
    expansion: &Expansion,
    insertion: Insertion<'_>,
) -> Result<DeliveryStep, DeliveryError> {
    let Some(replacement) = plan(editor.read()?, expansion, insertion)? else {
        return Ok(DeliveryStep::Wait(Duration::from_millis(5)));
    };
    verify(editor, &replacement)?;
    Ok(DeliveryStep::Inserted)
}

/// Result of a scheduled check for the triggering keystroke.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeliveryStep {
    /// The editor confirmed that the snippet replaced the trigger.
    Inserted,
    /// The editor has too little text yet. Check again after this interval.
    Wait(Duration),
}

/// An automatic replacement that converges briefly while the trigger reaches the target.
#[derive(Debug)]
pub struct KeywordDelivery {
    matched: KeywordMatch,
    expansion: Expansion,
    checks_left: u8,
}

impl KeywordDelivery {
    /// Prepare a one-shot replacement tied to the match's input generation.
    pub fn new(matched: KeywordMatch, expansion: Expansion) -> Self {
        Self {
            matched,
            expansion,
            checks_left: 8,
        }
    }

    /// Check once and let the caller schedule the next check if the keyword is still pending.
    pub fn step(
        &mut self,
        editor: &impl Editor,
        buffer: &KeywordBuffer,
    ) -> Result<DeliveryStep, DeliveryError> {
        if self.checks_left == 0 || !buffer.is_current(&self.matched) {
            self.checks_left = 0;
            return Err(DeliveryError::Changed);
        }
        let checks_left = std::mem::take(&mut self.checks_left) - 1;
        match try_native_delivery(
            editor,
            &self.expansion,
            Insertion::Keyword(&self.matched.typed),
        )? {
            DeliveryStep::Wait(_) if checks_left == 0 => Err(DeliveryError::Changed),
            result => {
                if matches!(result, DeliveryStep::Wait(_)) {
                    self.checks_left = checks_left;
                }
                Ok(result)
            }
        }
    }
}

fn verify(editor: &impl Editor, replacement: &Replacement) -> Result<(), DeliveryError> {
    editor.replace(replacement)?;
    if editor.read().map_err(|_| DeliveryError::Unverified)? != replacement.after {
        return Err(DeliveryError::Unverified);
    }
    Ok(())
}

/// Plans a guarded UTF-16 replacement without writing to the target.
pub fn plan(
    before: Field,
    expansion: &Expansion,
    insertion: Insertion<'_>,
) -> Result<Option<Replacement>, DeliveryError> {
    let mut start =
        byte_at_utf16(&before.text, before.selected.start).ok_or(DeliveryError::Changed)?;
    let end = byte_at_utf16(&before.text, before.selected.end).ok_or(DeliveryError::Changed)?;
    if start > end {
        return Err(DeliveryError::Changed);
    }
    let mut range = before.selected.clone();
    if let Insertion::Keyword(typed) = insertion {
        if start != end || typed.is_empty() {
            return Err(DeliveryError::Changed);
        }
        let graphemes = typed.graphemes(true).count();
        let prefix = &before.text[..start];
        let Some((index, _)) = prefix.grapheme_indices(true).rev().nth(graphemes - 1) else {
            return Ok(None);
        };
        start = index;
        let trigger = &before.text[start..end];
        if fold(trigger) != fold(typed) {
            return Err(DeliveryError::Changed);
        }
        range.start -= trigger.encode_utf16().count();
    }

    let text = expansion.text.as_str();
    let left = expansion.cursor.map_or(text, |cursor| {
        text.grapheme_indices(true)
            .nth(cursor)
            .map_or(text, |(byte, _)| &text[..byte])
    });
    let cursor = range.start + left.encode_utf16().count();
    let after = Field {
        text: format!("{}{text}{}", &before.text[..start], &before.text[end..]),
        selected: cursor..cursor,
    };
    Ok(Some(Replacement {
        before,
        range,
        inserted: text.to_owned(),
        after,
    }))
}

fn byte_at_utf16(text: &str, position: usize) -> Option<usize> {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units == position {
            return Some(byte);
        }
        if units > position {
            return None;
        }
        units += ch.len_utf16();
    }
    (units == position).then_some(text.len())
}

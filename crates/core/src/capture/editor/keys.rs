// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Vorssaint
// Ported from Vorssaint Utils, Sources/Vorssaint/Services/QuickTools/ScreenshotEditorController.swift
// and ScreenshotSupport.swift (89d2626 and faada18d).

use std::time::Duration;

use super::{Editor, Tool};

/// The key before the editor applies its shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Escape.
    Escape,
    /// Backspace or forward delete.
    Delete,
    /// Return or keypad Enter.
    Enter,
    /// A printable key.
    Character(char),
}

/// Shortcut modifiers relevant to local editor actions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// Command modifier.
    pub command: bool,
    /// Shift modifier.
    pub shift: bool,
    /// Option modifier.
    pub option: bool,
    /// Control modifier.
    pub control: bool,
}

/// A platform-independent keyboard event for the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    /// Key pressed.
    pub key: Key,
    /// Held modifiers.
    pub modifiers: Modifiers,
    /// The system generated this while the key was held down.
    pub repeat: bool,
    /// Another process posted a copy event shortly after pointer input.
    pub posted_copy: bool,
}

/// Actions consumed by the editor, or forwarded to its owner for output and dismissal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    /// Pick a tool by its shortcut number.
    Tool(Tool),
    /// Undo a change.
    Undo,
    /// Redo a change.
    Redo,
    /// Delete selected mark.
    Delete,
    /// Copy the rendered image.
    Copy,
    /// Write to the screenshot folder.
    Save,
    /// Ask for a destination.
    SaveAs,
    /// Close with the usual dirty-state check.
    Close,
    /// Close without confirmation.
    Discard,
    /// Commit the live text field.
    EndText,
    /// Apply the crop.
    ApplyCrop,
    /// Drop the crop draft.
    LeaveCrop,
    /// Clear selection.
    Deselect,
    /// Consume the key without an action.
    Ignore,
}

/// Detect another process's copy within 600 ms of recent pointer input.
pub fn is_posted_copy(source: i64, own: i64, elapsed: std::time::Duration) -> bool {
    source != 0 && source != own && elapsed < std::time::Duration::from_millis(600)
}

impl Editor {
    /// Resolve a key received from the window with the native copy-event source and pointer age.
    pub fn window_key_action(
        &self,
        mut event: KeyEvent,
        source: Option<i64>,
        pointer_age: Option<Duration>,
    ) -> Option<KeyAction> {
        let age = if self.drag.is_some() {
            Duration::ZERO
        } else {
            pointer_age.unwrap_or(Duration::MAX)
        };
        event.posted_copy |=
            source.is_some_and(|source| is_posted_copy(source, i64::from(std::process::id()), age));
        self.key_action(event)
    }

    /// Resolve editor shortcuts while respecting the live text field and Escape precedence.
    pub fn key_action(&self, event: KeyEvent) -> Option<KeyAction> {
        let key = match event.key {
            Key::Character(letter) => Key::Character(letter.to_ascii_lowercase()),
            key => key,
        };
        let Modifiers {
            command,
            shift,
            option,
            control,
        } = event.modifiers;
        if event.repeat && (key == Key::Enter || (command && key == Key::Character('c'))) {
            return Some(KeyAction::Ignore);
        }
        if option || control {
            return None;
        }
        if command && key == Key::Character('s') {
            return Some(if shift {
                KeyAction::SaveAs
            } else {
                KeyAction::Save
            });
        }
        if command && !shift && key == Key::Character('w') {
            return Some(KeyAction::Close);
        }
        if self.text.is_some() {
            return (!command && !shift && key == Key::Escape).then_some(KeyAction::EndText);
        }
        let action = match (command, shift, key) {
            (true, false, Key::Character('c')) => {
                if event.posted_copy {
                    KeyAction::Ignore
                } else {
                    KeyAction::Copy
                }
            }
            (true, false, Key::Delete) => KeyAction::Discard,
            (true, false, Key::Character('z')) => KeyAction::Undo,
            (true, true, Key::Character('z')) => KeyAction::Redo,
            (false, false, Key::Escape) if self.crop_draft.is_some() => KeyAction::LeaveCrop,
            (false, false, Key::Escape) if self.selected.is_some() => KeyAction::Deselect,
            (false, false, Key::Escape) => KeyAction::Close,
            (false, false, Key::Enter) if self.crop_draft.is_some() => KeyAction::ApplyCrop,
            (false, false, Key::Enter) => KeyAction::Copy,
            (false, false, Key::Delete) => KeyAction::Delete,
            (false, false, Key::Character(letter)) => {
                KeyAction::Tool(Tool::numbered(letter.to_digit(10)?)?)
            }
            _ => return None,
        };
        Some(action)
    }

    /// Apply a document action; output and dialog actions belong to the editor's owner.
    pub fn apply_key(&mut self, action: KeyAction) {
        match action {
            KeyAction::Tool(tool) => self.pick_tool(tool),
            KeyAction::Undo => self.undo(),
            KeyAction::Redo => self.redo(),
            KeyAction::Delete => self.delete_selected(),
            KeyAction::EndText => self.commit_text(),
            KeyAction::ApplyCrop => self.apply_crop(),
            KeyAction::LeaveCrop => self.pick_tool(Tool::Select),
            KeyAction::Deselect => self.deselect(),
            KeyAction::Copy
            | KeyAction::Save
            | KeyAction::SaveAs
            | KeyAction::Close
            | KeyAction::Discard
            | KeyAction::Ignore => {}
        }
    }
}

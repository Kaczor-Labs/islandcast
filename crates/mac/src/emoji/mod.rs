// Ported from Tinycast, Tinycast/Features/Clipboard/Service/Paster.swift, Tinycast/Platform/Permissions.swift, Tinycast/Platform/SystemLanguages.swift and Tinycast/Features/Emoji/Model/EmojiCatalog.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

//! macOS language matching, clipboard and targeted paste for the emoji picker.

use std::{fmt, process};

use dispatch2::{DispatchQueue, DispatchTime};
use islandcast_core::emoji::{Action, KEYWORD_LANGUAGES, Paste};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSApplicationActivationOptions, NSPasteboard, NSPasteboardItem, NSPasteboardTypeString,
    NSRunningApplication, NSWorkspace,
};
use objc2_application_services::{AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use objc2_core_foundation::{CFBoolean, CFDictionary};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID,
};
use objc2_foundation::{
    NSArray, NSBundle, NSGlobalDomain, NSLocale, NSString, NSUserDefaults, ns_string,
};

use crate::main_thread;

/// Clipboard history can check for this pasteboard type to exclude picker writes.
pub const HISTORY_MARKER_TYPE: &str = "com.islandcast.clipboard.internal";

/// Event marker for Islandcast-generated keyboard input.
pub const SYNTHETIC_EVENT_TAG: i64 = crate::SYNTHETIC_EVENT_TAG;

const ANSI_V: u16 = 0x09;

/// The external application captured before showing the picker.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PasteTarget {
    process: Process,
    name: Option<String>,
    bundle_path: Option<String>,
}

impl PasteTarget {
    /// Localized application name for labelling the Paste action.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Application bundle to use for the paste action icon.
    #[must_use]
    pub fn bundle_path(&self) -> Option<&str> {
        self.bundle_path.as_deref()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Process {
    pid: i32,
    launch_time: u64,
}

impl Process {
    fn from_application(application: &NSRunningApplication) -> Option<Self> {
        let pid = application.processIdentifier();
        if pid <= 0 || u32::try_from(pid).ok() == Some(process::id()) || application.isTerminated()
        {
            return None;
        }
        let launch_time = application
            .launchDate()?
            .timeIntervalSinceReferenceDate()
            .to_bits();
        Some(Self { pid, launch_time })
    }

    fn application(self) -> Option<Retained<NSRunningApplication>> {
        let application = NSRunningApplication::runningApplicationWithProcessIdentifier(self.pid)?;
        (Self::from_application(&application) == Some(self)).then_some(application)
    }

    fn is_frontmost(self) -> bool {
        frontmost_process() == Some(self)
    }
}

/// Captures the current external application for later paste.
///
/// # Panics
///
/// Panics if called off the main thread.
#[must_use]
pub fn capture_target() -> Option<PasteTarget> {
    main_thread();
    let application = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    Some(PasteTarget {
        process: Process::from_application(&application)?,
        name: application.localizedName().map(|name| name.to_string()),
        bundle_path: application
            .bundleURL()
            .and_then(|url| url.path())
            .map(|path| path.to_string()),
    })
}

/// Matches macOS preferred languages to the shipped native keyword packs.
#[must_use]
pub fn preferred_keyword_languages() -> Vec<String> {
    let preferred = global_languages().unwrap_or_else(NSLocale::preferredLanguages);
    keyword_languages(&preferred)
}

fn global_languages() -> Option<Retained<NSArray<NSString>>> {
    // SAFETY: this is Foundation's constant name for the global defaults domain.
    let domain = unsafe { NSGlobalDomain };
    let defaults = NSUserDefaults::standardUserDefaults().persistentDomainForName(domain)?;
    let raw = defaults
        .objectForKey(ns_string!("AppleLanguages"))?
        .downcast::<NSArray>()
        .ok()?;
    let languages: Option<Vec<_>> = raw
        .into_iter()
        .map(|value| value.downcast::<NSString>().ok())
        .collect();
    Some(NSArray::from_retained_slice(&languages?))
}

fn keyword_languages(preferred: &NSArray<NSString>) -> Vec<String> {
    let candidate_strings = KEYWORD_LANGUAGES.map(NSString::from_str);
    let candidates = NSArray::from_retained_slice(&candidate_strings);
    let mut matched = Vec::new();
    for language in preferred {
        let preference = NSArray::from_slice(&[&*language]);
        let options = NSBundle::preferredLocalizationsFromArray_forPreferences(
            &candidates,
            Some(&preference),
        );
        if let Some(first) = options.firstObject() {
            let code = first.to_string();
            if code != "en" && !matched.contains(&code) {
                matched.push(code);
            }
        }
    }
    matched
}

/// The marked text could not be written to the general clipboard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClipboardError;

impl fmt::Display for ClipboardError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("couldn't copy the emoji or symbol")
    }
}

impl std::error::Error for ClipboardError {}

/// Writes marked text and schedules a targeted paste when requested, after any picker dismissal.
///
/// # Errors
///
/// Returns an error if the marked text cannot be written to the clipboard.
///
/// # Panics
///
/// Panics if called off the main thread.
pub fn deliver(
    action: Action,
    text: &str,
    target: Option<&PasteTarget>,
) -> Result<(), ClipboardError> {
    main_thread();
    let clipboard_generation = write_marked(text)?;
    if let (Action::Paste(mode), Some(target)) = (action, target) {
        schedule_paste(mode, target.process, clipboard_generation);
    }
    Ok(())
}

/// Pastes a file selection using the same saved process identity and clipboard checks.
pub fn paste_file(hit: &islandcast_core::file_search::Hit, target: Option<&PasteTarget>) {
    main_thread();
    crate::file_search::copy_file(hit);
    if let Some(target) = target {
        schedule_paste(
            Paste::Close,
            target.process,
            NSPasteboard::generalPasteboard().changeCount(),
        );
    }
}

fn write_marked(text: &str) -> Result<isize, ClipboardError> {
    // SAFETY: this is AppKit's constant type for plain-text data.
    let text_type = unsafe { NSPasteboardTypeString };
    let item = NSPasteboardItem::new();
    if !item.setString_forType(&NSString::from_str(text), text_type)
        || !item.setString_forType(ns_string!(""), &NSString::from_str(HISTORY_MARKER_TYPE))
    {
        return Err(ClipboardError);
    }
    let item = ProtocolObject::from_retained(item);
    let objects = NSArray::from_retained_slice(&[item]);
    let clipboard = NSPasteboard::generalPasteboard();
    let generation = clipboard.clearContents();
    clipboard
        .writeObjects(&objects)
        .then_some(generation)
        .ok_or(ClipboardError)
}

fn schedule_paste(mode: Paste, target: Process, clipboard_generation: isize) {
    let Some(application) = target.application() else {
        return;
    };
    if mode == Paste::Close && !target.is_frontmost() {
        application.activateWithOptions(NSApplicationActivationOptions::empty());
    }
    let Ok(deadline) = DispatchTime::try_from(mode.delay()) else {
        return;
    };
    let _ = DispatchQueue::main().after(deadline, move || {
        finish_paste(
            || {
                ready_to_post(
                    mode,
                    target.application().is_some(),
                    mode == Paste::Close && target.is_frontmost(),
                    NSPasteboard::generalPasteboard().changeCount() == clipboard_generation,
                )
            },
            trusted_or_prompt,
            || post_command_v(target.pid),
        );
    });
}

fn ready_to_post(mode: Paste, live: bool, frontmost: bool, clipboard_current: bool) -> bool {
    clipboard_current && live && (mode == Paste::KeepOpen || frontmost)
}

fn finish_paste(
    mut ready: impl FnMut() -> bool,
    trusted: impl FnOnce() -> bool,
    post: impl FnOnce(),
) {
    if ready() && trusted() && ready() {
        post();
    }
}

fn frontmost_process() -> Option<Process> {
    let application = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    Process::from_application(&application)
}

fn trusted_or_prompt() -> bool {
    // SAFETY: the documented option key takes one CFBoolean value.
    unsafe {
        let options =
            CFDictionary::from_slices(&[kAXTrustedCheckOptionPrompt], &[CFBoolean::new(true)]);
        AXIsProcessTrustedWithOptions(Some(options.as_ref()))
    }
}

fn post_command_v(pid: i32) {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState);
    let (Some(down), Some(up)) = (
        CGEvent::new_keyboard_event(source.as_deref(), ANSI_V, true),
        CGEvent::new_keyboard_event(source.as_deref(), ANSI_V, false),
    ) else {
        return;
    };
    for event in [&*down, &*up] {
        CGEvent::set_flags(Some(event), CGEventFlags::MaskCommand);
        CGEvent::set_integer_value_field(
            Some(event),
            CGEventField::EventSourceUserData,
            SYNTHETIC_EVENT_TAG,
        );
        CGEvent::post_to_pid(pid, Some(event));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{NSArray, NSString, Paste, finish_paste, keyword_languages, ready_to_post};

    #[test]
    fn preferred_language_matches_use_foundation_and_preserve_order() {
        for (preferred, expected) in [
            (&["en-US"][..], &[][..]),
            (&["en-GB", "fr-CA"][..], &["fr"][..]),
            (&["fr-FR", "de-DE", "fr-CA"][..], &["fr", "de"][..]),
            (&["zh-CN"][..], &["zh-Hans"][..]),
            (&["zh-Hans-CN", "zh-SG"][..], &["zh-Hans"][..]),
            (&["zh-TW", "pl", "sr-Latn-RS"][..], &[][..]),
            (&["pt-PT"][..], &["pt"][..]),
        ] {
            let languages: Vec<_> = preferred
                .iter()
                .map(|value| NSString::from_str(value))
                .collect();
            assert_eq!(
                keyword_languages(&NSArray::from_retained_slice(&languages)),
                expected,
                "{preferred:?}"
            );
        }
    }

    #[test]
    fn paste_checks_target_clipboard_and_authorization_before_posting() {
        assert!(!ready_to_post(Paste::Close, false, false, true));
        assert!(!ready_to_post(Paste::Close, true, false, true));
        assert!(!ready_to_post(Paste::Close, true, true, false));
        assert!(ready_to_post(Paste::Close, true, true, true));
        assert!(ready_to_post(Paste::KeepOpen, true, false, true));
        assert!(!ready_to_post(Paste::KeepOpen, false, false, true));

        finish_paste(
            || false,
            || panic!("a missing target must not request permission"),
            || panic!("no target"),
        );
        finish_paste(|| true, || false, || panic!("permission denied"));
        let target_live = Cell::new(true);
        finish_paste(
            || target_live.get(),
            || {
                target_live.set(false);
                true
            },
            || panic!("target vanished"),
        );
        let posted = Cell::new(false);
        finish_paste(|| true, || true, || posted.set(true));
        assert!(posted.get());
    }
}

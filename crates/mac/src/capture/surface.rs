// Ported from the Swift capture reference, Screenshots/UI/ScreenshotSelectionSurface.swift
// and CaptureEditorPanel.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b). AGPL-3.0-or-later.

use islandcast_core::Rect;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSEvent, NSEventType, NSScreen, NSWindowSharingType};
use objc2_core_graphics::{CGEvent, CGEventField};
use raw_window_handle::HasWindowHandle;

use crate::Panel;

/// Configure a capture-only panel above the launcher and keep it out of app captures.
pub fn surface(window: &impl HasWindowHandle) -> Option<(Panel, u32)> {
    let panel = Panel::adopt(window)?;
    let id = u32::try_from(panel.window.windowNumber()).ok()?;
    panel
        .window
        .setLevel(objc2_app_kit::NSStatusWindowLevel + 2);
    panel.window.setBecomesKeyOnlyIfNeeded(false);
    panel.window.setHasShadow(false);
    panel.window.setSharingType(NSWindowSharingType::None);
    Some((panel, id))
}

/// Convert a Core Graphics capture frame to the coordinate space used by `Panel::place`.
pub fn selection_frame(frame: Rect) -> Option<Rect> {
    let screen = NSScreen::screens(MainThreadMarker::new()?).firstObject()?;
    let primary = screen.frame();
    Some(Rect {
        y: primary.origin.y + primary.size.height - frame.y - frame.height,
        ..frame
    })
}

/// Visible AppKit frame of the display at the pointer, with the primary display as fallback.
pub fn editor_screen() -> Option<Rect> {
    let all = NSScreen::screens(MainThreadMarker::new()?);
    let point = NSEvent::mouseLocation();
    let screen = all
        .iter()
        .find(|screen| {
            let frame = screen.frame();
            point.x >= frame.origin.x
                && point.x < frame.origin.x + frame.size.width
                && point.y >= frame.origin.y
                && point.y < frame.origin.y + frame.size.height
        })
        .or_else(|| all.firstObject())?;
    let frame = screen.visibleFrame();
    Some(Rect {
        x: frame.origin.x,
        y: frame.origin.y,
        width: frame.size.width,
        height: frame.size.height,
    })
}

/// Whether a notice takes clicks or lets them reach the island behind it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoticeInteraction {
    Clickable,
    PassThrough,
}

/// Set whether a notice has an interaction.
pub fn set_notice_interaction(panel: &Panel, interaction: NoticeInteraction) {
    panel
        .window
        .setIgnoresMouseEvents(interaction == NoticeInteraction::PassThrough);
}

/// Source process of the key-down event AppKit is dispatching on the main thread.
pub fn key_event_source() -> Option<i64> {
    let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
    let event = app.currentEvent()?;
    if event.r#type() != NSEventType::KeyDown {
        return None;
    }
    let event = event.CGEvent()?;
    Some(CGEvent::integer_value_field(
        Some(&event),
        CGEventField::EventSourceUnixProcessID,
    ))
}

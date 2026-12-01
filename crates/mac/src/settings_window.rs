// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5, Tinycast/Windows/AppWindowController.swift
// (`makeWindow`, `raise`) and Tinycast/Features/Settings/SettingsWindowChrome.swift.
// AGPL-3.0-or-later.
//
// Changed in the port: gpui makes the window, its title bar and its minimum size, so this adopts
// the window instead of building it. Closing hides the window where the source tears it down,
// because its pages live as long as the app. The system's blur stays behind the content, as it
// was behind the panel this window replaces.

//! The Settings window: an ordinary titled window at the normal level.

use islandcast_core::Rect;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSAutoresizingMaskOptions, NSView, NSWindow, NSWindowSharingType,
};
use objc2_foundation::ns_string;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::{add_blur, main_thread};

/// The Settings window macOS shows, moves, resizes, minimizes and remembers the frame of.
pub struct SettingsWindow {
    window: Retained<NSWindow>,
}

impl SettingsWindow {
    /// Takes over the window gpui opened. `None` if `window` is not an AppKit window.
    pub fn adopt(window: &impl HasWindowHandle) -> Option<Self> {
        main_thread();
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: an AppKit window handle points at a live NSView, and we are on the main thread.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let window = view.window()?;
        // A drag on a page must not move the window; its title bar does.
        window.setMovableByWindowBackground(false);
        add_blur(&*window.contentView()?).setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let name = ns_string!("SettingsWindow");
        if !window.setFrameUsingName(name) {
            window.center();
        }
        window.setFrameAutosaveName(name);
        Some(Self { window })
    }

    /// Whether the window is on screen or minimized into the Dock.
    pub fn is_open(&self) -> bool {
        self.window.isVisible() || self.window.isMiniaturized()
    }

    /// Whether the window has the keyboard.
    pub fn is_key(&self) -> bool {
        self.window.isKeyWindow()
    }

    /// The onscreen frame in AppKit coordinates, used to place notices below Settings.
    pub fn visible_frame(&self) -> Option<Rect> {
        if !self.window.isVisible() || self.window.isMiniaturized() {
            return None;
        }
        let frame = self.window.frame();
        Some(Rect {
            x: frame.origin.x,
            y: frame.origin.y,
            width: frame.size.width,
            height: frame.size.height,
        })
    }

    /// Brings the window to the front and gives it the keyboard, which makes Islandcast the
    /// active application. Activation is asynchronous, so call this again on the next turn of
    /// the run loop.
    pub fn raise(&self) {
        if self.window.isMiniaturized() {
            self.window.deminiaturize(None);
        }
        NSApplication::sharedApplication(main_thread()).activate();
        self.window.makeKeyAndOrderFront(None);
    }

    /// Puts the window away and hands the keyboard back to the application behind it.
    pub fn close(&self) {
        self.window.orderOut(None);
        NSApplication::sharedApplication(main_thread()).deactivate();
    }

    /// Applies AppKit's capture-sharing policy to the window.
    pub fn set_shows_in_captures(&self, shows: bool) {
        self.window.setSharingType(if shows {
            NSWindowSharingType::ReadOnly
        } else {
            NSWindowSharingType::None
        });
    }
}

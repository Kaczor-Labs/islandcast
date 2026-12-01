//! Everything that touches macOS. AppKit is called on the main thread.

pub mod capture;
pub mod clipboard;
pub mod downloads_extras;

/// Marks every key and mouse event Islandcast posts, so its own event taps let them through.
pub const SYNTHETIC_EVENT_TAG: i64 = 0x4953_4c44;

use std::ptr::NonNull;

use block2::RcBlock;
use islandcast_core::{Display, Rect};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSApplication,
    NSApplicationDidChangeScreenParametersNotification, NSAutoresizingMaskOptions, NSEvent,
    NSMainMenuWindowLevel, NSMenu, NSMenuItem, NSPanel, NSScreen, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindowCollectionBehavior, NSWindowLevel, NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_core_graphics::CGDisplayIsBuiltin;
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSNumber, NSPoint, NSRect, NSSize, ns_string,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
pub mod display_sound;
pub mod keyboard_mouse;
pub mod text_items;
pub mod window_management;

pub mod emoji;
/// Above the menu bar (24) and its status items (25), below pop-up menus (101).
const ISLAND_LEVEL: NSWindowLevel = NSMainMenuWindowLevel + 2;

fn main_thread() -> MainThreadMarker {
    MainThreadMarker::new().expect("AppKit is only used on the main thread")
}

/// The connected displays, the primary one first.
pub fn displays() -> Vec<Display> {
    NSScreen::screens(main_thread())
        .iter()
        .filter_map(|screen| {
            let id = screen
                .deviceDescription()
                .objectForKey(ns_string!("NSScreenNumber"))?
                .downcast::<NSNumber>()
                .ok()?
                .unsignedIntValue();
            let frame = screen.frame();
            let visible = screen.visibleFrame();
            Some(Display {
                frame: Rect {
                    x: frame.origin.x,
                    y: frame.origin.y,
                    width: frame.size.width,
                    height: frame.size.height,
                },
                menu_bar_height: (frame.origin.y + frame.size.height)
                    - (visible.origin.y + visible.size.height),
                built_in: CGDisplayIsBuiltin(id),
            })
        })
        .collect()
}

/// Calls `callback` when a display is connected, disconnected, rearranged or changes mode,
/// for as long as the app runs.
pub fn on_displays_changed(callback: impl Fn() + 'static) {
    main_thread();
    let block = RcBlock::new(move |_: NonNull<NSNotification>| callback());
    // SAFETY: AppKit posts this notification on the main thread and, with no queue, the block
    // runs right there, so it never leaves the thread it was made on. The notification centre
    // keeps the returned observer, and with it the block, alive.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSApplicationDidChangeScreenParametersNotification),
            None,
            None,
            &block,
        );
    }
}

/// The island's window: a borderless panel over the menu bar with the system's blur behind it.
#[derive(Clone)]
pub struct Panel {
    window: Retained<NSPanel>,
}

impl Panel {
    /// Turns an existing panel into the island's. `None` if `window` is not an AppKit panel.
    pub fn adopt(window: &impl HasWindowHandle) -> Option<Self> {
        let mtm = main_thread();
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: an AppKit window handle points at a live NSView, and we are on the main thread.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let window = view.window()?.downcast::<NSPanel>().ok()?;

        // No title bar: AppKit keeps titled windows below the menu bar and rounds their corners.
        window.setStyleMask(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel);
        window.setLevel(ISLAND_LEVEL);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        // The app is never active, and a panel hides itself in an inactive app by default.
        window.setHidesOnDeactivate(false);
        // A click must not take the keyboard from the front app.
        window.setBecomesKeyOnlyIfNeeded(true);
        window.setHasShadow(true);

        let content = window.contentView()?;
        let bounds = content.bounds();
        let blur = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), bounds);
        blur.setMaterial(NSVisualEffectMaterial::HUDWindow);
        blur.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        // Active even though the panel is never the key window.
        blur.setState(NSVisualEffectState::Active);
        // SAFETY: reading an AppKit constant.
        blur.setAppearance(
            NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref(),
        );
        blur.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        blur.setWantsLayer(true);
        if let Some(layer) = blur.layer() {
            layer.setCornerRadius(bounds.size.height / 2.0);
            layer.setMasksToBounds(true);
        }
        content.addSubview_positioned_relativeTo(&blur, NSWindowOrderingMode::Below, None);

        Some(Self { window })
    }

    /// Shows the panel at `frame`, or hides it when there is nowhere to put it.
    pub fn place(&self, frame: Option<Rect>) {
        let Some(frame) = frame else {
            self.window.orderOut(None);
            return;
        };
        let frame = NSRect::new(
            NSPoint::new(frame.x, frame.y),
            NSSize::new(frame.width, frame.height),
        );
        self.window.setFrame_display(frame, true);
        // Shows the panel without activating the app.
        self.window.orderFrontRegardless();
    }
}

/// Pops up the island's menu at the pointer. Returns when the menu closes.
pub fn show_menu() {
    let mtm = main_thread();
    let menu = NSMenu::new(mtm);
    // SAFETY: `terminate:` is NSApplication's own action, sent to NSApplication.
    let quit = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            ns_string!("Quit Islandcast"),
            Some(sel!(terminate:)),
            ns_string!(""),
        )
    };
    // SAFETY: the item does not retain its target; NSApplication lives as long as the process.
    unsafe { quit.setTarget(Some(&NSApplication::sharedApplication(mtm))) };
    menu.addItem(&quit);
    menu.popUpMenuPositioningItem_atLocation_inView(None, NSEvent::mouseLocation(), None);
}

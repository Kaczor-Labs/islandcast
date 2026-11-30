//! Everything that touches macOS, through public Apple APIs.

mod applications;
mod shortcut;

pub use applications::{InstalledApp, installed_apps, open_application};
pub use shortcut::{ShortcutError, register_launcher_shortcut};

use std::{cell::RefCell, ptr::NonNull};

use block2::RcBlock;
use islandcast_core::{Display, Rect};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSApplication,
    NSApplicationDidChangeScreenParametersNotification, NSAutoresizingMaskOptions, NSEvent,
    NSEventMask, NSMainMenuWindowLevel, NSMenu, NSMenuItem, NSPanel, NSScreen, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindowCollectionBehavior, NSWindowLevel, NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_core_graphics::CGDisplayIsBuiltin;
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSNumber, NSPoint, NSRect, NSSize, ns_string,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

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
pub struct Panel {
    window: Retained<NSPanel>,
    outside_click: RefCell<Option<OutsideClick>>,
}

impl Panel {
    /// Turns an existing panel into the island's. `None` if `window` is not an AppKit panel.
    pub fn adopt_pill(window: &impl HasWindowHandle) -> Option<Self> {
        let panel = Self::adopt(window)?;
        let content = panel.window.contentView()?;
        let bounds = content.bounds();
        let blur =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(main_thread()), bounds);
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

        Some(panel)
    }

    /// Adopts a non-activating AppKit panel for the launcher.
    pub fn adopt(window: &impl HasWindowHandle) -> Option<Self> {
        main_thread();
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: an AppKit window handle points at a live NSView, and we are on the main thread.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let window = view.window()?.downcast::<NSPanel>().ok()?;

        // A title bar keeps the panel below the menu bar and changes its frame.
        window.setStyleMask(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel);
        window.setLevel(ISLAND_LEVEL);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        window.setHidesOnDeactivate(false);
        window.setBecomesKeyOnlyIfNeeded(true);
        window.setHasShadow(true);
        Some(Self {
            window,
            outside_click: RefCell::new(None),
        })
    }

    /// Whether the panel is currently shown.
    pub fn is_visible(&self) -> bool {
        self.window.isVisible()
    }

    /// Gives the visible launcher keyboard focus without making the app active.
    pub fn make_key(&self) {
        self.window.makeKeyWindow();
    }

    /// Detects mouse clicks in other apps until the launcher panel is hidden.
    pub fn watch_outside_click(&self, callback: impl Fn() + 'static) {
        let block = RcBlock::new(move |_: NonNull<NSEvent>| callback());
        // The launcher is the only visible window we own while this monitor exists.
        let mask =
            NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown;
        let monitor = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &block);
        self.outside_click.replace(monitor.map(OutsideClick));
    }

    /// Shows the panel at `frame`, or hides it when there is nowhere to put it.
    pub fn place(&self, frame: Option<Rect>) {
        let Some(frame) = frame else {
            self.outside_click.take();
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

struct OutsideClick(Retained<AnyObject>);

impl Drop for OutsideClick {
    fn drop(&mut self) {
        // SAFETY: This token came from NSEvent and is removed exactly once, on the main thread.
        unsafe { NSEvent::removeMonitor(&self.0) };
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

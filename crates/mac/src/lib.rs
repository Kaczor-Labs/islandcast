//! Everything that touches macOS. AppKit is called on the main thread.

mod applications;
pub mod backup;
pub mod capture;
pub mod clipboard;
pub mod downloads_extras;
mod shortcut;
mod symbols;
mod system_actions;
pub mod taildrop;

use clipboard::taildrop_finder_selection;

pub use applications::{
    abbreviate_path, file_icon_png, is_application_installed, is_application_running,
    on_running_applications_changed, open_application, quit_all_target_count, quit_application,
    running_applications, scan_applications, show_in_finder, toggle_application,
};
pub use shortcut::{
    ActionShortcut, KeyCapture, ShortcutError, on_launcher_shortcut, set_launcher_shortcut,
};
pub use symbols::{SymbolImage, SymbolWeight, symbol_image};
pub use system_actions::{
    Failure, finder_warns_before_emptying_trash, frontmost_application_pid, open_url,
    run_system_action,
};
pub use window_management::shortcuts::{ChordRegistration, ShortcutRegistrationError};

/// Marks every key and mouse event Islandcast posts, so its own event taps let them through.
pub const SYNTHETIC_EVENT_TAG: i64 = 0x4953_4c44;

use std::{cell::RefCell, ptr::NonNull};

use block2::RcBlock;
use islandcast_core::launcher::romanization::{self, Transform};
use islandcast_core::{Display, Rect};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly, Message, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSApplication,
    NSApplicationDidChangeScreenParametersNotification, NSAutoresizingMaskOptions, NSColor,
    NSEvent, NSEventMask, NSMainMenuWindowLevel, NSMenu, NSMenuItem, NSPanel, NSScreen, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindowCollectionBehavior, NSWindowLevel, NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_core_graphics::CGDisplayIsBuiltin;
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSNumber, NSPoint, NSRect, NSSize, NSString,
    NSStringTransformMandarinToLatin, NSStringTransformToLatin, ns_string,
};
use objc2_quartz_core::{CALayer, CATransaction, kCACornerCurveContinuous};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
pub mod display_sound;
pub mod hyper_key;
pub mod keyboard_mouse;
pub mod text_items;
pub mod window_management;

pub mod emoji;
pub use shortcut::{on_command_shortcut, set_command_shortcut};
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
    view: Retained<NSView>,
    blur: Option<Box<Blur>>,
    outside_click: RefCell<Option<OutsideClick>>,
}

struct Blur {
    main: Retained<NSVisualEffectView>,
    accessories: RefCell<Vec<Retained<NSVisualEffectView>>>,
}

impl Blur {
    fn new(main: Retained<NSVisualEffectView>) -> Box<Self> {
        Box::new(Self {
            main,
            accessories: RefCell::new(Vec::new()),
        })
    }
}

impl Panel {
    /// Turns an existing panel into the resting pill's. `None` if `window` is not an AppKit panel.
    pub fn adopt_pill(window: &impl HasWindowHandle) -> Option<Self> {
        let mut panel = Self::adopt(window)?;
        let content = panel.window.contentView()?;
        let height = content.bounds().size.height;
        let blur = add_blur(&content);
        blur.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        if let Some(layer) = blur.layer() {
            layer.setCornerRadius(height / 2.0);
        }
        panel.blur = Some(Blur::new(blur));
        Some(panel)
    }

    /// Turns an existing panel into the launcher's: the blur sits wherever [`Self::set_outline`]
    /// puts it, so it can grow out of the pill.
    pub fn adopt_launcher(window: &impl HasWindowHandle) -> Option<Self> {
        let mut panel = Self::adopt(window)?;
        panel.blur = Some(Blur::new(add_blur(&*panel.window.contentView()?)));
        Some(panel)
    }

    /// Turns an existing panel into the Settings window's. It grows out of the pill like the
    /// launcher's, and a click anywhere in it gives it the keyboard back, so its fields can be
    /// typed in after the user has been to another application.
    pub fn adopt_settings(window: &impl HasWindowHandle) -> Option<Self> {
        let panel = Self::adopt_launcher(window)?;
        panel.window.setBecomesKeyOnlyIfNeeded(false);
        Some(panel)
    }

    /// Clips the painted content to `outline`, in window points from the top left.
    /// The backdrop, when present, moves with it. The window's shadow follows.
    pub fn set_outline(&self, outline: Rect, radius: f64) {
        self.set_outlines(&[(outline, radius)]);
    }

    /// Clips to the main region and any compact shortcut circles, with a blur behind each.
    pub fn set_outlines(&self, outlines: &[(Rect, f64)]) {
        let Some(content) = self.window.contentView() else {
            return;
        };
        let height = content.bounds().size.height;
        let frame = |outline: Rect| {
            NSRect::new(
                NSPoint::new(outline.x, height - outline.y - outline.height),
                NSSize::new(outline.width, outline.height),
            )
        };

        // GPUI supplies each animation frame. Core Animation must use that geometry immediately.
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        if let Some(blur) = &self.blur {
            let mut accessories = blur.accessories.borrow_mut();
            let count = outlines.len().saturating_sub(1);
            while accessories.len() < count {
                accessories.push(add_blur(&content));
            }
            for (index, view) in std::iter::once(&blur.main)
                .chain(accessories.iter())
                .enumerate()
            {
                let Some(&(outline, radius)) = outlines.get(index) else {
                    view.setHidden(true);
                    continue;
                };
                view.setFrame(frame(outline));
                if let Some(layer) = view.layer() {
                    layer.setCornerRadius(radius);
                }
                view.setHidden(false);
            }
        }
        // GPUI composites its children and window overlays into this layer. The native blur is
        // a sibling with its own rounded clip, so it can still sample behind the window.
        if let Some(layer) = self.view.layer() {
            let mask = layer.mask().unwrap_or_else(|| {
                let mask = CALayer::new();
                // SAFETY: The new mask has no superlayer, and Core Animation retains it.
                unsafe { layer.setMask(Some(&mask)) };
                mask
            });
            mask.setFrame(layer.bounds());
            // SAFETY: All layer access is on the main thread.
            let mut parts =
                unsafe { mask.sublayers() }.map_or_else(Vec::new, |parts| parts.to_vec());
            if outlines.len() != parts.len() {
                parts.truncate(outlines.len());
                parts.resize_with(outlines.len(), || {
                    let part = CALayer::new();
                    part.setBackgroundColor(Some(&NSColor::whiteColor().CGColor()));
                    part
                });
                // SAFETY: The parts are either already attached here or new unparented layers.
                unsafe {
                    mask.setSublayers(Some(&objc2_foundation::NSArray::from_retained_slice(
                        &parts,
                    )))
                };
            }
            for (part, &(outline, radius)) in parts.iter().zip(outlines) {
                part.setFrame(
                    self.view
                        .convertRect_fromView(frame(outline), Some(&content)),
                );
                part.setCornerRadius(radius);
            }
        }
        CATransaction::commit();
        self.window.invalidateShadow();
    }

    fn adopt(window: &impl HasWindowHandle) -> Option<Self> {
        main_thread();
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: an AppKit window handle points at a live NSView, and we are on the main thread.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let window = view.window()?.downcast::<NSPanel>().ok()?;

        // A title bar keeps the panel below the menu bar and changes its frame.
        window.setStyleMask(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel);
        // Losing the title bar hands the keyboard to the window itself: shortcuts would still
        // reach the view, typed text would not.
        window.makeFirstResponder(Some(view));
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
            view: view.retain(),
            blur: None,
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

    /// Changes the panel height without moving its top edge or changing keyboard focus.
    pub fn resize_from_top(&self, height: f64) {
        let mut frame = self.window.frame();
        if frame.size.height != height {
            frame.origin.y += frame.size.height - height;
            frame.size.height = height;
            self.window.setFrame_display(frame, true);
        }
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

/// Puts the system's dark blur behind everything else in `content`.
fn add_blur(content: &NSView) -> Retained<NSVisualEffectView> {
    let blur = NSVisualEffectView::initWithFrame(
        NSVisualEffectView::alloc(main_thread()),
        content.bounds(),
    );
    blur.setMaterial(NSVisualEffectMaterial::HUDWindow);
    blur.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    // Active even though the panel is never the main window.
    blur.setState(NSVisualEffectState::Active);
    // SAFETY: reading an AppKit constant.
    blur.setAppearance(
        NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref(),
    );
    blur.setWantsLayer(true);
    if let Some(layer) = blur.layer() {
        // SAFETY: reading a Core Animation constant.
        layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
        layer.setMasksToBounds(true);
    }
    content.addSubview_positioned_relativeTo(&blur, NSWindowOrderingMode::Below, None);
    blur
}

/// Lets the launcher's search read Chinese, Japanese, Korean and other scripts as the Latin
/// letters a user types for them. Call once at startup.
pub fn install_romanization() {
    romanization::set_transform(|text, transform| {
        // SAFETY: reading Foundation constants.
        let transform = unsafe {
            match transform {
                Transform::MandarinToLatin => NSStringTransformMandarinToLatin,
                Transform::ToLatin => NSStringTransformToLatin,
            }
        };
        NSString::from_str(text)
            .stringByApplyingTransform_reverse(transform, false)
            .map(|latin| latin.to_string())
    });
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

pub mod app_settings;

impl Panel {
    /// Applies AppKit's capture-sharing policy to this panel.
    pub fn set_shows_in_captures(&self, shows: bool) {
        use objc2_app_kit::NSWindowSharingType;
        self.window.setSharingType(if shows {
            NSWindowSharingType::ReadOnly
        } else {
            NSWindowSharingType::None
        });
    }
}

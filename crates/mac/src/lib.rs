//! Everything that touches macOS. AppKit is called on the main thread.

pub mod alarm;
mod applications;
pub mod archives;
#[cfg(target_os = "macos")]
pub use islandcast_mac_backup as backup;
#[cfg(target_os = "macos")]
pub mod bluetooth;
pub mod capture;
pub mod clipboard;
pub mod day;
mod deadline;
pub mod dictation;
pub mod downloads_extras;
mod memory;
pub mod music;
mod notifications;
pub mod script_commands;
mod settings_window;
mod shortcut;
mod symbols;
mod system_actions;
pub mod system_monitor;
pub mod system_notices;
pub mod taildrop;

use clipboard::taildrop_finder_selection;

pub use applications::{
    abbreviate_path, choose_search_scopes, expand_path, file_icon_png, is_application_installed,
    is_application_running, on_running_applications_changed, open_application, quit_all_targets,
    quit_application, running_applications, scan_applications, show_in_finder, toggle_application,
};
pub(crate) use downloads_extras::locate_executable;
pub use memory::release_memory;
pub use settings_window::SettingsWindow;
pub use shortcut::{
    ActionShortcut, KeyCapture, ShortcutError, ShortcutPhase, on_launcher_shortcut,
    set_launcher_shortcut,
};
pub use symbols::{SymbolImage, SymbolStyle, SymbolWeight, icon_style, symbol_image};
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
#[cfg(target_os = "macos")]
pub mod mac_tools;
pub mod processes;
pub mod text_items;
pub mod timer;
pub mod window_management;

pub mod emoji;
pub mod file_search;
#[cfg(unix)]
pub mod ipc;
pub mod speech;
pub mod transcription_server;
pub use shortcut::{on_command_shortcut, set_command_shortcut};
/// Above the menu bar (24) and its status items (25), below pop-up menus (101).
const ISLAND_LEVEL: NSWindowLevel = NSMainMenuWindowLevel + 2;

/// Reports whether AppKit can be called from the current thread.
pub fn is_main_thread() -> bool {
    MainThreadMarker::new().is_some()
}

/// Queues an event after the current native call returns to the main loop.
pub fn notify_host(name: &'static str) {
    post_host_notification(name, None);
}

/// Queues a main-thread event carrying a diagnostic as the notification object.
pub fn notify_host_message(name: &'static str, message: String) {
    post_host_notification(name, Some(message));
}

fn post_host_notification(name: &'static str, message: Option<String>) {
    dispatch2::DispatchQueue::main().exec_async(move || {
        let message = message.as_deref().map(NSString::from_str);
        // SAFETY: Notification delivery is on the main queue. Both strings live through delivery.
        unsafe {
            NSNotificationCenter::defaultCenter().postNotificationName_object(
                &NSString::from_str(name),
                message.as_deref().map(NSString::as_ref),
            );
        }
    });
}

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
                // An auto-hidden menu bar leaves no gap, but the camera housing stays.
                menu_bar_height: ((frame.origin.y + frame.size.height)
                    - (visible.origin.y + visible.size.height))
                    .max(screen.safeAreaInsets().top),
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
    blur: Option<Retained<NSVisualEffectView>>,
    /// The blur's corners follow the panel's height, as the resting pill's do.
    pill_radius: bool,
    outside_click: RefCell<Option<OutsideClick>>,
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
        panel.blur = Some(blur);
        panel.pill_radius = true;
        Some(panel)
    }

    /// Turns an existing panel into the launcher's: the blur sits wherever [`Self::set_outline`]
    /// puts it, so it can grow out of the pill.
    pub fn adopt_launcher(window: &impl HasWindowHandle) -> Option<Self> {
        let mut panel = Self::adopt(window)?;
        panel.blur = Some(add_blur(&*panel.window.contentView()?));
        Some(panel)
    }

    /// Clips the painted content to `outline`, in window points from the top left.
    /// The backdrop, when present, moves with it. The window's shadow follows.
    pub fn set_outline(&self, outline: Rect, radius: f64) {
        let Some(content) = self.window.contentView() else {
            return;
        };
        let frame = NSRect::new(
            NSPoint::new(
                outline.x,
                content.bounds().size.height - outline.y - outline.height,
            ),
            NSSize::new(outline.width, outline.height),
        );

        // GPUI supplies each animation frame. Core Animation must use that geometry immediately.
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        if let Some(blur) = &self.blur {
            blur.setFrame(frame);
            if let Some(layer) = blur.layer() {
                layer.setCornerRadius(radius);
            }
        }
        // GPUI composites its children and window overlays into this layer. The native blur is
        // a sibling with its own rounded clip, so it can still sample behind the window.
        if let Some(layer) = self.view.layer() {
            let mask = layer.mask().unwrap_or_else(|| {
                let mask = CALayer::new();
                mask.setBackgroundColor(Some(&NSColor::whiteColor().CGColor()));
                // SAFETY: The new mask has no superlayer, and Core Animation retains it.
                unsafe { layer.setMask(Some(&mask)) };
                mask
            });
            mask.setFrame(self.view.convertRect_fromView(frame, Some(&content)));
            mask.setCornerRadius(radius);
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
            pill_radius: false,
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
        if self.pill_radius
            && let Some(layer) = self.blur.as_ref().and_then(|blur| blur.layer())
        {
            CATransaction::begin();
            CATransaction::setDisableActions(true);
            layer.setCornerRadius(frame.size.height / 2.0);
            CATransaction::commit();
        }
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

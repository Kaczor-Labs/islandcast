// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/Service/WindowMover.swift @ 9d19a6e507efb49ab1796a47711ecf0f8acae6dc
// Tinycast/Features/WindowManagement/Service/AXScreens.swift @ 247092d7a44cec4ea52eb8e320b9cc183116409a
// Tinycast/Features/WindowManagement/Service/WindowTarget.swift @ 788237c12519a29b27635d2c1b8e18a4b7cdcbec
// Tinycast/Platform/FrontmostApp.swift @ 788237c12519a29b27635d2c1b8e18a4b7cdcbec

// Tinycast/Palette/PaletteWindowController.swift @ ea30b309809b1337a7716c4239a28a119d831fc5

//! Main-thread AppKit and Accessibility operations for window placement.

mod accessibility;
pub mod shortcuts;

mod recorder;
mod space;
pub use crate::deadline::MainWake;
pub use recorder::{Recorder, RecorderEvent};

use std::ptr;

use islandcast_core::Rect;
use islandcast_core::window_management::{
    ExitFullscreen, Screen, SpaceDirection, WindowBackend, WindowState, appkit_to_global,
    display_top,
};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSRunningApplication, NSScreen, NSWindow,
    NSWindowCollectionBehavior, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use self::accessibility::{EnhancedUiGuard, ExternalWindow, request_accessibility};

/// The application and native key window remembered before showing an overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FocusSnapshot {
    own: Option<isize>,
    external: Option<RunningApp>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RunningApp {
    pid: i32,
    launched_at: Option<f64>,
}

impl RunningApp {
    fn capture(app: &NSRunningApplication) -> Self {
        Self {
            pid: app.processIdentifier(),
            launched_at: app
                .launchDate()
                .map(|date| date.timeIntervalSinceReferenceDate()),
        }
    }

    fn is_running(self) -> bool {
        self.launched_at.is_some()
            && NSRunningApplication::runningApplicationWithProcessIdentifier(self.pid)
                .is_some_and(|app| !app.isTerminated() && Self::capture(&app) == self)
    }
}

/// A selected window, held across a possible native fullscreen transition.
#[derive(Debug)]
pub struct SelectedWindow(Surface);

#[derive(Debug)]
enum Surface {
    Own(Retained<NSWindow>),
    External(ExternalWindow),
}

impl PartialEq for SelectedWindow {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Surface::Own(left), Surface::Own(right)) => ptr::eq(&**left, &**right),
            (Surface::External(left), Surface::External(right)) => left == right,
            _ => false,
        }
    }
}

/// Keeps a target's enhanced Accessibility behavior restored on every resize exit path.
#[derive(Debug)]
#[must_use]
pub struct ResizeGuard {
    _enhanced_ui: Option<EnhancedUiGuard>,
}

/// Main-thread window operations used by the core runner.
#[derive(Debug)]
pub struct MacWindowBackend {
    main: MainThreadMarker,
    global_top: f64,
}

impl MacWindowBackend {
    /// Acquires the main-thread window backend when called from the AppKit thread.
    pub fn new() -> Option<Self> {
        Some(Self {
            main: MainThreadMarker::new()?,
            global_top: 0.0,
        })
    }

    /// Remembers focus for a later invocation without accessing another application's windows.
    pub fn capture_focus(&self) -> FocusSnapshot {
        let key = NSApplication::sharedApplication(self.main).keyWindow();
        let workspace = NSWorkspace::sharedWorkspace();
        let own_pid = NSRunningApplication::currentApplication().processIdentifier();
        let front = workspace.frontmostApplication();
        let front = if key.is_none()
            && front
                .as_ref()
                .is_some_and(|app| app.processIdentifier() == own_pid)
        {
            workspace.menuBarOwningApplication().or(front)
        } else {
            front
        };
        FocusSnapshot {
            own: key.map(|window| window.windowNumber()),
            external: front
                .filter(|app| app.processIdentifier() != own_pid)
                .as_deref()
                .map(RunningApp::capture),
        }
    }

    /// Gives focus back to the window or application remembered before the launcher opened.
    pub fn restore_focus(&self, focus: FocusSnapshot) {
        let own = focus.own.and_then(|number| {
            NSApplication::sharedApplication(self.main).windowWithWindowNumber(number)
        });
        if let Some(window) = own.filter(|window| window.isVisible()) {
            window.makeKeyAndOrderFront(None);
        } else if let Some(app) = focus
            .external
            .filter(|app| app.is_running())
            .and_then(|app| NSRunningApplication::runningApplicationWithProcessIdentifier(app.pid))
        {
            app.activateWithOptions(NSApplicationActivationOptions::empty());
        }
    }

    /// Returns the main screen's usable dimensions for a custom size editor snapshot.
    pub fn editor_reference_size(&self) -> Option<(f64, f64)> {
        let size = NSScreen::mainScreen(self.main)?.visibleFrame().size;
        Some((size.width, size.height))
    }
}

impl WindowBackend for MacWindowBackend {
    type Window = SelectedWindow;
    type Focus = FocusSnapshot;
    type ResizeGuard = ResizeGuard;

    fn target(&mut self, focus: Option<&FocusSnapshot>) -> Option<SelectedWindow> {
        let focus = focus.copied().unwrap_or_else(|| self.capture_focus());
        let own = focus
            .own
            .and_then(|number| {
                NSApplication::sharedApplication(self.main).windowWithWindowNumber(number)
            })
            .and_then(|window| {
                if placeable(&window) {
                    Some(window)
                } else {
                    window.parentWindow().filter(|parent| placeable(parent))
                }
            });
        if let Some(window) = own {
            return Some(SelectedWindow(Surface::Own(window)));
        }
        let app = focus.external?;
        if !app.is_running() || !request_accessibility() || !app.is_running() {
            return None;
        }
        ExternalWindow::focused(app.pid).map(|window| SelectedWindow(Surface::External(window)))
    }

    fn screens(&mut self) -> Vec<Screen> {
        let screens = NSScreen::screens(self.main);
        let frames: Vec<_> = screens
            .iter()
            .map(|screen| {
                (
                    from_native(screen.frame()),
                    from_native(screen.visibleFrame()),
                )
            })
            .collect();
        self.global_top = display_top(frames.iter().map(|(frame, _)| *frame));
        frames
            .into_iter()
            .map(|(frame, visible)| Screen {
                frame: appkit_to_global(frame, self.global_top),
                visible: appkit_to_global(visible, self.global_top),
            })
            .collect()
    }

    fn state(&mut self, window: &SelectedWindow) -> Option<WindowState> {
        let frame = self.frame(window)?;
        match &window.0 {
            Surface::Own(window) => {
                let style = window.styleMask();
                Some(WindowState {
                    frame,
                    can_move: window.isMovable(),
                    fullscreen: Some(style.contains(NSWindowStyleMask::FullScreen)),
                })
            }
            Surface::External(window) => Some(WindowState {
                frame,
                can_move: window.can_move(),
                fullscreen: window.fullscreen(),
            }),
        }
    }

    fn can_resize(&mut self, window: &SelectedWindow) -> bool {
        match &window.0 {
            Surface::Own(window) => window.styleMask().contains(NSWindowStyleMask::Resizable),
            Surface::External(window) => window.can_resize(),
        }
    }

    fn frame(&mut self, window: &SelectedWindow) -> Option<Rect> {
        match &window.0 {
            Surface::Own(window) if window.isVisible() => Some(appkit_to_global(
                from_native(window.frame()),
                self.global_top,
            )),
            Surface::Own(_) => None,
            Surface::External(window) => window.frame(),
        }
    }

    fn fullscreen_during_transition(&mut self, window: &SelectedWindow) -> Option<bool> {
        match &window.0 {
            Surface::Own(window) => {
                Some(window.styleMask().contains(NSWindowStyleMask::FullScreen))
            }
            Surface::External(window) => window.fullscreen_during_transition(),
        }
    }

    fn fullscreen(&mut self, window: &SelectedWindow) -> Option<bool> {
        match &window.0 {
            Surface::Own(window) => {
                Some(window.styleMask().contains(NSWindowStyleMask::FullScreen))
            }
            Surface::External(window) => window.fullscreen(),
        }
    }

    fn exit_fullscreen(&mut self, window: &SelectedWindow) -> ExitFullscreen {
        request_fullscreen(window, false)
    }

    fn enter_fullscreen(&mut self, window: &SelectedWindow) -> ExitFullscreen {
        request_fullscreen(window, true)
    }

    fn switch_space(&mut self, direction: SpaceDirection) -> bool {
        space::switch_space(direction)
    }

    fn prepare_resize(&mut self, window: &SelectedWindow) -> ResizeGuard {
        let guard = match &window.0 {
            Surface::Own(_) => None,
            Surface::External(window) => window.suppress_enhanced_ui(),
        };
        ResizeGuard {
            _enhanced_ui: guard,
        }
    }

    fn set_frame(&mut self, window: &SelectedWindow, frame: Rect) -> Option<bool> {
        let Surface::Own(window) = &window.0 else {
            return None;
        };
        let frame = appkit_to_global(frame, self.global_top);
        window.setFrame_display(
            NSRect::new(
                NSPoint::new(frame.x, frame.y),
                NSSize::new(frame.width, frame.height),
            ),
            true,
        );
        Some(true)
    }

    fn set_position(&mut self, window: &SelectedWindow, x: f64, y: f64) -> bool {
        match &window.0 {
            Surface::Own(window) => {
                let current_height = window.frame().size.height;
                window.setFrameOrigin(NSPoint::new(x, self.global_top - y - current_height));
                true
            }
            Surface::External(window) => window.set_position(x, y),
        }
    }

    fn set_size(&mut self, window: &SelectedWindow, width: f64, height: f64) {
        if let Surface::External(window) = &window.0 {
            window.set_size(width, height);
        }
    }
}

fn placeable(window: &NSWindow) -> bool {
    window.isVisible() && window.isMovable() && window.canBecomeMainWindow()
}

fn from_native(rect: NSRect) -> Rect {
    Rect {
        x: rect.origin.x,
        y: rect.origin.y,
        width: rect.size.width,
        height: rect.size.height,
    }
}

fn request_fullscreen(window: &SelectedWindow, wanted: bool) -> ExitFullscreen {
    match &window.0 {
        Surface::Own(window) => {
            let style = window.styleMask();
            let blocked = NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::FullScreenNone;
            if !style.contains(NSWindowStyleMask::Resizable)
                || window.collectionBehavior().intersects(blocked)
            {
                return ExitFullscreen::Unavailable;
            }
            if style.contains(NSWindowStyleMask::FullScreen) != wanted {
                window.toggleFullScreen(None);
            }
            ExitFullscreen::Accepted
        }
        Surface::External(window) => window.request_fullscreen(wanted),
    }
}

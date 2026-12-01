//! A panel keeps its view as first responder and clips its painted content offscreen.
//!
//! Runs without the test harness: AppKit needs the main thread, which the harness keeps.

use std::ptr::NonNull;

use islandcast_core::Rect;
use islandcast_core::island::{PILL_HEIGHT, PILL_WIDTH};
use islandcast_core::launcher::{PANEL_HEIGHT, PANEL_WIDTH};
use islandcast_core::settings::{WINDOW_HEIGHT, WINDOW_WIDTH};
use islandcast_mac::{Panel, SettingsWindow, capture};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSPanel, NSResponder, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;
use raw_window_handle::{
    AppKitWindowHandle, HandleError, HasWindowHandle, RawWindowHandle, WindowHandle,
};

const PANEL_RADIUS: f64 = 26.0;

define_class!(
    // SAFETY: NSView has no subclassing requirements, and the class adds no state.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "IslandcastTestKeyView"]
    struct KeyView;

    impl KeyView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }
    }
);

/// Stands in for a gpui window, which hands out the view it draws into.
struct Window(Retained<KeyView>);

impl HasWindowHandle for Window {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = AppKitWindowHandle::new(NonNull::from(&*self.0).cast());
        // SAFETY: the view lives as long as `self`, which the handle borrows.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::AppKit(handle)) })
    }
}

fn window(thread: MainThreadMarker, width: f64, height: f64) -> (Retained<NSPanel>, Window) {
    let frame = NSRect::new(NSPoint::ZERO, NSSize::new(width, height));
    // What gpui gives a pop-up window that asks for no title bar.
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::FullSizeContentView
        | NSWindowStyleMask::NonactivatingPanel;
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(thread),
        frame,
        style,
        NSBackingStoreType::Buffered,
        // Allocate the window number that capture::surface needs, without ordering it onscreen.
        false,
    );
    let view = attach_view(&panel, frame, thread);
    (panel, view)
}

fn attach_view(window: &NSWindow, frame: NSRect, thread: MainThreadMarker) -> Window {
    // SAFETY: `initWithFrame:` is NSView's designated initializer, and KeyView adds no state.
    let view: Retained<KeyView> =
        unsafe { msg_send![KeyView::alloc(thread), initWithFrame: frame] };
    view.setWantsLayer(true);
    view.setAutoresizingMask(
        objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable
            | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    window
        .contentView()
        .expect("a new panel has a content view")
        .addSubview(&view);
    Window(view)
}

fn main() {
    let thread = MainThreadMarker::new().expect("a test without a harness runs on the main thread");
    let (panel, view) = window(thread, PANEL_WIDTH, PANEL_HEIGHT);
    let responder: &NSResponder = &view.0;
    assert!(
        panel.makeFirstResponder(Some(responder)),
        "the view takes the keyboard before the window is adopted"
    );

    let launcher = Panel::adopt_launcher(&view).expect("the launcher is a panel");

    let holder = panel
        .firstResponder()
        .expect("a window has a first responder");
    assert!(
        std::ptr::eq(&raw const *holder, &raw const *responder),
        "typed text goes to {holder:?}, not to the view"
    );
    assert!(!panel.isVisible(), "the launcher stays offscreen");
    grow("launcher", &launcher, &view, PANEL_WIDTH, PANEL_HEIGHT);

    let frame = NSRect::new(NSPoint::ZERO, NSSize::new(WINDOW_WIDTH, WINDOW_HEIGHT));
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Resizable
        | NSWindowStyleMask::FullSizeContentView;
    // SAFETY: Rust owns this test window, and we disable AppKit's implicit release immediately.
    let titled = unsafe {
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(thread),
            frame,
            style,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        window
    };
    let view = attach_view(&titled, frame, thread);
    let settings = SettingsWindow::adopt(&view).expect("Settings is a titled window");
    assert!(!settings.is_open(), "Settings stays offscreen");
    assert_eq!(titled.styleMask(), style);
    assert_eq!(titled.level(), 0, "Settings is at the normal window level");

    let (width, height) = (640.0, 480.0);
    let (panel, view) = window(thread, width, height);
    let (editor, _) = capture::surface(&view).expect("the editor is a capture panel");
    let outline = Rect {
        x: 0.0,
        y: 0.0,
        width,
        height,
    };
    let layer = painted_layer(&view);
    editor.set_outline(outline, PANEL_RADIUS);
    assert!(!panel.isVisible(), "the editor stays offscreen");
    check_pixels("editor", &layer, outline);
}

fn grow(name: &str, panel: &Panel, view: &Window, width: f64, height: f64) {
    let layer = painted_layer(view);
    let pill_radius = PILL_HEIGHT / 2.0;
    for progress in [0.0, 0.25, 0.6, 1.0, 0.25] {
        let frame_width = PILL_WIDTH + (width - PILL_WIDTH) * progress;
        let outline = Rect {
            x: (width - frame_width) / 2.0,
            y: 0.0,
            width: frame_width,
            height: PILL_HEIGHT + (height - PILL_HEIGHT) * progress,
        };
        panel.set_outline(
            outline,
            pill_radius + (PANEL_RADIUS - pill_radius) * progress,
        );
        check_pixels(
            &format!("{name} at {:.0}%", progress * 100.0),
            &layer,
            outline,
        );
    }
}

fn painted_layer(view: &Window) -> Retained<CALayer> {
    // Stand-ins for the GPUI frame and the dialog scrim, both covering the window.
    let layer = view.0.layer().expect("the test view is layer-backed");
    layer.setBackgroundColor(Some(&NSColor::whiteColor().CGColor()));
    let overlay = CALayer::new();
    overlay.setFrame(layer.bounds());
    overlay.setBackgroundColor(Some(&NSColor::blackColor().CGColor()));
    overlay.setOpacity(0.5);
    layer.addSublayer(&overlay);
    layer
}

fn check_pixels(label: &str, layer: &CALayer, outline: Rect) {
    let scale = 2.0;
    let bounds = layer.bounds();
    let width = (bounds.size.width * scale) as usize;
    let height = (bounds.size.height * scale) as usize;
    let mut pixels = vec![0u8; width * height * 4];
    let rgb = CGColorSpace::new_device_rgb().expect("device RGB color space");
    // SAFETY: The buffer has four bytes per pixel and outlives the context.
    let context = unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            width,
            height,
            8,
            width * 4,
            Some(&rgb),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }
    .expect("RGBA bitmap context");
    CGContext::scale_ctm(Some(&context), scale, scale);
    layer.renderInContext(&context);
    drop(context);

    let alpha =
        |x: f64, y: f64| pixels[((y * scale) as usize * width + (x * scale) as usize) * 4 + 3];
    let left = outline.x + 1.0;
    let right = outline.x + outline.width - 1.0;
    let top = outline.y + 1.0;
    let bottom = outline.y + outline.height - 1.0;
    let corners = [
        alpha(left, top),
        alpha(right, top),
        alpha(left, bottom),
        alpha(right, bottom),
    ];
    let center = outline.x + outline.width / 2.0;
    let edge = alpha(center, top);
    println!("{label}: corner alpha {corners:?}, top edge alpha {edge}");
    assert_eq!(corners, [0; 4], "{label}: rounded corners are clear");
    assert_eq!(edge, 255, "{label}: the top of the panel stays painted");
    if outline.height < bounds.size.height {
        assert_eq!(
            alpha(center, bounds.size.height - 1.0),
            0,
            "{label}: the area below the panel is clear"
        );
    }
}

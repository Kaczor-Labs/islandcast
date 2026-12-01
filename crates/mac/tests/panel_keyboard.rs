//! A window taken over as a panel still gives typed text to its view.
//!
//! Runs without the test harness: AppKit needs the main thread, which the harness keeps.

use std::ptr::NonNull;

use islandcast_mac::Panel;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSBackingStoreType, NSPanel, NSResponder, NSView, NSWindowStyleMask};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use raw_window_handle::{
    AppKitWindowHandle, HandleError, HasWindowHandle, RawWindowHandle, WindowHandle,
};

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

fn main() {
    let thread = MainThreadMarker::new().expect("a test without a harness runs on the main thread");
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(200.0, 100.0));
    // What gpui gives a pop-up window that asks for no title bar.
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::FullSizeContentView
        | NSWindowStyleMask::NonactivatingPanel;
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(thread),
        frame,
        style,
        NSBackingStoreType::Buffered,
        true,
    );
    // SAFETY: `initWithFrame:` is NSView's designated initializer, and KeyView adds no state.
    let view: Retained<KeyView> =
        unsafe { msg_send![KeyView::alloc(thread), initWithFrame: frame] };
    panel
        .contentView()
        .expect("a new panel has a content view")
        .addSubview(&view);
    let responder: &NSResponder = &view;
    assert!(
        panel.makeFirstResponder(Some(responder)),
        "the view takes the keyboard before the window is adopted"
    );

    let _panel = Panel::adopt_launcher(&Window(view.clone())).expect("the window is a panel");

    let holder = panel
        .firstResponder()
        .expect("a window has a first responder");
    assert!(
        std::ptr::eq(&raw const *holder, &raw const *responder),
        "typed text goes to {holder:?}, not to the view"
    );
}

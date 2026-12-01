// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/UI/FileSearchList.swift (FileSearchResult.rowDrag).

use std::cell::RefCell;

use islandcast_core::file_search::Hit;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession,
    NSDraggingSource, NSEventType, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL,
};

type Completion = RefCell<Option<Box<dyn FnOnce(bool)>>>;

define_class!(
    // SAFETY: This main-thread-only source implements the documented AppKit drag callbacks.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Completion]
    #[name = "IslandcastFileDragSource"]
    struct Source;

    unsafe impl NSObjectProtocol for Source {}

    unsafe impl NSDraggingSource for Source {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn operations(&self, _: &NSDraggingSession, _: NSDraggingContext) -> NSDragOperation {
            NSDragOperation::Copy
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn ended(&self, _: &NSDraggingSession, _: NSPoint, operation: NSDragOperation) {
            if let Some(done) = self.ivars().take() {
                done(operation == NSDragOperation::Copy);
            }
        }
    }
);

/// Retains the native drag source while AppKit owns the gesture.
pub struct Drag {
    _source: Retained<Source>,
    _session: Retained<NSDraggingSession>,
}

impl Drag {
    pub fn start(
        hit: &Hit,
        panel: &crate::Panel,
        done: impl FnOnce(bool) + 'static,
    ) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let event = NSApplication::sharedApplication(mtm).currentEvent()?;
        if event.r#type() != NSEventType::LeftMouseDragged {
            return None;
        }
        let view = panel.window.contentView()?;
        let url = NSURL::from_path(&hit.path, hit.directory, None)?;
        let item = NSDraggingItem::initWithPasteboardWriter(
            NSDraggingItem::alloc(),
            ProtocolObject::from_ref(url.as_ref()),
        );
        let icon = NSWorkspace::sharedWorkspace()
            .iconForFile(&NSString::from_str(&hit.path.to_string_lossy()));
        let point = view.convertPoint_fromView(event.locationInWindow(), None);
        let side = 32.0;
        let frame = NSRect::new(
            NSPoint::new(point.x - side / 2.0, point.y - side / 2.0),
            NSSize::new(side, side),
        );
        // SAFETY: The dragging contents are the image AppKit expects. NSObject initializes our
        // source after objc2 has set its completion state.
        let source: Retained<Source> = unsafe {
            item.setDraggingFrame_contents(frame, Some(&icon));
            msg_send![
                super(Source::alloc(mtm).set_ivars(RefCell::new(Some(Box::new(done))))),
                init
            ]
        };
        let items = NSArray::<NSDraggingItem>::from_slice(&[&item]);
        let session = view.beginDraggingSessionWithItems_event_source(
            &items,
            &event,
            ProtocolObject::from_ref(source.as_ref()),
        );
        session.setAnimatesToStartingPositionsOnCancelOrFail(true);
        Some(Self {
            _source: source,
            _session: session,
        })
    }
}

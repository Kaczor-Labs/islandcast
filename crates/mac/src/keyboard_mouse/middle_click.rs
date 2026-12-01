// Ported from Vorssaint Utils 89d2626 (GPL-3.0-or-later), Copyright (C) 2026 Vorssaint:
// Sources/Vorssaint/Services/MiddleClick/MiddleClickService.swift
// Rebuilding input on wake and hotplug, posting the tap's click and rewriting a press.

use std::ffi::{CStr, c_char, c_void};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use dispatch2::DispatchQueue;
use islandcast_core::keyboard_mouse::middle_click::{
    ButtonEvent, ClickDecision, Engine, MiddleButton, Sink,
};
use islandcast_core::keyboard_mouse::{Feature, tap_policy};
use objc2_app_kit::NSWorkspaceDidWakeNotification;
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventType,
    CGMouseButton,
};

use super::context::Context;
use super::drag_monitor::DragMonitor;
use super::system::{self, Observation, Observe};
use super::tap::{Callback, EVENT_TAG, Handler, Id, Tap, Verdict};
use super::touch_source::{MultitouchSource, TouchSource};

/// The defaults domains of the built-in and the Bluetooth trackpad.
const TRACKPAD_DOMAINS: [&str; 2] = [
    "com.apple.AppleMultitouchTrackpad",
    "com.apple.driver.AppleBluetoothMultitouch.trackpad",
];

/// Receives the Three Finger Drag setting.
pub(super) type DragChanged = Arc<dyn Fn(bool) + Send + Sync>;
/// Reports Three Finger Drag at once and on every change, until its registration is dropped.
pub(super) type ObserveDrag = Box<dyn Fn(DragChanged) -> Observation + Send + Sync>;

/// The system side of trackpad middle click, injected so a test can fake it.
pub(super) struct MiddleClickSystem {
    pub(super) clock: Box<dyn Fn() -> f64 + Send + Sync>,
    pub(super) seconds_since_key_down: Box<dyn Fn() -> f64 + Send + Sync>,
    pub(super) post: Box<dyn Fn(MiddleButton) + Send + Sync>,
    /// A fresh frame reader, or none where the system has no such source.
    pub(super) make_source: Box<dyn Fn() -> Option<Box<dyn TouchSource>> + Send + Sync>,
    pub(super) observe_drag: ObserveDrag,
    pub(super) observe_wake: Observe,
    /// A multitouch device arrived or left.
    pub(super) observe_devices: Observe,
}

impl MiddleClickSystem {
    pub(super) fn live() -> Self {
        Self {
            clock: Box::new(system::uptime),
            seconds_since_key_down: Box::new(|| {
                CGEventSource::seconds_since_last_event_type(
                    CGEventSourceStateID::CombinedSessionState,
                    CGEventType::KeyDown,
                )
            }),
            post: Box::new(post),
            make_source: Box::new(|| {
                MultitouchSource::new().map(|source| Box::new(source) as Box<dyn TouchSource>)
            }),
            observe_drag: Box::new(|changed| {
                Observation::new(DragMonitor::new(&TRACKPAD_DOMAINS, changed))
            }),
            observe_wake: Box::new(|callback| {
                // SAFETY: AppKit exports this immutable notification name for the process
                // lifetime.
                let name = unsafe { NSWorkspaceDidWakeNotification };
                system::observe_workspace(name, callback)
            }),
            observe_devices: Box::new(|callback| Observation::new(DeviceWatcher::new(callback))),
        }
    }
}

/// Whether trackpad frames can be read on this system.
pub(super) fn is_available() -> bool {
    MultitouchSource::is_available()
}

// Posted at the HID tap so the window server routes it to the window under the pointer.
fn post(button: MiddleButton) {
    let kind = match button {
        MiddleButton::Down => CGEventType::OtherMouseDown,
        MiddleButton::Up => CGEventType::OtherMouseUp,
    };
    let location =
        CGEvent::new(None).map_or(CGPoint::ZERO, |event| CGEvent::location(Some(&event)));
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState);
    let Some(event) =
        CGEvent::new_mouse_event(source.as_deref(), kind, location, CGMouseButton::Center)
    else {
        return;
    };
    CGEvent::set_integer_value_field(Some(&event), CGEventField::EventSourceUserData, EVENT_TAG);
    CGEvent::set_integer_value_field(Some(&event), CGEventField::MouseEventClickState, 1);
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
}

fn button(kind: CGEventType) -> Option<ButtonEvent> {
    match kind {
        CGEventType::LeftMouseDown => Some(ButtonEvent::Down),
        CGEventType::LeftMouseDragged => Some(ButtonEvent::Drag),
        CGEventType::LeftMouseUp => Some(ButtonEvent::Up),
        _ => None,
    }
}

// A rewritten event keeps the window the window server routed it to; a newly posted one has none.
pub(super) fn rewrite(event: &CGEvent, decision: ClickDecision) {
    let kind = match decision {
        ClickDecision::Down => CGEventType::OtherMouseDown,
        ClickDecision::Drag => CGEventType::OtherMouseDragged,
        ClickDecision::Up => CGEventType::OtherMouseUp,
        ClickDecision::Pass | ClickDecision::Swallow => return,
    };
    CGEvent::set_type(Some(event), kind);
    CGEvent::set_integer_value_field(
        Some(event),
        CGEventField::MouseEventButtonNumber,
        i64::from(CGMouseButton::Center.0),
    );
}

struct Inner {
    engine: Arc<Engine>,
    make_source: Box<dyn Fn() -> Option<Box<dyn TouchSource>> + Send + Sync>,
    running: Mutex<Running>,
}

#[derive(Default)]
struct Running {
    started: bool,
    source: Option<Box<dyn TouchSource>>,
}

impl Inner {
    fn running(&self) -> MutexGuard<'_, Running> {
        self.running.lock().expect("middle click lock poisoned")
    }

    fn restart_source(&self) {
        let mut running = self.running();
        if !running.started {
            return;
        }
        self.engine.reset();
        self.start_source(&mut running);
    }

    fn start_source(&self, running: &mut Running) {
        // The stopped reader is released only once its successor exists, so the framework stays
        // loaded in between.
        let mut stopped = running.source.take();
        if let Some(source) = &mut stopped {
            source.stop();
        }
        let engine = self.engine.clone();
        let sink: Sink = Arc::new(move |device, points, time| engine.frame(device, points, time));
        running.source =
            (self.make_source)().and_then(|mut source| source.start(sink).then_some(source));
    }
}

pub(super) struct MiddleClick {
    inner: Arc<Inner>,
    context: Context,
    observe_drag: ObserveDrag,
    observe_wake: Observe,
    observe_devices: Observe,
    tap_token: Option<Id>,
    observers: Vec<Observation>,
}

impl MiddleClick {
    pub(super) fn new(context: Context, system: MiddleClickSystem) -> Self {
        Self {
            inner: Arc::new(Inner {
                engine: Arc::new(Engine::new(
                    system.clock,
                    system.seconds_since_key_down,
                    system.post,
                )),
                make_source: system.make_source,
                running: Mutex::default(),
            }),
            context,
            observe_drag: system.observe_drag,
            observe_wake: system.observe_wake,
            observe_devices: system.observe_devices,
            tap_token: None,
            observers: Vec::new(),
        }
    }

    pub(super) fn start(&mut self) {
        if self.tap_token.is_some() {
            return;
        }
        let engine = &self.inner.engine;
        let drag_monitor = (self.observe_drag)({
            let engine = engine.clone();
            Arc::new(move |enabled| engine.set_drag_enabled(enabled))
        });
        engine.activate();
        {
            let mut running = self.inner.running();
            running.started = true;
            self.inner.start_source(&mut running);
        }
        let mask = [
            CGEventType::LeftMouseDown,
            CGEventType::LeftMouseDragged,
            CGEventType::LeftMouseUp,
        ]
        .into_iter()
        .fold(0, |mask, kind| mask | tap_policy::mask(kind.0));
        let handler = {
            let engine = engine.clone();
            move |kind: CGEventType, event: &CGEvent| {
                let Some(button) = button(kind) else {
                    return Verdict::Pass;
                };
                let decision = engine.handle(button);
                rewrite(event, decision);
                if decision == ClickDecision::Swallow {
                    Verdict::Swallow
                } else {
                    Verdict::Pass
                }
            }
        };
        self.tap_token = Some(self.context.subscribe(Tap {
            feature: Feature::TrackpadMiddleClick,
            mask,
            skips_synthetic: true,
            handler: Handler::Synchronous(Arc::new(handler)),
            reset: Some({
                let engine = engine.clone();
                Arc::new(move || engine.reset())
            }),
        }));
        let restart = |inner: &Arc<Inner>| -> Callback {
            let weak: Weak<Inner> = Arc::downgrade(inner);
            Arc::new(move || {
                if let Some(inner) = weak.upgrade() {
                    inner.restart_source();
                }
            })
        };
        self.observers = vec![
            drag_monitor,
            // Sleep invalidates the multitouch devices, and the device list is only read at start.
            (self.observe_wake)(restart(&self.inner)),
            (self.observe_devices)(restart(&self.inner)),
        ];
    }

    pub(super) fn stop(&mut self) {
        let Some(tap_token) = self.tap_token.take() else {
            return;
        };
        self.inner.engine.deactivate();
        self.context.unsubscribe(tap_token);
        self.observers.clear();
        let mut running = self.inner.running();
        running.started = false;
        if let Some(mut source) = running.source.take() {
            source.stop();
        }
    }
}

// MARK: Device arrival and removal

type IoIterator = u32;
type MatchingCallback = unsafe extern "C" fn(*mut c_void, IoIterator);

const KERN_SUCCESS: i32 = 0;
const FIRST_MATCH: &CStr = c"IOServiceFirstMatch";
const TERMINATED: &CStr = c"IOServiceTerminate";

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IONotificationPortCreate(main_port: u32) -> *mut c_void;
    fn IONotificationPortSetDispatchQueue(port: *mut c_void, queue: &DispatchQueue);
    fn IONotificationPortDestroy(port: *mut c_void);
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceAddMatchingNotification(
        port: *mut c_void,
        notification_type: *const c_char,
        matching: *mut c_void,
        callback: MatchingCallback,
        context: *mut c_void,
        iterator: *mut IoIterator,
    ) -> i32;
    fn IOIteratorNext(iterator: IoIterator) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
}

/// Calls back whenever a multitouch device arrives or leaves, so a new trackpad is read at once.
struct DeviceWatcher {
    /// Boxed so the pointer `IOKit` holds stays put.
    relay: Box<Callback>,
    port: *mut c_void,
    iterators: Vec<IoIterator>,
}

impl DeviceWatcher {
    fn new(changed: Callback) -> Self {
        let mut watcher = Self {
            relay: Box::new(changed),
            port: std::ptr::null_mut(),
            iterators: Vec::new(),
        };
        // SAFETY: 0 is the default main port; a null port is handled.
        let port = unsafe { IONotificationPortCreate(0) };
        if port.is_null() {
            return watcher;
        }
        // SAFETY: the port was just created and the main queue lives forever.
        unsafe { IONotificationPortSetDispatchQueue(port, DispatchQueue::main()) };
        watcher.port = port;
        let context: *mut c_void = std::ptr::from_ref::<Callback>(&watcher.relay)
            .cast_mut()
            .cast();
        for kind in [FIRST_MATCH, TERMINATED] {
            // SAFETY: the class name is NUL-terminated.
            let matching = unsafe { IOServiceMatching(c"AppleMultitouchDevice".as_ptr()) };
            if matching.is_null() {
                continue;
            }
            let mut iterator: IoIterator = 0;
            // SAFETY: the call consumes one reference to the matching dictionary, and the
            // context outlives the port, which `drop` destroys first.
            let result = unsafe {
                IOServiceAddMatchingNotification(
                    port,
                    kind.as_ptr(),
                    matching,
                    device_changed,
                    context,
                    &raw mut iterator,
                )
            };
            if result != KERN_SUCCESS {
                continue;
            }
            drain(iterator);
            watcher.iterators.push(iterator);
        }
        watcher
    }
}

impl Drop for DeviceWatcher {
    fn drop(&mut self) {
        for iterator in &self.iterators {
            // SAFETY: each iterator was handed to us by IOKit and is released once.
            unsafe { IOObjectRelease(*iterator) };
        }
        if !self.port.is_null() {
            // SAFETY: the port was created in `new` and is destroyed once.
            unsafe { IONotificationPortDestroy(self.port) };
        }
    }
}

unsafe extern "C" fn device_changed(context: *mut c_void, iterator: IoIterator) {
    drain(iterator);
    // SAFETY: the context is the watcher's boxed callback, alive until its port is destroyed.
    let Some(relay) = (unsafe { context.cast::<Callback>().as_ref() }) else {
        return;
    };
    let relay = relay.clone();
    DispatchQueue::main().exec_async(move || relay());
}

// An iterator left undrained never fires again.
fn drain(iterator: IoIterator) {
    loop {
        // SAFETY: the iterator is live; each entry it returns is released at once.
        let entry = unsafe { IOIteratorNext(iterator) };
        if entry == 0 {
            break;
        }
        // SAFETY: the entry was just handed to us with one reference.
        unsafe { IOObjectRelease(entry) };
    }
}

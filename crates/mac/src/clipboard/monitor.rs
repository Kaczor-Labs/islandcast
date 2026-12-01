// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/Service/ClipboardManager.swift.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Duration;

use block2::RcBlock;
use islandcast_core::clipboard::{HISTORY_INTERVAL, HISTORY_TOLERANCE};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2_app_kit::{
    NSWorkspace, NSWorkspaceSessionDidBecomeActiveNotification,
    NSWorkspaceSessionDidResignActiveNotification,
};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSOperationQueue, NSRunLoop, NSRunLoopCommonModes,
    NSTimer,
};

/// An event delivered to the owner of the History store on its main thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureEvent {
    Baseline,
    Poll,
    Stop,
}

/// The native poll timer and session observers, installed only by an opted-in caller.
pub struct HistoryMonitor {
    state: Rc<State>,
    center: Retained<NSNotificationCenter>,
    observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

struct State {
    callback: Box<dyn Fn(CaptureEvent)>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    enabled: Cell<bool>,
    active: Cell<bool>,
}

impl std::fmt::Debug for HistoryMonitor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HistoryMonitor")
            .field("enabled", &self.state.enabled.get())
            .field("active", &self.state.active.get())
            .finish_non_exhaustive()
    }
}

impl HistoryMonitor {
    /// Observes session changes on the main thread, with the timer initially disabled.
    pub fn install(session: Session, callback: impl Fn(CaptureEvent) + 'static) -> Option<Self> {
        MainThreadMarker::new()?;
        let state = Rc::new(State {
            callback: Box::new(callback),
            timer: RefCell::new(None),
            enabled: Cell::new(false),
            active: Cell::new(session == Session::Active),
        });
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        // SAFETY: both notification names are immutable AppKit constants.
        let names = unsafe {
            [
                (NSWorkspaceSessionDidBecomeActiveNotification, true),
                (NSWorkspaceSessionDidResignActiveNotification, false),
            ]
        };
        Some(register(state, center, names))
    }

    /// Starts or stops polling and emits a fresh baseline on enable.
    pub fn set_enabled(&self, session: Polling) {
        self.state.enabled.set(session == Polling::Enabled);
        self.state.refresh();
    }
}

impl Drop for HistoryMonitor {
    fn drop(&mut self) {
        self.state.enabled.set(false);
        self.state.stop_timer();
        for observer in &self.observers {
            let observer: &AnyObject = (**observer).as_ref();
            // SAFETY: these are the observer tokens created by the same notification center.
            unsafe { self.center.removeObserver(observer) };
        }
    }
}

/// Initially observed GUI session state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    Active,
    Inactive,
}

/// Whether the caller has enabled the history capture timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Polling {
    Enabled,
    Disabled,
}

fn register(
    state: Rc<State>,
    center: Retained<NSNotificationCenter>,
    names: [(&objc2_foundation::NSString, bool); 2],
) -> HistoryMonitor {
    let queue = NSOperationQueue::mainQueue();
    let mut observers = Vec::new();
    for (name, active) in names {
        let state = Rc::downgrade(&state);
        let block = RcBlock::new(move |_: NonNull<NSNotification>| {
            if let Some(state) = state.upgrade() {
                state.active.set(active);
                state.refresh();
            }
        });
        // SAFETY: the notification center delivers on the main queue, where the state was created.
        observers.push(unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(name),
                None,
                Some(&queue),
                &block,
            )
        });
    }
    HistoryMonitor {
        state,
        center,
        observers,
    }
}

impl State {
    fn refresh(self: &Rc<Self>) {
        if !(self.active.get() && self.enabled.get()) {
            self.stop_timer();
            return;
        }
        if self.timer.borrow().is_some() {
            return;
        }
        let state = Rc::downgrade(self);
        let block = RcBlock::new(move |_: NonNull<NSTimer>| {
            if let Some(state) = state.upgrade() {
                (state.callback)(CaptureEvent::Poll);
            }
        });
        // SAFETY: the timer is installed in the main run loop only, and the block runs there.
        let timer = unsafe {
            NSTimer::timerWithTimeInterval_repeats_block(
                HISTORY_INTERVAL.as_secs_f64(),
                true,
                &block,
            )
        };
        timer.setTolerance(HISTORY_TOLERANCE.as_secs_f64());
        // SAFETY: this is the current main thread and the run loop mode is a Foundation constant.
        unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
        self.timer.replace(Some(timer));
        (self.callback)(CaptureEvent::Baseline);
    }

    fn stop_timer(&self) {
        if let Some(timer) = self.timer.take() {
            timer.invalidate();
            (self.callback)(CaptureEvent::Stop);
        }
    }
}

/// Schedules a single main-thread step for history paste or clipboard cleanup.
pub fn after(delay: Duration, callback: impl FnOnce() + 'static) -> bool {
    if MainThreadMarker::new().is_none() {
        return false;
    }
    let callback = RefCell::new(Some(callback));
    let block = RcBlock::new(move |_: NonNull<NSTimer>| {
        if let Some(callback) = callback.take() {
            callback();
        }
    });
    // SAFETY: the block runs on the main run loop to which this function confines it.
    unsafe {
        let timer =
            NSTimer::timerWithTimeInterval_repeats_block(delay.as_secs_f64(), false, &block);
        NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
    }
    true
}

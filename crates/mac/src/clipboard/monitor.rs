// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/Service/ClipboardManager.swift.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Duration;

use block2::RcBlock;
use islandcast_core::clipboard::{
    Backlog, HISTORY_INTERVAL, HISTORY_TOLERANCE, Pace, history_pace,
};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2_app_kit::{
    NSEvent, NSEventMask, NSWorkspace, NSWorkspaceDidActivateApplicationNotification,
    NSWorkspaceDidWakeNotification, NSWorkspaceScreensDidWakeNotification,
    NSWorkspaceSessionDidBecomeActiveNotification, NSWorkspaceSessionDidResignActiveNotification,
};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSOperationQueue, NSRunLoop, NSRunLoopCommonModes,
    NSString, NSTimer,
};

use super::idle_duration;

/// An event delivered to the owner of the History store on its main thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureEvent {
    Baseline,
    Poll,
    Stop,
}

/// The native poll timer and session observers, installed only by an opted-in caller.
///
/// After [`history_pace`] says rest, the timer stops and one-shot event monitors wait for the
/// next input; that input, a wake or an app activation reads the clipboard once and restarts it.
pub struct HistoryMonitor {
    state: Rc<State>,
    center: Retained<NSNotificationCenter>,
    observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

struct State {
    callback: Box<dyn Fn(CaptureEvent)>,
    backlog: Box<dyn Fn() -> Backlog>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    /// Input monitors while the timer rests; empty while it runs.
    resting: RefCell<Vec<EventMonitor>>,
    enabled: Cell<bool>,
    active: Cell<bool>,
}

impl std::fmt::Debug for HistoryMonitor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HistoryMonitor")
            .field("enabled", &self.state.enabled.get())
            .field("active", &self.state.active.get())
            .field("resting", &!self.state.resting.borrow().is_empty())
            .finish_non_exhaustive()
    }
}

impl HistoryMonitor {
    /// Observes session changes on the main thread, with the timer initially disabled.
    /// `backlog` tells the timer whether work other than capture still needs its ticks.
    pub fn install(
        session: Session,
        callback: impl Fn(CaptureEvent) + 'static,
        backlog: impl Fn() -> Backlog + 'static,
    ) -> Option<Self> {
        MainThreadMarker::new()?;
        let state = Rc::new(State {
            callback: Box::new(callback),
            backlog: Box::new(backlog),
            timer: RefCell::new(None),
            resting: RefCell::new(Vec::new()),
            enabled: Cell::new(false),
            active: Cell::new(session == Session::Active),
        });
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        // SAFETY: the notification names are immutable AppKit constants.
        let names = unsafe {
            [
                (
                    NSWorkspaceSessionDidBecomeActiveNotification,
                    Signal::Session(true),
                ),
                (
                    NSWorkspaceSessionDidResignActiveNotification,
                    Signal::Session(false),
                ),
                (NSWorkspaceDidWakeNotification, Signal::Back),
                (NSWorkspaceScreensDidWakeNotification, Signal::Back),
                (NSWorkspaceDidActivateApplicationNotification, Signal::Back),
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
        self.state.refresh();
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

#[derive(Clone, Copy)]
enum Signal {
    /// The GUI session became active (`true`) or inactive.
    Session(bool),
    /// Someone may be back at the Mac.
    Back,
}

fn register(
    state: Rc<State>,
    center: Retained<NSNotificationCenter>,
    names: [(&NSString, Signal); 5],
) -> HistoryMonitor {
    let queue = NSOperationQueue::mainQueue();
    let mut observers = Vec::new();
    for (name, signal) in names {
        let state = Rc::downgrade(&state);
        let block = RcBlock::new(move |_: NonNull<NSNotification>| {
            if let Some(state) = state.upgrade() {
                match signal {
                    Signal::Session(active) => {
                        state.active.set(active);
                        state.refresh();
                    }
                    Signal::Back => state.wake(),
                }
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
    /// Runs capture while enabled in the active session, and stops it otherwise.
    fn refresh(self: &Rc<Self>) {
        let running = self.timer.borrow().is_some() || !self.resting.borrow().is_empty();
        if !(self.active.get() && self.enabled.get()) {
            if running {
                self.stop_timer();
                self.resting.take();
                (self.callback)(CaptureEvent::Stop);
            }
            return;
        }
        if !running {
            self.start_timer();
            (self.callback)(CaptureEvent::Baseline);
        }
    }

    fn tick(self: &Rc<Self>) {
        (self.callback)(CaptureEvent::Poll);
        if history_pace(idle_duration(), (self.backlog)()) == Pace::Rest {
            self.rest();
        }
    }

    /// Stops the timer, keeping the baseline, until the next input or wake.
    fn rest(self: &Rc<Self>) {
        if self.timer.borrow().is_none() {
            return;
        }
        let state = Rc::downgrade(self);
        let back = move || {
            if let Some(state) = state.upgrade() {
                state.wake();
            }
        };
        let watchers = EventMonitor::input(back);
        // Nothing would start the timer again, so keep polling.
        if watchers.is_empty() {
            return;
        }
        self.stop_timer();
        self.resting.replace(watchers);
    }

    /// Reads the clipboard once for whatever arrived while resting, then polls again.
    fn wake(self: &Rc<Self>) {
        if self.resting.take().is_empty() {
            return;
        }
        (self.callback)(CaptureEvent::Poll);
        self.start_timer();
    }

    fn start_timer(self: &Rc<Self>) {
        let state = Rc::downgrade(self);
        let block = RcBlock::new(move |_: NonNull<NSTimer>| {
            if let Some(state) = state.upgrade() {
                state.tick();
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
    }

    fn stop_timer(&self) {
        if let Some(timer) = self.timer.take() {
            timer.invalidate();
        }
    }
}

/// An NSEvent monitor, removed when dropped.
struct EventMonitor(Retained<AnyObject>);

impl EventMonitor {
    /// Monitors pointer and key input in other apps and in this one. Key input from other apps
    /// arrives only when Accessibility is already granted; no permission is asked for.
    fn input(back: impl Fn() + Clone + 'static) -> Vec<Self> {
        let mask = NSEventMask::MouseMoved
            | NSEventMask::LeftMouseDown
            | NSEventMask::RightMouseDown
            | NSEventMask::OtherMouseDown
            | NSEventMask::ScrollWheel
            | NSEventMask::KeyDown
            | NSEventMask::FlagsChanged;
        let global = {
            let back = back.clone();
            RcBlock::new(move |_: NonNull<NSEvent>| back())
        };
        let local = RcBlock::new(move |event: NonNull<NSEvent>| {
            back();
            event.as_ptr()
        });
        let global = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &global);
        // SAFETY: the handler returns the event it was given, unchanged.
        let local = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &local) };
        global.into_iter().chain(local).map(Self).collect()
    }
}

impl Drop for EventMonitor {
    fn drop(&mut self) {
        // SAFETY: this token came from NSEvent and is removed exactly once, on the main thread.
        unsafe { NSEvent::removeMonitor(&self.0) };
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

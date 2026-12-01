//! The live tap session: a run-loop thread that owns the Core Graphics event tap.

use std::ffi::{c_int, c_void};
use std::ptr::{self, NonNull};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use block2::RcBlock;
use islandcast_core::keyboard_mouse::tap_policy::TapOptions;
use objc2::rc::autoreleasepool;
use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopMode, kCFRunLoopDefaultMode,
};
use objc2_core_graphics::{
    CGEvent, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy,
    CGEventType,
};

use super::hub::{SessionRequest, TapSession};
use super::router::{Outcome, Router};

const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;

unsafe extern "C" {
    fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: c_int) -> c_int;
}

struct Installation {
    run_loop: CFRetained<CFRunLoop>,
    port: CFRetained<CFMachPort>,
}

// SAFETY: Core Foundation's run-loop control is thread-safe, and the port is only enabled,
// queried and invalidated, which Core Graphics and Core Foundation allow from any thread.
unsafe impl Send for Installation {}

pub(super) struct TapThread {
    mask: u64,
    options: TapOptions,
    router: Arc<Router>,
    installation: Mutex<Option<Installation>>,
    finished: (Mutex<bool>, Condvar),
}

impl TapThread {
    pub(super) fn start(request: SessionRequest) -> Arc<dyn TapSession> {
        let session = Arc::new(Self {
            mask: request.mask,
            options: request.options,
            router: request.router,
            installation: Mutex::new(None),
            finished: (Mutex::new(false), Condvar::new()),
        });
        let worker = session.clone();
        let spawned = thread::Builder::new()
            .name("islandcast.input-events".into())
            .spawn(move || {
                // SAFETY: the call takes plain values and affects only this thread.
                unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
                worker.run();
            });
        if let Err(error) = spawned {
            log::error!("Event tap thread could not start: {error}");
            session.finish();
        }
        session
    }

    fn run(&self) {
        autoreleasepool(|_| self.install_and_run());
        self.finish();
    }

    fn finish(&self) {
        *self.lock_installation() = None;
        self.router.ended();
        *self.finished.0.lock().expect("tap thread lock poisoned") = true;
        self.finished.1.notify_all();
    }

    fn install_and_run(&self) {
        if !self.router.is_active() {
            return;
        }
        let options = match self.options {
            TapOptions::Default => CGEventTapOptions::Default,
            TapOptions::ListenOnly => CGEventTapOptions::ListenOnly,
        };
        // SAFETY: `self` outlives the tap: the thread holds its `Arc` until the run loop has
        // stopped and the port is invalidated below.
        let port = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                options,
                self.mask,
                Some(callback),
                ptr::from_ref(self).cast_mut().cast(),
            )
        };
        let Some(port) = port else {
            log::error!("Event tap could not be created");
            return;
        };
        if let (Some(source), Some(run_loop)) = (
            CFMachPort::new_run_loop_source(None, Some(&port), 0),
            CFRunLoop::current(),
        ) {
            run_loop.add_source(Some(&source), Some(default_mode()));
            let should_run = {
                let mut installation = self.lock_installation();
                self.router.is_active() && {
                    CGEvent::tap_enable(&port, true);
                    *installation = Some(Installation {
                        run_loop: run_loop.clone(),
                        port: port.clone(),
                    });
                    true
                }
            };
            if should_run {
                CFRunLoop::run();
            }
            run_loop.remove_source(Some(&source), Some(default_mode()));
        }
        CGEvent::tap_enable(&port, false);
        port.invalidate();
    }

    fn receive(&self, kind: CGEventType, event: &CGEvent) -> bool {
        match self.router.receive(kind, event) {
            Outcome::Pass => false,
            Outcome::Swallow => true,
            Outcome::Reenable(ids) => {
                log::info!("Event tap disabled by the system; re-enabling");
                let enabled = self.lock_installation().as_ref().is_some_and(|installed| {
                    CGEvent::tap_enable(&installed.port, true);
                    CGEvent::tap_is_enabled(&installed.port)
                });
                // A tap that stays disabled ends the session, whose `ended` reports it as lost.
                if enabled {
                    self.router.reenabled(ids);
                } else if let Some(run_loop) = CFRunLoop::current() {
                    run_loop.stop();
                }
                false
            }
        }
    }

    fn lock_installation(&self) -> std::sync::MutexGuard<'_, Option<Installation>> {
        self.installation.lock().expect("tap thread lock poisoned")
    }
}

impl TapSession for TapThread {
    fn mask(&self) -> u64 {
        self.mask
    }

    fn options(&self) -> TapOptions {
        self.options
    }

    fn router(&self) -> &Arc<Router> {
        &self.router
    }

    fn is_running(&self) -> bool {
        self.router.is_active() && self.lock_installation().is_some()
    }

    fn stop(&self) {
        self.router.deactivate();
        if let Some(installed) = self.lock_installation().as_ref() {
            // Queue the stop so teardown also works before the run loop has been entered.
            let stop = RcBlock::new(|| {
                if let Some(run_loop) = CFRunLoop::current() {
                    run_loop.stop();
                }
            });
            // SAFETY: Core Foundation copies the block, which captures nothing, and runs it on
            // the run loop's own thread.
            unsafe {
                installed
                    .run_loop
                    .perform_block(Some(default_mode().as_ref()), Some(&stop));
            }
            installed.run_loop.wake_up();
        }
        let mut finished = self.finished.0.lock().expect("tap thread lock poisoned");
        while !*finished {
            finished = self
                .finished
                .1
                .wait(finished)
                .expect("tap thread lock poisoned");
        }
    }
}

fn default_mode() -> &'static CFRunLoopMode {
    // SAFETY: Core Foundation exports this immutable run-loop mode for the process lifetime.
    unsafe { kCFRunLoopDefaultMode }.expect("Core Foundation exports kCFRunLoopDefaultMode")
}

unsafe extern "C-unwind" fn callback(
    _: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    context: *mut c_void,
) -> *mut CGEvent {
    // SAFETY: the context is the session that created the tap, alive until its port is
    // invalidated.
    let Some(worker) = (unsafe { context.cast::<TapThread>().as_ref() }) else {
        return event.as_ptr();
    };
    // SAFETY: Quartz keeps the event valid until this callback returns.
    if worker.receive(kind, unsafe { event.as_ref() }) {
        ptr::null_mut()
    } else {
        event.as_ptr()
    }
}

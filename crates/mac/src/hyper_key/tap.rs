// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Features/HotKeys/Service/HyperKeyTap.swift.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

use block2::RcBlock;
use dispatch2::DispatchQueue;
use islandcast_core::hyper_key::{
    COMMAND_KEY, Decision, Engine, Event, EventKind, Preferences, Route,
};
use objc2::rc::autoreleasepool;
use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopMode, CFRunLoopSource, kCFRunLoopDefaultMode,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType,
};
use objc2_foundation::NSProcessInfo;

use super::{SystemEvent, system_event};

struct Installation {
    port: CFRetained<CFMachPort>,
    run_loop: Option<(CFRetained<CFRunLoop>, CFRetained<CFRunLoopSource>)>,
}

// SAFETY: the owner thread alone serves the run loop. Core Foundation allows stopping, waking,
// adding a block, and querying the validity of run-loop sources from other threads.
unsafe impl Send for Installation {}

#[derive(Default)]
struct State {
    id: u64,
    engine: Engine,
    route: Option<Route>,
    installation: Option<Installation>,
}

pub(super) struct Tap {
    state: Arc<Mutex<State>>,
    worker: Option<thread::JoinHandle<()>>,
}

pub(super) enum StartError {
    Refused,
    Inactive,
}

impl Tap {
    /// Wait for the run-loop source before any keyboard can be remapped.
    pub(super) fn start(prefs: Preferences, route: Route) -> Result<Self, StartError> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let state = Arc::new(Mutex::new(State {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            ..State::default()
        }));
        let mut tap = Self {
            state: state.clone(),
            worker: None,
        };
        tap.configure(prefs, route);
        // SAFETY: the tap owns an Arc until the worker has detached and invalidated the port.
        let port = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::HIDEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                (1 << CGEventType::KeyDown.0)
                    | (1 << CGEventType::KeyUp.0)
                    | (1 << CGEventType::FlagsChanged.0),
                Some(receive),
                Arc::as_ptr(&state).cast_mut().cast(),
            )
        }
        .ok_or(StartError::Refused)?;
        lock(&state).installation = Some(Installation {
            port,
            run_loop: None,
        });
        let (ready, installed) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("islandcast.hyper-key".into())
            .spawn(move || autoreleasepool(|_| run(&state, ready)))
            .map_err(|error| {
                log::warn!("Could not start the Hyper Key event thread: {error}");
                StartError::Inactive
            })?;
        tap.worker = Some(worker);
        installed.recv().map_err(|_| StartError::Inactive)?;
        if !tap.operational() {
            return Err(StartError::Inactive);
        }
        Ok(tap)
    }

    pub(super) fn configure(&self, prefs: Preferences, route: Route) {
        let release = {
            let mut state = lock(&self.state);
            state.route = Some(route);
            state.engine.configure(prefs, Some(route))
        };
        if release {
            post_release();
        }
    }

    pub(super) fn reset(&self) {
        let release = lock(&self.state).engine.reset();
        if release {
            post_release();
        }
    }

    pub(super) fn enabled(&self) -> bool {
        lock(&self.state)
            .installation
            .as_ref()
            .is_some_and(|installed| CGEvent::tap_is_enabled(&installed.port))
    }

    pub(super) fn source_valid(&self) -> bool {
        lock(&self.state)
            .installation
            .as_ref()
            .and_then(|installed| installed.run_loop.as_ref())
            .is_some_and(|(_, source)| source.is_valid())
    }

    pub(super) fn operational(&self) -> bool {
        lock(&self.state)
            .installation
            .as_ref()
            .is_some_and(|installed| {
                installed.port.is_valid()
                    && installed
                        .run_loop
                        .as_ref()
                        .is_some_and(|(_, source)| source.is_valid())
                    && CGEvent::tap_is_enabled(&installed.port)
            })
    }

    pub(super) fn id(&self) -> u64 {
        lock(&self.state).id
    }

    pub(super) fn set_forwarding(&self, enabled: bool) {
        lock(&self.state).engine.set_forwarding(enabled);
    }

    pub(super) fn physical_release(&self, timestamp: u64, duration: f64) -> Option<f64> {
        lock(&self.state)
            .engine
            .physical_release(timestamp, duration)
    }

    pub(super) fn accepts(&self, origin: u64, route: Route, generation: u64) -> bool {
        let state = lock(&self.state);
        state.id == origin
            && state.route == Some(route)
            && state.engine.generation() == generation
            && state.installation.is_some()
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        let (needs_release, installed) = {
            let mut state = lock(&self.state);
            (state.engine.reset(), state.installation.take())
        };
        if needs_release {
            post_release();
        }
        if let Some(installed) = installed {
            if let Some((run_loop, _)) = &installed.run_loop {
                // A block also covers dropping between installation and entry into CFRunLoopRun.
                let stop = RcBlock::new(|| {
                    if let Some(run_loop) = CFRunLoop::current() {
                        run_loop.stop();
                    }
                });
                // SAFETY: Core Foundation copies the block, which has no borrowed captures.
                unsafe { run_loop.perform_block(Some(default_mode().as_ref()), Some(&stop)) };
                run_loop.wake_up();
            } else {
                invalidate(&installed.port);
            }
        }
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            log::error!("The Hyper Key event thread panicked");
        }
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().expect("Hyper Key event state was poisoned")
}

fn default_mode() -> &'static CFRunLoopMode {
    // SAFETY: Core Foundation exports this immutable run-loop mode.
    unsafe { kCFRunLoopDefaultMode.expect("CFRunLoop has a default mode") }
}

fn run(state: &Mutex<State>, ready: SyncSender<()>) {
    // SAFETY: setting QoS affects only this worker; relative priority zero is valid.
    unsafe { pthread_set_qos_class_self_np(0x21, 0) };
    let Some(port) = lock(state)
        .installation
        .as_ref()
        .map(|installed| installed.port.clone())
    else {
        return;
    };
    let source = CFMachPort::new_run_loop_source(None, Some(&port), 0);
    if let (Some(source), Some(run_loop)) = (source, CFRunLoop::current()) {
        run_loop.add_source(Some(&source), Some(default_mode()));
        let should_run = {
            let mut state = lock(state);
            if let Some(installed) = &mut state.installation
                && source.is_valid()
                && CGEvent::tap_is_enabled(&port)
            {
                installed.run_loop = Some((run_loop.clone(), source.clone()));
                true
            } else {
                false
            }
        };
        if should_run && ready.send(()).is_ok() {
            drop(ready);
            CFRunLoop::run();
        }
        run_loop.remove_source(Some(&source), Some(default_mode()));
    }
    invalidate(&port);
    let mut state = lock(state);
    if state.installation.take().is_some() {
        report_stopped(state.id);
    }
}

fn report_stopped(id: u64) {
    DispatchQueue::main().exec_async(move || system_event(SystemEvent::TapStopped(id)));
}

unsafe extern "C" {
    fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32;
}

fn invalidate(port: &CFMachPort) {
    CGEvent::tap_enable(port, false);
    port.invalidate();
}

unsafe extern "C-unwind" fn receive(
    _: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    context: *mut c_void,
) -> *mut CGEvent {
    // SAFETY: the worker keeps state and the tap alive until Core Graphics stops calling back.
    let state: &Mutex<State> = unsafe { &*context.cast() };
    if matches!(
        kind,
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
    ) {
        let release = {
            let mut state = lock(state);
            if let Some(installed) = &state.installation {
                CGEvent::tap_enable(&installed.port, true);
                if !CGEvent::tap_is_enabled(&installed.port) {
                    report_stopped(state.id);
                }
            }
            state.engine.reset()
        };
        if release {
            post_release();
        }
        return event.as_ptr();
    }
    let kind = match kind {
        CGEventType::KeyDown => EventKind::Down,
        CGEventType::KeyUp => EventKind::Up,
        CGEventType::FlagsChanged => EventKind::FlagsChanged,
        _ => return event.as_ptr(),
    };
    // SAFETY: Core Graphics keeps this event alive during the callback.
    let live = unsafe { event.as_ref() };
    let field = |field| CGEvent::integer_value_field(Some(live), field);
    if field(CGEventField::EventSourceUserData) == crate::SYNTHETIC_EVENT_TAG {
        return event.as_ptr();
    }
    let Ok(key_code) = u16::try_from(field(CGEventField::KeyboardEventKeycode)) else {
        return event.as_ptr();
    };
    let (decision, report) = {
        let mut state = lock(state);
        let Some(route) = state.route.filter(|_| state.installation.is_some()) else {
            return event.as_ptr();
        };
        let (decision, effect) = state.engine.handle(Event {
            kind,
            key_code,
            flags: CGEvent::flags(Some(live)).bits(),
            repeat: field(CGEventField::KeyboardEventAutorepeat) != 0,
            seconds: NSProcessInfo::processInfo().systemUptime(),
            secure_input: route.key_code == key_code && super::platform::secure_input(),
            timestamp: CGEvent::timestamp(Some(live)),
        });
        (
            decision,
            effect.map(|effect| (state.id, route, state.engine.generation(), effect)),
        )
    };
    if let Some((origin, route, generation, effect)) = report {
        DispatchQueue::main().exec_async(move || {
            system_event(SystemEvent::TapEffect {
                origin,
                route,
                generation,
                effect,
            })
        });
    }
    match decision {
        Decision::Pass => event.as_ptr(),
        Decision::Suppress => ptr::null_mut(),
        Decision::Rewrite {
            flags,
            transition_key,
        } => {
            if let Some(key) = transition_key {
                CGEvent::set_type(Some(live), CGEventType::FlagsChanged);
                CGEvent::set_integer_value_field(
                    Some(live),
                    CGEventField::KeyboardEventKeycode,
                    i64::from(key),
                );
            }
            CGEvent::set_flags(Some(live), CGEventFlags::from_bits_retain(flags));
            event.as_ptr()
        }
    }
}

fn post_release() {
    if let Some(event) = CGEvent::new(None) {
        CGEvent::set_type(Some(&event), CGEventType::FlagsChanged);
        CGEvent::set_integer_value_field(
            Some(&event),
            CGEventField::KeyboardEventKeycode,
            i64::from(COMMAND_KEY),
        );
        post(&event);
    }
}

pub(super) fn post_escape() {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState);
    for down in [true, false] {
        if let Some(event) = CGEvent::new_keyboard_event(source.as_deref(), 53, down) {
            post(&event);
        }
    }
}

fn post(event: &CGEvent) {
    CGEvent::set_flags(Some(event), CGEventFlags::empty());
    CGEvent::set_integer_value_field(
        Some(event),
        CGEventField::EventSourceUserData,
        crate::SYNTHETIC_EVENT_TAG,
    );
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(event));
}

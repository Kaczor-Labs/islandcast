use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use islandcast_core::keyboard_mouse::{
    Action, App, Decision, Feature, Input, Keyboard, Layout, Settings, Switch,
};
use objc2::rc::autoreleasepool;
use objc2_core_foundation::{
    CFAbsoluteTimeGetCurrent, CFMachPort, CFRetained, CFRunLoop, CFRunLoopMode, CFRunLoopSource,
    CFRunLoopSourceContext, CFRunLoopTimer, kCFRunLoopDefaultMode,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement,
    CGEventTapProxy, CGEventType,
};

use super::system::{self, MacSystem, REPLAY_TAG};
use super::{StartError, TapStatus};

// Model state and the tap are confined to the thread that owns the run loop.
thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

pub(super) type Revisions = [u64; Feature::ALL.len()];

static WORKER_RUNNING: AtomicBool = AtomicBool::new(false);

struct WorkerPermit;

impl WorkerPermit {
    fn acquire() -> Result<Self, StartError> {
        WORKER_RUNNING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| StartError::AlreadyRunning)
    }
}

impl Drop for WorkerPermit {
    fn drop(&mut self) {
        WORKER_RUNNING.store(false, Ordering::Release);
    }
}

#[derive(Default)]
struct Shared {
    open: AtomicBool,
    permissions: AtomicBool,
    status: AtomicU8,
    tap_revision: AtomicU64,
    feature_revisions: [AtomicU64; Feature::ALL.len()],
}

impl Shared {
    fn action_is_current(&self, feature: usize, feature_revision: u64, tap_revision: u64) -> bool {
        self.open.load(Ordering::Acquire)
            && self.permissions.load(Ordering::Acquire)
            && self.feature_revisions[feature].load(Ordering::Acquire) == feature_revision
            && self.tap_revision.load(Ordering::Acquire) == tap_revision
    }
}

pub(super) struct Worker {
    run_loop: RunLoopHandle,
    shared: Arc<Shared>,
}

impl Worker {
    pub(super) fn start(desktop: Switch) -> Result<Self, StartError> {
        let permit = WorkerPermit::acquire()?;
        let (ready, receiver) = mpsc::sync_channel(0);
        let shared = Arc::new(Shared::default());
        shared.open.store(true, Ordering::Release);
        let worker_shared = shared.clone();
        thread::Builder::new()
            .name("keyboard-mouse".into())
            .spawn(move || {
                let _permit = permit;
                autoreleasepool(|_| {
                    let Some(run_loop) = CFRunLoop::current() else {
                        return;
                    };
                    let Some(keep_alive) = keep_alive_source() else {
                        return;
                    };
                    run_loop.add_source(Some(&keep_alive), Some(default_mode()));
                    SESSION.set(Some(Session::new(worker_shared, desktop)));
                    if ready.send(RunLoopHandle(run_loop)).is_ok() {
                        CFRunLoop::run();
                    }
                    SESSION.set(None);
                });
            })
            .map_err(StartError::Thread)?;
        let run_loop = receiver.recv().map_err(|_| StartError::RunLoop)?;
        Ok(Self { run_loop, shared })
    }

    pub(super) fn configure(&self, settings: Settings, trusted: bool, revisions: Revisions) {
        self.shared.permissions.store(trusted, Ordering::Release);
        for (published, revision) in self.shared.feature_revisions.iter().zip(revisions) {
            published.store(revision, Ordering::Release);
        }
        self.run_loop
            .send(move |session| session.configure(settings, trusted, revisions));
    }

    pub(super) fn front_app(&self, front: Option<App>, revision: u64) {
        self.shared.feature_revisions[Feature::QuitProtection as usize]
            .store(revision, Ordering::Release);
        self.run_loop.send(move |session| {
            session.revisions[Feature::QuitProtection as usize] = revision;
            session.keyboard.set_front_app(front);
            session.sync_timer();
        });
    }

    pub(super) fn layout(&self, layout: Layout, revision: u64) {
        self.shared.feature_revisions[Feature::QuitProtection as usize]
            .store(revision, Ordering::Release);
        self.run_loop.send(move |session| {
            session.revisions[Feature::QuitProtection as usize] = revision;
            session.keyboard.set_layout(layout);
            session.sync_timer();
        });
    }

    pub(super) fn function_keys(&self, standard: Switch) {
        self.run_loop
            .send(move |session| session.keyboard.set_standard_function_keys(standard));
    }

    pub(super) fn reset(&self) {
        self.run_loop.send(Session::reset);
    }

    pub(super) fn status(&self) -> TapStatus {
        match self.shared.status.load(Ordering::Acquire) {
            1 => TapStatus::Active,
            2 => TapStatus::Failed,
            _ => TapStatus::Inactive,
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.open.store(false, Ordering::Release);
        self.run_loop.send(|session| {
            session.tap = None;
            session.reset();
            if let Some(run_loop) = CFRunLoop::current() {
                run_loop.stop();
            }
        });
    }
}

struct RunLoopHandle(CFRetained<CFRunLoop>);

// SAFETY: this wrapper only retains/releases the run loop and calls the thread-safe
// CFRunLoopPerformBlock and CFRunLoopWakeUp entry points. Work runs on the owning thread.
unsafe impl Send for RunLoopHandle {}

impl RunLoopHandle {
    fn send(&self, work: impl FnOnce(&mut Session) + Send + 'static) {
        let work = RefCell::new(Some(work));
        let block = RcBlock::new(move || {
            if let Some(work) = work.borrow_mut().take() {
                on_session(work);
            }
        });
        // SAFETY: Core Foundation copies the block, calls it on the run-loop thread, and
        // releases it after use. Its only captured value owns Send work and is used once.
        unsafe {
            self.0
                .perform_block(Some(default_mode().as_ref()), Some(&block));
        };
        self.0.wake_up();
    }
}

fn on_session(action: impl FnOnce(&mut Session)) {
    SESSION.with(|session| {
        if let Ok(mut session) = session.try_borrow_mut()
            && let Some(session) = session.as_mut()
        {
            action(session);
        }
    });
}

fn default_mode() -> &'static CFRunLoopMode {
    // SAFETY: Core Foundation exports this immutable run-loop mode for the process lifetime.
    unsafe { kCFRunLoopDefaultMode }.expect("Core Foundation exports kCFRunLoopDefaultMode")
}

fn keep_alive_source() -> Option<CFRetained<CFRunLoopSource>> {
    extern "C-unwind" fn no_work(_: *mut c_void) {}
    let mut context = CFRunLoopSourceContext {
        version: 0,
        info: ptr::null_mut(),
        retain: None,
        release: None,
        copyDescription: None,
        equal: None,
        hash: None,
        schedule: None,
        cancel: None,
        perform: Some(no_work),
    };
    // SAFETY: Core Foundation copies this context. It has no borrowed data or state.
    unsafe { CFRunLoopSource::new(None, 0, &raw mut context) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct TapPlan {
    observed: u64,
    filtered: u64,
}

impl TapPlan {
    fn keyboard(settings: Settings, desktop: Switch) -> Self {
        let hide = settings.switch(Feature::HideCommandM) == Switch::On;
        let desktop = settings.switch(Feature::ShowDesktop) == Switch::On && desktop == Switch::On;
        let quit = settings.protects_quit();
        let mut plan = Self::default();
        if hide || desktop || quit {
            plan.filtered |= 1 << CGEventType::KeyDown.0;
        }
        if quit {
            plan.filtered |= 1 << CGEventType::KeyUp.0;
            plan.observed |= 1 << CGEventType::FlagsChanged.0;
        }
        plan
    }

    fn mask(self) -> u64 {
        self.observed | self.filtered
    }

    fn mode(self) -> CGEventTapOptions {
        if self.filtered == 0 {
            CGEventTapOptions::ListenOnly
        } else {
            CGEventTapOptions::Default
        }
    }
}

struct Tap {
    port: CFRetained<CFMachPort>,
    source: CFRetained<CFRunLoopSource>,
    plan: TapPlan,
}

impl Tap {
    fn start(plan: TapPlan) -> Option<Self> {
        // SAFETY: the callback handles a nullable event pointer, and runs on the session's
        // run loop. It has no user-data pointer to keep alive.
        let ptr = unsafe {
            CGEventTapCreate(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                plan.mode(),
                plan.mask(),
                handle_event,
                ptr::null_mut(),
            )
        }?;
        // SAFETY: CGEventTapCreate returns an owned Mach port.
        let port = unsafe { CFRetained::from_raw(ptr) };
        let source = CFMachPort::new_run_loop_source(None, Some(&port), 0)?;
        let run_loop = CFRunLoop::current()?;
        run_loop.add_source(Some(&source), Some(default_mode()));
        Some(Self { port, source, plan })
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        self.source.invalidate();
        self.port.invalidate();
    }
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventTapCreate(
        location: CGEventTapLocation,
        placement: CGEventTapPlacement,
        mode: CGEventTapOptions,
        mask: u64,
        callback: extern "C-unwind" fn(
            CGEventTapProxy,
            CGEventType,
            *mut CGEvent,
            *mut c_void,
        ) -> *mut CGEvent,
        info: *mut c_void,
    ) -> Option<NonNull<CFMachPort>>;
}

extern "C-unwind" fn handle_event(
    _: CGEventTapProxy,
    kind: CGEventType,
    event: *mut CGEvent,
    _: *mut c_void,
) -> *mut CGEvent {
    let mut swallow = false;
    on_session(|session| {
        if matches!(
            kind,
            CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
        ) {
            session.reenable();
            return;
        }
        // SAFETY: the event belongs to Quartz and is valid until the callback returns.
        if let Some(event) = unsafe { event.as_ref() } {
            swallow = session.input(kind, event);
        }
    });
    if swallow { ptr::null_mut() } else { event }
}

struct Session {
    keyboard: Keyboard,
    desktop: Switch,
    revisions: Revisions,
    epoch: Instant,
    shared: Arc<Shared>,
    tap: Option<Tap>,
    timer: Option<(Duration, CFRetained<CFRunLoopTimer>)>,
}

impl Session {
    fn new(shared: Arc<Shared>, desktop: Switch) -> Self {
        let mut keyboard = Keyboard::new(
            Settings::default(),
            i32::try_from(std::process::id()).unwrap_or_default(),
        );
        keyboard.set_desktop_available(desktop);
        Self {
            keyboard,
            desktop,
            revisions: Revisions::default(),
            epoch: Instant::now(),
            shared,
            tap: None,
            timer: None,
        }
    }

    fn configure(&mut self, settings: Settings, trusted: bool, revisions: Revisions) {
        self.revisions = revisions;
        self.keyboard.set_settings(settings);
        let plan = TapPlan::keyboard(settings, self.desktop);
        if !trusted || plan.mask() == 0 {
            if self.tap.take().is_some() {
                self.reset();
            }
            self.shared
                .status
                .store(TapStatus::Inactive as u8, Ordering::Release);
        } else if self.tap.as_ref().is_none_or(|tap| {
            tap.plan.mask() != plan.mask()
                || tap.plan.mode() != plan.mode()
                || !CGEvent::tap_is_enabled(&tap.port)
        }) {
            if self.tap.take().is_some() {
                self.reset();
            }
            self.tap = Tap::start(plan);
            let status = if self.tap.is_some() {
                TapStatus::Active
            } else {
                log::warn!("event tap could not be created");
                TapStatus::Failed
            };
            self.shared.status.store(status as u8, Ordering::Release);
        }
        self.sync_timer();
    }

    fn reset(&mut self) {
        self.shared.tap_revision.fetch_add(1, Ordering::AcqRel);
        self.keyboard.reset();
        self.sync_timer();
    }

    fn reenable(&mut self) {
        let Some(tap) = self.tap.as_ref() else { return };
        let trusted = self.shared.open.load(Ordering::Acquire)
            && self.shared.permissions.load(Ordering::Acquire)
            && system::accessibility_trusted();
        if trusted {
            CGEvent::tap_enable(&tap.port, true);
        }
        if !trusted || !CGEvent::tap_is_enabled(&tap.port) {
            self.tap = None;
            self.shared
                .status
                .store(TapStatus::Failed as u8, Ordering::Release);
            log::warn!("event tap could not be re-enabled");
        }
        self.reset();
        let shared = self.shared.clone();
        DispatchQueue::main().exec_async(move || {
            if shared.open.load(Ordering::Acquire) {
                super::refresh_front_app();
            }
        });
    }

    fn input(&mut self, kind: CGEventType, event: &CGEvent) -> bool {
        if !self.shared.open.load(Ordering::Acquire)
            || !self.shared.permissions.load(Ordering::Acquire)
            || CGEvent::integer_value_field(Some(event), CGEventField::EventSourceUserData)
                == REPLAY_TAG
        {
            return false;
        }
        if system::secure_input() {
            self.reset();
            return false;
        }
        let modifiers = system::modifiers(CGEvent::flags(Some(event)));
        let code = u16::try_from(CGEvent::integer_value_field(
            Some(event),
            CGEventField::KeyboardEventKeycode,
        ))
        .ok();
        let input = match (kind, code) {
            (CGEventType::KeyDown, Some(code)) => Input::Down {
                code,
                modifiers,
                repeat: CGEvent::integer_value_field(
                    Some(event),
                    CGEventField::KeyboardEventAutorepeat,
                ) != 0,
            },
            (CGEventType::KeyUp, Some(code)) => Input::Up { code, modifiers },
            (CGEventType::FlagsChanged, _) => Input::Modifiers(modifiers),
            _ => return false,
        };
        let decision = self.keyboard.input(input, self.epoch.elapsed());
        self.sync_timer();
        match decision {
            Decision::Perform(actions) => {
                for action in actions {
                    self.dispatch(action);
                }
                true
            }
            Decision::Swallow => true,
            Decision::Pass => false,
        }
    }

    fn sync_timer(&mut self) {
        let deadline = self.keyboard.hold_deadline().map(|(_, at)| at);
        if self.timer.as_ref().map(|(at, _)| *at) == deadline {
            return;
        }
        if let Some((_, timer)) = self.timer.take() {
            timer.invalidate();
        }
        let (Some(at), Some(run_loop)) = (deadline, CFRunLoop::current()) else {
            return;
        };
        let delay = at.saturating_sub(self.epoch.elapsed());
        let callback = RcBlock::new(|_: *mut CFRunLoopTimer| on_session(Session::hold_deadline));
        // SAFETY: Core Foundation copies the callback, which uses only worker-local state.
        let timer = unsafe {
            CFRunLoopTimer::with_handler(
                None,
                CFAbsoluteTimeGetCurrent() + delay.as_secs_f64(),
                0.0,
                0,
                0,
                Some(&callback),
            )
        };
        if let Some(timer) = timer {
            run_loop.add_timer(Some(&timer), Some(default_mode()));
            self.timer = Some((at, timer));
        }
    }

    fn hold_deadline(&mut self) {
        if let Some((_, timer)) = self.timer.take() {
            timer.invalidate();
        }
        if !self.shared.open.load(Ordering::Acquire)
            || !self.shared.permissions.load(Ordering::Acquire)
            || system::secure_input()
            || !system::accessibility_trusted()
            || self
                .tap
                .as_ref()
                .is_none_or(|tap| !CGEvent::tap_is_enabled(&tap.port))
        {
            self.reset();
            return;
        }
        if let Some((code, _)) = self.keyboard.hold_deadline()
            && system::still_holding_quit(code)
        {
            if let Some(action) = self.keyboard.confirm_hold(self.epoch.elapsed()) {
                self.dispatch(action);
            } else {
                self.sync_timer();
            }
        }
    }

    fn dispatch(&self, action: Action) {
        let shared = self.shared.clone();
        let feature = action.feature() as usize;
        let feature_revision = self.revisions[feature];
        let tap_revision = shared.tap_revision.load(Ordering::Acquire);
        DispatchQueue::main().exec_async(move || {
            if shared.action_is_current(feature, feature_revision, tap_revision)
                && system::accessibility_trusted()
                && !system::secure_input()
            {
                action.run(&mut MacSystem);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_contains_only_types_used_by_enabled_rules() {
        let mut settings = Settings::default();
        let down = 1 << CGEventType::KeyDown.0;
        let up = 1 << CGEventType::KeyUp.0;
        let flags = 1 << CGEventType::FlagsChanged.0;
        let plan = TapPlan::keyboard(settings, Switch::On);
        assert_eq!(plan.mask(), down | up | flags);
        assert_eq!(plan.mode(), CGEventTapOptions::Default);
        settings.set_switch(Feature::QuitProtection, Switch::Off);
        assert_eq!(TapPlan::keyboard(settings, Switch::On).mask(), down);
        settings.set_switch(Feature::HideCommandM, Switch::Off);
        assert_eq!(TapPlan::keyboard(settings, Switch::Off).mask(), 0);
        settings.set_switch(Feature::ShowDesktop, Switch::Off);
        assert_eq!(TapPlan::keyboard(settings, Switch::On).mask(), 0);

        let observe = TapPlan {
            observed: flags,
            filtered: 0,
        };
        assert_eq!(observe.mask(), flags);
        assert_eq!(observe.mode(), CGEventTapOptions::ListenOnly);
    }

    #[test]
    fn queued_desktop_action_is_invalidated_by_switch_off_or_tap_loss() {
        let shared = Shared::default();
        let desktop = Feature::ShowDesktop as usize;
        shared.open.store(true, Ordering::Release);
        assert!(!shared.action_is_current(desktop, 0, 0));
        shared.permissions.store(true, Ordering::Release);
        assert!(shared.action_is_current(desktop, 0, 0));
        shared.feature_revisions[desktop].store(1, Ordering::Release);
        assert!(!shared.action_is_current(desktop, 0, 0));
        assert!(shared.action_is_current(desktop, 1, 0));
        shared.tap_revision.fetch_add(1, Ordering::AcqRel);
        assert!(!shared.action_is_current(desktop, 1, 0));
        assert!(shared.action_is_current(desktop, 1, 1));
        shared.open.store(false, Ordering::Release);
        assert!(!shared.action_is_current(desktop, 1, 1));
    }
}

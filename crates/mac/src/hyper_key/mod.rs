// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Features/HotKeys/Service/HyperKeyManager.swift.

mod carbon;
mod forwarding;
mod hid;
mod observers;
mod platform;
mod recorder;
mod remap;
mod tap;

pub use recorder::KeyCapture;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};

use islandcast_core::chord::Chord;
use islandcast_core::hyper_key::{
    ConflictingApp, Diagnostics, Effect, KeyboardIdentity, KeyboardTap, Mapping, PhysicalKey,
    Preferences, QuickAction, QuickPress, Route, Severity, Status, Takeover, is_karabiner_keyboard,
    needs_blocker_check, observes, retry_after,
};

use self::carbon::Carbon;
use self::forwarding::Forwarding;
use self::hid::Keyboard;
use self::platform::{CapsLock, SecureObserver};
use self::remap::{InstanceLock, Remapper};
use self::tap::Tap;

thread_local! {
    static RUNTIME: RefCell<Weak<RefCell<Inner>>> = const { RefCell::new(Weak::new()) };
}

/// The macOS runtime owns the event tap and any keyboard mappings until it stops.
#[derive(Clone)]
pub struct Runtime(Rc<RefCell<Inner>>);

impl std::fmt::Debug for Runtime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Runtime")
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

impl Runtime {
    /// Starts Hyper Key on the main thread. Returns None if a runtime already exists.
    pub fn start(
        folder: &Path,
        prefs: Preferences,
        changed: impl Fn() + 'static,
        problem: impl Fn(String) + 'static,
        summon: impl Fn() + 'static,
    ) -> Option<Self> {
        crate::main_thread();
        if RUNTIME.with(|runtime| runtime.borrow().upgrade().is_some()) {
            return None;
        }
        let mut inner = Inner {
            identity: next_runtime_id(),
            prefs,
            launcher: None,
            recording: false,
            status: Status::Off,
            pause: 0,
            secure_input: platform::secure_input(),
            tap: None,
            forwarding: None,
            caps_lock: CapsLock::default(),
            carbon: Carbon::default(),
            remapper: Remapper::new(folder.join("hyper-key-recovery.json")),
            lock: InstanceLock::new(std::env::temp_dir().join("com.islandcast.hyper-key.lock")),
            retry_pending: false,
            retry_attempt: 0,
            stopped: false,
            changed: Rc::new(changed),
            problem: Rc::new(problem),
            summon: Rc::new(summon),
            watch: None,
        };
        inner.clean_leftovers();
        let runtime = Rc::new(RefCell::new(inner));
        RUNTIME.with(|slot| slot.replace(Rc::downgrade(&runtime)));
        let result = Self(runtime);
        result.mutate(Inner::apply);
        Some(result)
    }

    pub fn status(&self) -> Status {
        self.0.borrow().status.clone()
    }

    pub fn route(&self) -> Option<Route> {
        let inner = self.0.borrow();
        inner.tap.as_ref()?;
        inner.prefs.route()
    }

    pub fn takeover(&self) -> Option<Takeover> {
        let mut inner = self.0.borrow_mut();
        if inner.status != Status::Active || inner.remapper.mapping.is_none() {
            return None;
        }
        let keyboards = inner.remapper.snapshot();
        takeover(
            &keyboards,
            inner.remapper.mapping,
            &platform::conflicts(),
            platform::keyboard_taps,
        )
    }

    pub fn diagnostics(&self) -> Diagnostics {
        self.0.borrow_mut().diagnostics()
    }

    pub fn apply(&self, prefs: Preferences) {
        self.mutate(|inner| {
            let selected = prefs.key != inner.prefs.key && prefs.key != PhysicalKey::None;
            inner.prefs = prefs;
            if selected && !platform::trusted() {
                platform::ensure_accessibility();
            }
            inner.apply();
        });
    }

    pub fn restart(&self) {
        self.mutate(|inner| {
            inner.stop(Status::Off);
            inner.apply();
        });
    }

    pub fn shutdown(&self) {
        let mut inner = self.0.borrow_mut();
        inner.stopped = true;
        inner.stop(Status::Off);
    }

    pub fn launcher_shortcut(&self, chord: Option<Chord>, recording: bool) {
        let mut inner = self.0.borrow_mut();
        inner.launcher = chord;
        inner.recording = recording;
        inner.sync_carbon();
    }

    pub fn open_accessibility_settings() {
        crate::open_url(
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
        );
    }

    pub fn open_keyboard_settings() {
        crate::open_url("x-apple.systempreferences:com.apple.Keyboard-Settings.extension");
    }

    fn mutate(&self, operation: impl FnOnce(&mut Inner)) {
        let (old, status, changed, problem) = {
            let mut inner = self.0.borrow_mut();
            if inner.stopped {
                return;
            }
            let old = inner.status.clone();
            operation(&mut inner);
            (
                old,
                inner.status.clone(),
                inner.changed.clone(),
                inner.problem.clone(),
            )
        };
        if old != status {
            if let Status::Blocked(app) = &status {
                problem(format!("Quit {app} to use the Hyper Key"));
            }
            changed();
        }
    }
}

fn next_runtime_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy)]
enum Pause {
    Sleep = 1,
    Lock = 2,
    Session = 4,
}

#[derive(Clone, Copy)]
enum SystemEvent {
    AppActivated,
    RunningAppsChanged,
    Pause(Pause, bool),
    TapRemoved,
    PermissionChanged,
    SecureInputChanged,
    KeyboardConnected(u64),
    Quit,
    Retry(u64),
    TapEffect {
        origin: u64,
        route: Route,
        generation: u64,
        effect: Effect,
    },
    PhysicalInput {
        id: u64,
        device: u32,
        usage: u64,
        down: bool,
        timestamp: u64,
        seconds: f64,
    },
    PhysicalRemoved {
        id: u64,
        device: u32,
    },
    SecureHint,
    SecureLauncher,
}

fn system_event(event: SystemEvent) {
    let Some(runtime) = RUNTIME.with(|slot| slot.borrow().upgrade()).map(Runtime) else {
        return;
    };
    // Notification callbacks can be reentrant while AppKit opens a permission prompt.
    if runtime.0.try_borrow_mut().is_err() {
        dispatch2::DispatchQueue::main().exec_async(move || system_event(event));
        return;
    }
    match event {
        SystemEvent::Quit => runtime.shutdown(),
        SystemEvent::SecureHint | SystemEvent::SecureLauncher => {
            let (go, problem, summon) = {
                let inner = runtime.0.borrow();
                (
                    inner.status == Status::Active && platform::secure_input() && !inner.recording,
                    inner.problem.clone(),
                    inner.summon.clone(),
                )
            };
            if go {
                match event {
                    SystemEvent::SecureHint => {
                        problem("The Hyper Key can't work while Secure Input is on".into())
                    }
                    SystemEvent::SecureLauncher => summon(),
                    _ => {}
                }
            }
        }
        _ => runtime.mutate(|inner| inner.receive(event)),
    }
}

struct Inner {
    identity: u64,
    prefs: Preferences,
    launcher: Option<Chord>,
    recording: bool,
    status: Status,
    pause: u8,
    secure_input: bool,
    tap: Option<Tap>,
    forwarding: Option<Forwarding>,
    caps_lock: CapsLock,
    carbon: Carbon,
    remapper: Remapper,
    lock: InstanceLock,
    retry_pending: bool,
    retry_attempt: u32,
    stopped: bool,
    changed: Rc<dyn Fn()>,
    problem: Rc<dyn Fn(String)>,
    summon: Rc<dyn Fn()>,
    watch: Option<Watch>,
}

/// System observers, held only while a route exists so an unused key wakes nothing.
struct Watch {
    _secure: Option<SecureObserver>,
    _observers: observers::Observers,
}

impl Inner {
    fn apply(&mut self) {
        self.sync_watch();
        let Some(route) = self.prefs.route() else {
            self.retry_attempt = 0;
            return self.stop(Status::Off);
        };
        if let Some(app) = blocker() {
            return self.wait(Status::Blocked(app));
        }
        if self.pause != 0 {
            return self.stop(Status::Paused);
        }
        if !platform::trusted() {
            return self.wait(Status::NeedsAccessibility);
        }
        if !self.lock.acquire() {
            let app = self
                .lock
                .holder()
                .and_then(platform::application)
                .and_then(|app| app.localizedName())
                .map_or_else(|| "Islandcast".into(), |name| name.to_string());
            return self.wait(Status::Blocked(app));
        }
        if self.tap.as_ref().is_some_and(|tap| !tap.enabled()) {
            self.tap = None;
        }
        if let Some(tap) = &self.tap {
            tap.configure(self.prefs, route);
        } else {
            self.tap = Tap::start(self.prefs, route);
        }
        if self.tap.is_none() {
            return self.wait(Status::TapRefused);
        }
        if route.key == PhysicalKey::CapsLock && self.remapper.mapping.is_none() {
            self.caps_lock.set(false);
        }
        if (self.remapper.mapping != route.remap || self.status != Status::Active)
            && !self.remapper.apply(route.remap).0
            && route.remap.is_some()
        {
            return self.wait(Status::RemapUnavailable);
        }
        self.status = Status::Active;
        self.retry_attempt = 0;
        self.update_forwarding();
        self.sync_carbon();
    }

    fn stop(&mut self, status: Status) {
        self.forwarding = None;
        self.tap = None;
        self.carbon.clear();
        self.clean_leftovers();
        self.status = status;
    }

    fn clean_leftovers(&mut self) {
        if self.remapper.has_journal() && self.lock.acquire() {
            self.remapper.apply(None);
        }
        self.remapper.mapping = None;
        self.lock.release();
    }

    fn sync_watch(&mut self) {
        let wanted = observes(self.prefs.route());
        if wanted == self.watch.is_some() {
            return;
        }
        if wanted {
            self.secure_input = platform::secure_input();
            self.watch = Some(Watch {
                _secure: SecureObserver::start(),
                _observers: observers::Observers::start(),
            });
        } else {
            self.watch = None;
            // Unpause notifications stop with the observers, so stale pauses must not outlive them.
            self.pause = 0;
        }
    }

    fn wait(&mut self, status: Status) {
        let delay = retry_after(&status, self.retry_attempt);
        self.stop(status);
        if let Some(delay) = delay
            && !self.retry_pending
        {
            self.retry_pending = true;
            self.retry_attempt = self.retry_attempt.saturating_add(1);
            observers::after(delay, SystemEvent::Retry(self.identity));
        }
    }

    fn receive(&mut self, event: SystemEvent) {
        match event {
            SystemEvent::AppActivated => self.update_forwarding(),
            SystemEvent::RunningAppsChanged if needs_blocker_check(&self.status) => {
                let known_blocker = blocker();
                if (known_blocker.is_some() && self.status == Status::Active)
                    || matches!(&self.status, Status::Blocked(name) if known_blocker.as_ref() != Some(name))
                {
                    self.apply();
                }
            }
            SystemEvent::Pause(reason, paused) => {
                if paused {
                    self.pause |= reason as u8;
                } else {
                    self.pause &= !(reason as u8);
                }
                self.apply();
            }
            SystemEvent::PermissionChanged => self.apply(),
            SystemEvent::TapRemoved => {
                if self.status == Status::Active
                    && self.tap.as_ref().is_none_or(|tap| !tap.enabled())
                {
                    self.tap = None;
                    self.apply();
                }
            }
            SystemEvent::SecureInputChanged => {
                let active = platform::secure_input();
                if active != self.secure_input {
                    self.secure_input = active;
                    if let Some(tap) = &self.tap {
                        tap.reset();
                    }
                    if let Some(forwarding) = &mut self.forwarding {
                        forwarding.press.cancel();
                    }
                    self.update_forwarding();
                    self.sync_carbon();
                }
            }
            SystemEvent::Retry(identity) if identity == self.identity => {
                self.retry_pending = false;
                if matches!(
                    self.status,
                    Status::NeedsAccessibility
                        | Status::TapRefused
                        | Status::Blocked(_)
                        | Status::RemapUnavailable
                ) {
                    self.apply();
                }
            }
            SystemEvent::KeyboardConnected(id) => {
                if self.status == Status::Active {
                    self.remapper.connected(id);
                    self.update_forwarding();
                } else if self.remapper.has_journal() && self.lock.acquire() {
                    self.remapper.connected(id);
                    self.lock.release();
                }
            }
            SystemEvent::TapEffect {
                origin,
                route,
                generation,
                effect,
            } => {
                if self.status == Status::Active
                    && self
                        .tap
                        .as_ref()
                        .is_some_and(|tap| tap.accepts(origin, route, generation))
                {
                    match effect {
                        Effect::UnmappedCapsLock => self.repair(),
                        Effect::UnusedPress(duration) => {
                            if self.forwarding.is_none() || platform::forwarding() {
                                self.quick_press(duration);
                            }
                        }
                    }
                }
            }
            SystemEvent::PhysicalInput {
                id,
                device,
                usage,
                down,
                timestamp,
                seconds,
            } => {
                if let Some(forwarding) = &mut self.forwarding
                    && forwarding.id() == id
                    && let Some(duration) = forwarding.press.handle(device, usage, down, seconds)
                    && let Some(duration) = self
                        .tap
                        .as_ref()
                        .filter(|tap| tap.enabled())
                        .and_then(|tap| tap.physical_release(timestamp, duration))
                    && platform::forwarding()
                {
                    self.quick_press(duration);
                }
            }
            SystemEvent::PhysicalRemoved { id, device } => {
                if let Some(forwarding) = &mut self.forwarding
                    && forwarding.id() == id
                {
                    forwarding.press.remove(device);
                }
            }
            _ => {}
        }
    }

    fn repair(&mut self) {
        let mapping = self.remapper.mapping;
        if mapping.is_none() {
            return;
        }
        let (success, changed) = self.remapper.apply(mapping);
        if !success {
            self.wait(Status::RemapUnavailable);
        } else if changed {
            self.caps_lock.set(false);
        }
    }

    fn update_forwarding(&mut self) {
        let Some(tap) = &self.tap else { return };
        let mapping = self.remapper.mapping.filter(|_| {
            self.prefs.quick_press != QuickPress::None
                && !platform::secure_input()
                && platform::forwarding()
                && platform::input_monitoring_granted()
        });
        if self
            .forwarding
            .as_ref()
            .map(|forwarding| forwarding.mapping)
            != mapping
        {
            self.forwarding = mapping.and_then(Forwarding::start);
            tap.set_forwarding(self.forwarding.is_some());
        }
    }

    fn quick_press(&mut self, duration: f64) {
        if platform::secure_input() {
            return;
        }
        let action = self.prefs.quick_press.action(
            duration,
            self.caps_lock.state(),
            platform::switches_input_source(),
        );
        match action {
            Some(QuickAction::Escape) => tap::post_escape(),
            Some(QuickAction::SetCapsLock(on)) => self.caps_lock.set(on),
            Some(QuickAction::SwitchInputSource) => platform::switch_input_source(),
            None => {}
        }
    }

    fn sync_carbon(&mut self) {
        if self.recording {
            self.carbon.clear();
        } else {
            self.carbon.set(
                self.prefs,
                self.launcher,
                self.status == Status::Active && self.secure_input,
            );
        }
    }

    fn diagnostics(&mut self) -> Diagnostics {
        let active = self.status == Status::Active;
        let keyboards = self.remapper.snapshot();
        let conflicting_apps = platform::conflicts();
        let keyboard_taps = platform::keyboard_taps();
        let mapping = self.remapper.mapping;
        let takeover = active
            .then(|| {
                takeover(&keyboards, mapping, &conflicting_apps, || {
                    keyboard_taps.clone()
                })
            })
            .flatten();
        Diagnostics {
            active_key: active.then_some(self.prefs.key),
            event_tap_enabled: self.tap.as_ref().map(Tap::enabled),
            run_loop_source_valid: self.tap.as_ref().map(Tap::source_valid),
            remapped_keyboards: keyboards
                .iter()
                .filter(|(_, entries)| mapping.is_some_and(|map| entries.contains(&map)))
                .map(|(keyboard, _)| keyboard.name.clone())
                .collect(),
            conflicting_apps,
            karabiner_virtual_keyboards: keyboards
                .iter()
                .map(|(keyboard, _)| &keyboard.name)
                .filter(|name| is_karabiner_keyboard(name))
                .cloned()
                .collect(),
            karabiner_conflict: self.remapper.saw_karabiner_conflict
                || platform::karabiner_conflict(self.prefs.key),
            caps_lock_mapping_conflicts: if self.prefs.key == PhysicalKey::CapsLock {
                platform::caps_lock_preferences()
                    .into_iter()
                    .map(|identity| keyboard_name(identity, &keyboards))
                    .collect()
            } else {
                Vec::new()
            },
            takeover,
            keyboard_taps,
            secure_input_compatibility_active: active && self.prefs.secure_compatible(),
            secure_input: platform::secure_report(),
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        if !self.stopped {
            self.stop(Status::Off);
        }
    }
}

fn blocker() -> Option<String> {
    platform::conflicts()
        .into_iter()
        .find(|app| app.severity == Severity::Blocking)
        .map(|app| app.name)
}

fn takeover(
    keyboards: &[(Keyboard, Vec<Mapping>)],
    mapping: Option<Mapping>,
    conflicts: &[ConflictingApp],
    taps: impl FnOnce() -> Vec<KeyboardTap>,
) -> Option<Takeover> {
    let mapping = mapping?;
    let keyboards: Vec<_> = keyboards
        .iter()
        .filter(|(_, entries)| mapping.conflicts(entries))
        .map(|(keyboard, _)| keyboard.name.clone())
        .collect();
    if keyboards.is_empty() {
        return None;
    }
    let mut seen = BTreeSet::new();
    let likely_apps = conflicts
        .iter()
        .map(|app| app.name.clone())
        .chain(taps().into_iter().map(|tap| tap.app_name))
        .filter(|name| seen.insert(name.clone()))
        .collect();
    Some(Takeover {
        keyboards,
        likely_apps,
    })
}

fn keyboard_name(identity: KeyboardIdentity, keyboards: &[(Keyboard, Vec<Mapping>)]) -> String {
    if identity.is_default() {
        return "All keyboards".into();
    }
    keyboards
        .iter()
        .map(|(keyboard, _)| keyboard)
        .find(|keyboard| keyboard.vendor == identity.vendor && keyboard.product == identity.product)
        .map_or_else(
            || format!("Keyboard {}-{}", identity.vendor, identity.product),
            |keyboard| keyboard.name.clone(),
        )
}

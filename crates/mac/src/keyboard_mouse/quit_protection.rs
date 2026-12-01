//! Quit Protection: the tap handler, the ticker that confirms a hold and the macOS calls
//! behind them.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use dispatch2::{DispatchQueue, DispatchTime};
use islandcast_core::keyboard_mouse::quit_protection::{
    Action, Configuration, Event, Key, Modifiers, Session, Target,
};
use islandcast_core::keyboard_mouse::{Feature, tap_policy};
use objc2_app_kit::{
    NSRunningApplication, NSWorkspace, NSWorkspaceDidActivateApplicationNotification,
};
use objc2_core_graphics::{CGEvent, CGEventField, CGEventFlags, CGEventType};

use super::context::Context;
use super::system::{self, Observation, Observe};
use super::tap::{Handler, Id, MainQueue, Tap, Verdict};

/// How often a pending confirmation is checked against its deadline.
pub(super) const TICK_INTERVAL: Duration = Duration::from_millis(50);

/// Runs the work on the main queue once the span has passed.
pub(super) type Sleep = Box<dyn Fn(Duration, Box<dyn FnOnce() + Send>) + Send + Sync>;

/// The system side of Quit Protection, injected so a test can fake it.
pub(super) struct QuitSystem {
    pub(super) uptime: Arc<dyn Fn() -> f64 + Send + Sync>,
    pub(super) frontmost: Box<dyn Fn() -> Option<Target> + Send + Sync>,
    pub(super) observe_front_app: Observe,
    pub(super) observe_input_source: Observe,
    pub(super) command_character: Box<dyn Fn(u16) -> Option<String> + Send + Sync>,
    pub(super) terminate: Box<dyn Fn(i32) -> bool + Send + Sync>,
    pub(super) post: Box<dyn Fn(i32, u16) + Send + Sync>,
    pub(super) sleep: Sleep,
}

impl QuitSystem {
    pub(super) fn live() -> Self {
        Self {
            uptime: Arc::new(system::uptime),
            frontmost: Box::new(|| {
                let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
                Some(Target {
                    process_identifier: app.processIdentifier(),
                    bundle_identifier: app.bundleIdentifier()?.to_string(),
                })
            }),
            observe_front_app: Box::new(|callback| {
                // SAFETY: AppKit exports this immutable notification name for the process
                // lifetime.
                let name = unsafe { NSWorkspaceDidActivateApplicationNotification };
                system::observe_workspace(name, callback)
            }),
            observe_input_source: Box::new(system::observe_input_source),
            command_character: Box::new(system::command_character),
            terminate: Box::new(|pid| {
                NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
                    .is_some_and(|app| app.terminate())
            }),
            post: Box::new(system::post_command_key),
            sleep: Box::new(|span, work| {
                let when = DispatchTime::try_from(span).unwrap_or(DispatchTime::NOW);
                // The queue reports no failure it could have; the work is dropped with it.
                let _ = DispatchQueue::main().after(when, work);
            }),
        }
    }
}

fn modifiers(flags: CGEventFlags) -> Modifiers {
    [
        (CGEventFlags::MaskCommand, Modifiers::COMMAND),
        (CGEventFlags::MaskShift, Modifiers::SHIFT),
        (CGEventFlags::MaskAlternate, Modifiers::OPTION),
        (CGEventFlags::MaskControl, Modifiers::CONTROL),
    ]
    .into_iter()
    .filter(|(flag, _)| flags.contains(*flag))
    .fold(Modifiers::NONE, |held, (_, modifier)| held.union(modifier))
}

struct Inner {
    system: QuitSystem,
    session: Arc<Mutex<Session>>,
    generation: AtomicU64,
    /// The running ticker's cancel flag.
    ticker: Mutex<Option<Arc<AtomicBool>>>,
    main: MainQueue,
}

impl Inner {
    fn session(&self) -> MutexGuard<'_, Session> {
        self.session.lock().expect("quit session lock poisoned")
    }

    fn set_configuration(&self, configuration: Configuration) {
        self.session().engine.set_configuration(configuration);
    }

    fn relayout(&self) {
        let characters: BTreeMap<u16, String> = (0..128)
            .filter_map(|code| Some((code, (self.system.command_character)(code)?)))
            .collect();
        self.session().characters = characters;
    }

    fn refresh_target(&self) {
        let target = (self.system.frontmost)();
        self.session().target = target;
    }

    fn reset_session(self: &Arc<Self>) {
        {
            let mut session = self.session();
            session.engine.reset();
            session.clear_actions();
        }
        self.refresh_target();
        self.update(self.generation.load(Ordering::Acquire));
    }

    fn update(self: &Arc<Self>, generation: u64) {
        if generation != self.generation.load(Ordering::Acquire) {
            return;
        }
        let now = (self.system.uptime)();
        let snapshot = self.session().drain(now);
        for action in &snapshot.actions {
            self.perform(action);
        }
        let mut ticker = self.ticker.lock().expect("quit ticker lock poisoned");
        if snapshot.deadline.is_none() {
            if let Some(cancelled) = ticker.take() {
                cancelled.store(true, Ordering::Release);
            }
        } else if ticker.is_none() {
            let cancelled = Arc::new(AtomicBool::new(false));
            *ticker = Some(cancelled.clone());
            drop(ticker);
            tick(Arc::downgrade(self), cancelled, generation);
        }
    }

    fn perform(&self, action: &Action) {
        let pid = action.target.process_identifier;
        if (self.system.frontmost)().as_ref() != Some(&action.target) {
            return;
        }
        if (self.system.terminate)(pid) {
            return;
        }
        (self.system.post)(pid, action.key_code);
    }

    fn cancel_ticker(&self) {
        if let Some(cancelled) = self
            .ticker
            .lock()
            .expect("quit ticker lock poisoned")
            .take()
        {
            cancelled.store(true, Ordering::Release);
        }
    }
}

/// Sleeps one interval, updates, and goes round again until it is cancelled.
fn tick(weak: Weak<Inner>, cancelled: Arc<AtomicBool>, generation: u64) {
    let Some(inner) = weak.upgrade() else { return };
    (inner.system.sleep)(
        TICK_INTERVAL,
        Box::new(move || {
            if cancelled.load(Ordering::Acquire) {
                return;
            }
            let Some(inner) = weak.upgrade() else { return };
            inner.update(generation);
            drop(inner);
            if !cancelled.load(Ordering::Acquire) {
                tick(weak, cancelled, generation);
            }
        }),
    );
}

pub(super) struct QuitProtection {
    inner: Arc<Inner>,
    context: Context,
    configuration: Configuration,
    subscription: Option<Id>,
    observers: Vec<Observation>,
}

impl QuitProtection {
    pub(super) fn new(
        context: Context,
        system: QuitSystem,
        configuration: Configuration,
        main: MainQueue,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                system,
                session: Arc::default(),
                generation: AtomicU64::new(0),
                ticker: Mutex::new(None),
                main,
            }),
            context,
            configuration,
            subscription: None,
            observers: Vec::new(),
        }
    }

    /// The stored preferences changed.
    pub(super) fn set_configuration(&mut self, configuration: Configuration) {
        self.configuration = configuration;
        if self.subscription.is_some() {
            self.inner.set_configuration(configuration);
            self.inner
                .update(self.inner.generation.load(Ordering::Acquire));
        }
    }

    pub(super) fn start(&mut self) {
        if self.subscription.is_some() {
            return;
        }
        let inner = &self.inner;
        inner.set_configuration(self.configuration);
        inner.relayout();
        inner.refresh_target();
        let generation = inner.generation.load(Ordering::Acquire);
        let mask = [
            CGEventType::KeyDown,
            CGEventType::KeyUp,
            CGEventType::FlagsChanged,
        ]
        .into_iter()
        .fold(0, |mask, kind| mask | tap_policy::mask(kind.0));
        let handler = {
            let (session, uptime) = (inner.session.clone(), inner.system.uptime.clone());
            let (weak, main) = (Arc::downgrade(inner), inner.main.clone());
            move |kind: CGEventType, event: &CGEvent| {
                let field = |field| CGEvent::integer_value_field(Some(event), field);
                // Truncating, as the key code field holds a 16-bit virtual key.
                let code = field(CGEventField::KeyboardEventKeycode) as u16;
                let modifiers = modifiers(CGEvent::flags(Some(event)));
                let is_repeat = field(CGEventField::KeyboardEventAutorepeat) != 0;
                let consumed = {
                    let mut session = session.lock().expect("quit session lock poisoned");
                    let key = Key {
                        code,
                        command_character: session.characters.get(&code).cloned(),
                    };
                    let event = match kind {
                        CGEventType::KeyDown => {
                            session.key_code = code;
                            Event::KeyDown {
                                key,
                                modifiers,
                                is_repeat,
                            }
                        }
                        CGEventType::KeyUp => Event::KeyUp(key),
                        CGEventType::FlagsChanged => Event::ModifiersChanged(modifiers),
                        _ => return Verdict::Pass,
                    };
                    session.consume(event, uptime())
                };
                if consumed.changed {
                    let weak = weak.clone();
                    main(Box::new(move || {
                        if let Some(inner) = weak.upgrade() {
                            inner.update(generation);
                        }
                    }));
                }
                if consumed.swallow {
                    Verdict::Swallow
                } else {
                    Verdict::Pass
                }
            }
        };
        self.subscription = Some(self.context.subscribe(Tap {
            feature: Feature::QuitProtection,
            mask,
            skips_synthetic: true,
            handler: Handler::Synchronous(Arc::new(handler)),
            reset: Some(on(inner, |inner| inner.reset_session())),
        }));
        self.observers = vec![
            (inner.system.observe_front_app)(on(inner, move |inner| {
                inner.refresh_target();
                inner.update(generation);
            })),
            (inner.system.observe_input_source)(on(inner, |inner| inner.relayout())),
        ];
    }

    pub(super) fn stop(&mut self) {
        self.inner.generation.fetch_add(1, Ordering::AcqRel);
        self.inner.cancel_ticker();
        if let Some(subscription) = self.subscription.take() {
            self.context.unsubscribe(subscription);
        }
        self.observers.clear();
        *self.inner.session() = Session::default();
    }
}

fn on(
    inner: &Arc<Inner>,
    action: impl Fn(&Arc<Inner>) + Send + Sync + 'static,
) -> Arc<dyn Fn() + Send + Sync> {
    let weak = Arc::downgrade(inner);
    Arc::new(move || {
        if let Some(inner) = weak.upgrade() {
            action(&inner);
        }
    })
}

//! The hub and the four modules, driven through a fake tap session: no real tap is created, no
//! key or click is posted and no app is hidden or quit.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use islandcast_core::keyboard_mouse::Feature;
use islandcast_core::keyboard_mouse::hide_command_m::Target as HideTarget;
use islandcast_core::keyboard_mouse::middle_click::{
    ClickDecision, MiddleButton, Sink, TouchPoint,
};
use islandcast_core::keyboard_mouse::quit_protection::{Configuration, Target as QuitTarget};
use islandcast_core::keyboard_mouse::tap_policy::{self, TapOptions};
use islandcast_core::keyboard_mouse::{QuitMode, hide_command_m as hide_policy};
use objc2_core_foundation::{CFRetained, CGPoint};
use objc2_core_graphics::{CGEvent, CGEventField, CGEventFlags, CGEventType, CGMouseButton};

use super::context::Context;
use super::hide_command_m::{HideCommandM, HideSystem};
use super::hub::{Hub, SessionRequest, TapSession};
use super::middle_click::{DragChanged, MiddleClick, MiddleClickSystem, rewrite};
use super::quit_protection::{QuitProtection, QuitSystem};
use super::router::{Outcome, Router};
use super::show_desktop::{ShowDesktop, ShowDesktopSystem};
use super::system::{Observation, Observe};
use super::tap::{Callback, Handler, Id, MainQueue, Tap, Verdict};
use super::touch_source::TouchSource;

const SYNTHETIC_TAG: i64 = 0x7E57;

// MARK: Fixtures

/// Stands in for the main queue: work runs when the test drains it.
#[derive(Clone, Default)]
struct ManualQueue(Arc<Mutex<VecDeque<Work>>>);

type Work = Box<dyn FnOnce() + Send>;

impl ManualQueue {
    fn queue(&self) -> MainQueue {
        let pending = self.0.clone();
        Arc::new(move |work| pending.lock().unwrap().push_back(work))
    }

    fn drain(&self) {
        loop {
            let Some(work) = self.0.lock().unwrap().pop_front() else {
                return;
            };
            work();
        }
    }
}

/// Stands in for the tap thread: no real tap is ever created.
struct FakeSession {
    mask: u64,
    options: TapOptions,
    router: Arc<Router>,
    running: AtomicBool,
}

impl FakeSession {
    /// What the tap thread does when the tap cannot be created: the session ends on its own.
    fn fail_install(&self) {
        self.running.store(false, Ordering::Release);
        self.router.ended();
    }

    fn receive(&self, kind: CGEventType, event: &CGEvent) -> Outcome {
        self.router.receive(kind, event)
    }

    /// A disable notice followed by a tap that came back.
    fn disable_and_reenable(&self) {
        let Outcome::Reenable(ids) = self.receive(CGEventType::TapDisabledByTimeout, &blank())
        else {
            panic!("a disable notice re-enables");
        };
        self.router.reenabled(ids);
    }
}

impl TapSession for FakeSession {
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
        self.running.load(Ordering::Acquire)
    }

    fn stop(&self) {
        self.running.store(false, Ordering::Release);
    }
}

#[derive(Clone)]
struct FakeTapSystem {
    trusted: Arc<AtomicBool>,
    sessions: Arc<Mutex<Vec<Arc<FakeSession>>>>,
    main: ManualQueue,
}

impl FakeTapSystem {
    fn new() -> Self {
        Self {
            trusted: Arc::new(AtomicBool::new(true)),
            sessions: Arc::default(),
            main: ManualQueue::default(),
        }
    }

    fn make_hub(&self, synthetic_tag: i64) -> Hub {
        let (trusted, sessions) = (self.trusted.clone(), self.sessions.clone());
        Hub::new(
            synthetic_tag,
            move || trusted.load(Ordering::Acquire),
            move |request: SessionRequest| {
                let session = Arc::new(FakeSession {
                    mask: request.mask,
                    options: request.options,
                    router: request.router,
                    running: AtomicBool::new(true),
                });
                sessions.lock().unwrap().push(session.clone());
                session as Arc<dyn TapSession>
            },
            self.main.queue(),
        )
    }

    fn count(&self) -> usize {
        self.sessions.lock().unwrap().len()
    }

    fn session(&self, index: usize) -> Arc<FakeSession> {
        self.sessions.lock().unwrap()[index].clone()
    }

    fn last(&self) -> Arc<FakeSession> {
        self.session(self.count() - 1)
    }

    fn live(&self) -> Option<Arc<FakeSession>> {
        let last = self.sessions.lock().unwrap().last().cloned()?;
        last.is_running().then_some(last)
    }
}

/// Drives the hub as the runtime does: the whole ordered list on every change.
struct Subscriptions {
    hub: Hub,
    list: Vec<(Id, Tap)>,
}

impl Subscriptions {
    fn add(&mut self, tap: Tap) -> Id {
        let id = Id::new();
        self.list.push((id, tap));
        self.hub.set_subscribers(self.list.clone());
        id
    }

    fn remove(&mut self, id: Id) {
        self.list.retain(|(other, _)| *other != id);
        self.hub.set_subscribers(self.list.clone());
    }

    /// The runtime re-adds a re-enabled tap under the token it always had.
    fn insert(&mut self, id: Id, tap: Tap, index: usize) {
        self.list.insert(index, (id, tap));
        self.hub.set_subscribers(self.list.clone());
    }

    fn reverse(&mut self) {
        self.list.reverse();
        self.hub.set_subscribers(self.list.clone());
    }
}

/// A change the system announces, fired by hand.
#[derive(Clone, Default)]
struct FakeSignal {
    callbacks: Arc<Mutex<BTreeMap<u64, Callback>>>,
    next: Arc<AtomicU64>,
}

struct SignalGuard {
    callbacks: Arc<Mutex<BTreeMap<u64, Callback>>>,
    key: u64,
}

impl Drop for SignalGuard {
    fn drop(&mut self) {
        self.callbacks.lock().unwrap().remove(&self.key);
    }
}

impl FakeSignal {
    fn observe(&self) -> Observe {
        let signal = self.clone();
        Box::new(move |callback| {
            let key = signal.next.fetch_add(1, Ordering::Relaxed);
            signal.callbacks.lock().unwrap().insert(key, callback);
            Observation::new(SignalGuard {
                callbacks: signal.callbacks.clone(),
                key,
            })
        })
    }

    fn fire(&self) {
        let callbacks: Vec<Callback> = self.callbacks.lock().unwrap().values().cloned().collect();
        for callback in callbacks {
            callback();
        }
    }

    fn observers(&self) -> usize {
        self.callbacks.lock().unwrap().len()
    }
}

fn mask(kind: CGEventType) -> u64 {
    tap_policy::mask(kind.0)
}

fn blank() -> CFRetained<CGEvent> {
    CGEvent::new(None).expect("an empty event can be made")
}

#[derive(Clone, Copy, Default)]
struct KeyOptions {
    up: bool,
    is_repeat: bool,
    synthetic: Option<i64>,
}

fn key_event(code: u16, flags: CGEventFlags, options: KeyOptions) -> CFRetained<CGEvent> {
    let event =
        CGEvent::new_keyboard_event(None, code, !options.up).expect("a key event can be made");
    CGEvent::set_flags(Some(&event), flags);
    if options.is_repeat {
        CGEvent::set_integer_value_field(Some(&event), CGEventField::KeyboardEventAutorepeat, 1);
    }
    if let Some(tag) = options.synthetic {
        CGEvent::set_integer_value_field(Some(&event), CGEventField::EventSourceUserData, tag);
    }
    event
}

fn mouse_event(kind: CGEventType, at: CGPoint, button: CGMouseButton) -> CFRetained<CGEvent> {
    CGEvent::new_mouse_event(None, kind, at, button).expect("a mouse event can be made")
}

fn observer(feature: Feature, mask: u64, seen: impl Fn(i64) + Send + Sync + 'static) -> Tap {
    Tap {
        feature,
        mask,
        skips_synthetic: true,
        handler: Handler::Observe(Arc::new(move |event| seen(event.key_code))),
        reset: None,
    }
}

fn with_reset(mut tap: Tap, reset: impl Fn() + Send + Sync + 'static) -> Tap {
    tap.reset = Some(Arc::new(reset));
    tap
}

type Log = Arc<Mutex<Vec<String>>>;

fn logging(log: &Log, entry: &'static str) -> impl Fn() + Send + Sync + 'static {
    let log = log.clone();
    move || log.lock().unwrap().push(entry.to_owned())
}

fn entries(log: &Log) -> Vec<String> {
    log.lock().unwrap().clone()
}

// MARK: The hub

#[test]
fn hub_shares_one_session_and_restarts_it_only_when_it_must() {
    let system = FakeTapSystem::new();
    let hub = system.make_hub(SYNTHETIC_TAG);
    let mut subs = Subscriptions {
        hub: hub.clone(),
        list: Vec::new(),
    };
    let key_mask = mask(CGEventType::KeyDown);
    let feature = Feature::HideCommandM;
    assert!(
        system.count() == 0 && !hub.is_running(),
        "no session without subscribers"
    );

    let seen = Arc::new(Mutex::new(Vec::new()));
    let resets = Log::default();
    let first = subs.add(with_reset(
        observer(feature, key_mask, {
            let seen = seen.clone();
            move |code| seen.lock().unwrap().push(code)
        }),
        logging(&resets, "a"),
    ));
    let second = subs.add(with_reset(
        observer(feature, key_mask, |_| {}),
        logging(&resets, "b"),
    ));
    assert!(
        system.count() == 1 && hub.is_running(),
        "one shared session"
    );
    let live = system.live().unwrap();
    assert_eq!(
        live.options,
        TapOptions::ListenOnly,
        "observers alone listen only"
    );

    let key = key_event(7, CGEventFlags(0), KeyOptions::default());
    assert_eq!(
        live.receive(CGEventType::KeyDown, &key),
        Outcome::Pass,
        "an observed event passes"
    );
    system.main.drain();
    assert_eq!(
        *seen.lock().unwrap(),
        [7],
        "observers get the event on main"
    );
    CGEvent::set_integer_value_field(Some(&key), CGEventField::EventSourceUserData, SYNTHETIC_TAG);
    live.receive(CGEventType::KeyDown, &key);
    system.main.drain();
    assert_eq!(
        *seen.lock().unwrap(),
        [7],
        "our own synthetic events are skipped"
    );

    let Outcome::Reenable(disabled) = live.receive(CGEventType::TapDisabledByTimeout, &key) else {
        panic!("a disable notice re-enables, naming its subscribers");
    };
    assert_eq!(disabled.len(), 2);
    system.main.drain();
    assert!(
        entries(&resets).is_empty(),
        "no reset before the tap is re-enabled"
    );
    live.router.reenabled(disabled);
    subs.remove(second);
    system.main.drain();
    assert_eq!(
        entries(&resets),
        ["a"],
        "reset reaches live subscribers only, once"
    );
    assert_eq!(system.count(), 1, "same mask keeps the session");
    let probe = subs.add(with_reset(
        observer(feature, key_mask, |_| {}),
        logging(&resets, "p"),
    ));
    subs.reverse();
    assert_eq!(system.count(), 1, "a reorder keeps the session");
    let Outcome::Reenable(reordered) = live.receive(CGEventType::TapDisabledByTimeout, &key) else {
        panic!("a reordered disable notice names its subscribers");
    };
    assert_eq!(reordered.len(), 2, "a reorder names both subscribers");
    live.router.reenabled(reordered);
    system.main.drain();
    assert_eq!(
        entries(&resets),
        ["a", "p", "a"],
        "a reorder keeps each subscriber's reset, in the new order"
    );
    subs.remove(probe);

    let swallowing = subs.add(Tap {
        feature,
        mask: mask(CGEventType::OtherMouseDown),
        skips_synthetic: true,
        handler: Handler::Synchronous(Arc::new(|_, _| Verdict::Swallow)),
        reset: None,
    });
    assert!(
        system.count() == 2 && !system.session(0).is_running(),
        "a mask change restarts"
    );
    let live = system.live().unwrap();
    assert_eq!(
        live.options,
        TapOptions::Default,
        "a synchronous tap makes it active"
    );
    let click = mouse_event(
        CGEventType::OtherMouseDown,
        CGPoint::ZERO,
        CGMouseButton::Center,
    );
    assert_eq!(
        live.receive(CGEventType::OtherMouseDown, &click),
        Outcome::Swallow,
        "a synchronous tap swallows"
    );
    assert_eq!(
        system
            .session(0)
            .receive(CGEventType::TapDisabledByTimeout, &key),
        Outcome::Pass,
        "a replaced session's router is inert"
    );
    system.main.drain();
    assert_eq!(
        entries(&resets),
        ["a", "p", "a"],
        "no reset from a replaced session"
    );

    let mouse = subs.add(with_reset(
        observer(feature, mask(CGEventType::LeftMouseDown), |_| {}),
        logging(&resets, "m"),
    ));
    let live = system.live().unwrap();
    let Outcome::Reenable(named) = live.receive(CGEventType::TapDisabledByUserInput, &key) else {
        panic!("a disable notice names its subscribers");
    };
    live.router.reenabled(named);
    let restarts = system.count();
    subs.remove(mouse);
    system.main.drain();
    assert_eq!(
        system.count(),
        restarts + 1,
        "removing another mask restarts"
    );
    assert_eq!(
        entries(&resets),
        ["a", "p", "a", "a"],
        "a restart before delivery keeps the survivor's reset"
    );

    let live = system.live().unwrap();
    let Outcome::Reenable(again) = live.receive(CGEventType::TapDisabledByTimeout, &key) else {
        panic!("a second disable notice names its subscribers");
    };
    live.router.reenabled(again);
    let late = subs.add(with_reset(
        observer(feature, key_mask, |_| {}),
        logging(&resets, "late"),
    ));
    system.main.drain();
    assert_eq!(
        entries(&resets),
        ["a", "p", "a", "a", "a"],
        "a subscriber added after the disable gets no reset"
    );
    subs.remove(late);

    subs.remove(swallowing);
    subs.remove(first);
    assert!(
        !hub.is_running() && hub.subscriber_count() == 0,
        "the last removal ends the session"
    );

    system.trusted.store(false, Ordering::Release);
    let token = subs.add(observer(feature, key_mask, |_| {}));
    assert!(
        !hub.is_running() && !hub.is_trusted(),
        "no session without trust"
    );
    system.trusted.store(true, Ordering::Release);
    hub.refresh_permission();
    assert!(
        hub.is_running() && hub.is_trusted(),
        "granting trust starts it"
    );
    subs.remove(token);
}

/// An event and a reset queued for A, then A leaves and returns under the same id.
#[test]
fn hub_drops_what_was_queued_for_an_earlier_activation() {
    let system = FakeTapSystem::new();
    let hub = system.make_hub(SYNTHETIC_TAG);
    let mut subs = Subscriptions {
        hub,
        list: Vec::new(),
    };
    let key_mask = mask(CGEventType::KeyDown);
    let (events, resets) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let tap = with_reset(
        observer(Feature::HideCommandM, key_mask, {
            let events = events.clone();
            move |_| {
                events.fetch_add(1, Ordering::Relaxed);
            }
        }),
        {
            let resets = resets.clone();
            move || {
                resets.fetch_add(1, Ordering::Relaxed);
            }
        },
    );
    let returning = subs.add(tap.clone());
    let keeper = subs.add(observer(Feature::ShowDesktop, key_mask, |_| {}));
    let sessions = system.count();
    let live = system.live().unwrap();
    let key = key_event(7, CGEventFlags(0), KeyOptions::default());
    live.receive(CGEventType::KeyDown, &key);
    live.disable_and_reenable();
    subs.remove(returning);
    subs.insert(returning, tap, 0);
    system.main.drain();
    assert_eq!(
        system.count(),
        sessions,
        "a return under the same id keeps the session"
    );
    assert_eq!(
        events.load(Ordering::Relaxed),
        0,
        "a returning tap gets no event queued for its last activation"
    );
    assert_eq!(
        resets.load(Ordering::Relaxed),
        0,
        "a returning tap gets no reset queued for its last activation"
    );
    live.receive(CGEventType::KeyDown, &key);
    live.disable_and_reenable();
    system.main.drain();
    assert!(
        events.load(Ordering::Relaxed) == 1 && resets.load(Ordering::Relaxed) == 1,
        "a returning tap gets its new activation's event and reset"
    );
    subs.remove(keeper);
    subs.remove(returning);
}

/// Another feature restarts the tap, the reinstall fails, and the first one's token stays.
#[test]
fn hub_reports_a_failed_reinstall_once_and_retries_on_refresh() {
    let system = FakeTapSystem::new();
    let hub = system.make_hub(SYNTHETIC_TAG);
    let mut subs = Subscriptions {
        hub: hub.clone(),
        list: Vec::new(),
    };
    let resets = Log::default();
    let music = subs.add(with_reset(
        observer(Feature::HideCommandM, mask(CGEventType::KeyDown), |_| {}),
        {
            let (resets, hub) = (resets.clone(), hub.clone());
            move || {
                resets
                    .lock()
                    .unwrap()
                    .push(format!("music live={}", hub.is_running()));
            }
        },
    ));
    assert!(hub.is_running(), "an installed tap is live");
    let other = subs.add(observer(
        Feature::ShowDesktop,
        mask(CGEventType::ScrollWheel),
        |_| {},
    ));
    system.session(system.count() - 2).router.ended();
    system.main.drain();
    assert!(
        entries(&resets).is_empty() && hub.is_running(),
        "a session the hub replaced reports no loss"
    );
    system.last().fail_install();
    system.main.drain();
    assert!(
        !hub.is_running() && hub.is_trusted() && hub.subscriber_count() == 2,
        "a failed reinstall is not live"
    );
    assert_eq!(
        entries(&resets),
        ["music live=false"],
        "a failed reinstall resets the armed tap once"
    );
    hub.refresh_permission();
    assert!(
        hub.is_running() && Arc::ptr_eq(&system.live().unwrap(), &system.last()),
        "refreshing the permission retries the install"
    );
    system.main.drain();
    assert_eq!(
        entries(&resets),
        ["music live=false"],
        "a retry that installs adds no reset"
    );
    subs.remove(other);
    subs.remove(music);
}

// MARK: Hide with Command-M

#[derive(Default)]
struct HideFake {
    frontmost: Option<HideTarget>,
    characters: BTreeMap<u16, &'static str>,
    window_owners: Vec<i32>,
    hide_fails: bool,
    hidden: Vec<i32>,
    replayed: Vec<(i32, u16)>,
}

fn hide_target(pid: i32, bundle: Option<&str>, can_hide: bool) -> Option<HideTarget> {
    Some(HideTarget {
        process_identifier: pid,
        bundle_identifier: bundle.map(str::to_owned),
        can_hide,
    })
}

struct HideRig {
    fake: Arc<Mutex<HideFake>>,
    taps: FakeTapSystem,
    hub: Hub,
    front_app: FakeSignal,
    module: HideCommandM,
}

impl HideRig {
    fn new(fake: HideFake) -> Self {
        let fake = Arc::new(Mutex::new(fake));
        let taps = FakeTapSystem::new();
        let hub = taps.make_hub(SYNTHETIC_TAG);
        let front_app = FakeSignal::default();
        let system = HideSystem {
            own_pid: 999,
            frontmost: Box::new({
                let fake = fake.clone();
                move || fake.lock().unwrap().frontmost.clone()
            }),
            command_character: Box::new({
                let fake = fake.clone();
                move |code| {
                    let character = fake.lock().unwrap().characters.get(&code).copied();
                    character.map(str::to_owned)
                }
            }),
            has_windows: Box::new({
                let fake = fake.clone();
                move |pid| fake.lock().unwrap().window_owners.contains(&pid)
            }),
            hide: Box::new({
                let fake = fake.clone();
                move |pid| {
                    let mut fake = fake.lock().unwrap();
                    if fake.hide_fails {
                        return false;
                    }
                    fake.hidden.push(pid);
                    true
                }
            }),
            replay: Box::new({
                let fake = fake.clone();
                move |pid, code| fake.lock().unwrap().replayed.push((pid, code))
            }),
            observe_front_app: front_app.observe(),
            observe_input_source: FakeSignal::default().observe(),
        };
        let [context, ..] = Context::all(&hub);
        let mut module = HideCommandM::new(context, system, taps.main.queue());
        module.start();
        Self {
            fake,
            taps,
            hub,
            front_app,
            module,
        }
    }

    fn key(&self, code: u16, flags: CGEventFlags, options: KeyOptions) -> Outcome {
        let event = key_event(code, flags, options);
        self.taps.last().receive(CGEventType::KeyDown, &event)
    }

    fn command(&self, code: u16) -> Outcome {
        self.key(code, CGEventFlags::MaskCommand, KeyOptions::default())
    }

    fn fake(&self) -> std::sync::MutexGuard<'_, HideFake> {
        self.fake.lock().unwrap()
    }
}

fn hide_fake() -> HideFake {
    HideFake {
        frontmost: hide_target(42, Some("com.example.app"), true),
        characters: BTreeMap::from([(46, "m")]),
        ..HideFake::default()
    }
}

#[test]
fn hide_module_hides_the_front_app_on_plain_command_m() {
    let rig = HideRig::new(hide_fake());
    assert!(
        rig.taps.last().is_running(),
        "default-on switch installs the tap"
    );
    assert_eq!(
        rig.command(46),
        Outcome::Swallow,
        "plain Command-M is swallowed"
    );
    rig.taps.main.drain();
    assert_eq!(
        rig.fake().hidden,
        [42],
        "plain Command-M hides the front app"
    );

    let command = CGEventFlags::MaskCommand;
    for flags in [
        command | CGEventFlags::MaskAlternate,
        command | CGEventFlags::MaskShift,
        command | CGEventFlags::MaskControl,
        command | CGEventFlags::MaskSecondaryFn,
        CGEventFlags(0),
    ] {
        assert_eq!(
            rig.key(46, flags, KeyOptions::default()),
            Outcome::Pass,
            "only plain Command hides: {flags:?}"
        );
    }
    assert_eq!(rig.command(45), Outcome::Pass, "another key passes");

    rig.fake().hidden.clear();
    let repeat = KeyOptions {
        is_repeat: true,
        ..KeyOptions::default()
    };
    assert_eq!(
        rig.key(46, command, repeat),
        Outcome::Swallow,
        "autorepeat never reaches the app"
    );
    rig.taps.main.drain();
    assert!(rig.fake().hidden.is_empty(), "autorepeat never hides again");

    let synthetic = KeyOptions {
        synthetic: Some(SYNTHETIC_TAG),
        ..KeyOptions::default()
    };
    assert_eq!(
        rig.key(46, command, synthetic),
        Outcome::Pass,
        "our own replay is not caught again"
    );

    assert_eq!(rig.command(46), Outcome::Swallow);
    rig.fake().frontmost = hide_target(7, None, true);
    rig.taps.main.drain();
    assert!(
        rig.fake().hidden.is_empty() && rig.fake().replayed.is_empty(),
        "a front app that changed is left alone"
    );

    rig.fake().frontmost = hide_target(7, None, false);
    rig.front_app.fire();
    assert_eq!(
        rig.command(46),
        Outcome::Pass,
        "an app that cannot hide gets its own Command-M"
    );

    rig.fake().frontmost = hide_target(8, None, true);
    rig.taps.last().disable_and_reenable();
    rig.taps.main.drain();
    assert_eq!(
        rig.command(46),
        Outcome::Swallow,
        "reset rereads the front app"
    );
    rig.fake().hide_fails = true;
    rig.taps.main.drain();
    assert_eq!(
        rig.fake().replayed,
        [(8, 46)],
        "a refused hide replays Command-M to the app"
    );

    rig.fake().frontmost = hide_target(999, None, true);
    rig.front_app.fire();
    assert_eq!(
        rig.command(46),
        Outcome::Pass,
        "Islandcast's own windows keep Command-M"
    );
}

#[test]
fn hide_module_replays_command_m_to_a_windowless_finder() {
    let rig = HideRig::new(HideFake {
        frontmost: hide_target(5, Some(hide_policy::FINDER_BUNDLE_IDENTIFIER), true),
        ..hide_fake()
    });
    assert_eq!(rig.command(46), Outcome::Swallow);
    rig.taps.main.drain();
    assert!(
        rig.fake().hidden.is_empty() && rig.fake().replayed == [(5, 46)],
        "windowless Finder gets Command-M replayed"
    );
    rig.fake().window_owners = vec![5];
    assert_eq!(rig.command(46), Outcome::Swallow);
    rig.taps.main.drain();
    assert_eq!(rig.fake().hidden, [5], "Finder with a window hides");
}

#[test]
fn hide_module_follows_the_layout_and_leaves_with_its_switch() {
    let mut rig = HideRig::new(HideFake {
        characters: BTreeMap::from([(46, ","), (41, "m")]),
        ..hide_fake()
    });
    assert_eq!(
        rig.command(46),
        Outcome::Pass,
        "on AZERTY 46 is Command-comma and passes"
    );
    assert_eq!(
        rig.command(41),
        Outcome::Swallow,
        "the layout's Command-M key hides"
    );
    rig.module.stop();
    assert!(
        rig.hub.subscriber_count() == 0 && !rig.taps.last().is_running(),
        "switch off removes the tap"
    );
    assert_eq!(rig.front_app.observers(), 0, "and its observers");
    rig.taps.main.drain();
    assert!(
        rig.fake().hidden.is_empty(),
        "a press queued before stop never hides"
    );
}

// MARK: Show Desktop with F3

struct DesktopRig {
    standard_function_keys: Arc<AtomicBool>,
    fn_state_reads: Arc<AtomicUsize>,
    toggles: Arc<AtomicUsize>,
    function_keys: FakeSignal,
    taps: FakeTapSystem,
    hub: Hub,
    module: ShowDesktop,
}

impl DesktopRig {
    fn new(standard_function_keys: bool) -> Self {
        let standard_function_keys = Arc::new(AtomicBool::new(standard_function_keys));
        let fn_state_reads = Arc::new(AtomicUsize::new(0));
        let toggles = Arc::new(AtomicUsize::new(0));
        let function_keys = FakeSignal::default();
        let taps = FakeTapSystem::new();
        let hub = taps.make_hub(SYNTHETIC_TAG);
        let system = ShowDesktopSystem {
            standard_function_keys: Box::new({
                let (state, reads) = (standard_function_keys.clone(), fn_state_reads.clone());
                move || {
                    reads.fetch_add(1, Ordering::Relaxed);
                    state.load(Ordering::Relaxed)
                }
            }),
            observe_function_keys: function_keys.observe(),
            toggle_desktop: Box::new({
                let toggles = toggles.clone();
                move || {
                    toggles.fetch_add(1, Ordering::Relaxed);
                }
            }),
        };
        let [_, context, ..] = Context::all(&hub);
        let mut module = ShowDesktop::new(context, system, taps.main.queue());
        module.start();
        Self {
            standard_function_keys,
            fn_state_reads,
            toggles,
            function_keys,
            taps,
            hub,
            module,
        }
    }

    fn key(&self, code: u16, flags: CGEventFlags, options: KeyOptions) -> Outcome {
        let event = key_event(code, flags, options);
        self.taps.last().receive(CGEventType::KeyDown, &event)
    }

    fn plain(&self, code: u16) -> Outcome {
        self.key(code, CGEventFlags(0), KeyOptions::default())
    }

    fn toggles(&self) -> usize {
        self.taps.main.drain();
        self.toggles.load(Ordering::Relaxed)
    }

    fn flip_standard_function_keys(&self, on: bool) {
        self.standard_function_keys.store(on, Ordering::Relaxed);
        self.function_keys.fire();
    }
}

#[test]
fn show_desktop_module_toggles_once_per_fresh_press() {
    let rig = DesktopRig::new(false);
    assert!(
        rig.taps.last().is_running(),
        "tap runs while the switch is on"
    );
    assert_eq!(rig.plain(160), Outcome::Swallow, "F3 swallows");
    assert_eq!(rig.toggles(), 1, "first F3 shows the desktop");
    assert_eq!(rig.plain(160), Outcome::Swallow, "second F3 swallows");
    assert_eq!(rig.toggles(), 2, "second F3 toggles the Dock back");
    for flags in [
        CGEventFlags::MaskCommand,
        CGEventFlags::MaskShift,
        CGEventFlags::MaskAlternate,
        CGEventFlags::MaskControl,
    ] {
        assert_eq!(
            rig.key(160, flags, KeyOptions::default()),
            Outcome::Pass,
            "modified F3 passes: {flags:?}"
        );
    }
    assert_eq!(rig.plain(99), Outcome::Pass, "99 passes with fnState off");
    let synthetic = KeyOptions {
        synthetic: Some(SYNTHETIC_TAG),
        ..KeyOptions::default()
    };
    assert_eq!(
        rig.key(160, CGEventFlags(0), synthetic),
        Outcome::Pass,
        "our own synthetic key passes"
    );
    assert_eq!(rig.toggles(), 2, "nothing passed through acted");
    let repeat = KeyOptions {
        is_repeat: true,
        ..KeyOptions::default()
    };
    assert_eq!(
        rig.key(160, CGEventFlags(0), repeat),
        Outcome::Swallow,
        "a held F3's repeat is swallowed"
    );
    assert_eq!(rig.toggles(), 2, "a held F3 toggles once");
    rig.flip_standard_function_keys(true);
    assert_eq!(
        rig.plain(99),
        Outcome::Swallow,
        "turning standard F-keys on mid-session catches 99"
    );
    assert_eq!(
        rig.key(99, CGEventFlags(0), repeat),
        Outcome::Swallow,
        "a held 99 repeats swallowed"
    );
    assert_eq!(rig.toggles(), 3, "99 toggles once after the change");
    rig.flip_standard_function_keys(false);
    assert_eq!(
        rig.plain(99),
        Outcome::Pass,
        "turning standard F-keys off mid-session releases 99"
    );
    assert_eq!(rig.toggles(), 3, "99 never acts once the change is off");
}

#[test]
fn show_desktop_module_drops_a_press_queued_before_stop() {
    let mut rig = DesktopRig::new(true);
    assert_eq!(
        rig.plain(99),
        Outcome::Swallow,
        "99 swallows with fnState on"
    );
    assert_eq!(
        rig.plain(160),
        Outcome::Swallow,
        "160 still acts with fnState on"
    );
    assert_eq!(rig.toggles(), 2, "both keys toggle with fnState on");

    assert_eq!(rig.plain(160), Outcome::Swallow, "queued before stop");
    rig.module.stop();
    assert_eq!(rig.toggles(), 2, "a press queued before stop never acts");
    assert_eq!(rig.hub.subscriber_count(), 0, "switch off unsubscribes");
    assert!(!rig.taps.last().is_running(), "switch off stops the tap");

    let reads = rig.fn_state_reads.load(Ordering::Relaxed);
    rig.flip_standard_function_keys(false);
    assert_eq!(
        rig.fn_state_reads.load(Ordering::Relaxed),
        reads,
        "stop tears the preference observer down"
    );
}

// MARK: Quit Protection

type Sleeper = (f64, Box<dyn FnOnce() + Send>);

#[derive(Default)]
struct QuitFake {
    clock: f64,
    uptime_reads: usize,
    scheduled_wakes: usize,
    frontmost: Option<QuitTarget>,
    terminate_fails: bool,
    terminated: Vec<i32>,
    posted: Vec<(i32, u16)>,
}

fn editor() -> Option<QuitTarget> {
    Some(QuitTarget {
        process_identifier: 42,
        bundle_identifier: "test.editor".into(),
    })
}

struct QuitRig {
    fake: Arc<Mutex<QuitFake>>,
    sleepers: Arc<Mutex<Vec<Sleeper>>>,
    front_app: FakeSignal,
    taps: FakeTapSystem,
    hub: Hub,
    module: QuitProtection,
}

impl QuitRig {
    fn new() -> Self {
        let fake = Arc::new(Mutex::new(QuitFake {
            clock: 100.0,
            frontmost: editor(),
            ..QuitFake::default()
        }));
        let sleepers: Arc<Mutex<Vec<Sleeper>>> = Arc::default();
        let front_app = FakeSignal::default();
        let taps = FakeTapSystem::new();
        let hub = taps.make_hub(SYNTHETIC_TAG);
        let system = QuitSystem {
            uptime: Arc::new({
                let fake = fake.clone();
                move || {
                    let mut fake = fake.lock().unwrap();
                    fake.uptime_reads += 1;
                    fake.clock
                }
            }),
            frontmost: Box::new({
                let fake = fake.clone();
                move || fake.lock().unwrap().frontmost.clone()
            }),
            observe_front_app: front_app.observe(),
            observe_input_source: FakeSignal::default().observe(),
            command_character: Box::new(|code| {
                let character = match code {
                    12 => "q",
                    13 => "w",
                    0 => "a",
                    _ => return None,
                };
                Some(character.to_owned())
            }),
            terminate: Box::new({
                let fake = fake.clone();
                move |pid| {
                    let mut fake = fake.lock().unwrap();
                    if fake.terminate_fails {
                        return false;
                    }
                    fake.terminated.push(pid);
                    true
                }
            }),
            post: Box::new({
                let fake = fake.clone();
                move |pid, code| fake.lock().unwrap().posted.push((pid, code))
            }),
            // The wake runs only when `advance` reaches its deadline.
            sleep: Box::new({
                let (fake, sleepers) = (fake.clone(), sleepers.clone());
                move |span: Duration, work| {
                    let deadline = {
                        let mut fake = fake.lock().unwrap();
                        fake.scheduled_wakes += 1;
                        fake.clock + span.as_secs_f64()
                    };
                    sleepers.lock().unwrap().push((deadline, work));
                    let sleepers = sleepers.clone();
                    Box::new(move || sleepers.lock().unwrap().retain(|(at, _)| *at != deadline))
                }
            }),
        };
        let [_, _, context, _] = Context::all(&hub);
        let mut module =
            QuitProtection::new(context, system, Configuration::default(), taps.main.queue());
        module.start();
        Self {
            fake,
            sleepers,
            front_app,
            taps,
            hub,
            module,
        }
    }

    fn send(&self, kind: CGEventType, event: &CGEvent) -> Outcome {
        self.taps.last().receive(kind, event)
    }

    fn key(&self, code: u16, flags: CGEventFlags, options: KeyOptions) -> Outcome {
        let kind = if options.up {
            CGEventType::KeyUp
        } else {
            CGEventType::KeyDown
        };
        self.send(kind, &key_event(code, flags, options))
    }

    fn down(&self, code: u16) -> Outcome {
        self.key(code, CGEventFlags::MaskCommand, KeyOptions::default())
    }

    fn up(&self, code: u16) -> Outcome {
        let up = KeyOptions {
            up: true,
            ..KeyOptions::default()
        };
        self.key(code, CGEventFlags::MaskCommand, up)
    }

    fn flags(&self, flags: CGEventFlags) -> Outcome {
        let event = blank();
        CGEvent::set_type(Some(&event), CGEventType::FlagsChanged);
        CGEvent::set_flags(Some(&event), flags);
        self.send(CGEventType::FlagsChanged, &event)
    }

    fn drain(&self) {
        self.taps.main.drain();
    }

    /// Lets queued work run first, then wakes every pending wake the new uptime has reached.
    fn advance(&self, time: f64) {
        self.drain();
        self.fake().clock = time;
        let due: Vec<Sleeper> = {
            let mut sleepers = self.sleepers.lock().unwrap();
            let (due, waiting) = std::mem::take(&mut *sleepers)
                .into_iter()
                .partition(|(deadline, _)| *deadline <= time);
            *sleepers = waiting;
            due
        };
        for (_, wake) in due {
            wake();
        }
        self.drain();
    }

    fn set_mode(&mut self, mode: QuitMode) {
        self.module.set_configuration(Configuration {
            quit_enabled: true,
            mode,
        });
        self.drain();
    }

    fn fake(&self) -> std::sync::MutexGuard<'_, QuitFake> {
        self.fake.lock().unwrap()
    }

    fn terminated(&self) -> Vec<i32> {
        self.fake().terminated.clone()
    }
}

#[test]
fn quit_module_confirms_a_hold_and_a_double_press() {
    let mut rig = QuitRig::new();
    assert!(
        rig.taps.last().is_running(),
        "default-on switch installs the tap"
    );

    rig.advance(100.0);
    assert_eq!(rig.down(12), Outcome::Swallow, "Command-Q arms");
    rig.advance(100.4);
    assert!(rig.terminated().is_empty(), "nothing quits before 0.8 s");
    rig.advance(100.8);
    assert!(
        rig.terminated() == [42] && rig.fake().posted.is_empty(),
        "0.8 s hold terminates natively"
    );
    assert_eq!(
        rig.up(12),
        Outcome::Swallow,
        "the confirming release is swallowed"
    );

    rig.fake().terminate_fails = true;
    rig.advance(110.0);
    rig.down(12);
    rig.advance(110.8);
    assert_eq!(
        rig.fake().posted,
        [(42, 12)],
        "a refused terminate falls back to a posted Command-Q"
    );
    rig.up(12);
    rig.fake().terminate_fails = false;

    rig.advance(120.0);
    rig.down(12);
    rig.fake().frontmost = Some(QuitTarget {
        process_identifier: 43,
        bundle_identifier: "test.other".into(),
    });
    rig.advance(120.8);
    assert!(
        rig.terminated() == [42] && rig.fake().posted == [(42, 12)],
        "a target no longer frontmost is spared"
    );
    rig.up(12);
    rig.fake().frontmost = editor();
    rig.front_app.fire();

    rig.advance(125.0);
    assert_eq!(rig.down(13), Outcome::Pass, "Command-W is never protected");
    rig.up(13);

    rig.set_mode(QuitMode::DoublePress);
    rig.advance(130.0);
    assert_eq!(rig.down(12), Outcome::Swallow, "first press swallowed");
    rig.up(12);
    rig.flags(CGEventFlags(0));
    rig.drain();
    assert_eq!(rig.terminated(), [42], "one Command-Q does not quit");
    rig.advance(130.9);
    rig.flags(CGEventFlags::MaskCommand);
    assert_eq!(rig.down(12), Outcome::Swallow, "second press swallowed");
    rig.drain();
    assert_eq!(
        rig.terminated(),
        [42, 42],
        "double press within 1 s quits after releasing Command"
    );
    rig.up(12);
    rig.drain();

    rig.advance(140.0);
    rig.down(12);
    rig.up(12);
    let escape_down = KeyOptions::default();
    let escape_up = KeyOptions {
        up: true,
        ..KeyOptions::default()
    };
    assert_eq!(
        rig.key(53, CGEventFlags(0), escape_down),
        Outcome::Swallow,
        "Esc is swallowed while armed"
    );
    assert_eq!(
        rig.key(53, CGEventFlags(0), escape_up),
        Outcome::Swallow,
        "its release too"
    );
    rig.advance(140.3);
    rig.down(12);
    rig.drain();
    assert_eq!(
        rig.terminated(),
        [42, 42],
        "after Esc a press arms again instead of quitting"
    );
    rig.up(12);
    rig.advance(141.301);

    rig.set_mode(QuitMode::Hold);
    rig.advance(150.0);
    assert_eq!(rig.down(48), Outcome::Pass, "Command-Tab passes");
    assert_eq!(
        rig.down(12),
        Outcome::Pass,
        "Command-Q in the app switcher passes"
    );
    rig.up(12);
    rig.advance(151.0);
    assert_eq!(rig.terminated(), [42, 42], "Command-Tab never arms");
    rig.flags(CGEventFlags(0));

    rig.advance(160.0);
    assert_eq!(
        rig.down(12),
        Outcome::Swallow,
        "arms again after Command is released"
    );
    rig.drain();
    rig.taps.last().disable_and_reenable();
    rig.drain();
    rig.advance(161.0);
    assert_eq!(
        rig.terminated(),
        [42, 42],
        "reset clears the half-armed hold"
    );
    assert_eq!(
        rig.up(12),
        Outcome::Pass,
        "reset forgets the swallowed release"
    );

    let reads = rig.fake().uptime_reads;
    let (none, up) = (CGEventFlags(0), escape_up);
    rig.key(0, none, KeyOptions::default());
    rig.key(0, none, up);
    rig.down(0);
    rig.flags(CGEventFlags::MaskShift);
    rig.flags(none);
    rig.drain();
    assert_eq!(
        rig.fake().uptime_reads - reads,
        5,
        "events that change nothing never hop to main"
    );

    rig.advance(170.0);
    rig.down(12);
    rig.drain();
    rig.module.stop();
    rig.advance(171.0);
    assert_eq!(
        rig.terminated(),
        [42, 42],
        "a hold armed before stop never fires"
    );
    assert!(
        rig.hub.subscriber_count() == 0 && !rig.taps.last().is_running(),
        "switch off removes the tap"
    );
    assert!(
        rig.sleepers.lock().unwrap().is_empty(),
        "and the wake is cancelled with it"
    );
}

#[test]
fn quit_module_uses_one_wake_at_the_confirmation_deadline() {
    let rig = QuitRig::new();
    rig.advance(100.0);
    assert!(rig.sleepers.lock().unwrap().is_empty(), "idle has no wake");
    rig.down(12);
    rig.drain();
    let deadlines: Vec<_> = rig
        .sleepers
        .lock()
        .unwrap()
        .iter()
        .map(|(at, _)| *at)
        .collect();
    assert_eq!(deadlines, [100.8], "hold schedules its deadline once");
    rig.front_app.fire();
    rig.drain();
    assert_eq!(
        rig.fake().scheduled_wakes,
        1,
        "an unchanged deadline is not rescheduled"
    );
    rig.advance(100.79);
    assert!(rig.terminated().is_empty(), "the hold is still pending");
    rig.advance(100.8);
    assert_eq!(rig.terminated(), [42]);
    assert!(
        rig.sleepers.lock().unwrap().is_empty(),
        "confirmation has no next wake"
    );
}

// MARK: Trackpad middle click

#[derive(Default)]
struct SourceLog {
    made: usize,
    started: usize,
    stopped: usize,
    sink: Option<Sink>,
}

struct FakeSource {
    log: Arc<Mutex<SourceLog>>,
    has_devices: bool,
}

impl TouchSource for FakeSource {
    fn start(&mut self, sink: Sink) -> bool {
        if !self.has_devices {
            return false;
        }
        let mut log = self.log.lock().unwrap();
        log.started += 1;
        log.sink = Some(sink);
        true
    }

    fn stop(&mut self) {
        let mut log = self.log.lock().unwrap();
        log.stopped += 1;
        log.sink = None;
    }
}

struct ClickRig {
    clock: Arc<Mutex<f64>>,
    posted: Arc<Mutex<Vec<MiddleButton>>>,
    source: Arc<Mutex<SourceLog>>,
    has_devices: Arc<AtomicBool>,
    drag: Arc<Mutex<Option<DragChanged>>>,
    wake: FakeSignal,
    devices: FakeSignal,
    taps: FakeTapSystem,
    hub: Hub,
    module: MiddleClick,
}

impl ClickRig {
    fn new() -> Self {
        let clock = Arc::new(Mutex::new(100.0));
        let posted: Arc<Mutex<Vec<MiddleButton>>> = Arc::default();
        let source: Arc<Mutex<SourceLog>> = Arc::default();
        let has_devices = Arc::new(AtomicBool::new(true));
        let drag: Arc<Mutex<Option<DragChanged>>> = Arc::default();
        let (wake, devices) = (FakeSignal::default(), FakeSignal::default());
        let taps = FakeTapSystem::new();
        let hub = taps.make_hub(SYNTHETIC_TAG);
        let system = MiddleClickSystem {
            clock: Box::new({
                let clock = clock.clone();
                move || *clock.lock().unwrap()
            }),
            seconds_since_key_down: Box::new(|| 10.0),
            post: Box::new({
                let posted = posted.clone();
                move |button| posted.lock().unwrap().push(button)
            }),
            make_source: Box::new({
                let (log, has_devices) = (source.clone(), has_devices.clone());
                move || {
                    log.lock().unwrap().made += 1;
                    Some(Box::new(FakeSource {
                        log: log.clone(),
                        has_devices: has_devices.load(Ordering::Relaxed),
                    }) as Box<dyn TouchSource>)
                }
            }),
            // Like the live monitor, reports the setting at once.
            observe_drag: Box::new({
                let drag = drag.clone();
                move |changed| {
                    changed(false);
                    *drag.lock().unwrap() = Some(changed);
                    Observation::new(())
                }
            }),
            observe_wake: wake.observe(),
            observe_devices: devices.observe(),
        };
        let [.., context] = Context::all(&hub);
        let mut module = MiddleClick::new(context, system);
        module.start();
        Self {
            clock,
            posted,
            source,
            has_devices,
            drag,
            wake,
            devices,
            taps,
            hub,
            module,
        }
    }

    fn frame(&self, points: &[TouchPoint]) {
        let sink = self.source.lock().unwrap().sink.clone();
        let sink = sink.expect("the touch source is started");
        // Read first: the engine asks the same clock while the sink runs.
        let time = *self.clock.lock().unwrap();
        sink(1, points, time);
    }

    fn advance(&self, seconds: f64) {
        *self.clock.lock().unwrap() += seconds;
    }

    /// Sends a left-button event through the tap and returns its outcome and resulting type.
    fn send(&self, kind: CGEventType) -> (Outcome, CGEventType) {
        let event = mouse_event(kind, CGPoint::ZERO, CGMouseButton::Left);
        let outcome = self.taps.last().receive(kind, &event);
        (outcome, CGEvent::r#type(Some(&event)))
    }

    fn posted(&self) -> Vec<MiddleButton> {
        std::mem::take(&mut *self.posted.lock().unwrap())
    }
}

fn fingers() -> Vec<TouchPoint> {
    [0.0_f32, 0.1, 0.2]
        .into_iter()
        .zip(0..)
        .map(|(x, id)| TouchPoint {
            id,
            x,
            y: 0.5,
            down: true,
        })
        .collect()
}

#[test]
fn middle_click_module_subscribes_to_the_left_button_sequence() {
    let mut rig = ClickRig::new();
    let wanted = mask(CGEventType::LeftMouseDown)
        | mask(CGEventType::LeftMouseDragged)
        | mask(CGEventType::LeftMouseUp);
    let live = rig.taps.live().unwrap();
    assert!(
        live.mask == wanted && live.options == TapOptions::Default,
        "the module subscribes synchronously to the left-button sequence"
    );
    assert_eq!(rig.hub.subscriber_count(), 1);
    assert_eq!(
        rig.source.lock().unwrap().started,
        1,
        "and reads the devices"
    );

    rig.module.stop();
    assert!(
        rig.hub.subscriber_count() == 0 && rig.taps.live().is_none(),
        "stop removes the module's tap"
    );
    assert!(
        rig.source.lock().unwrap().sink.is_none(),
        "and stops the touch source"
    );
    assert!(
        rig.wake.observers() == 0 && rig.devices.observers() == 0,
        "and its observers"
    );
}

#[test]
fn middle_click_module_turns_frames_and_presses_into_middle_clicks() {
    let rig = ClickRig::new();
    rig.frame(&fingers());
    rig.advance(0.1);
    rig.frame(&[]);
    assert_eq!(
        rig.posted(),
        [MiddleButton::Down, MiddleButton::Up],
        "a three-finger tap posts one middle click"
    );

    rig.advance(1.0);
    rig.frame(&fingers());
    rig.advance(0.1);
    rig.frame(&fingers());
    assert_eq!(
        rig.send(CGEventType::LeftMouseDown),
        (Outcome::Pass, CGEventType::OtherMouseDown),
        "a three-finger press is rewritten to a middle down"
    );
    assert_eq!(
        rig.send(CGEventType::LeftMouseDragged),
        (Outcome::Pass, CGEventType::OtherMouseDragged)
    );
    assert_eq!(
        rig.send(CGEventType::LeftMouseUp),
        (Outcome::Pass, CGEventType::OtherMouseUp)
    );
    assert!(rig.posted().is_empty(), "a press posts nothing");
    rig.advance(0.1);
    rig.frame(&fingers());
    assert_eq!(
        rig.send(CGEventType::LeftMouseDown),
        (Outcome::Swallow, CGEventType::LeftMouseDown),
        "the trackpad's bounce is swallowed"
    );
    rig.send(CGEventType::LeftMouseUp);

    rig.advance(1.0);
    rig.frame(&fingers());
    rig.advance(0.1);
    rig.frame(&fingers());
    rig.send(CGEventType::LeftMouseDown);
    rig.taps.last().disable_and_reenable();
    rig.taps.main.drain();
    assert_eq!(
        rig.posted(),
        [MiddleButton::Up],
        "a tap that lost events releases the held middle button"
    );

    let drag = rig.drag.lock().unwrap().clone().unwrap();
    drag(true);
    rig.advance(1.0);
    rig.frame(&fingers());
    rig.advance(0.1);
    rig.frame(&fingers());
    assert_eq!(
        rig.send(CGEventType::LeftMouseDown),
        (Outcome::Pass, CGEventType::LeftMouseDown),
        "Three Finger Drag owns the press"
    );
}

#[test]
fn middle_click_module_rereads_the_devices_on_wake_and_hotplug() {
    let mut rig = ClickRig::new();
    rig.frame(&fingers());
    rig.advance(0.1);
    rig.frame(&fingers());
    rig.send(CGEventType::LeftMouseDown);
    rig.wake.fire();
    {
        let source = rig.source.lock().unwrap();
        assert!(
            source.made == 2 && source.started == 2 && source.stopped == 1,
            "wake stops the old source and starts a new one"
        );
    }
    assert_eq!(
        rig.posted(),
        [MiddleButton::Up],
        "and releases what was held"
    );
    rig.devices.fire();
    assert_eq!(
        rig.source.lock().unwrap().started,
        3,
        "a device arriving or leaving does the same"
    );

    rig.has_devices.store(false, Ordering::Relaxed);
    rig.devices.fire();
    {
        let source = rig.source.lock().unwrap();
        assert!(
            source.made == 4 && source.started == 3 && source.sink.is_none(),
            "with no trackpad left the source is dropped"
        );
    }
    assert_eq!(
        rig.send(CGEventType::LeftMouseDown),
        (Outcome::Pass, CGEventType::LeftMouseDown),
        "and clicks stay ordinary"
    );
    rig.has_devices.store(true, Ordering::Relaxed);
    rig.devices.fire();
    assert_eq!(
        rig.source.lock().unwrap().started,
        4,
        "a trackpad that comes back is read again"
    );

    rig.module.stop();
    rig.wake.fire();
    assert_eq!(
        rig.source.lock().unwrap().made,
        5,
        "a stopped module starts no source"
    );
}

#[test]
fn rewrite_changes_the_button_and_keeps_the_event() {
    for (decision, kind) in [
        (ClickDecision::Down, CGEventType::OtherMouseDown),
        (ClickDecision::Drag, CGEventType::OtherMouseDragged),
        (ClickDecision::Up, CGEventType::OtherMouseUp),
    ] {
        let at = CGPoint { x: 40.0, y: 50.0 };
        let event = mouse_event(CGEventType::LeftMouseDown, at, CGMouseButton::Left);
        rewrite(&event, decision);
        assert_eq!(CGEvent::r#type(Some(&event)), kind);
        assert_eq!(
            CGEvent::integer_value_field(Some(&event), CGEventField::MouseEventButtonNumber),
            2
        );
        assert_eq!(CGEvent::location(Some(&event)), at);
    }
    for decision in [ClickDecision::Pass, ClickDecision::Swallow] {
        let untouched = mouse_event(
            CGEventType::LeftMouseDown,
            CGPoint::ZERO,
            CGMouseButton::Left,
        );
        rewrite(&untouched, decision);
        assert_eq!(
            CGEvent::r#type(Some(&untouched)),
            CGEventType::LeftMouseDown
        );
    }
}

//! The one shared event tap: installed only while something subscribes, gone with the last.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use islandcast_core::keyboard_mouse::tap_policy::{self, TapOptions};

use super::router::{Consumer, Router};
use super::tap::{Handler, Id, MainQueue, Tap, TapEvent};

/// What the hub asks its session factory for; the live factory is the tap thread.
pub(super) struct SessionRequest {
    pub(super) mask: u64,
    pub(super) options: TapOptions,
    pub(super) router: Arc<Router>,
}

/// One installed tap. The hub creates a new session whenever its mask or options change.
pub(super) trait TapSession: Send + Sync {
    fn mask(&self) -> u64;
    fn options(&self) -> TapOptions;
    fn router(&self) -> &Arc<Router>;
    fn is_running(&self) -> bool;
    fn stop(&self);
}

type MakeSession = Box<dyn Fn(SessionRequest) -> Arc<dyn TapSession> + Send + Sync>;

#[derive(Default)]
struct State {
    /// Trust as last read; macOS announces no change, so `refresh_permission` rereads it.
    is_trusted: bool,
    taps: HashMap<Id, Tap>,
    activations: HashMap<Id, Id>,
    order: Vec<Id>,
    session: Option<Arc<dyn TapSession>>,
    generation: u64,
}

struct Inner {
    state: Mutex<State>,
    synthetic_tag: i64,
    read_trust: Box<dyn Fn() -> bool + Send + Sync>,
    make_session: MakeSession,
    main: MainQueue,
}

/// Every method runs on the main queue.
#[derive(Clone)]
pub(super) struct Hub(Arc<Inner>);

impl Hub {
    pub(super) fn new(
        synthetic_tag: i64,
        is_trusted: impl Fn() -> bool + Send + Sync + 'static,
        make_session: impl Fn(SessionRequest) -> Arc<dyn TapSession> + Send + Sync + 'static,
        main: MainQueue,
    ) -> Self {
        Self(Arc::new(Inner {
            state: Mutex::default(),
            synthetic_tag,
            read_trust: Box::new(is_trusted),
            make_session: Box::new(make_session),
            main,
        }))
    }

    pub(super) fn is_trusted(&self) -> bool {
        self.0.lock().is_trusted
    }

    pub(super) fn subscriber_count(&self) -> usize {
        self.0.lock().order.len()
    }

    pub(super) fn is_running(&self) -> bool {
        let session = self.0.lock().session.clone();
        session.is_some_and(|session| session.is_running())
    }

    pub(super) fn has_live_session(&self) -> bool {
        let session = self.0.lock().session.clone();
        session.is_some_and(|session| session.router().is_active())
    }

    /// The whole ordered list each time: synchronous handlers run in this order.
    pub(super) fn set_subscribers(&self, subscribers: Vec<(Id, Tap)>) {
        assert!(
            subscribers.iter().all(|(_, tap)| tap.mask != 0),
            "a tap must ask for at least one event type"
        );
        let mut state = self.0.lock();
        // A returning caller id gets a new activation, so nothing queued for the old one lands.
        let previous = std::mem::take(&mut state.activations);
        state.taps.clear();
        state.order.clear();
        for (caller, tap) in subscribers {
            let activation = previous.get(&caller).copied().unwrap_or_else(Id::new);
            state.activations.insert(caller, activation);
            state.taps.insert(activation, tap);
            state.order.push(activation);
        }
        self.0.reconcile(&mut state);
    }

    pub(super) fn stop(&self) {
        let mut state = self.0.lock();
        state.taps.clear();
        state.activations.clear();
        state.order.clear();
        self.0.reconcile(&mut state);
    }

    /// Restarts a tap that could not start for lack of trust; reading trust never prompts.
    pub(super) fn refresh_permission(&self) {
        let mut state = self.0.lock();
        self.0.reconcile(&mut state);
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("tap hub lock poisoned")
    }

    fn reconcile(self: &Arc<Self>, state: &mut State) {
        let trusted = (self.read_trust)();
        state.is_trusted = trusted;
        if state.order.is_empty() || !trusted {
            end_session(state);
            return;
        }
        let consumers: Vec<Consumer> = state
            .order
            .iter()
            .filter_map(|id| {
                let tap = state.taps.get(id)?;
                Some(Consumer {
                    id: *id,
                    mask: tap.mask,
                    skips_synthetic: tap.skips_synthetic,
                    synchronous: match &tap.handler {
                        Handler::Synchronous(handler) => Some(handler.clone()),
                        Handler::Observe(_) => None,
                    },
                })
            })
            .collect();
        let options = tap_policy::options(
            consumers
                .iter()
                .any(|consumer| consumer.synchronous.is_some()),
        );
        let mask = consumers
            .iter()
            .fold(0, |mask, consumer| mask | consumer.mask);
        if let Some(session) = &state.session
            && session.mask() == mask
            && session.options() == options
            && session.router().is_active()
        {
            session.router().update(consumers);
            return;
        }
        end_session(state);
        state.generation += 1;
        let current = state.generation;
        let router = Router::new(
            consumers,
            self.synthetic_tag,
            {
                let (hub, main) = (Arc::downgrade(self), self.main.clone());
                move |ids| {
                    let hub = hub.clone();
                    main(Box::new(move || reset_subscribers(&hub, &ids)));
                }
            },
            {
                // One queue keeps event order without moving the event itself across threads.
                let (hub, main) = (Arc::downgrade(self), self.main.clone());
                move |event, ids| {
                    let hub = hub.clone();
                    main(Box::new(move || deliver(&hub, &event, &ids, current)));
                }
            },
        );
        state.session = Some((self.make_session)(SessionRequest {
            mask,
            options,
            router: Arc::new(router),
        }));
    }
}

fn end_session(state: &mut State) {
    if let Some(session) = state.session.take() {
        session.router().deactivate();
        session.stop();
    }
}

fn deliver(hub: &Weak<Inner>, event: &TapEvent, ids: &[Id], generation: u64) {
    let Some(hub) = hub.upgrade() else { return };
    let observers: Vec<_> = {
        let state = hub.lock();
        if generation != state.generation {
            return;
        }
        ids.iter()
            .filter_map(|id| match &state.taps.get(id)?.handler {
                Handler::Observe(observer) => Some(observer.clone()),
                Handler::Synchronous(_) => None,
            })
            .collect()
    };
    for observer in observers {
        observer(event);
    }
}

// By activation, not generation: a restart in between must not cost a survivor its reset.
fn reset_subscribers(hub: &Weak<Inner>, ids: &[Id]) {
    let Some(hub) = hub.upgrade() else { return };
    let resets: Vec<_> = {
        let state = hub.lock();
        ids.iter()
            .filter_map(|id| state.taps.get(id)?.reset.clone())
            .collect()
    };
    for reset in resets {
        reset();
    }
}

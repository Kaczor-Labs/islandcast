//! The tap thread's half of the hub: routes one event to its consumers without the main queue.

use std::sync::{Arc, Mutex, MutexGuard};

use islandcast_core::keyboard_mouse::tap_policy;
use objc2_core_graphics::{CGEvent, CGEventField, CGEventType};

use super::tap::{Id, Synchronous, TapEvent, Verdict};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Outcome {
    Pass,
    Swallow,
    Reenable(Vec<Id>),
}

#[derive(Clone)]
pub(super) struct Consumer {
    pub(super) id: Id,
    pub(super) mask: u64,
    pub(super) skips_synthetic: bool,
    pub(super) synchronous: Option<Synchronous>,
}

struct State {
    active: bool,
    consumers: Arc<[Consumer]>,
}

pub(super) struct Router {
    state: Mutex<State>,
    synthetic_tag: i64,
    on_lost: Box<dyn Fn(Vec<Id>) + Send + Sync>,
    on_event: Box<dyn Fn(TapEvent, Vec<Id>) + Send + Sync>,
}

impl Router {
    pub(super) fn new(
        consumers: Vec<Consumer>,
        synthetic_tag: i64,
        on_lost: impl Fn(Vec<Id>) + Send + Sync + 'static,
        on_event: impl Fn(TapEvent, Vec<Id>) + Send + Sync + 'static,
    ) -> Self {
        Self {
            state: Mutex::new(State {
                active: true,
                consumers: consumers.into(),
            }),
            synthetic_tag,
            on_lost: Box::new(on_lost),
            on_event: Box::new(on_event),
        }
    }

    pub(super) fn is_active(&self) -> bool {
        self.lock().active
    }

    pub(super) fn update(&self, consumers: Vec<Consumer>) {
        self.lock().consumers = consumers.into();
    }

    pub(super) fn deactivate(&self) {
        self.lock().active = false;
    }

    /// The tap thread calls this once the tap is live again, with the ids the disable notice named.
    pub(super) fn reenabled(&self, ids: Vec<Id>) {
        (self.on_lost)(ids);
    }

    /// The session calls this once its tap is gone; a session the hub already ended reports nothing.
    pub(super) fn ended(&self) {
        let ids = {
            let mut state = self.lock();
            if !state.active {
                return;
            }
            state.active = false;
            ids(&state.consumers)
        };
        (self.on_lost)(ids);
    }

    pub(super) fn receive(&self, kind: CGEventType, event: &CGEvent) -> Outcome {
        let consumers = {
            let state = self.lock();
            if !state.active {
                return Outcome::Pass;
            }
            state.consumers.clone()
        };
        if tap_policy::is_disabled_notice(kind.0) {
            return Outcome::Reenable(ids(&consumers));
        }
        let bit = tap_policy::mask(kind.0);
        let synthetic =
            CGEvent::integer_value_field(Some(event), CGEventField::EventSourceUserData)
                == self.synthetic_tag;
        let mut swallowed = false;
        let mut observers = Vec::new();
        for consumer in consumers.iter() {
            if consumer.mask & bit == 0 || (synthetic && consumer.skips_synthetic) {
                continue;
            }
            match &consumer.synchronous {
                Some(handler) => swallowed |= handler(kind, event) == Verdict::Swallow,
                None => observers.push(consumer.id),
            }
        }
        if !observers.is_empty() {
            (self.on_event)(TapEvent::new(kind, event, self.synthetic_tag), observers);
        }
        if swallowed {
            Outcome::Swallow
        } else {
            Outcome::Pass
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("tap router lock poisoned")
    }
}

fn ids(consumers: &[Consumer]) -> Vec<Id> {
    consumers.iter().map(|consumer| consumer.id).collect()
}

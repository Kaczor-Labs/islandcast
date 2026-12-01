//! The door from a feature's module to the shared tap: its taps, in the features' fixed order.

use std::sync::{Arc, Mutex};

use islandcast_core::keyboard_mouse::Feature;

use super::hub::Hub;
use super::tap::{Id, Tap};

struct Subscriptions {
    hub: Hub,
    wanted: Mutex<[Vec<(Id, Tap)>; Feature::ALL.len()]>,
}

/// One feature's handle; its taps run where the feature sits in the settings order, whenever
/// they were subscribed.
#[derive(Clone)]
pub(super) struct Context {
    feature: Feature,
    subscriptions: Arc<Subscriptions>,
}

impl Context {
    /// One context per feature, all feeding the same hub.
    pub(super) fn all(hub: &Hub) -> [Self; Feature::ALL.len()] {
        let subscriptions = Arc::new(Subscriptions {
            hub: hub.clone(),
            wanted: Mutex::default(),
        });
        Feature::ALL.map(|feature| Self {
            feature,
            subscriptions: subscriptions.clone(),
        })
    }

    /// Installed until the token is handed back.
    pub(super) fn subscribe(&self, tap: Tap) -> Id {
        let token = Id::new();
        self.change(|taps| taps.push((token, tap)));
        token
    }

    pub(super) fn unsubscribe(&self, token: Id) {
        self.change(|taps| taps.retain(|(id, _)| *id != token));
    }

    /// Hands the hub the full list, so a tap enabled late still runs where it was subscribed.
    fn change(&self, change: impl FnOnce(&mut Vec<(Id, Tap)>)) {
        let desired = {
            let mut wanted = self
                .subscriptions
                .wanted
                .lock()
                .expect("tap subscriptions lock poisoned");
            change(&mut wanted[self.feature as usize]);
            wanted.iter().flatten().cloned().collect()
        };
        self.subscriptions.hub.set_subscribers(desired);
    }
}

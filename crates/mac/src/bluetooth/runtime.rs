use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use islandcast_core::bluetooth::{Accessory, LowBattery, Settings, Watch};
use objc2_app_kit::{NSWorkspace, NSWorkspaceDidWakeNotification};

use crate::{deadline::Deadline, notifications::Observers, timer};

use super::{
    accessories, any_connected, hid_levels, on_accessories_changed, stop_accessories_changed,
};

#[derive(Default)]
struct Battery {
    watch: Watch,
    settings: Settings,
    accessories: Vec<Accessory>,
    notice: Option<LowBattery>,
}

impl Battery {
    fn update(&mut self, now: Duration) {
        self.notice = self.watch.update(&self.accessories, &self.settings, now);
    }
}

#[derive(Default)]
struct State {
    battery: Battery,
    reading: bool,
    refresh_pending: bool,
    deadline: Option<Deadline>,
}

impl State {
    fn wake_is_due(&self, now: Duration) -> bool {
        self.battery.watch.next_wake().is_some_and(|at| at <= now)
    }

    fn begin_read(&mut self) -> bool {
        if self.reading {
            self.refresh_pending = true;
            return false;
        }
        self.reading = true;
        true
    }

    fn finish_read(&mut self, accessories: Vec<Accessory>) -> bool {
        self.reading = false;
        if std::mem::take(&mut self.refresh_pending) {
            return true;
        }
        self.battery.accessories = accessories;
        false
    }
}

struct Live {
    state: Mutex<State>,
    changed: Box<dyn Fn() + Send + Sync>,
}

/// Owns the accessory notifications and the single pending dismissal wake.
pub struct Runtime {
    live: Arc<Live>,
    _wake: Observers,
}

impl std::fmt::Debug for Runtime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Runtime").finish_non_exhaustive()
    }
}

impl Runtime {
    /// Starts reading levels on the main thread. The callback runs on the main thread.
    pub fn start(settings: Settings, changed: impl Fn() + Send + Sync + 'static) -> Self {
        let state = State {
            battery: Battery {
                settings,
                ..Battery::default()
            },
            ..State::default()
        };
        let live = Arc::new(Live {
            state: Mutex::new(state),
            changed: Box::new(changed),
        });
        let weak = Arc::downgrade(&live);
        on_accessories_changed(move || {
            if let Some(live) = weak.upgrade() {
                live.refresh();
            }
        });
        let mut wake = Observers::default();
        let weak = Arc::downgrade(&live);
        // SAFETY: AppKit provides this immutable name for the life of the process.
        let name = unsafe { NSWorkspaceDidWakeNotification };
        wake.observe(
            &NSWorkspace::sharedWorkspace().notificationCenter(),
            name,
            move |_| {
                if let Some(live) = weak.upgrade() {
                    let due = live
                        .state
                        .lock()
                        .expect("Bluetooth state lock poisoned")
                        .wake_is_due(timer::now());
                    if due {
                        live.refresh();
                    }
                }
            },
        );
        live.refresh();
        Self { live, _wake: wake }
    }

    /// Requests a read, for example when the launcher opens.
    pub fn refresh(&self) {
        self.live.refresh();
    }

    /// Returns the last levels and the current low battery notice.
    pub fn snapshot(&self) -> (Vec<Accessory>, Option<LowBattery>) {
        let state = self
            .live
            .state
            .lock()
            .expect("Bluetooth state lock poisoned");
        (
            state.battery.accessories.clone(),
            state.battery.notice.clone(),
        )
    }

    /// Applies notice preferences without reading hardware again.
    pub fn configure(&self, settings: Settings) {
        self.live
            .state
            .lock()
            .expect("Bluetooth state lock poisoned")
            .battery
            .settings = settings;
        self.live.publish();
    }

    /// Dismisses the currently displayed accessory until its one-shot deadline.
    pub fn dismiss(&self, id: &str) {
        let mut state = self
            .live
            .state
            .lock()
            .expect("Bluetooth state lock poisoned");
        if state
            .battery
            .notice
            .as_ref()
            .is_some_and(|notice| notice.id == id)
        {
            state.battery.watch.dismiss(id, timer::now());
        }
        drop(state);
        self.live.publish();
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        stop_accessories_changed();
    }
}

impl Live {
    fn refresh(self: &Arc<Self>) {
        let should_read = self
            .state
            .lock()
            .expect("Bluetooth state lock poisoned")
            .begin_read();
        if !should_read {
            return;
        }
        if !any_connected() {
            self.complete(&[]);
            return;
        }
        let weak = Arc::downgrade(self);
        DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(
            DispatchQoS::Utility,
        ))
        .exec_async(move || {
            let levels = hid_levels();
            DispatchQueue::main().exec_async(move || {
                if let Some(live) = weak.upgrade() {
                    live.complete(&levels);
                }
            });
        });
    }

    fn complete(self: &Arc<Self>, hid: &[(String, u8)]) {
        let accessories = accessories(hid);
        let again = self
            .state
            .lock()
            .expect("Bluetooth state lock poisoned")
            .finish_read(accessories);
        if again {
            self.refresh();
        } else {
            self.publish();
        }
    }

    fn publish(self: &Arc<Self>) {
        let now = timer::now();
        let mut state = self.state.lock().expect("Bluetooth state lock poisoned");
        state.battery.update(now);
        state.deadline = state.battery.watch.next_wake().map(|at| {
            let weak = Arc::downgrade(self);
            Deadline::after(at.saturating_sub(now), move || {
                if let Some(live) = weak.upgrade() {
                    live.refresh();
                }
            })
        });
        drop(state);
        (self.changed)();
    }
}

#[cfg(test)]
mod tests {
    use islandcast_core::bluetooth::Levels;

    use super::*;

    #[test]
    fn waking_only_refreshes_a_due_dismissal() {
        let mut state = State::default();
        assert!(!state.wake_is_due(Duration::ZERO));
        state.battery.accessories.push(Accessory {
            id: "fixture".into(),
            name: "Earbuds".into(),
            connected: true,
            levels: Levels::from_reported(0, 20, 85, 1),
        });
        state.battery.update(Duration::ZERO);
        state.battery.watch.dismiss("fixture", Duration::ZERO);
        let deadline = state.battery.watch.next_wake().unwrap();
        assert!(!state.wake_is_due(deadline - Duration::from_secs(1)));
        assert!(state.wake_is_due(deadline));
    }

    #[test]
    fn a_new_event_coalesces_with_the_read_in_flight() {
        let mut state = State::default();
        assert!(state.begin_read());
        assert!(!state.begin_read());
        assert!(!state.begin_read());
        assert!(state.finish_read(Vec::new()));
        assert!(state.begin_read());
        assert!(!state.finish_read(Vec::new()));
    }

    #[test]
    fn accessory_events_keep_hysteresis_across_disconnects() {
        let mut battery = Battery::default();
        battery.accessories.push(Accessory {
            id: "fixture".into(),
            name: "Earbuds".into(),
            connected: true,
            levels: Levels::from_reported(0, 20, 85, 1),
        });
        battery.update(Duration::ZERO);
        assert_eq!(battery.notice.as_ref().map(|notice| notice.level), Some(20));
        battery.accessories[0].connected = false;
        battery.update(Duration::ZERO);
        assert!(battery.notice.is_none());
        battery.accessories[0].connected = true;
        battery.accessories[0].levels.left = Some(24);
        battery.update(Duration::ZERO);
        assert_eq!(battery.notice.as_ref().map(|notice| notice.level), Some(24));
        battery.accessories[0].levels.left = Some(25);
        battery.update(Duration::ZERO);
        assert!(battery.notice.is_none());
        assert_eq!(battery.watch.next_wake(), None);
    }
}

//! Quit Protection: Command-Q quits only after a hold or a second press.

use std::collections::{BTreeMap, BTreeSet};

use super::QuitMode;

/// How long Command-Q must be held in hold mode, in seconds.
pub const HOLD_INTERVAL: f64 = 0.8;
/// How long after the first press a second one still confirms, in seconds.
pub const DOUBLE_PRESS_INTERVAL: f64 = 1.0;
/// The Tab key, which with Command opens the app switcher.
pub const TAB_KEY_CODE: u16 = 48;
/// The Escape key, which cancels a pending confirmation.
pub const ESCAPE_KEY_CODE: u16 = 53;
/// The physical Q key, used when the layout has no Command character for a key.
pub const QUIT_KEY_CODE: u16 = 12;

/// The stored Quit Protection preferences.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Configuration {
    /// The hidden gate under the visible switch; off leaves Command-Q alone.
    pub quit_enabled: bool,
    /// How a quit is confirmed.
    pub mode: QuitMode,
}

impl Default for Configuration {
    fn default() -> Self {
        Self {
            quit_enabled: true,
            mode: QuitMode::Hold,
        }
    }
}

/// The app a confirmed Command-Q quits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    /// The front app's process identifier.
    pub process_identifier: i32,
    /// The front app's bundle identifier.
    pub bundle_identifier: String,
}

/// A key as the tap saw it, with its character in the layout's Command table.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Key {
    /// The virtual key code.
    pub code: u16,
    /// What the key types with Command held, when the layout translates it.
    pub command_character: Option<String>,
}

impl Key {
    /// The layout's Command table wins; the physical Q key counts only without a translation.
    #[must_use]
    pub fn is_quit(&self) -> bool {
        match &self.command_character {
            Some(character) => character.to_lowercase() == "q",
            None => self.code == QUIT_KEY_CODE,
        }
    }
}

/// The four modifiers the engine tells apart. Fn and Caps Lock are not among them.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Modifiers(u8);

impl Modifiers {
    /// No modifier held.
    pub const NONE: Self = Self(0);
    /// Either Command key.
    pub const COMMAND: Self = Self(1);
    /// Either Shift key.
    pub const SHIFT: Self = Self(2);
    /// Either Option key.
    pub const OPTION: Self = Self(4);
    /// Either Control key.
    pub const CONTROL: Self = Self(8);

    /// The modifiers held in either value.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether every modifier of `other` is held.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether no modifier is held.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// One input to the engine.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A key went down, or repeated while held.
    KeyDown {
        /// The key.
        key: Key,
        /// The modifiers held with it.
        modifiers: Modifiers,
        /// Whether macOS generated the event from a held key.
        is_repeat: bool,
    },
    /// A key came up.
    KeyUp(Key),
    /// The held modifiers changed.
    ModifiersChanged(Modifiers),
    /// Time passed while a confirmation is pending.
    Tick,
    /// Forget everything.
    Cancel,
}

/// What happens to the event the engine was given.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Decision {
    /// Deliver the event.
    Pass,
    /// Drop the event.
    Swallow,
    /// Drop the event and quit this app.
    Quit(Action),
}

#[derive(Clone, Debug)]
struct Pending {
    key: Key,
    target: Target,
    started: f64,
    mode: QuitMode,
    released: bool,
}

/// Decides, event by event, whether a Command-Q is a slip or a confirmed quit.
#[derive(Clone, Debug, Default)]
pub struct Engine {
    configuration: Configuration,
    pending: Option<Pending>,
    swallowed_keys: BTreeSet<u16>,
    last_timestamp: Option<f64>,
    /// Command held since Command-Tab: Q then belongs to the app switcher, never to the front app.
    switching: bool,
}

impl Engine {
    /// An engine with nothing pending.
    #[must_use]
    pub fn new(configuration: Configuration) -> Self {
        Self {
            configuration,
            ..Self::default()
        }
    }

    /// The preferences the engine judges with.
    #[must_use]
    pub fn configuration(&self) -> Configuration {
        self.configuration
    }

    /// Replaces the preferences; a change drops a pending confirmation but keeps its release
    /// paired.
    pub fn set_configuration(&mut self, configuration: Configuration) {
        if configuration != self.configuration {
            self.pending = None;
        }
        self.configuration = configuration;
    }

    /// When the pending confirmation fires (hold) or lapses (double press), in uptime seconds.
    #[must_use]
    pub fn deadline(&self) -> Option<f64> {
        self.pending.as_ref().map(|pending| match pending.mode {
            QuitMode::Hold => pending.started + HOLD_INTERVAL,
            // The last valid double press is inclusive.
            QuitMode::DoublePress => (pending.started + DOUBLE_PRESS_INTERVAL).next_up(),
        })
    }

    /// Forgets the pending confirmation, the swallowed keys and the clock.
    pub fn reset(&mut self) {
        self.pending = None;
        self.swallowed_keys.clear();
        self.last_timestamp = None;
        self.switching = false;
    }

    /// Judges one event at an uptime in seconds against the app that is in front right now.
    pub fn consume(&mut self, event: Event, timestamp: f64, target: Option<&Target>) -> Decision {
        if !timestamp.is_finite() {
            self.reset();
            return Decision::Pass;
        }
        if self.last_timestamp.is_some_and(|last| timestamp < last) {
            self.reset();
        }
        self.last_timestamp = Some(timestamp);
        if self.pending.as_ref().map(|pending| &pending.target) != target {
            self.pending = None;
        }

        match event {
            Event::Cancel => {
                self.reset();
                Decision::Pass
            }
            Event::ModifiersChanged(modifiers) => {
                if !modifiers.contains(Modifiers::COMMAND) {
                    self.switching = false;
                }
                let between_double_presses = modifiers.is_empty()
                    && self
                        .pending
                        .as_ref()
                        .is_some_and(|pending| pending.mode == QuitMode::DoublePress);
                if modifiers != Modifiers::COMMAND && !between_double_presses {
                    self.pending = None;
                }
                Decision::Pass
            }
            Event::KeyUp(key) => {
                if !self.swallowed_keys.remove(&key.code) {
                    return Decision::Pass;
                }
                if let Some(mode) = self
                    .pending
                    .as_ref()
                    .filter(|pending| pending.key.code == key.code)
                    .map(|pending| pending.mode)
                {
                    if mode == QuitMode::Hold {
                        let decision = self.tick(timestamp);
                        self.pending = None;
                        if decision != Decision::Pass {
                            return decision;
                        }
                    } else if let Some(pending) = &mut self.pending {
                        pending.released = true;
                    }
                }
                Decision::Swallow
            }
            Event::Tick => self.tick(timestamp),
            Event::KeyDown {
                key,
                modifiers,
                is_repeat,
            } => self.key_down(key, modifiers, is_repeat, timestamp, target),
        }
    }

    fn key_down(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        is_repeat: bool,
        timestamp: f64,
        target: Option<&Target>,
    ) -> Decision {
        if self.swallowed_keys.contains(&key.code) {
            let pending_key = self
                .pending
                .as_ref()
                .is_some_and(|pending| pending.key.code == key.code && !pending.released);
            if is_repeat || pending_key {
                return Decision::Swallow;
            }
            self.swallowed_keys.remove(&key.code);
        }
        if key.code == TAB_KEY_CODE && modifiers.contains(Modifiers::COMMAND) {
            self.switching = true;
            self.pending = None;
            return Decision::Pass;
        }
        if self.switching {
            if modifiers.contains(Modifiers::COMMAND) {
                return Decision::Pass;
            }
            self.switching = false;
        }
        if key.code == ESCAPE_KEY_CODE && self.pending.is_some() {
            self.pending = None;
            self.swallowed_keys.insert(key.code);
            return Decision::Swallow;
        }
        let Some(target) = target.filter(|_| {
            key.is_quit() && modifiers == Modifiers::COMMAND && self.configuration.quit_enabled
        }) else {
            self.pending = None;
            return Decision::Pass;
        };
        if is_repeat {
            return Decision::Swallow;
        }
        self.swallowed_keys.insert(key.code);
        if self.pending.as_ref().is_some_and(|pending| {
            pending.mode == QuitMode::DoublePress
                && pending.key.code == key.code
                && pending.released
                && timestamp <= pending.started + DOUBLE_PRESS_INTERVAL
        }) {
            self.pending = None;
            return Decision::Quit(Action {
                target: target.clone(),
                key_code: key.code,
            });
        }
        self.pending = Some(Pending {
            key,
            target: target.clone(),
            started: timestamp,
            mode: self.configuration.mode,
            released: false,
        });
        Decision::Swallow
    }

    fn tick(&mut self, timestamp: f64) -> Decision {
        let (Some(pending), Some(deadline)) = (&self.pending, self.deadline()) else {
            return Decision::Pass;
        };
        if timestamp < deadline {
            return Decision::Pass;
        }
        let decision = if pending.mode == QuitMode::Hold {
            Decision::Quit(Action {
                target: pending.target.clone(),
                key_code: pending.key.code,
            })
        } else {
            Decision::Pass
        };
        self.pending = None;
        decision
    }
}

/// A confirmed quit waiting for the main thread to carry it out.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Action {
    /// The app to quit.
    pub target: Target,
    /// The key to replay with Command when the app cannot be asked to terminate.
    pub key_code: u16,
}

impl Action {
    /// Requests termination only for the original front app and returns the key to replay on refusal.
    pub fn replay_after_request(
        &self,
        frontmost: Option<&Target>,
        request_termination: impl FnOnce(i32) -> bool,
    ) -> Option<u16> {
        (frontmost == Some(&self.target) && !request_termination(self.target.process_identifier))
            .then_some(self.key_code)
    }
}

/// What the main thread has to do after the tap thread's events.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// The quits confirmed since the last drain, oldest first.
    pub actions: Vec<Action>,
    /// The engine's next one-shot deadline in uptime seconds, if a confirmation is pending.
    pub deadline: Option<f64>,
}

/// What one event did to the session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Consumed {
    /// Whether to drop the event.
    pub swallow: bool,
    /// Whether the main thread has something new to do.
    pub changed: bool,
}

/// The engine plus what the tap thread and the main thread share around it.
#[derive(Clone, Debug, Default)]
pub struct Session {
    /// The engine itself.
    pub engine: Engine,
    /// The front app, as last read on the main thread.
    pub target: Option<Target>,
    /// The layout's Command characters by key code.
    pub characters: BTreeMap<u16, String>,
    actions: Vec<Action>,
}

impl Session {
    /// Feeds the engine one event and queues the quit it may confirm.
    pub fn consume(&mut self, event: Event, time: f64) -> Consumed {
        let deadline = self.engine.deadline();
        let decision = self.engine.consume(event, time, self.target.as_ref());
        let swallow = decision != Decision::Pass;
        if let Decision::Quit(action) = decision {
            self.actions.push(action);
        }
        Consumed {
            swallow,
            changed: !self.actions.is_empty() || self.engine.deadline() != deadline,
        }
    }

    /// Ticks the engine and hands over the queued quits.
    pub fn drain(&mut self, time: f64) -> Snapshot {
        self.consume(Event::Tick, time);
        Snapshot {
            actions: std::mem::take(&mut self.actions),
            deadline: self.engine.deadline(),
        }
    }

    /// Drops quits queued for the main thread, as after a tap that lost events.
    pub fn clear_actions(&mut self) {
        self.actions.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: u16) -> Key {
        Key {
            code,
            command_character: None,
        }
    }

    fn target() -> Target {
        Target {
            process_identifier: 1,
            bundle_identifier: "example.app".into(),
        }
    }

    #[test]
    fn escape_stays_swallowed_through_modifier_changes_until_release() {
        let mut engine = Engine::default();
        let target = target();
        let mut send = |event, time| engine.consume(event, time, Some(&target));
        let down = |code, modifiers, is_repeat| Event::KeyDown {
            key: key(code),
            modifiers,
            is_repeat,
        };

        assert_eq!(
            send(down(QUIT_KEY_CODE, Modifiers::COMMAND, false), 1.0),
            Decision::Swallow
        );
        assert_eq!(
            send(down(ESCAPE_KEY_CODE, Modifiers::COMMAND, false), 1.1),
            Decision::Swallow
        );
        assert_eq!(
            send(Event::ModifiersChanged(Modifiers::NONE), 1.2),
            Decision::Pass
        );
        assert_eq!(
            send(down(ESCAPE_KEY_CODE, Modifiers::NONE, true), 1.3),
            Decision::Swallow
        );
        assert_eq!(
            send(Event::KeyUp(key(ESCAPE_KEY_CODE)), 1.4),
            Decision::Swallow
        );
        assert_eq!(
            send(Event::KeyUp(key(QUIT_KEY_CODE)), 1.5),
            Decision::Swallow
        );
    }

    #[test]
    fn double_press_expires_at_its_one_shot_deadline() {
        let mut engine = Engine::new(Configuration {
            mode: QuitMode::DoublePress,
            ..Configuration::default()
        });
        let app = target();
        let down = Event::KeyDown {
            key: key(QUIT_KEY_CODE),
            modifiers: Modifiers::COMMAND,
            is_repeat: false,
        };
        engine.consume(down.clone(), 1.0, Some(&app));
        engine.consume(Event::KeyUp(key(QUIT_KEY_CODE)), 1.1, Some(&app));
        let deadline = engine.deadline().unwrap();
        assert!(
            deadline > 2.0,
            "the second press is valid through 2 seconds"
        );
        let mut confirmed = engine.clone();
        assert!(matches!(
            confirmed.consume(down, 2.0, Some(&app)),
            Decision::Quit(_)
        ));
        assert_eq!(
            engine.consume(Event::Tick, deadline, Some(&app)),
            Decision::Pass
        );
        assert_eq!(engine.deadline(), None, "the expiry needs only one wake");
    }

    #[test]
    fn confirmed_hold_replays_the_physical_key_that_started_it() {
        let mut session = Session {
            target: Some(target()),
            ..Session::default()
        };
        let layout_q = Key {
            code: 42,
            command_character: Some("Q".into()),
        };
        assert!(
            session
                .consume(
                    Event::KeyDown {
                        key: layout_q.clone(),
                        modifiers: Modifiers::COMMAND,
                        is_repeat: false,
                    },
                    1.0
                )
                .swallow
        );
        assert!(session.consume(Event::KeyUp(layout_q), 2.0).swallow);
        let snapshot = session.drain(2.1);
        assert_eq!(snapshot.deadline, None);
        let action = &snapshot.actions[0];
        let front = target();
        assert_eq!(
            action.replay_after_request(Some(&front), |pid| {
                assert_eq!(pid, front.process_identifier);
                false
            }),
            Some(42)
        );
        assert_eq!(action.replay_after_request(Some(&front), |_| true), None);
        let replacement = Target {
            bundle_identifier: "other.app".into(),
            ..front
        };
        assert_eq!(
            action.replay_after_request(Some(&replacement), |_| panic!("quit for stale target")),
            None
        );
        assert!(session.drain(2.2).actions.is_empty(), "confirm only once");
    }
}

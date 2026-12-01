// Ported from Vorssaint Utils 89d2626 (GPL-3.0-or-later), Copyright (C) 2026 Vorssaint:
// Sources/Vorssaint/Services/MiddleClick/MiddleClickService.swift
// The bounce window opens when a click ends.

use std::fmt;
use std::sync::Mutex;

use super::{ButtonEvent, ClickDecision, Filter, HeldPress, ThreeFingerPads, ThreeFingerPress};
use super::{TouchPoint, tap_allowed};

/// A middle-button event the engine asks its owner to post.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MiddleButton {
    /// The middle button goes down.
    Down,
    /// The middle button comes up.
    Up,
}

#[derive(Default)]
struct State {
    active: bool,
    drag_enabled: bool,
    filter: Filter,
    pads: ThreeFingerPads,
}

type Clock = Box<dyn Fn() -> f64 + Send + Sync>;

/// Touch frames and the tap arrive on different threads; one lock serializes decisions and posts.
pub struct Engine {
    storage: Mutex<State>,
    clock: Clock,
    seconds_since_key_down: Clock,
    post: Box<dyn Fn(MiddleButton) + Send + Sync>,
}

impl fmt::Debug for Engine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Engine").finish_non_exhaustive()
    }
}

impl Engine {
    /// `clock` is the uptime in seconds, `seconds_since_key_down` the time since the session's
    /// last key-down, and `post` sends a middle-button event at the pointer.
    pub fn new(
        clock: impl Fn() -> f64 + Send + Sync + 'static,
        seconds_since_key_down: impl Fn() -> f64 + Send + Sync + 'static,
        post: impl Fn(MiddleButton) + Send + Sync + 'static,
    ) -> Self {
        Self {
            storage: Mutex::default(),
            clock: Box::new(clock),
            seconds_since_key_down: Box::new(seconds_since_key_down),
            post: Box::new(post),
        }
    }

    /// Starts judging frames and presses.
    pub fn activate(&self) {
        self.lock().active = true;
    }

    /// While Three Finger Drag is on it owns three-finger touches, so nothing is transformed.
    pub fn set_drag_enabled(&self, enabled: bool) {
        let mut state = self.lock();
        if state.drag_enabled != enabled {
            state.drag_enabled = enabled;
            state.pads = ThreeFingerPads::default();
        }
    }

    /// Releases what is held and stops judging.
    pub fn deactivate(&self) {
        self.reset();
        self.lock().active = false;
    }

    /// Releases a relayed middle down and forgets every gesture, as after a tap that lost events.
    pub fn reset(&self) {
        let mut state = self.lock();
        let held = state.filter.reset();
        state.pads = ThreeFingerPads::default();
        if held {
            self.release(&mut state);
        }
    }

    /// Takes one trackpad frame; a completed tap posts a middle click.
    pub fn frame(&self, device: usize, points: &[TouchPoint], time: f64) {
        let mut state = self.lock();
        if !state.active
            || !state.pads.frame(device, points, time, (self.clock)())
            || state.drag_enabled
            || !tap_allowed((self.seconds_since_key_down)())
        {
            return;
        }
        (self.post)(MiddleButton::Down);
        (self.post)(MiddleButton::Up);
        state.pads.mark_middle_click((self.clock)());
    }

    /// Runs on the tap thread and says what the left-button event becomes.
    pub fn handle(&self, button: ButtonEvent) -> ClickDecision {
        let mut state = self.lock();
        if !state.active {
            return ClickDecision::Pass;
        }
        let now = (self.clock)();
        if button == ButtonEvent::Down {
            match state.filter.check_held(now) {
                HeldPress::Duplicate => return ClickDecision::Swallow,
                HeldPress::Lost => self.release(&mut state),
                HeldPress::None => {}
            }
        }
        let press = if button == ButtonEvent::Down && !state.drag_enabled {
            state.pads.press(now)
        } else {
            ThreeFingerPress::Plain
        };
        let decision = state.filter.decide(button, press, now);
        if decision == ClickDecision::Up {
            state.pads.mark_middle_click(now);
        }
        decision
    }

    fn release(&self, state: &mut State) {
        (self.post)(MiddleButton::Up);
        state.pads.mark_middle_click((self.clock)());
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.storage
            .lock()
            .expect("middle click engine lock poisoned")
    }
}

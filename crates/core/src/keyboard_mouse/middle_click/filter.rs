// Ported from Vorssaint Utils 89d2626 (GPL-3.0-or-later), Copyright (C) 2026 Vorssaint:
// Sources/Vorssaint/Services/MiddleClick/MiddleClickService.swift
// Duplicate presses and the lost-hold release; the event rewrite is in the `mac` crate.

use super::ThreeFingerPress;

/// A hold or swallowed sequence older than this lost its release; the next press ends it. Seconds.
pub const LOST_HOLD_TIMEOUT: f64 = 10.0;

/// One event of a left-button sequence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ButtonEvent {
    /// The button went down.
    Down,
    /// The pointer moved with the button down.
    Drag,
    /// The button came up.
    Up,
}

/// What a left-button event becomes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClickDecision {
    /// Delivered unchanged.
    Pass,
    /// Dropped.
    Swallow,
    /// Rewritten to a middle-button down.
    Down,
    /// Rewritten to a middle-button drag.
    Drag,
    /// Rewritten to a middle-button up.
    Up,
}

/// What a new press means while the middle button is still held.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeldPress {
    /// Nothing is held.
    None,
    /// A second down inside a sequence: swallowed.
    Duplicate,
    /// The held sequence lost its release: the caller posts the middle up.
    Lost,
}

/// Pairs each left-button sequence with what it becomes: a middle click, swallowed, or passed.
#[derive(Clone, Copy, Debug, Default)]
pub struct Filter {
    held_since: Option<f64>,
    swallowing_since: Option<f64>,
}

impl Filter {
    /// Asked on every down before its press is judged; `Lost` means the caller posts the middle up.
    pub fn check_held(&mut self, now: f64) -> HeldPress {
        if self
            .swallowing_since
            .is_some_and(|since| now - since > LOST_HOLD_TIMEOUT)
        {
            self.swallowing_since = None;
        }
        if self
            .held_since
            .is_some_and(|since| now - since > LOST_HOLD_TIMEOUT)
        {
            self.held_since = None;
            self.swallowing_since = None;
            return HeldPress::Lost;
        }
        if self.held_since.is_none() && self.swallowing_since.is_none() {
            return HeldPress::None;
        }
        if self.swallowing_since.is_none() {
            self.swallowing_since = Some(now);
        }
        HeldPress::Duplicate
    }

    /// Decides one event of the sequence; `press` is only read for a down.
    pub fn decide(
        &mut self,
        event: ButtonEvent,
        press: ThreeFingerPress,
        now: f64,
    ) -> ClickDecision {
        match event {
            ButtonEvent::Down => match press {
                ThreeFingerPress::Middle => {
                    self.held_since = Some(now);
                    ClickDecision::Down
                }
                ThreeFingerPress::Bounce => {
                    self.swallowing_since = Some(now);
                    ClickDecision::Swallow
                }
                ThreeFingerPress::Plain => ClickDecision::Pass,
            },
            ButtonEvent::Drag => {
                if self.held_since.is_some() {
                    ClickDecision::Drag
                } else if self.swallowing_since.is_some() {
                    ClickDecision::Swallow
                } else {
                    ClickDecision::Pass
                }
            }
            ButtonEvent::Up => {
                if self.swallowing_since.take().is_some() {
                    return ClickDecision::Swallow;
                }
                if self.held_since.take().is_some() {
                    ClickDecision::Up
                } else {
                    ClickDecision::Pass
                }
            }
        }
    }

    /// Returns true when a middle down was relayed without its up, so the caller must release it.
    pub fn reset(&mut self) -> bool {
        self.swallowing_since = None;
        self.held_since.take().is_some()
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Ported to Rust from Vorssaint Utils, commit 89d2626 (2026-12-01).
// Sources/Vorssaint/Services/MiddleClick/MiddleClickSupport.swift
// Sources/Vorssaint/Services/MiddleClick/MiddleClickService.swift

use std::collections::BTreeMap;
use std::time::Duration;

use super::Switch;

const FRESH: Duration = Duration::from_millis(250);
const SETTLE: Duration = Duration::from_millis(40);
const BOUNCE: Duration = Duration::from_millis(300);
const KEYBOARD_IDLE: Duration = Duration::from_millis(500);
const LOST_RELEASE: Duration = Duration::from_secs(10);
const MAX_TRAVEL: f64 = 0.02;
const MAX_CONTACTS: usize = 16;

/// A currently down contact with a stable identity within its touch sequence.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// The contact identifier assigned by the device.
    pub id: u32,
    /// The normalized horizontal position.
    pub x: f64,
    /// The normalized vertical position.
    pub y: f64,
}

/// One device's complete snapshot of currently down contacts, including an empty lift frame.
#[derive(Clone, Copy, Debug)]
pub struct TrackpadFrame<'a> {
    /// The device identifier, absent when the source has no device for the frame.
    pub device: Option<u64>,
    /// The generation captured by the source when it was started.
    pub generation: u64,
    /// The device's monotonic clock, used to measure a tap.
    pub captured_at: Duration,
    /// The session clock, used to compare against keyboard and button events.
    pub received_at: Duration,
    /// The down contacts, absent when the frame is malformed.
    pub contacts: Option<&'a [Contact]>,
}

/// The phase of an original left-button event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Button {
    /// The left button went down.
    Down,
    /// The pointer moved while the left button was down.
    Drag,
    /// The left button went up.
    Up,
}

/// How the original left-button event should be delivered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ButtonRoute {
    /// Deliver the left-button event unchanged.
    Pass,
    /// Change the button to middle, retaining the original routing and phase.
    Middle,
    /// Consume the original event without replacement.
    Swallow,
}

/// The routing decision and any release owed for a stale middle-button press.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ButtonDecision {
    /// The route to apply to the original event.
    pub route: ButtonRoute,
    /// Whether to post a middle-button up before routing the original event.
    pub release_previous_middle: bool,
}

#[derive(Debug)]
struct Tap {
    at: Duration,
    origin: [Contact; 3],
}

impl Tap {
    fn within_limits(&self, at: Duration, contacts: &[Contact]) -> bool {
        at.checked_sub(self.at).is_some_and(|age| age <= FRESH)
            && contacts.iter().all(|contact| {
                self.origin.iter().any(|origin| {
                    contact.id == origin.id
                        && (contact.x - origin.x).hypot(contact.y - origin.y) <= MAX_TRAVEL
                })
            })
    }
}

#[derive(Debug)]
enum Gesture {
    Waiting,
    Tapping(Tap),
    Used,
}

#[derive(Debug)]
struct Pad {
    captured_at: Duration,
    received_at: Duration,
    touching: bool,
    three_since: Option<Duration>,
    gesture: Gesture,
}

impl Pad {
    fn new(frame: TrackpadFrame<'_>) -> Self {
        Self {
            captured_at: frame.captured_at,
            received_at: frame.received_at,
            touching: false,
            three_since: None,
            gesture: Gesture::Waiting,
        }
    }

    fn frame(&mut self, frame: TrackpadFrame<'_>, contacts: &[Contact]) -> bool {
        if frame.captured_at < self.captured_at || frame.received_at < self.received_at {
            return false;
        }
        self.captured_at = frame.captured_at;
        self.received_at = frame.received_at;
        self.touching = !contacts.is_empty();
        let is_three = contacts.len() == 3;
        self.three_since = is_three.then(|| self.three_since.unwrap_or(frame.received_at));

        let mut tapped = false;
        self.gesture = match (&self.gesture, contacts) {
            (Gesture::Waiting, &[a, b, c]) => Gesture::Tapping(Tap {
                at: frame.captured_at,
                origin: [a, b, c],
            }),
            (Gesture::Tapping(tap), contacts) if contacts.len() <= 3 => {
                let qualified = tap.within_limits(frame.captured_at, contacts);
                if qualified && is_three {
                    return false;
                }
                tapped = qualified;
                Gesture::Used
            }
            (Gesture::Waiting, contacts) if contacts.len() < 3 => Gesture::Waiting,
            _ => Gesture::Used,
        };
        if !self.touching {
            self.gesture = Gesture::Waiting;
        }
        tapped
    }
}

#[derive(Debug, Default)]
struct Pairing {
    middle_since: Option<Duration>,
    swallow_since: Option<Duration>,
}

/// Recognizes three-finger gestures from an external contact source and pairs button events.
#[derive(Debug, Default)]
pub struct Trackpad {
    generation: u64,
    paused: bool,
    pads: BTreeMap<u64, Pad>,
    pairing: Pairing,
    last_middle: Option<Duration>,
    last_key_down: Option<Duration>,
}

impl Trackpad {
    /// Returns the generation a new touch source must attach to its frames.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Clears devices and pairing on tap loss, device changes, wake or switch-off, returning any owed middle up.
    pub fn reset(&mut self) -> bool {
        self.generation = self.generation.wrapping_add(1);
        self.pads.clear();
        self.last_middle = None;
        self.last_key_down = None;
        std::mem::take(&mut self.pairing).middle_since.is_some()
    }

    /// Updates the system drag preference and drops touch candidates while keeping active button pairs.
    pub fn set_three_finger_drag(&mut self, setting: Switch) {
        let paused = setting == Switch::On;
        if self.paused != paused {
            self.pads.clear();
            self.paused = paused;
        }
    }

    /// Records a keyboard down anywhere in the session for the tap idle guard.
    pub fn key_down(&mut self, at: Duration) {
        self.last_key_down = Some(at);
    }

    /// Returns whether to post one middle down/up at the current pointer for a qualified tap.
    pub fn frame(&mut self, frame: TrackpadFrame<'_>) -> bool {
        let (Some(device), Some(contacts)) = (frame.device, frame.contacts) else {
            return false;
        };
        if self.paused || frame.generation != self.generation || !valid(contacts) {
            return false;
        }
        let pad = self.pads.entry(device).or_insert_with(|| Pad::new(frame));
        let tapped = pad.frame(frame, contacts);
        if tapped
            && self.last_key_down.is_none_or(|last| {
                frame
                    .received_at
                    .checked_sub(last)
                    .is_some_and(|age| age >= KEYBOARD_IDLE)
            })
        {
            self.last_middle = Some(frame.received_at);
            return true;
        }
        false
    }

    /// Routes an original left-button event while keeping down, drag and up paired.
    pub fn button(&mut self, button: Button, at: Duration) -> ButtonDecision {
        let mut release_previous_middle = false;
        let route = match button {
            Button::Down => {
                if self
                    .pairing
                    .swallow_since
                    .is_some_and(|began| stale(began, at))
                {
                    self.pairing.swallow_since = None;
                }
                if self
                    .pairing
                    .middle_since
                    .is_some_and(|began| stale(began, at))
                {
                    self.pairing = Pairing::default();
                    self.last_middle = Some(at);
                    release_previous_middle = true;
                }
                self.press(at)
            }
            Button::Drag if self.pairing.middle_since.is_some() => ButtonRoute::Middle,
            Button::Drag if self.pairing.swallow_since.is_some() => ButtonRoute::Swallow,
            Button::Up if self.pairing.swallow_since.take().is_some() => ButtonRoute::Swallow,
            Button::Up if self.pairing.middle_since.take().is_some() => {
                self.last_middle = Some(at);
                ButtonRoute::Middle
            }
            Button::Drag | Button::Up => ButtonRoute::Pass,
        };
        ButtonDecision {
            route,
            release_previous_middle,
        }
    }

    fn press(&mut self, at: Duration) -> ButtonRoute {
        if self.pairing.middle_since.is_some() || self.pairing.swallow_since.is_some() {
            self.pairing.swallow_since.get_or_insert(at);
            return ButtonRoute::Swallow;
        }
        if self.paused {
            return ButtonRoute::Pass;
        }
        let Some((&device, pad)) = self
            .pads
            .iter()
            .filter(|(_, pad)| pad.three_since.is_some() && fresh(pad.received_at, at))
            .max_by_key(|(_, pad)| pad.received_at)
        else {
            return ButtonRoute::Pass;
        };
        let settled = pad
            .three_since
            .and_then(|began| at.checked_sub(began))
            .is_some_and(|age| age >= SETTLE);
        let ambiguous = self
            .pads
            .iter()
            .any(|(&other, pad)| other != device && pad.touching && fresh(pad.received_at, at));
        if ambiguous {
            return ButtonRoute::Pass;
        }
        if let Some(pad) = self.pads.get_mut(&device) {
            pad.gesture = Gesture::Used;
        }
        if self
            .last_middle
            .and_then(|last| at.checked_sub(last))
            .is_some_and(|age| age < BOUNCE)
        {
            self.pairing.swallow_since = Some(at);
            ButtonRoute::Swallow
        } else if settled {
            self.pairing.middle_since = Some(at);
            ButtonRoute::Middle
        } else {
            ButtonRoute::Pass
        }
    }
}

fn valid(contacts: &[Contact]) -> bool {
    contacts.len() <= MAX_CONTACTS
        && contacts.iter().enumerate().all(|(index, contact)| {
            (0.0..=1.0).contains(&contact.x)
                && (0.0..=1.0).contains(&contact.y)
                && contacts[..index]
                    .iter()
                    .all(|previous| previous.id != contact.id)
        })
}

fn fresh(frame: Duration, at: Duration) -> bool {
    at.checked_sub(frame).is_some_and(|age| age <= FRESH)
}

fn stale(began: Duration, at: Duration) -> bool {
    at.checked_sub(began).is_some_and(|age| age > LOST_RELEASE)
}

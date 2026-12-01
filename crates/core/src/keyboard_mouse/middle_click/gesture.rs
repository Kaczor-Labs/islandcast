// Ported from Vorssaint Utils 89d2626 (GPL-3.0-or-later), Copyright (C) 2026 Vorssaint:
// Sources/Vorssaint/Services/MiddleClick/MiddleClickSupport.swift
// The press guards and their order.

use std::collections::BTreeMap;

/// One contact of a trackpad frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchPoint {
    /// The contact's identifier, stable while the finger stays down.
    pub id: i32,
    /// The normalized horizontal position.
    pub x: f32,
    /// The normalized vertical position.
    pub y: f32,
    /// Whether the finger touches the pad in this frame.
    pub down: bool,
}

/// The longest a three-finger tap may rest, in seconds.
pub const MAX_DURATION: f64 = 0.25;
/// The farthest a finger of a tap may move, in normalized pad units.
pub const MAX_TRAVEL: f32 = 0.02;

#[derive(Clone, Debug)]
struct TouchDown {
    time: f64,
    positions: BTreeMap<i32, (f32, f32)>,
}

/// One trackpad's three-finger tap, judged frame by frame.
#[derive(Clone, Debug, Default)]
pub struct ThreeFingerGesture {
    start: Option<TouchDown>,
    spent: bool,
    three_down: bool,
}

impl ThreeFingerGesture {
    /// Whether exactly three fingers were down in the last frame.
    #[must_use]
    pub fn three_down(&self) -> bool {
        self.three_down
    }

    /// Takes one frame at the device's clock and returns true when it completes a tap.
    pub fn frame(&mut self, touches: &[TouchPoint], time: f64) -> bool {
        let down: Vec<TouchPoint> = touches.iter().copied().filter(|touch| touch.down).collect();
        self.three_down = down.len() == 3;
        // All three fingers often lift in one frame: judge the tap before the empty frame resets.
        let tapped = self.judge(&down, time);
        if down.is_empty() {
            self.start = None;
            self.spent = false;
        }
        tapped
    }

    /// A physical click took this touch, so it can no longer end as a tap.
    pub fn claim_click(&mut self) {
        self.spent = true;
    }

    fn judge(&mut self, down: &[TouchPoint], time: f64) -> bool {
        if down.len() > 3 {
            self.spent = true;
        }
        if self.spent {
            return false;
        }
        if down.len() == 3 {
            let Some(start) = &self.start else {
                let mut positions = BTreeMap::new();
                for finger in down {
                    positions.entry(finger.id).or_insert((finger.x, finger.y));
                }
                self.start = Some(TouchDown { time, positions });
                return false;
            };
            if time - start.time > MAX_DURATION || moved(down, start) {
                self.spent = true;
            }
            return false;
        }
        let Some(begun) = self.start.take() else {
            return false;
        };
        self.spent = true;
        (0.0..=MAX_DURATION).contains(&(time - begun.time)) && !moved(down, &begun)
    }
}

fn moved(down: &[TouchPoint], start: &TouchDown) -> bool {
    down.iter().any(|finger| {
        let Some(origin) = start.positions.get(&finger.id) else {
            return true;
        };
        (finger.x - origin.0).hypot(finger.y - origin.1) > MAX_TRAVEL
    })
}

/// The oldest trackpad frame a press may be matched against, in seconds.
pub const FINGER_FRESHNESS: f64 = 0.25;
/// How long three fingers must have rested before a press counts, in seconds.
pub const MINIMUM_SETTLE: f64 = 0.04;
/// A press this soon after a middle click ended is the trackpad's bounce, in seconds.
pub const REPEAT_GUARD: f64 = 0.30;
/// A tap this soon after a key-down is a resting palm, in seconds.
pub const KEYBOARD_IDLE: f64 = 0.5;

/// What a left-button press means given the fingers on the pads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThreeFingerPress {
    /// A settled three-finger press: a middle click.
    Middle,
    /// The trackpad's repeat of a click that just ended: swallowed.
    Bounce,
    /// The user's own click.
    Plain,
}

/// Judges a press from the pad state, all spans in seconds.
#[must_use]
pub fn press(
    three_down: bool,
    frame_age: f64,
    settled_for: f64,
    since_last_middle: Option<f64>,
) -> ThreeFingerPress {
    if !three_down || !(0.0..=FINGER_FRESHNESS).contains(&frame_age) {
        return ThreeFingerPress::Plain;
    }
    // The trackpad's repeat click passes the settle guard, so the bounce is judged first.
    if since_last_middle.is_some_and(|since| (0.0..REPEAT_GUARD).contains(&since)) {
        return ThreeFingerPress::Bounce;
    }
    if settled_for >= MINIMUM_SETTLE {
        ThreeFingerPress::Middle
    } else {
        ThreeFingerPress::Plain
    }
}

/// Whether the keyboard has been idle long enough for a tap to count.
#[must_use]
pub fn tap_allowed(seconds_since_key_down: f64) -> bool {
    seconds_since_key_down >= KEYBOARD_IDLE
}

#[derive(Clone, Debug, Default)]
struct PadTrack {
    gesture: ThreeFingerGesture,
    last_frame: f64,
    three_since: Option<f64>,
    touching: bool,
}

/// Every trackpad's gesture plus the last middle click; the engine's lock owns it.
#[derive(Clone, Debug, Default)]
pub struct ThreeFingerPads {
    pads: BTreeMap<usize, PadTrack>,
    last_middle: Option<f64>,
}

impl ThreeFingerPads {
    /// `time` is the device's frame clock, `now` the uptime clock the presses are judged on.
    pub fn frame(&mut self, device: usize, touches: &[TouchPoint], time: f64, now: f64) -> bool {
        let pad = self.pads.entry(device).or_default();
        let tapped = pad.gesture.frame(touches, time);
        pad.last_frame = now;
        pad.touching = touches.iter().any(|touch| touch.down);
        if !pad.gesture.three_down() {
            pad.three_since = None;
        } else if pad.three_since.is_none() {
            pad.three_since = Some(now);
        }
        tapped
    }

    /// Judges a left-button press against the pads and claims the touch it came from.
    pub fn press(&mut self, now: f64) -> ThreeFingerPress {
        let mut newest = f64::NEG_INFINITY;
        let mut three_pad: Option<(usize, f64, Option<f64>)> = None;
        for (&device, pad) in &self.pads {
            if !pad.gesture.three_down() {
                continue;
            }
            newest = newest.max(pad.last_frame);
            if three_pad.is_none_or(|(_, last_frame, _)| last_frame < pad.last_frame) {
                three_pad = Some((device, pad.last_frame, pad.three_since));
            }
        }
        let three_device = three_pad.map(|(device, _, _)| device);
        // The click carries no device: with fingers on another pad it may have come from there.
        let other_pad_touched = self.pads.iter().any(|(&device, pad)| {
            Some(device) != three_device && pad.touching && now - pad.last_frame <= FINGER_FRESHNESS
        });
        let result = press(
            three_pad.is_some() && !other_pad_touched,
            now - newest,
            three_pad
                .and_then(|(_, _, three_since)| three_since)
                .map_or(0.0, |since| now - since),
            self.last_middle.map(|last| now - last),
        );
        if result != ThreeFingerPress::Bounce
            && let Some(pad) = three_device.and_then(|device| self.pads.get_mut(&device))
        {
            pad.gesture.claim_click();
        }
        result
    }

    /// Opens the bounce window: a middle click ended at `now`.
    pub fn mark_middle_click(&mut self, now: f64) {
        self.last_middle = Some(now);
    }
}

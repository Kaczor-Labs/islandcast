// Ported from Vorssaint Utils 89d2626 (GPL-3.0-or-later), Copyright (C) 2026 Vorssaint:
// Sources/Vorssaint/Services/MiddleClick/MiddleClickService.swift
// The contact-frame layout, its sanity check and the relay that fences a stopped source's frames.

use std::fmt;
use std::ops::RangeInclusive;
use std::sync::{Arc, Mutex};

use super::TouchPoint;

/// The most contacts one frame may carry.
pub const MAX_TOUCHES: usize = 16;
/// The size of one contact record in a frame, in bytes.
pub const RECORD_STRIDE: usize = 96;

const IDENTIFIER_OFFSET: usize = 16;
const STATE_OFFSET: usize = 20;
const X_OFFSET: usize = 32;
const Y_OFFSET: usize = 36;
const CONTACT_STATES: RangeInclusive<i32> = 3..=4;

/// Reads the contacts out of a frame's records; trailing bytes short of a record are ignored.
#[must_use]
pub fn read_points(records: &[u8]) -> Vec<TouchPoint> {
    records
        .as_chunks::<RECORD_STRIDE>()
        .0
        .iter()
        .map(|record| TouchPoint {
            id: i32::from_ne_bytes(field(record, IDENTIFIER_OFFSET)),
            x: f32::from_ne_bytes(field(record, X_OFFSET)),
            y: f32::from_ne_bytes(field(record, Y_OFFSET)),
            down: CONTACT_STATES.contains(&i32::from_ne_bytes(field(record, STATE_OFFSET))),
        })
        .collect()
}

fn field(record: &[u8; RECORD_STRIDE], offset: usize) -> [u8; 4] {
    [
        record[offset],
        record[offset + 1],
        record[offset + 2],
        record[offset + 3],
    ]
}

/// A frame with too many contacts or a coordinate outside the pad is dropped.
#[must_use]
pub fn is_sane(points: &[TouchPoint]) -> bool {
    points.len() <= MAX_TOUCHES
        && points
            .iter()
            .all(|point| (0.0..=1.0).contains(&point.x) && (0.0..=1.0).contains(&point.y))
}

/// Receives a frame: the device, its contacts and the device's timestamp in seconds.
pub type Sink = Arc<dyn Fn(usize, &[TouchPoint], f64) + Send + Sync>;

struct State {
    generation: u64,
    sink: Option<Sink>,
}

/// Hands frames to the open session's sink; a frame begun under an earlier session is dropped.
pub struct FrameRelay {
    state: Mutex<State>,
}

impl fmt::Debug for FrameRelay {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("FrameRelay").finish_non_exhaustive()
    }
}

impl Default for FrameRelay {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameRelay {
    /// A closed relay.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                generation: 0,
                sink: None,
            }),
        }
    }

    /// Starts a session that delivers to `sink`.
    pub fn open(&self, sink: Sink) {
        let mut state = self.lock();
        state.generation = state.generation.wrapping_add(1);
        state.sink = Some(sink);
    }

    /// Ends the session; returns only once no frame of it is in flight.
    pub fn close(&self) {
        let mut state = self.lock();
        state.generation = state.generation.wrapping_add(1);
        state.sink = None;
    }

    /// Taken before a frame is read, so a stop or restart while it is read drops it.
    #[must_use]
    pub fn session(&self) -> Option<u64> {
        let state = self.lock();
        state.sink.as_ref().map(|_| state.generation)
    }

    /// Delivered under the lock, so `close` returns only once no frame of its session is in flight.
    pub fn deliver(&self, session: u64, device: usize, points: &[TouchPoint], time: f64) {
        let state = self.lock();
        if state.generation == session
            && let Some(sink) = &state.sink
        {
            sink(device, points, time);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("frame relay lock poisoned")
    }
}

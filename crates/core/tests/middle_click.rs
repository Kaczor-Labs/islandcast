//! The middle click guards, their order and the engine's pairing of presses and releases.

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;

use islandcast_core::keyboard_mouse::middle_click::{
    ButtonEvent, ClickDecision, Engine, FINGER_FRESHNESS, FrameRelay, KEYBOARD_IDLE,
    MINIMUM_SETTLE, MiddleButton, RECORD_STRIDE, REPEAT_GUARD, ThreeFingerGesture, ThreeFingerPads,
    ThreeFingerPress, TouchPoint, is_sane, press, read_points, tap_allowed,
};

fn fingers() -> Vec<TouchPoint> {
    [0.0_f32, 0.1, 0.2]
        .into_iter()
        .zip(0..)
        .map(|(x, id)| TouchPoint {
            id,
            x,
            y: 0.5,
            down: true,
        })
        .collect()
}

fn lifted() -> Vec<TouchPoint> {
    fingers()
        .into_iter()
        .map(|finger| TouchPoint {
            down: false,
            ..finger
        })
        .collect()
}

#[test]
fn gesture() {
    let fingers = fingers();
    let mut gesture = ThreeFingerGesture::default();
    assert!(!gesture.frame(&fingers, 1.0));
    assert!(gesture.frame(&fingers[..2], 1.1));
    assert!(!gesture.frame(&[], 1.2));
    assert!(!gesture.frame(&fingers, 2.0));
    assert!(
        !gesture.frame(&fingers[..2], 2.3),
        "a long rest is not a tap"
    );
    gesture.frame(&[], 3.0);
    gesture.frame(&fingers, 3.1);
    let mut moved = fingers.clone();
    moved[0].x += 0.1;
    assert!(!gesture.frame(&moved, 3.15));
    assert!(!gesture.frame(&moved[..2], 3.2), "a swipe is not a tap");
    gesture.frame(&[], 4.0);
    gesture.frame(&fingers, 4.1);
    gesture.claim_click();
    assert!(
        !gesture.frame(&fingers[..2], 4.2),
        "a claimed touch is no tap"
    );
    gesture.frame(&[], 5.0);
    let mut four = fingers.clone();
    four.push(TouchPoint {
        id: 8,
        x: 0.8,
        y: 0.5,
        down: true,
    });
    gesture.frame(&four, 5.1);
    assert!(
        !gesture.frame(&fingers, 5.2),
        "a fourth finger spends the touch"
    );
    assert!(!gesture.frame(&[], 5.3));
}

#[test]
fn real_frames() {
    let (fingers, lifted) = (fingers(), lifted());
    let mut gesture = ThreeFingerGesture::default();
    assert!(!gesture.frame(&fingers[..1], 10.0));
    assert!(!gesture.frame(&fingers[..2], 10.01));
    assert!(!gesture.frame(&fingers, 10.02));
    assert!(
        gesture.frame(&lifted, 10.12),
        "three fingers lifting in one frame are a tap"
    );
    assert!(!gesture.frame(&lifted, 10.13));
    assert!(!gesture.frame(&[], 10.14));
    assert!(!gesture.frame(&fingers, 11.0));
    assert!(gesture.frame(&[], 11.1), "a frame emptied at once is a tap");
    assert!(!gesture.frame(&fingers, 12.0));
    assert!(gesture.frame(&[fingers[0], fingers[1], lifted[2]], 12.1));
    assert!(!gesture.frame(&[fingers[0], lifted[1], lifted[2]], 12.11));
    assert!(!gesture.frame(&lifted, 12.12), "one tap is one click");
    assert!(!gesture.frame(&[], 12.13));
}

#[test]
fn guards() {
    use ThreeFingerPress::{Bounce, Middle, Plain};
    assert!((REPEAT_GUARD, MINIMUM_SETTLE) == (0.30, 0.04));
    assert!((FINGER_FRESHNESS, KEYBOARD_IDLE) == (0.25, 0.5));
    assert_eq!(
        press(true, 0.0, 1.0, Some(0.29)),
        Bounce,
        "a settled press inside the repeat guard is the trackpad's bounce, not a click"
    );
    assert_eq!(press(true, 0.0, 1.0, Some(0.30)), Middle);
    assert_eq!(
        press(false, 0.0, 1.0, Some(0.1)),
        Plain,
        "without three fingers a quick click is the user's own"
    );
    assert_eq!(press(true, 0.0, 0.04, None), Middle);
    assert_eq!(press(true, 0.0, 0.039, None), Plain);
    assert_eq!(press(true, 0.25, 1.0, None), Middle);
    assert_eq!(press(true, 0.251, 1.0, None), Plain);
    assert!(!tap_allowed(0.499) && tap_allowed(0.5));
}

#[test]
fn pads() {
    let (fingers, lifted) = (fingers(), lifted());
    let mut pads = ThreeFingerPads::default();
    assert!(!pads.frame(1, &fingers, 0.0, 100.0));
    assert!(!pads.frame(1, &fingers, 0.1, 100.1));
    assert_eq!(
        pads.press(100.1),
        ThreeFingerPress::Middle,
        "a settled three-finger press is a middle click"
    );
    assert!(
        !pads.frame(1, &lifted, 0.15, 100.15),
        "the press claims the touch"
    );
    assert_eq!(
        pads.press(100.15),
        ThreeFingerPress::Plain,
        "a click after the fingers lift is a plain click"
    );

    let mut two = ThreeFingerPads::default();
    assert!(!two.frame(1, &fingers, 0.0, 200.0));
    assert!(!two.frame(2, &fingers[..1], 0.0, 200.0));
    assert!(!two.frame(1, &fingers, 0.1, 200.1));
    assert!(!two.frame(2, &fingers[..1], 0.1, 200.1));
    assert_eq!(
        two.press(200.1),
        ThreeFingerPress::Plain,
        "a click while another pad is touched may be that pad's"
    );
    assert!(!two.frame(2, &[], 0.15, 200.15));
    assert!(!two.frame(1, &fingers, 0.15, 200.15));
    assert_eq!(
        two.press(200.15),
        ThreeFingerPress::Middle,
        "an idle second pad leaves the press a middle click"
    );
}

// MARK: Engine

struct Rig {
    clock: Arc<Mutex<f64>>,
    key_idle: Arc<Mutex<f64>>,
    posted: Arc<Mutex<Vec<MiddleButton>>>,
    engine: Engine,
}

impl Rig {
    fn new() -> Self {
        let clock = Arc::new(Mutex::new(100.0));
        let key_idle = Arc::new(Mutex::new(10.0));
        let posted = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::new(
            {
                let clock = clock.clone();
                move || *clock.lock().unwrap()
            },
            {
                let key_idle = key_idle.clone();
                move || *key_idle.lock().unwrap()
            },
            {
                let posted = posted.clone();
                move |button| posted.lock().unwrap().push(button)
            },
        );
        engine.activate();
        Self {
            clock,
            key_idle,
            posted,
            engine,
        }
    }

    fn now(&self) -> f64 {
        *self.clock.lock().unwrap()
    }

    fn advance(&self, seconds: f64) {
        *self.clock.lock().unwrap() += seconds;
    }

    fn idle(&self, seconds: f64) {
        *self.key_idle.lock().unwrap() = seconds;
    }

    fn drain(&self) -> Vec<MiddleButton> {
        std::mem::take(&mut *self.posted.lock().unwrap())
    }

    /// One frame from pad 1 at the current time.
    fn touch(&self, points: &[TouchPoint]) {
        self.engine.frame(1, points, self.now());
    }

    /// Three fingers resting on pad 1 from now, framed again `settle` seconds later.
    fn rest(&self, settle: f64) {
        self.touch(&fingers());
        self.advance(settle);
        self.touch(&fingers());
    }

    fn send(&self, button: ButtonEvent) -> ClickDecision {
        self.engine.handle(button)
    }
}

use ButtonEvent::{Down, Drag, Up};

#[test]
fn engine_middle_click() {
    let rig = Rig::new();
    rig.rest(0.1);
    assert_eq!(
        rig.send(Down),
        ClickDecision::Down,
        "a three-finger press is a middle down"
    );
    assert_eq!(rig.send(Drag), ClickDecision::Drag);
    assert_eq!(rig.send(Up), ClickDecision::Up);
    assert!(
        rig.drain().is_empty(),
        "a pressed middle click rewrites the native events, posting none"
    );
    rig.touch(&[]);
    rig.advance(0.5);
    assert_eq!(
        rig.send(Down),
        ClickDecision::Pass,
        "with the fingers lifted a click stays left"
    );
    assert_eq!(rig.send(Up), ClickDecision::Pass);
    rig.engine.deactivate();
    rig.rest(0.1);
    assert_eq!(
        rig.send(Down),
        ClickDecision::Pass,
        "an inactive engine touches nothing"
    );
}

#[test]
fn engine_bounce() {
    let rig = Rig::new();
    rig.rest(0.1);
    rig.send(Down);
    rig.advance(0.5);
    rig.touch(&fingers());
    rig.send(Up);
    rig.advance(0.29);
    rig.touch(&fingers());
    assert_eq!(
        rig.send(Down),
        ClickDecision::Swallow,
        "a bounce 0.29 s after the click ended is swallowed"
    );
    assert_eq!(rig.send(Drag), ClickDecision::Swallow);
    assert_eq!(
        rig.send(Up),
        ClickDecision::Swallow,
        "the bounce's release goes with it"
    );
    rig.advance(0.31);
    rig.touch(&fingers());
    assert_eq!(
        rig.send(Down),
        ClickDecision::Down,
        "a click after 0.30 s passes"
    );
    assert_eq!(rig.send(Up), ClickDecision::Up);
}

#[test]
fn engine_settle_and_freshness() {
    let early = Rig::new();
    early.rest(0.03);
    assert_eq!(
        early.send(Down),
        ClickDecision::Pass,
        "fingers settled 0.03 s are not a press"
    );
    let settled = Rig::new();
    settled.rest(0.05);
    assert_eq!(
        settled.send(Down),
        ClickDecision::Down,
        "fingers settled 0.05 s are"
    );
    let stale = Rig::new();
    stale.rest(0.1);
    stale.advance(0.3);
    assert_eq!(
        stale.send(Down),
        ClickDecision::Pass,
        "a frame 0.3 s old is not fresh"
    );
    let fresh = Rig::new();
    fresh.rest(0.1);
    fresh.advance(0.25);
    assert_eq!(
        fresh.send(Down),
        ClickDecision::Down,
        "a frame 0.25 s old is fresh"
    );
}

#[test]
fn engine_keyboard_idle() {
    let rig = Rig::new();
    rig.idle(0.4);
    rig.rest(0.1);
    rig.touch(&[]);
    assert!(
        rig.drain().is_empty(),
        "a tap 0.4 s after typing is dropped"
    );
    rig.advance(1.0);
    rig.idle(0.5);
    rig.rest(0.1);
    rig.touch(&[]);
    assert_eq!(
        rig.drain(),
        [MiddleButton::Down, MiddleButton::Up],
        "a tap after 0.5 s idle middle-clicks"
    );
    rig.advance(0.1);
    rig.touch(&fingers());
    assert_eq!(
        rig.send(Down),
        ClickDecision::Swallow,
        "a tap's middle click opens the bounce window too"
    );
}

#[test]
fn engine_three_finger_drag() {
    let rig = Rig::new();
    rig.engine.set_drag_enabled(true);
    rig.rest(0.1);
    assert_eq!(
        rig.send(Down),
        ClickDecision::Pass,
        "Three Finger Drag owns the press"
    );
    assert_eq!(rig.send(Up), ClickDecision::Pass);
    rig.advance(1.0);
    rig.rest(0.1);
    rig.touch(&[]);
    assert!(rig.drain().is_empty(), "Three Finger Drag owns the tap");
}

#[test]
fn engine_lost_hold() {
    let rig = Rig::new();
    rig.rest(0.1);
    assert_eq!(rig.send(Down), ClickDecision::Down);
    rig.advance(5.0);
    assert_eq!(
        rig.send(Down),
        ClickDecision::Swallow,
        "a second down while held is a duplicate"
    );
    assert_eq!(rig.send(Up), ClickDecision::Swallow);
    rig.advance(5.5);
    assert_eq!(
        rig.send(Down),
        ClickDecision::Pass,
        "past the lost-hold timeout a press counts"
    );
    assert_eq!(
        rig.drain(),
        [MiddleButton::Up],
        "and the lost middle button is released first"
    );
    assert_eq!(rig.send(Up), ClickDecision::Pass);
}

#[test]
fn engine_reset() {
    let rig = Rig::new();
    rig.rest(0.1);
    rig.send(Down);
    rig.engine.reset();
    assert_eq!(
        rig.drain(),
        [MiddleButton::Up],
        "a reset releases the relayed middle down"
    );
    assert_eq!(rig.send(Up), ClickDecision::Pass, "and forgets its pairing");
    rig.engine.reset();
    assert!(
        rig.drain().is_empty(),
        "a reset with nothing held posts nothing"
    );
}

#[test]
fn engine_lost_up_while_swallowing() {
    let rig = Rig::new();
    rig.rest(0.1);
    assert_eq!(rig.send(Down), ClickDecision::Down);
    rig.advance(0.9);
    assert_eq!(
        rig.send(Down),
        ClickDecision::Swallow,
        "a duplicate down while held is swallowed"
    );
    rig.advance(19.0);
    assert_eq!(
        rig.send(Down),
        ClickDecision::Pass,
        "with the duplicate's up lost, a press past the timeout still counts"
    );
    assert_eq!(
        rig.drain(),
        [MiddleButton::Up],
        "and the held middle button is released"
    );
    assert_eq!(rig.send(Up), ClickDecision::Pass);
}

#[test]
fn engine_expired_bounce() {
    let rig = Rig::new();
    rig.rest(0.1);
    rig.send(Down);
    rig.send(Up);
    rig.advance(0.1);
    rig.touch(&fingers());
    assert_eq!(
        rig.send(Down),
        ClickDecision::Swallow,
        "a bounce is swallowed"
    );
    rig.touch(&[]);
    rig.advance(20.0);
    assert_eq!(
        rig.send(Down),
        ClickDecision::Pass,
        "with the bounce's up lost, a plain press 20 s later passes"
    );
    assert_eq!(rig.send(Up), ClickDecision::Pass);
    assert!(rig.drain().is_empty());
}

#[test]
fn engine_drag_ownership_change() {
    let rig = Rig::new();
    rig.engine.set_drag_enabled(true);
    rig.rest(0.1);
    rig.engine.set_drag_enabled(false);
    assert_eq!(
        rig.send(Down),
        ClickDecision::Pass,
        "fingers rested while Three Finger Drag owned them are no candidate"
    );
    assert_eq!(rig.send(Up), ClickDecision::Pass);
    rig.advance(1.0);
    rig.rest(0.1);
    rig.engine.set_drag_enabled(false);
    assert_eq!(
        rig.send(Down),
        ClickDecision::Down,
        "an unchanged setting keeps candidates"
    );
}

// MARK: Touch frames

fn recorder(
    scale: usize,
) -> (
    Arc<Mutex<Vec<usize>>>,
    islandcast_core::keyboard_mouse::middle_click::Sink,
) {
    let got = Arc::new(Mutex::new(Vec::new()));
    let sink = {
        let got = got.clone();
        Arc::new(move |device: usize, _: &[TouchPoint], _: f64| {
            got.lock().unwrap().push(device * scale);
        })
    };
    (got, sink)
}

#[test]
fn relay_fence() {
    let relay = FrameRelay::new();
    assert_eq!(relay.session(), None, "a closed relay starts no frame");
    let (got, first) = recorder(1);
    relay.open(first);
    let stale = relay.session().unwrap();
    relay.close();
    let (tens, second) = recorder(10);
    relay.open(second);
    relay.deliver(stale, 1, &[], 0.0);
    assert!(
        got.lock().unwrap().is_empty() && tens.lock().unwrap().is_empty(),
        "a frame begun before a stop and start is dropped"
    );
    relay.deliver(relay.session().unwrap(), 2, &[], 0.0);
    assert_eq!(*tens.lock().unwrap(), [20]);
    let closing = relay.session().unwrap();
    relay.close();
    relay.deliver(closing, 3, &[], 0.0);
    assert_eq!(
        *tens.lock().unwrap(),
        [20],
        "a frame finished after stop is dropped"
    );
}

#[test]
fn relay_close_waits_for_the_frame_in_flight() {
    let relay = Arc::new(FrameRelay::new());
    let (entered, has_entered) = mpsc::channel();
    let (closing, is_closing) = mpsc::channel::<()>();
    let finished = Arc::new(Mutex::new(false));
    relay.open({
        let finished = finished.clone();
        let is_closing = Mutex::new(is_closing);
        Arc::new(move |_, _: &[TouchPoint], _| {
            entered.send(()).unwrap();
            // Held until the test is about to close the relay, then given every chance to lose.
            is_closing.lock().unwrap().recv().unwrap();
            for _ in 0..1000 {
                thread::yield_now();
            }
            *finished.lock().unwrap() = true;
        })
    });
    let session = relay.session().unwrap();
    let delivery = {
        let relay = relay.clone();
        thread::spawn(move || relay.deliver(session, 4, &[], 0.0))
    };
    has_entered.recv().unwrap();
    closing.send(()).unwrap();
    relay.close();
    assert!(
        *finished.lock().unwrap(),
        "close returns only after the in-flight frame is done"
    );
    delivery.join().unwrap();
}

/// The sink call must not grow the stack frame over frame.
#[test]
fn relay_delivers_at_a_flat_stack_depth() {
    let relay = FrameRelay::new();
    let depths = Arc::new(Mutex::new(Vec::new()));
    relay.open({
        let depths = depths.clone();
        Arc::new(move |_, _: &[TouchPoint], _| {
            let marker = 0_u8;
            depths
                .lock()
                .unwrap()
                .push(std::ptr::from_ref(&marker).addr());
        })
    });
    let frames = 5000;
    for _ in 0..frames {
        relay.deliver(relay.session().unwrap(), 1, &[], 0.0);
    }
    let seen = depths.lock().unwrap().clone();
    assert_eq!(
        seen.len(),
        frames,
        "every frame of the open session reaches the sink"
    );
    let growth = seen[0].abs_diff(seen[frames - 1]);
    assert!(
        growth <= 256,
        "the sink call grew the stack by {growth} bytes over {frames} frames"
    );

    let stale = relay.session().unwrap();
    relay.open({
        let depths = depths.clone();
        Arc::new(move |_, _: &[TouchPoint], _| depths.lock().unwrap().push(0))
    });
    relay.deliver(stale, 1, &[], 0.0);
    let closing = relay.session().unwrap();
    relay.close();
    relay.deliver(closing, 1, &[], 0.0);
    assert!(
        relay.session().is_none() && depths.lock().unwrap().len() == frames,
        "a frame of an old or closed session is dropped"
    );
}

#[test]
fn frames_with_wild_coordinates_or_too_many_contacts_are_dropped() {
    let fingers = fingers();
    let mut moved = fingers.clone();
    moved[0].x = f32::NAN;
    assert!(is_sane(&fingers));
    assert!(!is_sane(&moved));
    moved[0].x = 1.01;
    assert!(!is_sane(&moved));
    moved[0].x = 1.0;
    moved[0].y = -0.01;
    assert!(!is_sane(&moved));
    assert!(is_sane(&[]), "an empty frame is valid and ends a touch");
    assert!(is_sane(&[fingers[0]; 16]));
    assert!(!is_sane(&[fingers[0]; 17]));
}

#[test]
fn contact_records_are_read_at_their_offsets() {
    let mut records = vec![0_u8; RECORD_STRIDE * 3 + 5];
    let mut write = |index: usize, id: i32, state: i32, x: f32, y: f32| {
        let record = &mut records[index * RECORD_STRIDE..];
        record[16..20].copy_from_slice(&id.to_ne_bytes());
        record[20..24].copy_from_slice(&state.to_ne_bytes());
        record[32..36].copy_from_slice(&x.to_ne_bytes());
        record[36..40].copy_from_slice(&y.to_ne_bytes());
    };
    write(0, 7, 4, 0.25, 0.75);
    write(1, 8, 3, 0.5, 0.5);
    write(2, 9, 7, 1.0, 0.0);
    let point = |id, x, y, down| TouchPoint { id, x, y, down };
    assert_eq!(
        read_points(&records),
        [
            point(7, 0.25, 0.75, true),
            point(8, 0.5, 0.5, true),
            point(9, 1.0, 0.0, false),
        ],
        "states 3 and 4 are contacts, and a trailing partial record is ignored"
    );
    assert!(read_points(&[]).is_empty());
}

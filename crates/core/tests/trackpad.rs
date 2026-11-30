use std::time::Duration;

use islandcast_core::keyboard_mouse::{
    Button, ButtonRoute, Contact, Switch, Trackpad, TrackpadFrame,
};

const THREE: [Contact; 3] = [
    Contact {
        id: 1,
        x: 0.0,
        y: 0.2,
    },
    Contact {
        id: 2,
        x: 0.4,
        y: 0.2,
    },
    Contact {
        id: 3,
        x: 0.6,
        y: 0.2,
    },
];

fn ms(milliseconds: u64) -> Duration {
    Duration::from_millis(milliseconds)
}

fn frame(pad: &mut Trackpad, device: u64, at: u64, contacts: &[Contact]) -> bool {
    pad.frame(TrackpadFrame {
        device: Some(device),
        generation: pad.generation(),
        captured_at: ms(at),
        received_at: ms(at),
        contacts: Some(contacts),
    })
}

#[test]
fn taps_end_at_first_lift_and_use_inclusive_time_and_travel_limits() {
    let mut pad = Trackpad::default();
    let mut remaining = THREE[..2].to_vec();
    remaining[0].x = 0.02;
    assert!(!frame(&mut pad, 1, 0, &THREE));
    assert!(frame(&mut pad, 1, 250, &remaining));
    assert!(!frame(&mut pad, 1, 260, &[]));
    frame(&mut pad, 1, 300, &THREE);
    assert!(frame(&mut pad, 1, 300, &[]));
    frame(&mut pad, 1, 400, &THREE);
    assert!(!frame(&mut pad, 1, 651, &[]));
}

#[test]
fn disqualified_taps_require_an_empty_frame_to_start_again() {
    let mut pad = Trackpad::default();
    let mut moved = THREE;
    moved[0].x = 0.021;
    let mut new_id = THREE;
    new_id[0].id = 4;
    let fourth = [THREE[0], THREE[1], THREE[2], new_id[0]];
    for (index, disqualified) in [&moved[..], &new_id[..2], &fourth[..]]
        .into_iter()
        .enumerate()
    {
        let at = (index as u64) * 100;
        frame(&mut pad, 1, at, &THREE);
        assert!(!frame(&mut pad, 1, at + 10, disqualified));
        assert!(!frame(&mut pad, 1, at + 20, &THREE));
        assert!(!frame(&mut pad, 1, at + 30, &[]));
    }
    frame(&mut pad, 1, 500, &THREE);
    assert!(frame(&mut pad, 1, 510, &[]));
}

#[test]
fn taps_wait_for_keyboard_idle_but_physical_clicks_ignore_it_and_motion() {
    let mut pad = Trackpad::default();
    pad.key_down(ms(0));
    frame(&mut pad, 1, 400, &THREE);
    assert!(!frame(&mut pad, 1, 499, &[]));
    frame(&mut pad, 1, 499, &THREE);
    assert!(frame(&mut pad, 1, 500, &[]));

    let mut moved = THREE;
    moved[0].x = 0.5;
    frame(&mut pad, 1, 600, &THREE);
    frame(&mut pad, 1, 950, &moved);
    pad.key_down(ms(950));
    assert_eq!(pad.button(Button::Down, ms(950)).route, ButtonRoute::Middle);
    assert!(!frame(&mut pad, 1, 960, &[]));
    assert_eq!(pad.button(Button::Drag, ms(970)).route, ButtonRoute::Middle);
    assert_eq!(pad.button(Button::Up, ms(980)).route, ButtonRoute::Middle);
    assert_eq!(pad.button(Button::Drag, ms(990)).route, ButtonRoute::Pass);
}

#[test]
fn physical_press_requires_settled_fresh_contacts_on_one_pad() {
    for (at, expected) in [
        (39, ButtonRoute::Pass),
        (40, ButtonRoute::Middle),
        (250, ButtonRoute::Middle),
        (251, ButtonRoute::Pass),
    ] {
        let mut pad = Trackpad::default();
        frame(&mut pad, 1, 0, &THREE);
        assert_eq!(pad.button(Button::Down, ms(at)).route, expected, "age {at}");
        if expected == ButtonRoute::Middle {
            assert!(!frame(&mut pad, 1, at, &[]));
        }
    }

    let mut pad = Trackpad::default();
    frame(&mut pad, 2, 0, &THREE[..1]);
    frame(&mut pad, 1, 10, &THREE);
    assert_eq!(pad.button(Button::Down, ms(250)).route, ButtonRoute::Pass);
    assert_eq!(pad.button(Button::Down, ms(251)).route, ButtonRoute::Middle);
}

#[test]
fn bounce_precedes_settle_and_ends_at_300_ms() {
    let mut pad = Trackpad::default();
    frame(&mut pad, 1, 0, &THREE);
    frame(&mut pad, 1, 50, &[]);
    frame(&mut pad, 1, 348, &THREE);
    assert_eq!(
        pad.button(Button::Down, ms(349)).route,
        ButtonRoute::Swallow
    );
    assert_eq!(
        pad.button(Button::Drag, ms(349)).route,
        ButtonRoute::Swallow
    );
    assert_eq!(pad.button(Button::Up, ms(349)).route, ButtonRoute::Swallow);
    frame(&mut pad, 1, 350, &[]);

    let mut pad = Trackpad::default();
    frame(&mut pad, 1, 0, &THREE);
    frame(&mut pad, 1, 50, &[]);
    frame(&mut pad, 1, 310, &THREE);
    assert_eq!(pad.button(Button::Down, ms(350)).route, ButtonRoute::Middle);
}

#[test]
fn drag_preference_pauses_new_gestures_and_keeps_a_relayed_pair() {
    let mut pad = Trackpad::default();
    frame(&mut pad, 1, 0, &THREE);
    assert_eq!(pad.button(Button::Down, ms(40)).route, ButtonRoute::Middle);
    pad.set_three_finger_drag(Switch::On);
    assert!(!frame(&mut pad, 1, 50, &[]));
    assert_eq!(pad.button(Button::Drag, ms(60)).route, ButtonRoute::Middle);
    assert_eq!(pad.button(Button::Up, ms(70)).route, ButtonRoute::Middle);
    frame(&mut pad, 1, 400, &THREE);
    assert_eq!(pad.button(Button::Down, ms(440)).route, ButtonRoute::Pass);
    pad.set_three_finger_drag(Switch::Off);
    assert!(!frame(&mut pad, 1, 450, &[]));
    frame(&mut pad, 1, 460, &THREE);
    assert!(frame(&mut pad, 1, 470, &[]));
}

#[test]
fn duplicate_down_and_lost_release_keep_pairs_balanced() {
    let mut pad = Trackpad::default();
    frame(&mut pad, 1, 0, &THREE);
    assert_eq!(pad.button(Button::Down, ms(40)).route, ButtonRoute::Middle);
    let duplicate = pad.button(Button::Down, ms(10040));
    assert_eq!(duplicate.route, ButtonRoute::Swallow);
    assert!(!duplicate.release_previous_middle);
    assert_eq!(
        pad.button(Button::Up, ms(10040)).route,
        ButtonRoute::Swallow
    );
    let after_loss = pad.button(Button::Down, ms(10041));
    assert_eq!(after_loss.route, ButtonRoute::Pass);
    assert!(after_loss.release_previous_middle);

    frame(&mut pad, 1, 10400, &THREE);
    assert_eq!(
        pad.button(Button::Down, ms(10440)).route,
        ButtonRoute::Middle
    );
    assert!(pad.reset());
    assert!(!pad.reset());
    assert_eq!(pad.button(Button::Up, ms(10500)).route, ButtonRoute::Pass);
}

#[test]
fn malformed_frames_and_old_generations_cannot_change_the_candidate() {
    let mut pad = Trackpad::default();
    frame(&mut pad, 1, 0, &THREE);
    let invalid = [Contact {
        x: f64::NAN,
        ..THREE[0]
    }];
    let out_of_bounds = [Contact {
        y: 1.01,
        ..THREE[0]
    }];
    let oversized: Vec<_> = (0..17).map(|id| Contact { id, ..THREE[0] }).collect();
    let generation = pad.generation();
    let base = TrackpadFrame {
        device: Some(1),
        generation,
        captured_at: ms(10),
        received_at: ms(10),
        contacts: Some(&[]),
    };
    for malformed in [
        TrackpadFrame {
            device: None,
            ..base
        },
        TrackpadFrame {
            contacts: None,
            ..base
        },
        TrackpadFrame {
            contacts: Some(&invalid),
            ..base
        },
        TrackpadFrame {
            contacts: Some(&out_of_bounds),
            ..base
        },
        TrackpadFrame {
            contacts: Some(&oversized),
            ..base
        },
    ] {
        assert!(!pad.frame(malformed));
    }
    assert!(frame(&mut pad, 1, 20, &[]));
    pad.reset();
    assert!(!pad.frame(TrackpadFrame {
        contacts: Some(&THREE),
        ..base
    }));
    assert!(!frame(&mut pad, 1, 30, &[]));
}

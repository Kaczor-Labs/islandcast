use core_rules::chord::{self, Capture, Chord, Modifiers};
use core_rules::keyboard_mouse::middle_click::{ThreeFingerPress, press};

use crate::{INVALID_ARGUMENT, IcCore, Status, with_core};

pub(super) const COMMAND: u8 = 1 << 0;
pub(super) const OPTION: u8 = 1 << 1;
pub(super) const CONTROL: u8 = 1 << 2;
pub(super) const SHIFT: u8 = 1 << 3;
pub(super) const FUNCTION: u8 = 1 << 4;
const MODIFIERS: u8 = COMMAND | OPTION | CONTROL | SHIFT | FUNCTION;

pub(super) const CHORD_IGNORE: u8 = 0;
pub(super) const CHORD_CANCEL: u8 = 1;
pub(super) const CHORD_CLEAR: u8 = 2;
pub(super) const CHORD_BIND: u8 = 3;
pub(super) const GESTURE_PLAIN: u8 = 0;
pub(super) const GESTURE_MIDDLE: u8 = 1;
pub(super) const GESTURE_BOUNCE: u8 = 2;

/// # Safety
/// The handle must satisfy `with_core`. A non-null output must be writable
/// and disjoint from the handle.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_chord_decide(
    core: *mut IcCore,
    key_code: u16,
    modifiers: u8,
    out: *mut u8,
) -> Status {
    // SAFETY: The handle is exclusively borrowed. Output storage is separate and writable.
    unsafe {
        with_core(core, |_| {
            if out.is_null() || modifiers & !MODIFIERS != 0 {
                return Err(INVALID_ARGUMENT);
            }
            let chord = Chord {
                key_code,
                modifiers: Modifiers {
                    command: modifiers & COMMAND != 0,
                    option: modifiers & OPTION != 0,
                    control: modifiers & CONTROL != 0,
                    shift: modifiers & SHIFT != 0,
                    function: modifiers & FUNCTION != 0,
                },
            };
            out.write(match chord::capture(chord) {
                Capture::Ignore => CHORD_IGNORE,
                Capture::Cancel => CHORD_CANCEL,
                Capture::Clear => CHORD_CLEAR,
                Capture::Bind(_) => CHORD_BIND,
            });
            Ok(())
        })
    }
}

/// # Safety
/// The handle must satisfy `with_core`. A non-null output must be writable
/// and disjoint from the handle.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_gesture_decide(
    core: *mut IcCore,
    three_down: u8,
    frame_age: f64,
    settled_for: f64,
    has_last_middle: u8,
    since_last_middle: f64,
    out: *mut u8,
) -> Status {
    // SAFETY: The handle is exclusively borrowed. Output storage is separate and writable.
    unsafe {
        with_core(core, |_| {
            if out.is_null()
                || three_down > 1
                || has_last_middle > 1
                || !frame_age.is_finite()
                || !settled_for.is_finite()
                || (has_last_middle == 1 && !since_last_middle.is_finite())
            {
                return Err(INVALID_ARGUMENT);
            }
            let since_last_middle = (has_last_middle == 1).then_some(since_last_middle);
            out.write(
                match press(three_down == 1, frame_age, settled_for, since_last_middle) {
                    ThreeFingerPress::Plain => GESTURE_PLAIN,
                    ThreeFingerPress::Middle => GESTURE_MIDDLE,
                    ThreeFingerPress::Bounce => GESTURE_BOUNCE,
                },
            );
            Ok(())
        })
    }
}

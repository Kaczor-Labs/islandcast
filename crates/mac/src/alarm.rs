//! The alarms' wall clock and their ring.

use chrono::{Local, TimeZone, Utc};
use islandcast_core::alarm::Clock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::ns_string;

/// The Mac's clock in its current time zone.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> i64 {
        Utc::now().timestamp()
    }

    fn offset(&self, unix: i64) -> i32 {
        Local
            .timestamp_opt(unix, 0)
            .single()
            .map_or(0, |time| time.offset().local_minus_utc())
    }
}

/// Plays the system's Glass sound once. Call it on the main thread.
pub fn play_ring_sound() {
    // Looked up at run time: AppKit is loaded, and the crate's AppKit bindings leave NSSound out.
    let Some(class) = AnyClass::get(c"NSSound") else {
        return;
    };
    // SAFETY: `+soundNamed:` takes an NSString and returns a cached sound or nil; `-stop` and
    // `-play` take nothing and return BOOL.
    unsafe {
        let sound: Option<Retained<AnyObject>> = msg_send![class, soundNamed: ns_string!("Glass")];
        if let Some(sound) = sound {
            // The cached sound does not start again while it still plays.
            let _: bool = msg_send![&sound, stop];
            let _: bool = msg_send![&sound, play];
        }
    }
}

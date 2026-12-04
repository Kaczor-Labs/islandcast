//! The timer's clock and its finish sound.

use std::time::Duration;

use objc2_app_kit::NSSound;
use objc2_foundation::ns_string;

/// Monotonic time that keeps counting while the Mac sleeps, so a countdown keeps real time.
pub fn now() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is a valid, writable timespec for the call to fill.
    let status = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    assert_eq!(status, 0, "CLOCK_MONOTONIC is always available");
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

/// Plays the system's Glass sound once. Call it on the main thread.
pub fn play_finish_sound() {
    if let Some(sound) = NSSound::soundNamed(ns_string!("Glass")) {
        // The cached sound does not restart while it still plays.
        sound.stop();
        sound.play();
    }
}

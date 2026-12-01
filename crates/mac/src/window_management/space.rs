// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/Service/SpaceSwitcher.swift @ ed49c95a5c275a7bf4f534f9f2439f757e75b9cd

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use islandcast_core::window_management::{
    SpaceDirection, SpaceField, SpacePhase, augment_space_event, space_fields,
};
use objc2_core_foundation::CFData;
use objc2_core_graphics::{CGEvent, CGEventField, CGEventTapLocation};
use objc2_foundation::{NSProcessInfo, NSString, NSUserDefaults};

use super::accessibility::request_accessibility;

static BUSY: AtomicBool = AtomicBool::new(false);

struct Swipe;

impl Drop for Swipe {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

pub(super) fn switch_space(direction: SpaceDirection) -> bool {
    if BUSY.load(Ordering::Acquire) || !request_accessibility() || BUSY.swap(true, Ordering::AcqRel)
    {
        return false;
    }
    let swipe = Swipe;
    let augmented = NSProcessInfo::processInfo()
        .operatingSystemVersion()
        .majorVersion
        >= 27;
    let direction = if augmented && natural_scrolling() {
        direction.reversed()
    } else {
        direction
    };
    std::thread::Builder::new()
        .name("space-swipe".into())
        .spawn(move || {
            let _swipe = swipe;
            for phase in SpacePhase::ALL {
                let Some(event) = CGEvent::new(None) else {
                    break;
                };
                // SAFETY: mach_absolute_time takes no pointers or mutable state.
                let timestamp = unsafe { mach2::mach_time::mach_absolute_time() };
                for field in space_fields(phase, direction, augmented, timestamp) {
                    match field {
                        SpaceField::Integer(key, value) => {
                            CGEvent::set_integer_value_field(
                                Some(&event),
                                CGEventField(key),
                                value,
                            );
                        }
                        SpaceField::Double(key, value) => {
                            CGEvent::set_double_value_field(Some(&event), CGEventField(key), value);
                        }
                    }
                }
                let posted = if augmented {
                    let Some(data) = CGEvent::new_data(None, Some(&event)) else {
                        break;
                    };
                    let bytes = data.to_vec();
                    let Some(bytes) = augment_space_event(&bytes, phase, direction, timestamp)
                    else {
                        break;
                    };
                    let encoded = CFData::from_bytes(&bytes);
                    let Some(decoded) = CGEvent::from_data(None, Some(&encoded)) else {
                        break;
                    };
                    decoded
                } else {
                    event
                };
                CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&posted));
                if augmented && phase != SpacePhase::Ended {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        })
        .is_ok()
}

fn natural_scrolling() -> bool {
    let key = NSString::from_str("com.apple.swipescrolldirection");
    let defaults = NSUserDefaults::standardUserDefaults();
    defaults.objectForKey(&key).is_none() || defaults.boolForKey(&key)
}

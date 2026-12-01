use std::{collections::HashMap, ptr::NonNull};

use islandcast_core::{
    Rect,
    display_sound::{DisplayId, Screen},
};
use objc2_app_kit::NSScreen;
use objc2_core_foundation::{CFRetained, CFUUID};
use objc2_core_graphics::{
    CGDisplayBounds, CGDisplayIsActive, CGDisplayIsAsleep, CGDisplayIsBuiltin, CGError,
    CGGetOnlineDisplayList,
};
use objc2_foundation::{NSNumber, ns_string};

use crate::main_thread;

#[link(name = "ColorSync", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayCreateUUIDFromDisplayID(display: u32) -> Option<NonNull<CFUUID>>;
}

pub(super) fn display_uuid(display: u32) -> Option<String> {
    // SAFETY: The public ColorSync Create function returns an owned CFUUID on success.
    let uuid = unsafe { CFRetained::from_raw(CGDisplayCreateUUIDFromDisplayID(display)?) };
    Some(
        CFUUID::new_string(None, Some(&uuid))?
            .to_string()
            .to_uppercase(),
    )
}

fn display_number(screen: &NSScreen) -> Option<u32> {
    Some(
        screen
            .deviceDescription()
            .objectForKey(ns_string!("NSScreenNumber"))?
            .downcast::<NSNumber>()
            .ok()?
            .unsignedIntValue(),
    )
}

/// Lists awake, active online displays in system order, or returns an enumeration failure.
pub fn screens() -> Option<Vec<Screen>> {
    let names = NSScreen::screens(main_thread())
        .iter()
        .filter_map(|screen| Some((display_number(&screen)?, screen.localizedName().to_string())))
        .collect::<HashMap<_, _>>();
    let ids = online_numbers()?;
    Some(
        ids.into_iter()
            .filter(|&id| CGDisplayIsActive(id) && !CGDisplayIsAsleep(id))
            .filter_map(|number| {
                let frame = CGDisplayBounds(number);
                Some(Screen {
                    id: DisplayId {
                        number,
                        uuid: display_uuid(number)?,
                    },
                    name: names.get(&number).cloned().unwrap_or_default(),
                    bounds: Rect {
                        x: frame.origin.x,
                        y: frame.origin.y,
                        width: frame.size.width,
                        height: frame.size.height,
                    },
                    built_in: CGDisplayIsBuiltin(number),
                })
            })
            .collect(),
    )
}

pub(super) fn online_numbers() -> Option<Vec<u32>> {
    let mut count = 0;
    // SAFETY: With no buffer, Quartz writes the current number of online displays into count.
    if unsafe { CGGetOnlineDisplayList(0, std::ptr::null_mut(), &raw mut count) }
        != CGError::Success
    {
        return None;
    }
    if count == 0 {
        return Some(Vec::new());
    }
    let mut ids = vec![0; count as usize];
    // SAFETY: ids has room for count display IDs, and count is writable.
    if unsafe { CGGetOnlineDisplayList(count, ids.as_mut_ptr(), &raw mut count) }
        != CGError::Success
    {
        return None;
    }
    ids.truncate(count as usize);
    Some(ids)
}

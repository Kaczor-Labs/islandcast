// Ported from Vorssaint Utils, Sources/Vorssaint/Services/Display/BrightnessService.swift,
// bf4836d, GPL-3.0-or-later. Software dimming uses an AppKit shade.

use std::{collections::HashMap, ptr::NonNull};

use islandcast_core::{
    Rect,
    display_sound::{BrightnessError, DisplayId, Fraction, PictureDimming, Screen},
};
use objc2::{MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSMainMenuWindowLevel, NSPanel, NSScreen, NSView,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CFRetained, CFUUID};
use objc2_core_graphics::{
    CGDisplayBounds, CGDisplayIsActive, CGDisplayIsAsleep, CGDisplayIsBuiltin, CGError,
    CGGetOnlineDisplayList,
};
use objc2_foundation::{NSNumber, ns_string};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::main_thread;

#[link(name = "ColorSync", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayCreateUUIDFromDisplayID(display: u32) -> Option<NonNull<CFUUID>>;
}

fn display_uuid(display: u32) -> Option<String> {
    // SAFETY: The public ColorSync Create function returns an owned CFUUID on success.
    let uuid = unsafe { CFRetained::from_raw(CGDisplayCreateUUIDFromDisplayID(display)?) };
    Some(CFUUID::new_string(None, Some(&uuid))?.to_string())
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

/// Owns the click-through dimming shade panels on the main thread.
#[derive(Debug, Default)]
pub struct Shades(HashMap<DisplayId, Retained<NSPanel>>);

impl Shades {
    /// Places an existing Islandcast window above the shades so its brightness controls stay readable.
    pub fn keep_window_readable(window: &impl HasWindowHandle) -> Option<()> {
        main_thread();
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: An AppKit window handle points to its live NSView, and we are on the main thread.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let window = view.window()?;
        if window.level() < NSMainMenuWindowLevel {
            window.setLevel(NSMainMenuWindowLevel);
        }
        Some(())
    }
}

impl PictureDimming for Shades {
    fn set_picture_output(
        &mut self,
        display: &DisplayId,
        output: Fraction,
    ) -> Result<(), BrightnessError> {
        if output == Fraction::FULL {
            if let Some(window) = self.0.remove(display) {
                window.orderOut(None);
            }
            return Ok(());
        }
        let mtm = main_thread();
        let screen = NSScreen::screens(mtm)
            .iter()
            .find(|screen| display_number(screen) == Some(display.number))
            .ok_or(BrightnessError::Unavailable)?;
        if display_uuid(display.number).as_deref() != Some(&display.uuid)
            || CGDisplayIsAsleep(display.number)
            || !CGDisplayIsActive(display.number)
        {
            return Err(BrightnessError::Unavailable);
        }
        let frame = screen.frame();
        let panel = self.0.entry(display.clone()).or_insert_with(|| {
            let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
                NSPanel::alloc(mtm),
                frame,
                NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                NSBackingStoreType::Buffered,
                false,
            );
            panel.setOpaque(false);
            panel.setBackgroundColor(Some(&NSColor::blackColor()));
            panel.setHasShadow(false);
            panel.setIgnoresMouseEvents(true);
            panel.setBecomesKeyOnlyIfNeeded(true);
            panel.setHidesOnDeactivate(false);
            // Shade normal windows while keeping the menu bar and island readable.
            panel.setLevel(NSMainMenuWindowLevel - 1);
            panel.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::Stationary
                    | NSWindowCollectionBehavior::FullScreenAuxiliary
                    | NSWindowCollectionBehavior::IgnoresCycle,
            );
            panel
        });
        if panel.frame() != frame {
            panel.setFrame_display(frame, true);
        }
        panel.setAlphaValue(1.0 - f64::from(output.get()));
        panel.orderFrontRegardless();
        Ok(())
    }

    fn clear_shades(&mut self) {
        for (_, panel) in self.0.drain() {
            panel.orderOut(None);
        }
    }
}

impl Drop for Shades {
    fn drop(&mut self) {
        self.clear_shades();
    }
}

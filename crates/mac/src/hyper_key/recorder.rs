// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Features/HotKeys/Service/ShortcutCaptureSession.swift (Hyper combos).

use std::cell::Cell;
use std::ptr::{self, NonNull};

use block2::RcBlock;
use islandcast_core::chord::Chord;
use islandcast_core::hyper_key::{PhysicalKey, Preferences, Route, SHIFT_FLAG};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventType};
use objc2_core_graphics::CGEventFlags;

/// A local shortcut recorder that understands the active Hyper route.
pub struct KeyCapture(Retained<AnyObject>);

impl std::fmt::Debug for KeyCapture {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("KeyCapture").finish_non_exhaustive()
    }
}

impl KeyCapture {
    /// Receives chords in Islandcast's own windows until dropped. Call on the main thread.
    pub fn start(
        prefs: Preferences,
        route: Option<Route>,
        on_key: impl Fn(Chord) -> bool + 'static,
    ) -> Option<Self> {
        crate::main_thread();
        let held = Cell::new(false);
        let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: the local monitor borrows the event until it returns.
            let (kind, key_code, flags) = unsafe {
                let event = event.as_ref();
                (
                    event.r#type(),
                    event.keyCode(),
                    event.modifierFlags().bits() as u64,
                )
            };
            if let Some(route) = route
                && route.key == PhysicalKey::CapsLock
                && route.modifier_held(flags).is_none()
                && route.key_code == key_code
            {
                held.set(kind == NSEventType::KeyDown);
                return ptr::null_mut();
            }
            if kind != NSEventType::KeyDown {
                return event.as_ptr();
            }
            let mut modifiers = super::carbon::modifiers(CGEventFlags::from_bits_retain(flags));
            if let Some(route) = route
                && (held.get() || route.modifier_held(flags) == Some(true))
                && let Some(hyper) = prefs.modifiers()
            {
                modifiers.command = true;
                modifiers.control = true;
                modifiers.option = true;
                let other_shift = match route.key {
                    PhysicalKey::LeftShift => flags & 0x4 != 0,
                    PhysicalKey::RightShift => flags & 0x2 != 0,
                    _ => flags & SHIFT_FLAG != 0,
                };
                modifiers.shift = hyper.shift || other_shift;
            }
            if on_key(Chord {
                key_code,
                modifiers,
            }) {
                ptr::null_mut()
            } else {
                event.as_ptr()
            }
        });
        // SAFETY: the tagged block returns the supplied event or null and is used only on main.
        unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                NSEventMask::KeyDown | NSEventMask::KeyUp,
                &block,
            )
        }
        .map(Self)
    }
}

impl Drop for KeyCapture {
    fn drop(&mut self) {
        // SAFETY: the monitor is owned here and removed exactly once, on the main thread.
        unsafe { NSEvent::removeMonitor(&self.0) };
    }
}

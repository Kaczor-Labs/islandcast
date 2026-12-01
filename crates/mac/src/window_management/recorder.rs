// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/HotKeys/Service/ShortcutCaptureSession.swift @ f74cd29fb8a51f46c687402ad8347a714e373efd

use std::cell::Cell;
use std::ptr::{NonNull, null_mut};

use block2::RcBlock;
use islandcast_core::window_management::{Chord, ModifierKey, Modifiers, TapEvent};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSEventType};

use super::shortcuts::physical_modifiers;

/// A physical key-down or a local modifier transition, requiring no system grant.
#[derive(Clone, Copy, Debug)]
pub enum RecorderEvent {
    Key(Chord),
    Modifier(TapEvent),
}

/// Receives events in the app only while one shortcut field is recording.
#[must_use]
pub struct Recorder(Retained<AnyObject>);

impl Recorder {
    /// Installs the monitor on the AppKit thread and consumes key-downs while recording.
    pub fn start(receive: impl Fn(RecorderEvent) + 'static) -> Option<Self> {
        MainThreadMarker::new()?;
        let globe = Cell::new(false);
        let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: AppKit hands us a live event for this call and only invokes this block
            // for key-down and modifier-change events.
            let (kind, key_code, flags) = unsafe {
                let event = event.as_ref();
                (event.r#type(), event.keyCode(), event.modifierFlags())
            };
            if kind == NSEventType::FlagsChanged {
                if ModifierKey::from_key_code(key_code) == Some(ModifierKey::Function) {
                    globe.set(flags.contains(NSEventModifierFlags::Function));
                }
                receive(RecorderEvent::Modifier(TapEvent::Modifiers(
                    physical_modifiers(flags.bits() as u64, globe.get()),
                )));
                event.as_ptr()
            } else {
                receive(RecorderEvent::Key(Chord {
                    key_code,
                    modifiers: Modifiers {
                        command: flags.contains(NSEventModifierFlags::Command),
                        option: flags.contains(NSEventModifierFlags::Option),
                        control: flags.contains(NSEventModifierFlags::Control),
                        shift: flags.contains(NSEventModifierFlags::Shift),
                        function: globe.get(),
                    },
                }));
                null_mut()
            }
        });
        // SAFETY: The block returns null or its live input, and is installed on the main thread.
        unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                NSEventMask::KeyDown | NSEventMask::FlagsChanged,
                &block,
            )
        }
        .map(Self)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        // SAFETY: This token came from NSEvent on the main thread and is removed once.
        unsafe { NSEvent::removeMonitor(&self.0) };
    }
}

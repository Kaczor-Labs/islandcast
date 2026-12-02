// Ported function-key mapping from Vorssaint Utils,
// Sources/Vorssaint/Services/Display/BrightnessSupport.swift, 89d2626, GPL-3.0-or-later.

use std::{ffi::c_void, ptr::NonNull, rc::Rc, time::Duration};

use islandcast_core::display_sound::{
    Disposition, Key, KeyEvent, KeyOrigin, KeyPhase, Modifiers, Switch, TapAvailability,
};
use objc2::AnyThread;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSWorkspace};
use objc2_application_services::{
    AXIsProcessTrusted, AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource,
    kCFRunLoopCommonModes,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType,
};
use objc2_foundation::{NSDictionary, NSNumber, NSPoint, NSURL, NSUserDefaults, ns_string};

use crate::main_thread;

const REPLAY_TAG: i64 = crate::SYNTHETIC_EVENT_TAG;
const SYSTEM_DEFINED: CGEventType = CGEventType(14);
const MEDIA_SUBTYPE: i16 = 8;

/// Reports whether the process has Accessibility access without prompting.
pub fn accessibility() -> Switch {
    // SAFETY: AXIsProcessTrusted takes no arguments and does not prompt.
    if unsafe { AXIsProcessTrusted() } {
        Switch::On
    } else {
        Switch::Off
    }
}

/// Opens the system Accessibility settings from an explicit Settings action.
pub fn open_accessibility_settings() -> bool {
    main_thread();
    let url =
        ns_string!("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility");
    NSURL::URLWithString(url).is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url))
}

/// Reads the system's F14/F15 brightness shortcut settings, treating missing entries as enabled.
pub fn function_keys_adjust_brightness() -> Switch {
    let shortcuts = NSUserDefaults::initWithSuiteName(
        NSUserDefaults::alloc(),
        Some(ns_string!("com.apple.symbolichotkeys")),
    )
    .and_then(|defaults| defaults.dictionaryForKey(ns_string!("AppleSymbolicHotKeys")));
    let Some(shortcuts) = shortcuts else {
        return Switch::On;
    };
    for key in [ns_string!("53"), ns_string!("54")] {
        let disabled = shortcuts
            .objectForKey(key)
            .and_then(|entry| entry.downcast::<NSDictionary<AnyObject>>().ok())
            .and_then(|entry| {
                let enabled: &AnyObject = ns_string!("enabled");
                entry.objectForKey(enabled)
            })
            .and_then(|enabled| enabled.downcast::<NSNumber>().ok())
            .is_some_and(|enabled| !enabled.boolValue());
        if disabled {
            return Switch::Off;
        }
    }
    Switch::On
}

/// Chooses a passive tap for transport keys or an active tap for level-key ownership.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TapMode {
    Observe,
    OwnMedia,
    OwnLevels,
}

/// A decoded event or a tap-loss notification.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TapEvent {
    Key(KeyEvent, ReplayKey),
    Disabled,
}

/// The equivalent media code and original flags used for the native fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplayKey {
    code: u16,
    flags: u64,
}

struct TapCallback {
    callback: Box<dyn Fn(TapEvent) -> Disposition>,
    mode: TapMode,
}

/// Owns the system key tap and its main-run-loop source.
pub struct KeyTap {
    port: CFRetained<CFMachPort>,
    source: CFRetained<CFRunLoopSource>,
    _context: Rc<TapCallback>,
}

impl std::fmt::Debug for KeyTap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyTap")
            .field("availability", &self.availability())
            .finish_non_exhaustive()
    }
}

impl KeyTap {
    /// Installs a main-thread callback that routes each key before returning to macOS.
    ///
    /// # Errors
    ///
    /// Returns the tap status when Accessibility is missing or Quartz rejects the tap.
    pub fn install(
        mode: TapMode,
        callback: impl Fn(TapEvent) -> Disposition + 'static,
    ) -> Result<Self, TapAvailability> {
        main_thread();
        if !accessibility().enabled() {
            return Err(TapAvailability::NeedsAccessibility);
        }
        let context = Rc::new(TapCallback {
            callback: Box::new(callback),
            mode,
        });
        let (options, mask) = match mode {
            TapMode::Observe => (CGEventTapOptions::ListenOnly, 1_u64 << SYSTEM_DEFINED.0),
            TapMode::OwnMedia => (CGEventTapOptions::Default, 1_u64 << SYSTEM_DEFINED.0),
            TapMode::OwnLevels => (
                CGEventTapOptions::Default,
                (1_u64 << SYSTEM_DEFINED.0)
                    | (1_u64 << CGEventType::KeyDown.0)
                    | (1_u64 << CGEventType::KeyUp.0),
            ),
        };
        // SAFETY: The context allocation outlives the source. It is only accessed by the callback
        // on the main run loop, and Drop invalidates the source before the context is released.
        let port = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                options,
                mask,
                Some(handle_event),
                Rc::as_ptr(&context).cast_mut().cast(),
            )
        }
        .ok_or(TapAvailability::Unavailable)?;
        let source = CFMachPort::new_run_loop_source(None, Some(&port), 0)
            .ok_or(TapAvailability::Unavailable)?;
        let run_loop = CFRunLoop::main().ok_or(TapAvailability::Unavailable)?;
        // SAFETY: This immutable system constant is initialized by Core Foundation.
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        Ok(Self {
            port,
            source,
            _context: context,
        })
    }

    /// Reports whether the installed tap can currently observe or own keys.
    pub fn availability(&self) -> TapAvailability {
        if !accessibility().enabled() {
            TapAvailability::NeedsAccessibility
        } else if CGEvent::tap_is_enabled(&self.port) {
            TapAvailability::Live
        } else {
            TapAvailability::Unavailable
        }
    }

    /// Re-enables the tap after a disabled event if Accessibility is still granted.
    pub fn resume(&self) -> TapAvailability {
        if accessibility().enabled() {
            CGEvent::tap_enable(&self.port, true);
        }
        self.availability()
    }
}

impl Drop for KeyTap {
    fn drop(&mut self) {
        self.source.invalidate();
        self.port.invalidate();
    }
}

unsafe extern "C-unwind" fn handle_event(
    _: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    context: *mut c_void,
) -> *mut CGEvent {
    let context = context.cast::<TapCallback>();
    // SAFETY: The source is installed only on the main thread. Retain the context while calling
    // user code, which may itself drop the installed source. Quartz lends a live event.
    let (context, raw) = unsafe {
        Rc::increment_strong_count(context);
        (Rc::from_raw(context), event.as_ref())
    };
    if matches!(
        kind,
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
    ) {
        (context.callback)(TapEvent::Disabled);
        return event.as_ptr();
    }
    if CGEvent::integer_value_field(Some(raw), CGEventField::EventSourceUserData) == REPLAY_TAG {
        return event.as_ptr();
    }
    if let Some((decoded, replay)) = decode(kind, raw)
        && (context.callback)(TapEvent::Key(decoded, replay)) == Disposition::Consume
        && context.mode != TapMode::Observe
    {
        return std::ptr::null_mut();
    }
    event.as_ptr()
}

fn decode(kind: CGEventType, event: &CGEvent) -> Option<(KeyEvent, ReplayKey)> {
    let (key, code, phase, origin) = if kind == SYSTEM_DEFINED {
        let native = NSEvent::eventWithCGEvent(event)?;
        if native.r#type() != NSEventType::SystemDefined || native.subtype().0 != MEDIA_SUBTYPE {
            return None;
        }
        let (key, code, phase) = decode_media(native.data1())?;
        (key, code, phase, KeyOrigin::Media)
    } else {
        let code = u16::try_from(CGEvent::integer_value_field(
            Some(event),
            CGEventField::KeyboardEventKeycode,
        ))
        .ok()?;
        let (key, media_code) = match code {
            107 => (Key::F14, 3),
            113 => (Key::F15, 2),
            144 => (Key::BrightnessUp, 2),
            145 => (Key::BrightnessDown, 3),
            _ => return None,
        };
        let phase = if kind == CGEventType::KeyUp {
            KeyPhase::Up
        } else if CGEvent::integer_value_field(Some(event), CGEventField::KeyboardEventAutorepeat)
            != 0
        {
            KeyPhase::Repeat
        } else {
            KeyPhase::Down
        };
        (key, media_code, phase, KeyOrigin::Keyboard)
    };
    let flags = CGEvent::flags(Some(event));
    let fine = CGEventFlags::MaskAlternate | CGEventFlags::MaskShift;
    let shortcut = flags.intersection(fine | CGEventFlags::MaskControl | CGEventFlags::MaskCommand);
    let modifiers = if shortcut.is_empty() {
        Modifiers::Unmodified
    } else if shortcut == fine {
        Modifiers::OptionShift
    } else {
        Modifiers::Other
    };
    let pointer = CGEvent::location(Some(event));
    let decoded = KeyEvent {
        key,
        origin,
        phase,
        modifiers,
        pointer: (pointer.x, pointer.y),
        timestamp: Duration::from_nanos(CGEvent::timestamp(Some(event))),
        replay: false,
    };
    Some((
        decoded,
        ReplayKey {
            code,
            flags: flags.bits(),
        },
    ))
}

fn decode_media(data: isize) -> Option<(Key, u16, KeyPhase)> {
    let code = u16::try_from((data >> 16) & 0xFFFF).ok()?;
    let key = match code {
        0 => Key::VolumeUp,
        1 => Key::VolumeDown,
        2 => Key::BrightnessUp,
        3 => Key::BrightnessDown,
        7 => Key::Mute,
        16 => Key::PlayPause,
        17 => Key::Next,
        18 => Key::Previous,
        19 => Key::FastForward,
        20 => Key::Rewind,
        _ => return None,
    };
    let phase = match ((data >> 8) & 0xff, data & 1) {
        (0xA, 0) => KeyPhase::Down,
        (0xA, _) => KeyPhase::Repeat,
        (0xB, _) => KeyPhase::Up,
        _ => return None,
    };
    Some((key, code, phase))
}

/// Posts a launcher transport command by the same route as a keyboard media key.
pub fn post_transport_key(key: Key) -> bool {
    let code = match key {
        Key::PlayPause => 16,
        Key::Next => 17,
        Key::Previous => 18,
        _ => return false,
    };
    // SAFETY: The Accessibility check takes the documented CFString and CFBoolean pair.
    let trusted = unsafe {
        let options =
            CFDictionary::from_slices(&[kAXTrustedCheckOptionPrompt], &[CFBoolean::new(true)]);
        AXIsProcessTrustedWithOptions(Some(options.as_opaque()))
    };
    trusted && post_media_key(ReplayKey { code, flags: 0 }, None)
}

/// Posts a tagged down/up pair with the original modifiers so macOS can handle a failed owned key.
pub fn replay_key(key: ReplayKey) -> bool {
    post_media_key(key, Some(REPLAY_TAG))
}

fn post_media_key(key: ReplayKey, tag: Option<i64>) -> bool {
    main_thread();
    let Ok(code) = isize::try_from(key.code) else {
        return false;
    };
    let Ok(flags) = usize::try_from(key.flags) else {
        return false;
    };
    let make_event = |state: u8| {
        NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
            NSEventType::SystemDefined, NSPoint::ZERO,
            NSEventModifierFlags::from_bits_retain(flags),
            0.0, 0, None, MEDIA_SUBTYPE,
            (code << 16) | (isize::from(state) << 8), -1,
        )?.CGEvent()
    };
    let Some(down) = make_event(0xA) else {
        return false;
    };
    let Some(up) = make_event(0xB) else {
        return false;
    };
    post_pair(&down, &up, key.flags, tag);
    true
}

fn post_pair(down: &CGEvent, up: &CGEvent, flags: u64, tag: Option<i64>) {
    for event in [down, up] {
        CGEvent::set_flags(Some(event), CGEventFlags::from_bits_retain(flags));
        if let Some(tag) = tag {
            CGEvent::set_integer_value_field(Some(event), CGEventField::EventSourceUserData, tag);
        }
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(event));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_only_supported_media_types_and_phases() {
        for (code, key) in [
            (0, Key::VolumeUp),
            (1, Key::VolumeDown),
            (2, Key::BrightnessUp),
            (3, Key::BrightnessDown),
            (7, Key::Mute),
            (16, Key::PlayPause),
            (17, Key::Next),
            (18, Key::Previous),
            (19, Key::FastForward),
            (20, Key::Rewind),
        ] {
            for (flags, phase) in [
                (0xA00, KeyPhase::Down),
                (0xA01, KeyPhase::Repeat),
                (0xB00, KeyPhase::Up),
            ] {
                assert_eq!(
                    decode_media((isize::try_from(code).unwrap() << 16) | flags),
                    Some((key, code, phase))
                );
            }
        }
        assert!(decode_media((21 << 16) | 0xA00).is_none());
        assert!(decode_media((16 << 16) | 0xC00).is_none());
    }
}

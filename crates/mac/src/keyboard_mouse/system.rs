use std::ffi::{c_ulong, c_void};
use std::path::Path;
use std::ptr::NonNull;

use block2::RcBlock;
use islandcast_core::keyboard_mouse::{App, Layout, Modifiers, Switch, System};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace, NSWorkspaceOpenConfiguration,
};
use objc2_core_foundation::{CFData, CFRetained, CFString, CFType};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID,
    CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID, kCGWindowLayer,
    kCGWindowOwnerPID,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSError, NSNumber, NSString, NSURL, NSUserDefaults, ns_string,
};

const MISSION_CONTROL: &str = "/System/Applications/Mission Control.app";
pub(super) const FUNCTION_KEYS_CHANGED: &str = "com.apple.keyboard.fnstatedidchange";
pub(super) const REPLAY_TAG: i64 = 0x49_53_4c_41_4e_44;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
    fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> Option<NonNull<CFType>>;
    fn TISGetInputSourceProperty(source: &CFType, key: &CFString) -> *const c_void;
    static kTISPropertyUnicodeKeyLayoutData: &'static CFString;
    static kTISNotifySelectedKeyboardInputSourceChanged: &'static CFString;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const u8,
        code: u16,
        action: u16,
        modifiers: u32,
        keyboard_type: u32,
        options: u32,
        dead_keys: &mut u32,
        capacity: c_ulong,
        length: &mut c_ulong,
        output: *mut u16,
    ) -> i32;
}

pub(super) fn accessibility_trusted() -> bool {
    // SAFETY: this public query takes no pointers and never prompts for access.
    unsafe { AXIsProcessTrusted() }
}

pub(super) fn secure_input() -> bool {
    // SAFETY: this public query takes no pointers and does not change Secure Input.
    unsafe { IsSecureEventInputEnabled() != 0 }
}

pub(super) fn input_source_changed() -> &'static CFString {
    // SAFETY: Carbon exports this immutable notification name for the life of the process.
    unsafe { kTISNotifySelectedKeyboardInputSourceChanged }
}

pub(super) fn keyboard_layout() -> Layout {
    // SAFETY: the Copy function returns a retained Core Foundation object, if any.
    let Some(source) = (unsafe {
        TISCopyCurrentASCIICapableKeyboardLayoutInputSource().map(|ptr| CFRetained::from_raw(ptr))
    }) else {
        return Layout::default();
    };
    // SAFETY: the public property is a CFData whose bytes live as long as the input source.
    let Some(data) = (unsafe {
        TISGetInputSourceProperty(&source, kTISPropertyUnicodeKeyLayoutData)
            .cast::<CFData>()
            .as_ref()
    }) else {
        return Layout::default();
    };
    let bytes = data.byte_ptr();
    if bytes.is_null() || data.is_empty() {
        return Layout::default();
    }
    // SAFETY: this public query takes no pointers.
    let keyboard_type = u32::from(unsafe { LMGetKbdType() });
    let mut characters = [None; 128];
    for (code, character) in (0_u16..).zip(&mut characters) {
        const DISPLAY_ACTION: u16 = 3;
        const COMMAND_MODIFIER: u32 = 1;
        const NO_DEAD_KEYS: u32 = 1;
        let mut output = [0; 4];
        let mut length = 0;
        // SAFETY: bytes point to a system-provided UCKeyboardLayout. The capacity matches output.
        let status = unsafe {
            UCKeyTranslate(
                bytes,
                code,
                DISPLAY_ACTION,
                COMMAND_MODIFIER,
                keyboard_type,
                NO_DEAD_KEYS,
                &mut 0,
                4,
                &mut length,
                output.as_mut_ptr(),
            )
        };
        if status == 0 && length != 0 {
            // A multi-character translation is present but is neither M nor Q.
            *character = Some(if length == 1 {
                char::from_u32(u32::from(output[0])).unwrap_or('\u{fffd}')
            } else {
                '\u{fffd}'
            });
        }
    }
    Layout::new(characters)
}

pub(super) fn standard_function_keys() -> Switch {
    if NSUserDefaults::standardUserDefaults().boolForKey(ns_string!("com.apple.keyboard.fnState")) {
        Switch::On
    } else {
        Switch::Off
    }
}

pub(super) fn desktop_available() -> Switch {
    if Path::new(MISSION_CONTROL).is_dir() {
        Switch::On
    } else {
        Switch::Off
    }
}

pub(super) fn modifiers(flags: CGEventFlags) -> Modifiers {
    Modifiers {
        command: flags.contains(CGEventFlags::MaskCommand),
        shift: flags.contains(CGEventFlags::MaskShift),
        option: flags.contains(CGEventFlags::MaskAlternate),
        control: flags.contains(CGEventFlags::MaskControl),
        function: flags.contains(CGEventFlags::MaskSecondaryFn),
    }
}

pub(super) fn still_holding_quit(code: u16) -> bool {
    let source = CGEventSourceStateID::HIDSystemState;
    let flags = modifiers(CGEventSource::flags_state(source));
    flags.command
        && !flags.shift
        && !flags.option
        && !flags.control
        && CGEventSource::key_state(source, code)
}

pub(super) fn front_app() -> Option<App> {
    let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    Some(App {
        pid: app.processIdentifier(),
        bundle_id: app.bundleIdentifier().map(|bundle| bundle.to_string()),
        regular: app.activationPolicy() == NSApplicationActivationPolicy::Regular,
    })
}

pub(super) fn open_accessibility_settings() -> bool {
    let Some(url) = NSURL::URLWithString(ns_string!(
        "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
    )) else {
        return false;
    };
    NSWorkspace::sharedWorkspace().openURL(&url)
}

pub(super) struct MacSystem;

impl System for MacSystem {
    fn front_app(&self) -> Option<App> {
        front_app()
    }

    fn finder_has_window(&self, pid: i32) -> bool {
        let options =
            CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
        let Some(windows) = CGWindowListCopyWindowInfo(options, kCGNullWindowID) else {
            return false;
        };
        let windows: &AnyObject = windows.as_ref();
        let Some(windows) = windows.downcast_ref::<NSArray>() else {
            return false;
        };
        // SAFETY: Core Graphics exports immutable names for these window attributes.
        let (owner, layer) = unsafe { (kCGWindowOwnerPID, kCGWindowLayer) };
        windows.iter().any(|window| {
            let Some(window) = window.downcast_ref::<NSDictionary>() else {
                return false;
            };
            let number = |name: &CFString| {
                let name: &NSString = name.as_ref();
                Some(
                    window
                        .objectForKey(name)?
                        .downcast::<NSNumber>()
                        .ok()?
                        .intValue(),
                )
            };
            number(owner) == Some(pid) && number(layer) == Some(0)
        })
    }

    fn hide(&mut self, pid: i32) -> bool {
        running_app(pid).is_some_and(|app| app.hide())
    }

    fn terminate(&mut self, pid: i32) -> bool {
        running_app(pid).is_some_and(|app| app.terminate())
    }

    fn replay_command(&mut self, pid: i32, code: u16) {
        let (Some(down), Some(up)) = (
            CGEvent::new_keyboard_event(None, code, true),
            CGEvent::new_keyboard_event(None, code, false),
        ) else {
            return;
        };
        for event in [&*down, &*up] {
            CGEvent::set_flags(Some(event), CGEventFlags::MaskCommand);
            CGEvent::set_integer_value_field(
                Some(event),
                CGEventField::EventSourceUserData,
                REPLAY_TAG,
            );
            CGEvent::post_to_pid(pid, Some(event));
        }
    }

    fn show_desktop(&mut self) {
        let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(MISSION_CONTROL), true);
        let config = NSWorkspaceOpenConfiguration::configuration();
        config.setArguments(&NSArray::from_slice(&[ns_string!("1")]));
        config.setPromptsUserIfNeeded(false);
        let completion = RcBlock::new(|_: *mut NSRunningApplication, error: *mut NSError| {
            if !error.is_null() {
                log::warn!("Mission Control could not open Show Desktop");
            }
        });
        NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
            &url,
            &config,
            Some(&completion),
        );
    }
}

fn running_app(pid: i32) -> Option<Retained<NSRunningApplication>> {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
}

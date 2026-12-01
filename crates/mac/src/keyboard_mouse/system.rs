// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Platform/ASCIIKeyboardLayout.swift (the Command character of a key) and
// Tinycast/Platform/Permissions.swift (Accessibility trust and its Settings pane).
// The rest of this file is the glue the features share: the main queue, observers and the clock.

use std::any::Any;
use std::ffi::c_ulong;
use std::ptr::NonNull;
use std::sync::Arc;

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::Message;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSWorkspace;
use objc2_core_foundation::{CFData, CFRetained, CFString, CFType};
use objc2_core_graphics::{CGEvent, CGEventField, CGEventFlags};
use objc2_foundation::{
    NSDistributedNotificationCenter, NSNotification, NSNotificationCenter, NSOperationQueue,
    NSProcessInfo, NSString, NSURL, ns_string,
};

use super::tap::{Callback, EVENT_TAG, MainQueue};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C-unwind" {
    fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> Option<NonNull<CFType>>;
    fn TISGetInputSourceProperty(source: &CFType, key: &CFString) -> *const CFType;
    static kTISPropertyUnicodeKeyLayoutData: &'static CFString;
    static kTISNotifySelectedKeyboardInputSourceChanged: &'static CFString;
    fn LMGetKbdType() -> u8;
    #[expect(
        clashing_extern_declarations,
        reason = "the two counts are `UniCharCount`, an unsigned long; the crate's other declaration has them 32-bit"
    )]
    fn UCKeyTranslate(
        layout: *const u8,
        code: u16,
        action: u16,
        modifiers: u32,
        keyboard_type: u32,
        options: u32,
        dead_keys: *mut u32,
        capacity: c_ulong,
        length: *mut c_ulong,
        output: *mut u16,
    ) -> i32;
}

/// `kUCKeyActionDisplay`.
const DISPLAY_ACTION: u16 = 3;
/// `cmdKey >> 8`: the Command bit in `UCKeyTranslate`'s modifier byte.
const COMMAND_MODIFIER: u32 = 1;
/// `kUCKeyTranslateNoDeadKeysBit`, as the source passes it.
const NO_DEAD_KEYS: u32 = 0;

pub(super) fn accessibility_trusted() -> bool {
    // SAFETY: this public query takes no pointers and never prompts for access.
    unsafe { AXIsProcessTrusted() }
}

pub(super) fn open_accessibility_settings() -> bool {
    let Some(url) = NSURL::URLWithString(ns_string!(
        "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
    )) else {
        return false;
    };
    NSWorkspace::sharedWorkspace().openURL(&url)
}

/// What the key types with Command held in the current ASCII-capable layout.
pub(super) fn command_character(key_code: u16) -> Option<String> {
    // SAFETY: the Copy function returns a retained Core Foundation object, if any.
    let source = unsafe {
        TISCopyCurrentASCIICapableKeyboardLayoutInputSource().map(|ptr| CFRetained::from_raw(ptr))
    }?;
    // SAFETY: the property is a CFData whose bytes belong to `source`, retained until return.
    let data = unsafe {
        TISGetInputSourceProperty(&source, kTISPropertyUnicodeKeyLayoutData)
            .cast::<CFData>()
            .as_ref()
    }?;
    let layout = data.byte_ptr();
    if layout.is_null() {
        return None;
    }
    let mut output = [0_u16; 4];
    let mut length: c_ulong = 0;
    let mut dead_keys = 0_u32;
    // SAFETY: `layout` points at the system's keyboard layout and the capacity matches `output`.
    let status = unsafe {
        UCKeyTranslate(
            layout,
            key_code,
            DISPLAY_ACTION,
            COMMAND_MODIFIER,
            u32::from(LMGetKbdType()),
            NO_DEAD_KEYS,
            &raw mut dead_keys,
            output.len() as c_ulong,
            &raw mut length,
            output.as_mut_ptr(),
        )
    };
    let length = usize::try_from(length).ok()?.min(output.len());
    (status == 0 && length > 0).then(|| String::from_utf16_lossy(&output[..length]))
}

/// Seconds since boot, not counting sleep: the clock every rule is judged on.
pub(super) fn uptime() -> f64 {
    NSProcessInfo::processInfo().systemUptime()
}

pub(super) fn main_queue() -> MainQueue {
    Arc::new(|work| DispatchQueue::main().exec_async(work))
}

/// Posts a Command key-down and key-up for `key_code` to one process, tagged as our own.
pub(super) fn post_command_key(pid: i32, key_code: u16) {
    for down in [true, false] {
        let Some(event) = CGEvent::new_keyboard_event(None, key_code, down) else {
            continue;
        };
        CGEvent::set_flags(Some(&event), CGEventFlags::MaskCommand);
        CGEvent::set_integer_value_field(
            Some(&event),
            CGEventField::EventSourceUserData,
            EVENT_TAG,
        );
        CGEvent::post_to_pid(pid, Some(&event));
    }
}

/// A registered observer; dropping it stops the callbacks.
pub(super) struct Observation(#[expect(dead_code, reason = "held for its Drop")] Box<dyn Any>);

impl Observation {
    pub(super) fn new(guard: impl Any) -> Self {
        Self(Box::new(guard))
    }
}

/// Registers a callback for one kind of change and returns its registration.
pub(super) type Observe = Box<dyn Fn(Callback) -> Observation + Send + Sync>;

struct NotificationToken {
    center: Retained<NSNotificationCenter>,
    observer: Retained<AnyObject>,
}

impl Drop for NotificationToken {
    fn drop(&mut self) {
        // SAFETY: the token is the object the centre returned when the block was registered.
        unsafe { self.center.removeObserver(&self.observer) };
    }
}

/// Calls `callback` on the main queue for every notification of `name` from `center`.
pub(super) fn observe(
    center: &NSNotificationCenter,
    name: &NSString,
    callback: Callback,
) -> Observation {
    let block = RcBlock::new(move |_: NonNull<NSNotification>| callback());
    // SAFETY: the block owns its `Send + Sync` callback and runs on the main queue.
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(name),
            None,
            Some(&NSOperationQueue::mainQueue()),
            &block,
        )
    };
    Observation::new(NotificationToken {
        center: center.retain(),
        observer: observer.into(),
    })
}

/// A notification macOS posts to every process, such as a changed keyboard setting.
pub(super) fn observe_distributed(name: &NSString, callback: Callback) -> Observation {
    observe(
        &NSDistributedNotificationCenter::defaultCenter(),
        name,
        callback,
    )
}

/// A notification of `NSWorkspace`, such as another app coming forward.
pub(super) fn observe_workspace(name: &NSString, callback: Callback) -> Observation {
    observe(
        &NSWorkspace::sharedWorkspace().notificationCenter(),
        name,
        callback,
    )
}

/// The selected keyboard input source changed, so the Command characters may have moved.
pub(super) fn observe_input_source(callback: Callback) -> Observation {
    // SAFETY: Carbon exports this immutable notification name for the life of the process.
    let name: &NSString = unsafe { kTISNotifySelectedKeyboardInputSourceChanged }.as_ref();
    observe_distributed(name, callback)
}

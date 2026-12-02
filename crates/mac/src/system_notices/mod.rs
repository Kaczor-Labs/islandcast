//! Battery and free disk space readings. macOS tells the app when either may have changed;
//! nothing here polls.

use std::ffi::c_void;
use std::ptr::{self, NonNull};

use block2::RcBlock;
use islandcast_core::system_notices::Power;
use objc2_app_kit::{NSWorkspace, NSWorkspaceDidWakeNotification};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFRunLoop, CFRunLoopSource, CFString,
    CFType, kCFRunLoopCommonModes,
};
use objc2_foundation::NSNotification;

type Changed = unsafe extern "C" fn(*mut c_void);

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> Option<NonNull<CFType>>;
    fn IOPSCopyPowerSourcesList(blob: &CFType) -> Option<NonNull<CFArray>>;
    fn IOPSGetPowerSourceDescription(blob: &CFType, source: &CFType) -> *const CFDictionary;
    fn IOPSNotificationCreateRunLoopSource(
        callback: Changed,
        context: *mut c_void,
    ) -> Option<NonNull<CFRunLoopSource>>;
}

/// The internal battery's state, or [`Power::NoBattery`] on a Mac without one.
pub fn power() -> Power {
    // SAFETY: Copy returns an owned snapshot, or null when IOKit has none.
    let Some(blob) = (unsafe { IOPSCopyPowerSourcesInfo() }) else {
        return Power::NoBattery;
    };
    // SAFETY: the snapshot is owned by this call.
    let blob = unsafe { CFRetained::from_raw(blob) };
    // SAFETY: the snapshot is live; Copy returns an owned array or null.
    let Some(list) = (unsafe { IOPSCopyPowerSourcesList(&blob) }) else {
        return Power::NoBattery;
    };
    // SAFETY: the array is owned by this call.
    let list = unsafe { CFRetained::from_raw(list) };
    // SAFETY: the list holds CF power source handles.
    let list: &CFArray<CFType> = unsafe { &*ptr::from_ref(&*list).cast() };
    list.iter()
        .find_map(|source| {
            // SAFETY: both come from the same live snapshot; the description is borrowed from it.
            let description = unsafe { IOPSGetPowerSourceDescription(&blob, &source) };
            // SAFETY: a power source description is a dictionary with string keys and CF values,
            // valid while the snapshot lives.
            let description = unsafe {
                description
                    .cast::<CFDictionary<CFString, CFType>>()
                    .as_ref()?
            };
            battery(description)
        })
        .unwrap_or(Power::NoBattery)
}

fn battery(description: &CFDictionary<CFString, CFType>) -> Option<Power> {
    let value = |key: &str| description.get(&CFString::from_str(key));
    let text = |key: &str| {
        value(key)?
            .downcast::<CFString>()
            .ok()
            .map(|text| text.to_string())
    };
    let number = |key: &str| value(key)?.downcast::<CFNumber>().ok()?.as_i64();
    let flag = |key: &str| {
        value(key)?
            .downcast::<CFBoolean>()
            .ok()
            .map(|flag| flag.as_bool())
    };
    if text("Type").as_deref() != Some("InternalBattery") || flag("Is Present") == Some(false) {
        return None;
    }
    let current = number("Current Capacity")?;
    let max = number("Max Capacity")?.max(1);
    let percent = u8::try_from((current.saturating_mul(100) / max).clamp(0, 100)).ok()?;
    let on_battery = text("Power Source State").as_deref() == Some("Battery Power")
        && flag("Is Charging") != Some(true);
    Some(if on_battery {
        Power::Battery { percent }
    } else {
        Power::External { percent }
    })
}

/// Calls `callback` on the main thread whenever macOS reports a power source change, such as
/// the charge moving or the adapter being plugged in, for as long as the app runs.
pub fn on_power_changed(callback: impl Fn() + 'static) {
    crate::main_thread();
    unsafe extern "C" fn changed(context: *mut c_void) {
        // SAFETY: the context is the closure leaked below, and the source fires on the main run
        // loop, the thread the closure was made on.
        let callback = unsafe { &*context.cast::<Box<dyn Fn()>>() };
        // A panic must not unwind into IOKit's C frames.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(callback));
    }
    let callback: Box<Box<dyn Fn()>> = Box::new(Box::new(callback));
    let context = Box::into_raw(callback);
    // SAFETY: the context outlives the source, which is never removed.
    let Some(source) = (unsafe { IOPSNotificationCreateRunLoopSource(changed, context.cast()) })
    else {
        // SAFETY: IOKit refused the context, so this is its only owner.
        drop(unsafe { Box::from_raw(context) });
        return;
    };
    // SAFETY: Create returns an owned run loop source.
    let source = unsafe { CFRetained::from_raw(source) };
    // SAFETY: this is the exported process-wide common-mode token.
    let (Some(run_loop), Some(mode)) = (CFRunLoop::main(), unsafe { kCFRunLoopCommonModes }) else {
        drop(source);
        // SAFETY: the source was never scheduled and is released, so nothing else uses the context.
        drop(unsafe { Box::from_raw(context) });
        return;
    };
    // The run loop keeps the source for as long as the app runs.
    run_loop.add_source(Some(&source), Some(mode));
}

/// Calls `callback` on the main thread each time the Mac wakes from sleep.
pub fn on_wake(callback: impl Fn() + 'static) {
    crate::main_thread();
    let block = RcBlock::new(move |_: NonNull<NSNotification>| callback());
    // SAFETY: NSWorkspace posts this on the main thread and, with no queue, the block runs there.
    // The notification centre keeps the observer, and with it the block, alive.
    unsafe {
        NSWorkspace::sharedWorkspace()
            .notificationCenter()
            .addObserverForName_object_queue_usingBlock(
                Some(NSWorkspaceDidWakeNotification),
                None,
                None,
                &block,
            );
    }
}

/// Free space on the startup volume available to the user, in bytes.
pub fn free_disk_bytes() -> Option<u64> {
    let mut disk = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: the path is a C string and statvfs sets the entire struct on success.
    if unsafe { libc::statvfs(c"/".as_ptr(), disk.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statvfs successfully initialized the result.
    let disk = unsafe { disk.assume_init() };
    Some(u64::from(disk.f_bavail).saturating_mul(disk.f_frsize))
}

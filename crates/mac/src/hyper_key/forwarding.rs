// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Features/HotKeys/Service/ForwardedQuickPressMonitor.swift.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU64, Ordering};

use dispatch2::DispatchQueue;
use islandcast_core::hyper_key::{Mapping, PhysicalPress};
use objc2_core_foundation::{
    CFArray, CFDictionary, CFNumber, CFRetained, CFRunLoop, CFRunLoopMode, CFString, CFType,
    kCFRunLoopCommonModes,
};

use super::{SystemEvent, system_event};

type ValueCallback = unsafe extern "C" fn(*mut u64, i32, *mut c_void, NonNull<c_void>);

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDManagerCreate(allocator: *const c_void, options: u32) -> Option<NonNull<CFType>>;
    fn IOHIDManagerSetDeviceMatchingMultiple(manager: &CFType, matching: &CFArray);
    fn IOHIDManagerSetInputValueMatchingMultiple(manager: &CFType, matching: &CFArray);
    fn IOHIDManagerOpen(manager: &CFType, options: u32) -> i32;
    fn IOHIDManagerClose(manager: &CFType, options: u32) -> i32;
    fn IOHIDManagerRegisterInputValueCallback(
        manager: &CFType,
        callback: ValueCallback,
        context: *mut u64,
    );
    fn IOHIDManagerRegisterDeviceRemovalCallback(
        manager: &CFType,
        callback: ValueCallback,
        context: *mut u64,
    );
    fn IOHIDManagerScheduleWithRunLoop(
        manager: &CFType,
        run_loop: &CFRunLoop,
        mode: &CFRunLoopMode,
    );
    fn IOHIDManagerUnscheduleFromRunLoop(
        manager: &CFType,
        run_loop: &CFRunLoop,
        mode: &CFRunLoopMode,
    );
    fn IOHIDValueGetElement(value: NonNull<c_void>) -> NonNull<c_void>;
    fn IOHIDElementGetUsage(element: NonNull<c_void>) -> u32;
    fn IOHIDElementGetUsagePage(element: NonNull<c_void>) -> u32;
    fn IOHIDElementGetDevice(element: NonNull<c_void>) -> NonNull<c_void>;
    fn IOHIDDeviceGetService(device: NonNull<c_void>) -> u32;
    fn IOHIDValueGetTimeStamp(value: NonNull<c_void>) -> u64;
    fn IOHIDValueGetIntegerValue(value: NonNull<c_void>) -> isize;
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioConvertHostTimeToNanos(time: u64) -> u64;
}

pub(super) struct Forwarding {
    manager: CFRetained<CFType>,
    run_loop: CFRetained<CFRunLoop>,
    mode: &'static CFRunLoopMode,
    id: Box<u64>,
    pub(super) mapping: Mapping,
    pub(super) press: PhysicalPress,
}

impl Forwarding {
    pub(super) fn start(mapping: Mapping) -> Option<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut id = Box::new(NEXT.fetch_add(1, Ordering::Relaxed));
        let run_loop = CFRunLoop::main()?;
        // SAFETY: this is the exported process-wide common-mode token.
        let mode = unsafe { kCFRunLoopCommonModes? };
        // SAFETY: default allocator and no options; Create returns an owned HID manager.
        let manager = unsafe { CFRetained::from_raw(IOHIDManagerCreate(ptr::null(), 0)?) };
        let devices = matching(
            "DeviceUsagePage",
            "DeviceUsage",
            [(1, Some(6)), (1, Some(7))],
        );
        let elements = matching(
            "UsagePage",
            "Usage",
            [(7, None), (0xff, Some(3)), (0xff01, Some(3))],
        );
        // SAFETY: the manager and arrays are live. The run loop owns delivery and context points
        // to an allocation kept until the manager is unscheduled.
        unsafe {
            IOHIDManagerSetDeviceMatchingMultiple(&manager, devices.as_ref());
            IOHIDManagerSetInputValueMatchingMultiple(&manager, elements.as_ref());
            if IOHIDManagerOpen(&manager, 0) != 0 {
                return None;
            }
            IOHIDManagerRegisterInputValueCallback(&manager, received, &raw mut *id);
            IOHIDManagerRegisterDeviceRemovalCallback(&manager, removed, &raw mut *id);
            IOHIDManagerScheduleWithRunLoop(&manager, &run_loop, mode);
        }
        Some(Self {
            manager,
            run_loop,
            mode,
            id,
            mapping,
            press: PhysicalPress::new(mapping),
        })
    }

    pub(super) fn id(&self) -> u64 {
        *self.id
    }
}

impl Drop for Forwarding {
    fn drop(&mut self) {
        // SAFETY: removing the input source on its run loop stops callbacks before id is freed.
        unsafe {
            IOHIDManagerUnscheduleFromRunLoop(&self.manager, &self.run_loop, self.mode);
            IOHIDManagerClose(&self.manager, 0);
        }
    }
}

fn matching(
    page_key: &str,
    usage_key: &str,
    entries: impl IntoIterator<Item = (i32, Option<i32>)>,
) -> CFRetained<CFArray<CFType>> {
    let page_key = CFString::from_str(page_key);
    let usage_key = CFString::from_str(usage_key);
    let entries: Vec<_> = entries
        .into_iter()
        .map(|(page, usage)| {
            let page = CFNumber::new_i32(page);
            match usage {
                Some(usage) => {
                    let usage = CFNumber::new_i32(usage);
                    CFDictionary::from_slices(&[&*page_key, &*usage_key], &[&*page, &*usage])
                }
                None => CFDictionary::from_slices(&[&*page_key], &[&*page]),
            }
        })
        .collect();
    let entries: Vec<&CFType> = entries.iter().map(|entry| (**entry).as_ref()).collect();
    CFArray::from_objects(&entries)
}

unsafe extern "C" fn received(
    context: *mut u64,
    status: i32,
    _: *mut c_void,
    value: NonNull<c_void>,
) {
    if status != 0 {
        return;
    }
    // SAFETY: IOKit owns value and its element for the callback, and our main-loop context is live.
    let (page, usage, id, device, timestamp, seconds, down) = unsafe {
        let element = IOHIDValueGetElement(value);
        let timestamp = IOHIDValueGetTimeStamp(value);
        (
            IOHIDElementGetUsagePage(element),
            IOHIDElementGetUsage(element),
            *context,
            IOHIDDeviceGetService(IOHIDElementGetDevice(element)),
            timestamp,
            AudioConvertHostTimeToNanos(timestamp) as f64 / 1_000_000_000.0,
            IOHIDValueGetIntegerValue(value) != 0,
        )
    };
    if page == 7 && !(4..=0xe7).contains(&usage) {
        return;
    }
    let usage = (u64::from(page) << 32) | u64::from(usage);
    DispatchQueue::main().exec_async(move || {
        system_event(SystemEvent::PhysicalInput {
            id,
            device,
            usage,
            down,
            timestamp,
            seconds,
        })
    });
}

unsafe extern "C" fn removed(context: *mut u64, _: i32, _: *mut c_void, device: NonNull<c_void>) {
    // SAFETY: IOKit provides a live device and registered manager context for this callback.
    let (id, device) = unsafe { (*context, IOHIDDeviceGetService(device)) };
    DispatchQueue::main()
        .exec_async(move || system_event(SystemEvent::PhysicalRemoved { id, device }));
}

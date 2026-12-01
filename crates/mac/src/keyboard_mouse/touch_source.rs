// Ported from Vorssaint Utils 89d2626 (GPL-3.0-or-later), Copyright (C) 2026 Vorssaint:
// Sources/Vorssaint/Services/MiddleClick/MiddleClickService.swift
// The MultitouchSupport frame reader.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::NonNull;
use std::slice;

use islandcast_core::keyboard_mouse::middle_click::{
    FrameRelay, MAX_TOUCHES, RECORD_STRIDE, Sink, is_sane, read_points,
};
use objc2_core_foundation::{CFArray, CFRetained};

type Device = *mut c_void;
type FrameCallback = unsafe extern "C" fn(Device, *mut c_void, i32, f64, i32) -> i32;
type CreateList = unsafe extern "C" fn() -> Option<NonNull<CFArray>>;
type Register = unsafe extern "C" fn(Device, FrameCallback);
type StartDevice = unsafe extern "C" fn(Device, i32);
type StopDevice = unsafe extern "C" fn(Device);

const RTLD_LAZY: c_int = 1;
const PATH: &CStr =
    c"/System/Library/PrivateFrameworks/MultitouchSupport.framework/MultitouchSupport";

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

// The C callback has no context argument, so its one sink lives behind a static lock.
static RELAY: FrameRelay = FrameRelay::new();

/// Where the middle-click engine gets its trackpad frames from.
pub(super) trait TouchSource: Send {
    /// Reads the device list and starts every device; false when there is none.
    fn start(&mut self, sink: Sink) -> bool;
    fn stop(&mut self);
}

/// The system's multitouch devices, read through symbols looked up at run time.
pub(super) struct MultitouchSource {
    handle: NonNull<c_void>,
    create_list: CreateList,
    register: Register,
    unregister: Register,
    start_device: StartDevice,
    stop_device: StopDevice,
    devices: Option<CFRetained<CFArray>>,
}

// SAFETY: the handle and the device list are only used by the one owner of this value, and
// the middle-click module keeps it behind its lock on the main queue.
unsafe impl Send for MultitouchSource {}

impl MultitouchSource {
    /// `None` when the framework or one of its five symbols is missing.
    pub(super) fn new() -> Option<Self> {
        // SAFETY: the path is NUL-terminated; a null handle is handled.
        let handle = NonNull::new(unsafe { dlopen(PATH.as_ptr(), RTLD_LAZY) })?;
        let symbol = |name: &CStr| {
            // SAFETY: the handle is open and the name is NUL-terminated.
            NonNull::new(unsafe { dlsym(handle.as_ptr(), name.as_ptr()) })
        };
        let (Some(list), Some(register), Some(unregister), Some(start), Some(stop)) = (
            symbol(c"MTDeviceCreateList"),
            symbol(c"MTRegisterContactFrameCallback"),
            symbol(c"MTUnregisterContactFrameCallback"),
            symbol(c"MTDeviceStart"),
            symbol(c"MTDeviceStop"),
        ) else {
            // SAFETY: the handle came from `dlopen` and nothing was taken from it.
            unsafe { dlclose(handle.as_ptr()) };
            return None;
        };
        // SAFETY: each symbol is the C function of that name, with the signature the
        // framework has had since it first shipped.
        unsafe {
            Some(Self {
                handle,
                create_list: std::mem::transmute::<*mut c_void, CreateList>(list.as_ptr()),
                register: std::mem::transmute::<*mut c_void, Register>(register.as_ptr()),
                unregister: std::mem::transmute::<*mut c_void, Register>(unregister.as_ptr()),
                start_device: std::mem::transmute::<*mut c_void, StartDevice>(start.as_ptr()),
                stop_device: std::mem::transmute::<*mut c_void, StopDevice>(stop.as_ptr()),
                devices: None,
            })
        }
    }

    /// Whether the framework and its symbols can be loaded on this system.
    pub(super) fn is_available() -> bool {
        Self::new().is_some()
    }
}

fn each_device(list: &CFArray, mut body: impl FnMut(Device)) {
    for index in 0..list.count() {
        // SAFETY: the index is within the array's count.
        let device = unsafe { list.value_at_index(index) };
        if !device.is_null() {
            body(device.cast_mut());
        }
    }
}

impl TouchSource for MultitouchSource {
    fn start(&mut self, sink: Sink) -> bool {
        self.stop();
        // SAFETY: the function takes nothing and returns an array the caller owns, or null.
        let Some(list) = (unsafe { (self.create_list)() }) else {
            return false;
        };
        // SAFETY: a Create function hands over one retain.
        let list = unsafe { CFRetained::from_raw(list) };
        if list.count() <= 0 {
            return false;
        }
        RELAY.open(sink);
        each_device(&list, |device| {
            // SAFETY: the device comes from the list, which is kept until `stop`.
            unsafe {
                (self.register)(device, callback);
                (self.start_device)(device, 0);
            }
        });
        self.devices = Some(list);
        true
    }

    fn stop(&mut self) {
        let Some(list) = self.devices.take() else {
            return;
        };
        each_device(&list, |device| {
            // SAFETY: the device was started and registered by `start` and is still retained.
            unsafe {
                (self.stop_device)(device);
                (self.unregister)(device, callback);
            }
        });
        RELAY.close();
    }
}

impl Drop for MultitouchSource {
    fn drop(&mut self) {
        self.stop();
        // SAFETY: the handle came from `dlopen`, and no device calls back once stopped.
        unsafe { dlclose(self.handle.as_ptr()) };
    }
}

unsafe extern "C" fn callback(
    device: Device,
    touches: *mut c_void,
    count: i32,
    timestamp: f64,
    _frame: i32,
) -> i32 {
    let Ok(count) = usize::try_from(count) else {
        return 0;
    };
    if device.is_null() || (count != 0 && touches.is_null()) || count > MAX_TOUCHES {
        return 0;
    }
    let Some(session) = RELAY.session() else {
        return 0;
    };
    let records = if count == 0 {
        &[]
    } else {
        // SAFETY: the framework passes `count` contact records of `RECORD_STRIDE` bytes each,
        // valid until this callback returns.
        unsafe { slice::from_raw_parts(touches.cast::<u8>(), count * RECORD_STRIDE) }
    };
    let points = read_points(records);
    if is_sane(&points) {
        RELAY.deliver(session, device.addr(), &points, timestamp);
    }
    0
}

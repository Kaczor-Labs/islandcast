//! Paired Bluetooth accessories through IOBluetooth, loaded at run time: their battery levels,
//! the headphones' noise control mode, and a call when one connects or disconnects. Nothing
//! here polls; levels are read when an accessory connects and whenever the app asks.

mod runtime;

pub use runtime::Runtime;

use std::cell::RefCell;
use std::ffi::c_void;
use std::process::Command;
use std::rc::Rc;
use std::sync::OnceLock;

use islandcast_core::bluetooth::{
    self, Accessory, Levels, NoiseControl, Refusal, Switch, registry,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, MessageReceiver, NSObject, NSObjectProtocol, Sel};
use objc2::{AnyThread, define_class, msg_send, sel};
use objc2_foundation::{NSArray, NSString};

thread_local! {
    static CHANGED: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    static WATCH: RefCell<Option<(Retained<Observer>, Retained<AnyObject>)>> =
        const { RefCell::new(None) };
    /// The disconnect registration of each connected device, held until it fires.
    static DISCONNECTS: RefCell<Vec<Retained<AnyObject>>> = const { RefCell::new(Vec::new()) };
}

/// The single scalar type an encoding names, past any leading qualifiers; `None` for anything
/// else, such as a pointer.
fn scalar(encoding: &[u8]) -> Option<u8> {
    let start = encoding
        .iter()
        .position(|byte| !b"rnNoORV".contains(byte))?;
    match encoding[start..] {
        [kind] => Some(kind),
        _ => None,
    }
}

/// The device class, once IOBluetooth is loaded; the framework stays loaded for the app's life.
fn device_class() -> Option<&'static AnyClass> {
    static LOADED: OnceLock<bool> = OnceLock::new();
    let loaded = *LOADED.get_or_init(|| {
        // SAFETY: the path is a NUL-terminated static string; the handle is kept open on purpose.
        let handle: *mut c_void = unsafe {
            libc::dlopen(
                c"/System/Library/Frameworks/IOBluetooth.framework/IOBluetooth".as_ptr(),
                libc::RTLD_NOW,
            )
        };
        !handle.is_null()
    });
    loaded
        .then(|| AnyClass::get(c"IOBluetoothDevice"))
        .flatten()
}

/// A non-negative integer the device answers `selector` with, read as the type its method
/// declares; `None` when it has no such method or answers below zero.
fn integer(device: &AnyObject, selector: Sel) -> Option<u64> {
    let method = device.class().instance_method(selector)?;
    let kind = scalar(method.return_type().to_bytes())?;
    // SAFETY: the selector takes no argument, and each arm reads the type its encoding names.
    unsafe {
        match kind {
            b'B' => Some(u64::from(
                device.send_message::<_, Bool>(selector, ()).as_bool(),
            )),
            b'C' => Some(u64::from(device.send_message::<_, u8>(selector, ()))),
            b'c' => u64::try_from(device.send_message::<_, i8>(selector, ())).ok(),
            b'S' => Some(u64::from(device.send_message::<_, u16>(selector, ()))),
            b's' => u64::try_from(device.send_message::<_, i16>(selector, ())).ok(),
            b'I' => Some(u64::from(device.send_message::<_, u32>(selector, ()))),
            b'i' => u64::try_from(device.send_message::<_, i32>(selector, ())).ok(),
            b'Q' => Some(device.send_message::<_, u64>(selector, ())),
            b'q' => u64::try_from(device.send_message::<_, i64>(selector, ())).ok(),
            _ => None,
        }
    }
}

fn level(device: &AnyObject, selector: Sel) -> u8 {
    integer(device, selector).map_or(0, |level| u8::try_from(level).unwrap_or(0))
}

fn text(device: &AnyObject, selector: Sel) -> Option<String> {
    if !device.class().responds_to(selector) {
        return None;
    }
    // SAFETY: both selectors used here take no argument and return an autoreleased `NSString`
    // or nil, which is retained before the pool can drain.
    let value = unsafe { Retained::retain(device.send_message::<_, *mut NSString>(selector, ())) };
    value.map(|value| value.to_string())
}

fn paired_devices() -> Vec<Retained<AnyObject>> {
    let Some(class) = device_class() else {
        return Vec::new();
    };
    // SAFETY: `pairedDevices` takes no argument and returns an array of devices or nil.
    let devices: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![class, pairedDevices] };
    devices.map(|devices| devices.to_vec()).unwrap_or_default()
}

fn is_connected(device: &AnyObject) -> bool {
    integer(device, sel!(isConnected)).is_some_and(|connected| connected != 0)
}

/// Whether any paired accessory is connected, which is when [`hid_levels`] has anything to read.
pub fn any_connected() -> bool {
    paired_devices().iter().any(|device| is_connected(device))
}

/// The levels Bluetooth keyboards, mice and trackpads report, by address. It runs `ioreg`, so
/// call it off the main thread.
pub fn hid_levels() -> Vec<(String, u8)> {
    Command::new("/usr/sbin/ioreg")
        .args(["-r", "-l", "-c", "AppleDeviceManagementHIDEventService"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| registry::hid_batteries(&String::from_utf8_lossy(&output.stdout)))
        .unwrap_or_default()
}

/// Every paired accessory with an address, its battery levels read now. An accessory that
/// reports no level of its own takes the one [`hid_levels`] found for its address.
pub fn accessories(hid: &[(String, u8)]) -> Vec<Accessory> {
    paired_devices()
        .iter()
        .filter_map(|device| {
            let id = bluetooth::address(&text(device, sel!(addressString))?)?;
            let mut levels = Levels::from_reported(
                level(device, sel!(batteryPercentSingle)),
                level(device, sel!(batteryPercentLeft)),
                level(device, sel!(batteryPercentRight)),
                level(device, sel!(batteryPercentCase)),
            );
            if levels.lowest().is_none() {
                levels.single = hid
                    .iter()
                    .find(|(address, _)| *address == id)
                    .map(|(_, level)| *level);
            }
            Some(Accessory {
                name: text(device, sel!(nameOrAddress)).unwrap_or_else(|| id.clone()),
                id,
                connected: is_connected(device),
                levels,
            })
        })
        .collect()
}

/// The first connected headphones with noise control, and the mode they are in.
fn headphones() -> Option<(Retained<AnyObject>, NoiseControl)> {
    paired_devices().into_iter().find_map(|device| {
        if !is_connected(&device) {
            return None;
        }
        let code = integer(&device, sel!(listeningMode))?;
        let mode = NoiseControl::from_code(u32::try_from(code).ok()?)?;
        Some((device, mode))
    })
}

/// The mode the connected headphones are in, if any have noise control.
pub fn noise_control() -> Option<NoiseControl> {
    headphones().map(|(_, mode)| mode)
}

/// Switches the connected headphones to `mode`.
///
/// # Errors
///
/// Fails when no connected headphones have noise control, or they cannot take `mode`.
pub fn set_noise_control(mode: NoiseControl) -> Result<Switch, Refusal> {
    let (device, current) = headphones().unzip();
    let switch = bluetooth::noise::switch(current, &NoiseControl::ALL, mode)?;
    let (Switch::Set(mode), Some(device)) = (switch, device) else {
        return Ok(switch);
    };
    let selector = sel!(setListeningMode:);
    let unsupported = Refusal::Unsupported(mode);
    let method = device
        .class()
        .instance_method(selector)
        .ok_or(unsupported)?;
    let kind = method
        .argument_type(2)
        .and_then(|kind| scalar(kind.to_bytes()));
    let answers = scalar(method.return_type().to_bytes());
    let code = u8::try_from(mode.code()).map_err(|_| unsupported)?;
    match answers {
        Some(b'v') => send::<()>(&device, selector, kind, code).ok_or(unsupported)?,
        Some(b'B') => {
            let taken = send::<Bool>(&device, selector, kind, code).ok_or(unsupported)?;
            if !taken.as_bool() {
                return Err(unsupported);
            }
        }
        Some(b'c') => {
            if send::<i8>(&device, selector, kind, code).ok_or(unsupported)? == 0 {
                return Err(unsupported);
            }
        }
        _ => return Err(unsupported),
    }
    Ok(switch)
}

/// Sends the setter `code` as the integer type `kind` names, reading back an `R`; `None` for a
/// type it does not take.
fn send<R: objc2::encode::EncodeReturn>(
    device: &AnyObject,
    selector: Sel,
    kind: Option<u8>,
    code: u8,
) -> Option<R> {
    // SAFETY: the setter takes one integer; each arm passes the type its encoding names, and the
    // caller picked `R` from the method's return encoding.
    unsafe {
        Some(match kind {
            Some(b'C') => device.send_message(selector, (code,)),
            Some(b'c') => device.send_message(selector, (code.cast_signed(),)),
            Some(b'I') => device.send_message(selector, (u32::from(code),)),
            Some(b'i') => device.send_message(selector, (i32::from(code),)),
            Some(b'Q') => device.send_message(selector, (u64::from(code),)),
            Some(b'q') => device.send_message(selector, (i64::from(code),)),
            _ => return None,
        })
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and the observer has no state.
    #[unsafe(super(NSObject))]
    struct Observer;

    impl Observer {
        #[unsafe(method(connected:device:))]
        fn connected(&self, _note: Option<&AnyObject>, device: Option<&AnyObject>) {
            if let Some(device) = device {
                // SAFETY: the observer lives as long as the app and answers this selector.
                let registration: Option<Retained<AnyObject>> = unsafe {
                    msg_send![
                        device,
                        registerForDisconnectNotification: self,
                        selector: sel!(disconnected:device:)
                    ]
                };
                DISCONNECTS.with_borrow_mut(|held| held.extend(registration));
            }
            changed();
        }

        #[unsafe(method(disconnected:device:))]
        fn disconnected(&self, note: Option<&AnyObject>, _device: Option<&AnyObject>) {
            if let Some(note) = note {
                // SAFETY: `unregister` takes no argument; a fired registration is not needed again.
                let _: () = unsafe { msg_send![note, unregister] };
                DISCONNECTS.with_borrow_mut(|held| {
                    held.retain(|registration| !std::ptr::eq(&**registration, note));
                });
            }
            changed();
        }
    }

    unsafe impl NSObjectProtocol for Observer {}
);

fn changed() {
    if let Some(callback) = CHANGED.with_borrow(Clone::clone) {
        callback();
    }
}

/// Calls `callback` on the main thread whenever an accessory connects or disconnects, for as
/// long as the app runs. IOBluetooth also reports the accessories already connected.
pub fn on_accessories_changed(callback: impl Fn() + 'static) {
    crate::main_thread();
    CHANGED.set(Some(Rc::new(callback)));
    let Some(class) = device_class() else {
        return;
    };
    if WATCH.with_borrow(Option::is_some) {
        return;
    }
    // SAFETY: NSObject's init initialises this stateless observer.
    let observer: Retained<Observer> = unsafe { msg_send![Observer::alloc(), init] };
    // SAFETY: the observer answers the selector; the registration is kept below for the app's
    // life, so IOBluetooth never calls a released observer.
    let registration: Option<Retained<AnyObject>> = unsafe {
        msg_send![
            class,
            registerForConnectNotifications: &*observer,
            selector: sel!(connected:device:)
        ]
    };
    if let Some(registration) = registration {
        WATCH.set(Some((observer, registration)));
    }
}

fn stop_accessories_changed() {
    CHANGED.set(None);
    if let Some((observer, registration)) = WATCH.with_borrow_mut(Option::take) {
        // SAFETY: IOBluetooth returned this registration and the observer is still live.
        let _: () = unsafe { msg_send![&*registration, unregister] };
        let registrations = DISCONNECTS.with_borrow_mut(std::mem::take);
        for registration in registrations {
            // SAFETY: Each object is a live IOBluetooth disconnect registration.
            let _: () = unsafe { msg_send![&*registration, unregister] };
        }
        drop(observer);
    }
}

#[cfg(test)]
mod tests {
    use super::scalar;

    #[test]
    fn only_a_single_scalar_type_reads_past_its_qualifiers() {
        assert_eq!(scalar(b"C"), Some(b'C'));
        assert_eq!(scalar(b"rnQ"), Some(b'Q'));
        assert_eq!(scalar(b"^i"), None);
        assert_eq!(scalar(b"r^c"), None);
        assert_eq!(scalar(b"{CGPoint=dd}"), None);
        assert_eq!(scalar(b""), None);
    }
}

// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/Service/AXWindowAccess.swift @ 247092d7a44cec4ea52eb8e320b9cc183116409a
// Tinycast/Features/WindowManagement/Service/WindowMover.swift @ 9d19a6e507efb49ab1796a47711ecf0f8acae6dc
// Tinycast/Platform/Permissions.swift @ 9e9be9887b62225133a9738c8cbafd06e7b825de

use std::ptr::{self, NonNull};

use islandcast_core::Rect;
use islandcast_core::window_management::ExitFullscreen;
use objc2_app_kit::NSWorkspace;
use objc2_application_services::{
    AXError, AXIsProcessTrustedWithOptions, AXUIElement, AXValue, AXValueType,
    kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFRetained, CFString, CFType, kCFBooleanFalse, kCFBooleanTrue,
};
use objc2_foundation::{NSPoint, NSSize};

const NORMAL_TIMEOUT: f32 = 1.0;
const TRANSITION_TIMEOUT: f32 = 0.5;
const POSITION: &str = "AXPosition";
const SIZE: &str = "AXSize";
const FULLSCREEN: &str = "AXFullScreen";
const ENHANCED_UI: &str = "AXEnhancedUserInterface";

#[derive(Debug)]
pub(super) struct ExternalWindow {
    app: CFRetained<AXUIElement>,
    element: CFRetained<AXUIElement>,
}

impl PartialEq for ExternalWindow {
    fn eq(&self, other: &Self) -> bool {
        *self.element == *other.element
    }
}

pub(super) fn request_accessibility() -> bool {
    // SAFETY: These are immutable process-lifetime constants from Core Foundation and AX.
    let (key, value) = unsafe { (kAXTrustedCheckOptionPrompt, kCFBooleanTrue) };
    let Some(value) = value else {
        return false;
    };
    let options = CFDictionary::from_slices(&[key], &[value]);
    // SAFETY: The dictionary contains the documented CFString/CFBoolean option pair.
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) }
}

impl ExternalWindow {
    pub(super) fn focused(pid: i32) -> Option<Self> {
        // SAFETY: AX accepts a PID value and returns an owned application-level object.
        let app = unsafe { AXUIElement::new_application(pid) };
        set_timeout(&app, NORMAL_TIMEOUT);
        let element = ["AXFocusedWindow", "AXMainWindow"]
            .into_iter()
            .filter_map(|name| attribute(&app, name)?.downcast::<AXUIElement>().ok())
            .find(|window| eligible(window))
            .or_else(|| {
                let windows = attribute(&app, "AXWindows")?.downcast::<CFArray>().ok()?;
                // SAFETY: The AXWindows attribute is a retained array of CFType objects.
                let windows = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(windows) };
                windows
                    .into_iter()
                    .filter_map(|window| window.downcast::<AXUIElement>().ok())
                    .find(|window| eligible(window))
            })?;
        Some(Self { app, element })
    }

    pub(super) fn frame(&self) -> Option<Rect> {
        frame(&self.element)
    }

    pub(super) fn can_move(&self) -> bool {
        settable(&self.element, POSITION)
    }

    pub(super) fn can_resize(&self) -> bool {
        settable(&self.element, SIZE)
    }

    pub(super) fn fullscreen(&self) -> Option<bool> {
        attribute(&self.element, FULLSCREEN).map(|value| {
            value
                .downcast_ref::<CFBoolean>()
                .is_some_and(CFBoolean::value)
        })
    }

    pub(super) fn fullscreen_during_transition(&self) -> Option<bool> {
        set_timeout(&self.element, TRANSITION_TIMEOUT);
        let state = self.fullscreen();
        set_timeout(&self.element, NORMAL_TIMEOUT);
        state
    }

    pub(super) fn request_fullscreen(&self, wanted: bool) -> ExitFullscreen {
        if settable(&self.element, FULLSCREEN) {
            return if write_bool(&self.element, FULLSCREEN, wanted) {
                ExitFullscreen::Accepted
            } else {
                ExitFullscreen::Unconfirmed
            };
        }
        let Some(button) = attribute(&self.element, "AXFullScreenButton")
            .and_then(|value| value.downcast::<AXUIElement>().ok())
        else {
            return ExitFullscreen::Unavailable;
        };
        set_timeout(&button, NORMAL_TIMEOUT);
        // SAFETY: The button and action name are valid AX and CF objects.
        if unsafe { button.perform_action(&CFString::from_str("AXPress")) } == AXError::Success {
            ExitFullscreen::Accepted
        } else {
            ExitFullscreen::Unavailable
        }
    }

    pub(super) fn suppress_enhanced_ui(&self) -> Option<EnhancedUiGuard> {
        if NSWorkspace::sharedWorkspace().isVoiceOverEnabled()
            || bool_attribute(&self.app, ENHANCED_UI) != Some(true)
        {
            return None;
        }
        // Keep the guard even on an ambiguous timeout. The remote write may have succeeded.
        write_bool(&self.app, ENHANCED_UI, false);
        Some(EnhancedUiGuard(self.app.clone()))
    }

    pub(super) fn set_position(&self, x: f64, y: f64) -> bool {
        let point = NSPoint::new(x, y);
        // SAFETY: AXValue copies an initialized CGPoint from the live pointer.
        unsafe { AXValue::new(AXValueType::CGPoint, NonNull::from(&point).cast()) }
            .is_some_and(|value| write(&self.element, POSITION, &value))
    }

    pub(super) fn set_size(&self, width: f64, height: f64) {
        let size = NSSize::new(width, height);
        // SAFETY: AXValue copies an initialized CGSize from the live pointer.
        if let Some(value) =
            unsafe { AXValue::new(AXValueType::CGSize, NonNull::from(&size).cast()) }
        {
            write(&self.element, SIZE, &value);
        }
    }
}

#[derive(Debug)]
pub(super) struct EnhancedUiGuard(CFRetained<AXUIElement>);

impl Drop for EnhancedUiGuard {
    fn drop(&mut self) {
        write_bool(&self.0, ENHANCED_UI, true);
    }
}

fn set_timeout(element: &AXUIElement, seconds: f32) {
    // SAFETY: The element is live and the timeout is a finite positive interval.
    unsafe { element.set_messaging_timeout(seconds) };
}

fn attribute(element: &AXUIElement, name: &str) -> Option<CFRetained<CFType>> {
    let mut value = ptr::null();
    // SAFETY: The attribute name is retained for the call and the out parameter is writable.
    let status = unsafe {
        element.copy_attribute_value(&CFString::from_str(name), NonNull::from(&mut value))
    };
    if status != AXError::Success {
        return None;
    }
    let value = NonNull::new(value.cast_mut())?;
    // SAFETY: On success, the AX Copy function returns a retained object.
    Some(unsafe { CFRetained::from_raw(value) })
}

fn bool_attribute(element: &AXUIElement, name: &str) -> Option<bool> {
    Some(
        attribute(element, name)?
            .downcast_ref::<CFBoolean>()?
            .value(),
    )
}

fn write_bool(element: &AXUIElement, name: &str, value: bool) -> bool {
    // SAFETY: These are immutable process-lifetime constants from Core Foundation.
    let value = unsafe {
        if value {
            kCFBooleanTrue
        } else {
            kCFBooleanFalse
        }
    };
    value.is_some_and(|value| write(element, name, value))
}

fn settable(element: &AXUIElement, name: &str) -> bool {
    let mut settable = 0;
    // SAFETY: The name is live and settable points to a writable Boolean.
    let status = unsafe {
        element.is_attribute_settable(&CFString::from_str(name), NonNull::from(&mut settable))
    };
    status == AXError::Success && settable != 0
}

fn write(element: &AXUIElement, name: &str, value: &CFType) -> bool {
    // SAFETY: The element, attribute and value are live CF objects.
    unsafe { element.set_attribute_value(&CFString::from_str(name), value) == AXError::Success }
}

fn eligible(element: &AXUIElement) -> bool {
    // A window does not inherit its application's timeout, so set it before the first request.
    set_timeout(element, NORMAL_TIMEOUT);
    let role = attribute(element, "AXRole");
    role.as_deref()
        .and_then(CFType::downcast_ref::<CFString>)
        .is_some_and(|role| *role == *CFString::from_str("AXWindow"))
        && bool_attribute(element, "AXMinimized") != Some(true)
        && frame(element).is_some()
}

fn frame(element: &AXUIElement) -> Option<Rect> {
    let position = attribute(element, POSITION)?.downcast::<AXValue>().ok()?;
    let size = attribute(element, SIZE)?.downcast::<AXValue>().ok()?;
    let mut point = NSPoint::new(0.0, 0.0);
    let mut dimensions = NSSize::new(0.0, 0.0);
    // SAFETY: Each output points to a writable native structure of the specified AXValueType.
    let read = unsafe {
        position.value(AXValueType::CGPoint, NonNull::from(&mut point).cast())
            && size.value(AXValueType::CGSize, NonNull::from(&mut dimensions).cast())
    };
    read.then_some(Rect {
        x: point.x,
        y: point.y,
        width: dimensions.width,
        height: dimensions.height,
    })
}

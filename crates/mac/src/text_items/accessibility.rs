// Ported from Tinycast, Tinycast/Features/TextInjection/Service/TextInjector.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::ops::Range;
use std::ptr::{self, NonNull};

use islandcast_core::text_items::snippets::{DeliveryError, Editor, Field, Replacement};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication, NSWorkspace};
use objc2_application_services::{
    AXError, AXIsProcessTrusted, AXIsProcessTrustedWithOptions, AXTextMarkerRange, AXUIElement,
    AXValue, AXValueType, kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFRange, CFRetained, CFString, CFType};

const FOCUSED: &str = "AXFocusedUIElement";
const VALUE: &str = "AXValue";
const SELECTION: &str = "AXSelectedText";
const RANGE: &str = "AXSelectedTextRange";

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
}

/// Check the grant without showing the system consent prompt.
pub fn accessibility_granted() -> bool {
    // SAFETY: this status query has no arguments.
    unsafe { AXIsProcessTrusted() }
}

/// Ask macOS for Accessibility access after the user explicitly requests it.
pub fn request_accessibility() -> bool {
    // SAFETY: this is the framework's constant key for a CFBoolean option.
    let key = unsafe { kAXTrustedCheckOptionPrompt };
    let options = CFDictionary::from_slices(&[key], &[CFBoolean::new(true)]);
    // SAFETY: the dictionary contains the expected prompt key and Boolean.
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) }
}

pub(super) fn secure_input() -> bool {
    // SAFETY: this status query has no arguments.
    unsafe { IsSecureEventInputEnabled() != 0 }
}

pub(super) fn frontmost_pid() -> Option<i32> {
    Some(
        NSWorkspace::sharedWorkspace()
            .frontmostApplication()?
            .processIdentifier(),
    )
}

/// The focused Accessibility element captured for an external process on the main thread.
#[derive(Clone, Debug)]
pub struct TextTarget {
    application: Retained<NSRunningApplication>,
    element: Option<CFRetained<AXUIElement>>,
    _main_thread: MainThreadMarker,
}

impl TextTarget {
    /// Capture the current external target before the launcher takes focus.
    pub fn frontmost() -> Result<Self, DeliveryError> {
        Self::for_process(frontmost_pid().ok_or(DeliveryError::MissingTarget)?)
    }

    /// Capture the intended process's current focused element.
    pub fn for_process(pid: i32) -> Result<Self, DeliveryError> {
        let main_thread = MainThreadMarker::new().ok_or(DeliveryError::MissingTarget)?;
        if u32::try_from(pid).ok() == Some(std::process::id()) || secure_input() {
            return Err(DeliveryError::MissingTarget);
        }
        if !accessibility_granted() {
            return Err(DeliveryError::Accessibility);
        }
        let application = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
            .filter(|app| !app.isTerminated())
            .ok_or(DeliveryError::MissingTarget)?;
        let element = focused(pid);
        if element.as_deref().is_some_and(secure_field) {
            return Err(DeliveryError::MissingTarget);
        }
        Ok(Self {
            application,
            element,
            _main_thread: main_thread,
        })
    }

    /// Ask the captured process to activate; wait for its activation before delivering.
    pub fn activate(&self) -> Result<(), DeliveryError> {
        if self.application.isTerminated() || secure_input() {
            return Err(DeliveryError::MissingTarget);
        }
        if frontmost_pid() == Some(self.application.processIdentifier())
            || self
                .application
                .activateWithOptions(NSApplicationActivationOptions::empty())
        {
            Ok(())
        } else {
            Err(DeliveryError::MissingTarget)
        }
    }

    /// Checks that the captured process and its target still have focus.
    pub fn still_focused(&self) -> bool {
        self.check_frontmost().is_ok()
    }

    /// Read selection only from the same surviving element, even while the launcher is frontmost.
    pub fn selection(&self) -> Result<Option<String>, DeliveryError> {
        self.check_target()?;
        let Some(element) = self.element.as_deref() else {
            return Ok(None);
        };
        let text = text_attribute(element, SELECTION).filter(|text| !text.is_empty());
        if text.is_some() {
            return Ok(text);
        }
        // Some editors expose a readable range and value but omit the selected-text attribute.
        let selection = read_range(element).filter(|range| !range.is_empty());
        let Some(selection) = selection else {
            return Ok(None);
        };
        let Some(text) = text_attribute(element, VALUE) else {
            return Ok(None);
        };
        let text: Vec<_> = text.encode_utf16().collect();
        self.check_target()?;
        Ok(text
            .get(selection)
            .and_then(|units| String::from_utf16(units).ok()))
    }

    pub(super) fn check_target(&self) -> Result<(), DeliveryError> {
        if !accessibility_granted() {
            return Err(DeliveryError::Accessibility);
        }
        if self.application.isTerminated() || secure_input() {
            return Err(DeliveryError::MissingTarget);
        }
        let current = focused(self.pid());
        if self.element.is_some() && self.element != current {
            return Err(DeliveryError::Changed);
        }
        if current.as_deref().is_some_and(secure_field) {
            return Err(DeliveryError::MissingTarget);
        }
        Ok(())
    }

    pub(super) fn pid(&self) -> i32 {
        self.application.processIdentifier()
    }

    pub(super) fn check_frontmost(&self) -> Result<(), DeliveryError> {
        if frontmost_pid() != Some(self.application.processIdentifier()) {
            return Err(DeliveryError::Changed);
        }
        self.check_target()
    }
}

impl Editor for TextTarget {
    fn read(&self) -> Result<Field, DeliveryError> {
        self.check_frontmost()?;
        let element = self.element.as_deref().ok_or(DeliveryError::Refused)?;
        if uses_text_markers(element) {
            return Err(DeliveryError::Refused);
        }
        let text = text_attribute(element, VALUE).ok_or(DeliveryError::Refused)?;
        let selected = read_range(element).ok_or(DeliveryError::Refused)?;
        Ok(Field { text, selected })
    }

    fn replace(&self, replacement: &Replacement) -> Result<(), DeliveryError> {
        self.check_frontmost()?;
        let element = self.element.as_deref().ok_or(DeliveryError::Refused)?;
        if uses_text_markers(element) || !writable(element, SELECTION) || !writable(element, RANGE)
        {
            return Err(DeliveryError::Refused);
        }
        let shifting = replacement.before.selected != replacement.range;
        let inserted = CFString::from_str(&replacement.inserted);
        if self.read()? != replacement.before {
            return Err(DeliveryError::Changed);
        }
        if shifting && !set_range(element, &replacement.range) {
            return Err(DeliveryError::Refused);
        }
        let selected = self.read()?;
        if selected.text != replacement.before.text || selected.selected != replacement.range {
            return Err(DeliveryError::Changed);
        }

        self.check_frontmost()?;
        // SAFETY: AXSelectedText expects a CFString. This writes the entire replacement once.
        let wrote =
            unsafe { element.set_attribute_value(&CFString::from_str(SELECTION), &inserted) }
                == AXError::Success;
        let observed = self.read().map_err(|_| DeliveryError::Unverified)?;
        if !wrote || observed.text != replacement.after.text {
            if shifting && observed == selected {
                set_range(element, &replacement.before.selected);
            }
            return Err(
                if observed.text == replacement.before.text
                    && self.read().ok().as_ref() == Some(&replacement.before)
                {
                    DeliveryError::Refused
                } else {
                    DeliveryError::Unverified
                },
            );
        }
        if observed.selected != replacement.after.selected
            && !set_range(element, &replacement.after.selected)
        {
            return Err(DeliveryError::Unverified);
        }
        Ok(())
    }
}

fn uses_text_markers(element: &AXUIElement) -> bool {
    attribute(element, "AXSelectedTextMarkerRange")
        .is_some_and(|value| value.downcast::<AXTextMarkerRange>().is_ok())
}

fn focused(pid: i32) -> Option<CFRetained<AXUIElement>> {
    // SAFETY: this creates a reference for the supplied process ID.
    let application = unsafe { AXUIElement::new_application(pid) };
    attribute(&application, FOCUSED)?.downcast().ok()
}

fn secure_field(element: &AXUIElement) -> bool {
    attribute(element, "AXSubrole")
        .and_then(|value| value.downcast::<CFString>().ok())
        .is_some_and(|role| *role == *CFString::from_str("AXSecureTextField"))
}

fn attribute(element: &AXUIElement, name: &str) -> Option<CFRetained<CFType>> {
    let mut value = ptr::null();
    // SAFETY: the output is a valid pointer to a nullable CF reference.
    if unsafe { element.copy_attribute_value(&CFString::from_str(name), NonNull::from(&mut value)) }
        != AXError::Success
    {
        return None;
    }
    let value = NonNull::new(value.cast_mut())?;
    // SAFETY: the successful Copy call transferred one retain to this function.
    Some(unsafe { CFRetained::from_raw(value) })
}

fn text_attribute(element: &AXUIElement, name: &str) -> Option<String> {
    attribute(element, name)?
        .downcast::<CFString>()
        .ok()
        .map(|value| value.to_string())
}

fn writable(element: &AXUIElement, name: &str) -> bool {
    let mut settable = 0;
    // SAFETY: settable points to a live Boolean output.
    let status = unsafe {
        element.is_attribute_settable(&CFString::from_str(name), NonNull::from(&mut settable))
    };
    status == AXError::Success && settable != 0
}

fn read_range(element: &AXUIElement) -> Option<Range<usize>> {
    let value = attribute(element, RANGE)?.downcast::<AXValue>().ok()?;
    let mut range = CFRange::new(0, 0);
    // SAFETY: the destination has the layout and size expected for CFRange.
    if !unsafe { value.value(AXValueType::CFRange, NonNull::from(&mut range).cast()) } {
        return None;
    }
    let start = usize::try_from(range.location).ok()?;
    let end = start.checked_add(usize::try_from(range.length).ok()?)?;
    Some(start..end)
}

fn set_range(element: &AXUIElement, range: &Range<usize>) -> bool {
    let Some(value) = make_range(range) else {
        return false;
    };
    // SAFETY: the setter expects the AXValue containing the range made below.
    unsafe { element.set_attribute_value(&CFString::from_str(RANGE), &value) == AXError::Success }
}

fn make_range(range: &Range<usize>) -> Option<CFRetained<AXValue>> {
    let location = isize::try_from(range.start).ok()?;
    let length = isize::try_from(range.end.checked_sub(range.start)?).ok()?;
    let range = CFRange::new(location, length);
    // SAFETY: AXValue copies a CFRange from a pointer valid for the duration of this call.
    unsafe { AXValue::new(AXValueType::CFRange, NonNull::from(&range).cast()) }
}

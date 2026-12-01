use std::collections::{HashSet, VecDeque};
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use islandcast_core::clipboard::{CopyPathError, FinderFocus, NativePaste, Window};
use objc2_application_services::{
    AXError, AXIsProcessTrusted, AXIsProcessTrustedWithOptions, AXUIElement,
    kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType, CFURL,
};
use objc2_foundation::NSURL;

const FOCUS_TIMEOUT: f32 = 0.25;
const MAX_TREE: usize = 2_000;

type Element = CFRetained<AXUIElement>;

/// Queries the Accessibility grant without showing a prompt.
pub fn accessibility_granted() -> bool {
    // SAFETY: this function only reads the process's grant.
    unsafe { AXIsProcessTrusted() }
}

/// Asks macOS to show its Accessibility grant prompt if the grant is missing.
pub fn request_accessibility() -> bool {
    // SAFETY: the single documented option accepts a CFBoolean.
    unsafe {
        let options =
            CFDictionary::from_slices(&[kAXTrustedCheckOptionPrompt], &[CFBoolean::new(true)]);
        AXIsProcessTrustedWithOptions(Some(options.as_opaque()))
    }
}

fn app(pid: i32) -> Element {
    // SAFETY: macOS returns an AX proxy for the PID, with validity verified by subsequent reads.
    unsafe { AXUIElement::new_application(pid) }
}

fn system() -> Element {
    // SAFETY: this API creates a retained proxy for the system accessibility root.
    unsafe { AXUIElement::new_system_wide() }
}

fn attribute(
    element: &AXUIElement,
    name: &str,
    timeout: f32,
) -> Result<Option<CFRetained<CFType>>, AXError> {
    let name = CFString::from_str(name);
    let mut value = std::ptr::null();
    // SAFETY: value is a writable slot for the +1 Copy result, and all calls are synchronous.
    let status = unsafe {
        element.set_messaging_timeout(timeout);
        element.copy_attribute_value(&name, NonNull::from(&mut value))
    };
    match status {
        AXError::Success => Ok(NonNull::new(value.cast_mut()).map(|value| {
            // SAFETY: on success the AX Copy call transfers one retain for every non-null result.
            unsafe { CFRetained::from_raw(value) }
        })),
        AXError::NoValue | AXError::AttributeUnsupported | AXError::NotImplemented => Ok(None),
        _ => Err(status),
    }
}

fn element(element: &AXUIElement, name: &str, timeout: f32) -> Result<Option<Element>, AXError> {
    Ok(attribute(element, name, timeout)?.and_then(|value| value.downcast().ok()))
}

fn string(element: &AXUIElement, name: &str, timeout: f32) -> Result<Option<String>, AXError> {
    Ok(attribute(element, name, timeout)?.and_then(|value| {
        value
            .downcast::<CFString>()
            .ok()
            .map(|value| value.to_string())
    }))
}

fn number(element: &AXUIElement, name: &str, timeout: f32) -> Result<Option<i64>, AXError> {
    Ok(
        attribute(element, name, timeout)?.and_then(|value| match value.downcast::<CFNumber>() {
            Ok(value) => value.as_i64(),
            Err(value) => value
                .downcast::<CFBoolean>()
                .ok()
                .map(|boolean| i64::from(boolean.as_bool())),
        }),
    )
}

fn array(
    element: &AXUIElement,
    name: &str,
    timeout: f32,
) -> Result<Option<CFRetained<CFArray<CFType>>>, AXError> {
    Ok(attribute(element, name, timeout)?
        .and_then(|value| value.downcast::<CFArray>().ok())
        .map(|array| {
            // SAFETY: the AX API returns an array of CF objects for the attributes used here.
            unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(array) }
        }))
}

fn children(element: &AXUIElement, timeout: f32) -> Result<impl Iterator<Item = Element>, AXError> {
    Ok(array(element, "AXChildren", timeout)?
        .into_iter()
        .flat_map(|array| array.to_vec())
        .filter_map(|value| value.downcast().ok()))
}

fn pid(element: &AXUIElement) -> Option<i32> {
    let mut pid = 0;
    // SAFETY: pid is a valid out parameter and element is retained for the call.
    let status = unsafe { element.pid(NonNull::from(&mut pid)) };
    (status == AXError::Success).then_some(pid)
}

fn press(element: &AXUIElement) -> AXError {
    // SAFETY: AXPress is an action name and the proxy stays alive for the call.
    unsafe { element.perform_action(&CFString::from_static_str("AXPress")) }
}

fn try_finder_focus(pid: i32) -> Option<FinderFocus> {
    let mut target = element(&app(pid), "AXFocusedUIElement", FOCUS_TIMEOUT).ok()??;
    let mut selected = false;
    for depth in 0..16 {
        let role = string(&target, "AXRole", FOCUS_TIMEOUT).ok()??;
        if depth == 0 && text_role(&role) {
            return Some(FinderFocus::Text);
        }
        if matches!(
            role.as_str(),
            "AXMenu" | "AXMenuItem" | "AXMenuBar" | "AXMenuBarItem" | "AXSheet"
        ) || matches!(
            string(&target, "AXSubrole", FOCUS_TIMEOUT).ok()?.as_deref(),
            Some("AXDialog" | "AXSystemDialog")
        ) {
            return Some(FinderFocus::Blocked);
        }
        selected |= ["AXSelectedRows", "AXSelectedChildren"].iter().any(|name| {
            array(&target, name, FOCUS_TIMEOUT)
                .ok()
                .flatten()
                .is_some_and(|array| !array.is_empty())
        });
        if role == "AXWindow" {
            break;
        }
        let Some(parent) = element(&target, "AXParent", FOCUS_TIMEOUT).ok()? else {
            break;
        };
        target = parent;
    }
    Some(if selected {
        FinderFocus::FileSelection
    } else {
        FinderFocus::FileList
    })
}

/// Rechecks Finder's file, text, menu or dialog focus for an intercepted command.
pub fn finder_focus(finder_pid: i32) -> FinderFocus {
    try_finder_focus(finder_pid).unwrap_or(FinderFocus::Blocked)
}

/// Returns whether Finder itself still holds a readable non-text focus for image paste.
pub fn finder_accepts_image(finder_pid: i32) -> bool {
    let Some(focus) = element(&system(), "AXFocusedUIElement", FOCUS_TIMEOUT)
        .ok()
        .flatten()
    else {
        return false;
    };
    pid(&focus) == Some(finder_pid)
        && string(&focus, "AXRole", FOCUS_TIMEOUT)
            .ok()
            .flatten()
            .is_some_and(|role| !text_role(&role))
}

fn text_role(role: &str) -> bool {
    matches!(
        role,
        "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSecureTextField"
    )
}

#[derive(Debug, Default)]
pub(super) struct MatchStyle {
    missing: HashSet<i32>,
}

impl MatchStyle {
    pub(super) fn press(&mut self, pid: i32, bundle: &str) -> NativePaste {
        if bundle == "com.apple.finder" || self.missing.contains(&pid) {
            return NativePaste::Unavailable;
        }
        let Ok(Some(menu)) = element(&app(pid), "AXMenuBar", FOCUS_TIMEOUT) else {
            return NativePaste::Unavailable;
        };
        let mut stack = vec![(menu, 0)];
        let mut visited = 0;
        let mut disabled = false;
        while let Some((item, depth)) = stack.pop() {
            if visited >= 512 {
                break;
            }
            visited += 1;
            let result = match_style_item(&item);
            match result {
                Err(AXError::CannotComplete) => return NativePaste::Unavailable,
                Ok(Some(true)) => {
                    return match press(&item) {
                        AXError::Success => NativePaste::Pressed,
                        AXError::CannotComplete => NativePaste::TimedOut,
                        _ => NativePaste::Unavailable,
                    };
                }
                Ok(Some(false)) => disabled = true,
                _ => {}
            }
            if depth < 8 {
                match children(&item, FOCUS_TIMEOUT) {
                    Ok(items) => {
                        let items: Vec<_> = items.collect();
                        stack.extend(items.into_iter().rev().map(|item| (item, depth + 1)));
                    }
                    Err(AXError::CannotComplete) => return NativePaste::Unavailable,
                    _ => {}
                }
            }
        }
        if visited < 512 && !disabled {
            if self.missing.len() >= 64 {
                self.missing.clear();
            }
            self.missing.insert(pid);
        }
        NativePaste::Unavailable
    }
}

fn match_style_item(item: &AXUIElement) -> Result<Option<bool>, AXError> {
    let key = string(item, "AXMenuItemCmdChar", FOCUS_TIMEOUT)?;
    let modifiers = number(item, "AXMenuItemCmdModifiers", FOCUS_TIMEOUT)?;
    if key.is_some_and(|key| key.eq_ignore_ascii_case("v")) && modifiers == Some(3) {
        Ok(Some(number(item, "AXEnabled", FOCUS_TIMEOUT)? != Some(0)))
    } else {
        Ok(None)
    }
}

fn read_error(error: AXError) -> CopyPathError {
    if error == AXError::APIDisabled {
        CopyPathError::Accessibility
    } else {
        CopyPathError::Unavailable
    }
}

pub(super) fn document(pid: i32, window: Window) -> Result<Option<String>, CopyPathError> {
    require_accessibility()?;
    let key = match window {
        Window::Focused => "AXFocusedWindow",
        Window::Main => "AXMainWindow",
    };
    let Some(window) = element(&app(pid), key, 1.).map_err(read_error)? else {
        return Ok(None);
    };
    string(&window, "AXDocument", 1.).map_err(read_error)
}

fn require_accessibility() -> Result<(), CopyPathError> {
    if accessibility_granted() {
        Ok(())
    } else {
        Err(CopyPathError::Accessibility)
    }
}

pub(super) fn web_area(
    pid: i32,
    current: &impl Fn() -> bool,
) -> Result<Option<String>, CopyPathError> {
    require_accessibility()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let host = app(pid);
    // Gecko starts creating its accessibility tree when the client reads the application role.
    string(&host, "AXRole", 1.).map_err(read_error)?;
    let result = page_address(&host, deadline, current)?;
    if result.is_some()
        || !current()
        || deadline.saturating_duration_since(Instant::now()) <= Duration::from_millis(700)
    {
        return Ok(result);
    }
    std::thread::sleep(Duration::from_millis(500));
    page_address(&host, deadline, current)
}

fn page_address(
    host: &AXUIElement,
    deadline: Instant,
    current: &impl Fn() -> bool,
) -> Result<Option<String>, CopyPathError> {
    let run = || -> Result<Option<String>, AXError> {
        let mut focus = element(host, "AXFocusedUIElement", leash(deadline, current, 1.)?)?;
        for _ in 0..MAX_TREE {
            let Some(target) = focus else {
                break;
            };
            if let Some(address) = address(&target, deadline, current)? {
                return Ok(Some(address));
            }
            focus = element(&target, "AXParent", leash(deadline, current, 1.)?)?;
        }
        let mut queue: VecDeque<_> =
            element(host, "AXFocusedWindow", leash(deadline, current, 1.)?)?
                .into_iter()
                .collect();
        for _ in 0..MAX_TREE {
            let Some(target) = queue.pop_front() else {
                break;
            };
            if let Some(address) = address(&target, deadline, current)? {
                return Ok(Some(address));
            }
            queue.extend(children(&target, leash(deadline, current, 1.)?)?);
        }
        Ok(None)
    };
    budgeted(run(), deadline)
}

fn address(
    target: &AXUIElement,
    deadline: Instant,
    current: &impl Fn() -> bool,
) -> Result<Option<String>, AXError> {
    if string(target, "AXRole", leash(deadline, current, 1.)?)?.as_deref() != Some("AXWebArea") {
        return Ok(None);
    }
    let raw = attribute(target, "AXURL", leash(deadline, current, 1.)?)?;
    let Some(url) = raw.and_then(|value| value.downcast::<CFURL>().ok()) else {
        return Ok(None);
    };
    let url: &NSURL = url.as_ref();
    Ok(url
        .scheme()
        .filter(|scheme| matches!(scheme.to_string().as_str(), "http" | "https" | "file"))
        .and_then(|_| url.absoluteString())
        .map(|url| url.to_string()))
}

pub(super) fn selected_tabs(pid: i32, current: &impl Fn() -> bool) -> Result<usize, CopyPathError> {
    require_accessibility()?;
    let deadline = Instant::now() + Duration::from_secs(1);
    let read = || -> Result<usize, AXError> {
        let mut queue: VecDeque<_> =
            element(&app(pid), "AXFocusedWindow", leash(deadline, current, 1.)?)?
                .into_iter()
                .collect();
        let mut selected = 0;
        for _ in 0..MAX_TREE {
            let Some(target) = queue.pop_front() else {
                break;
            };
            let role = string(&target, "AXRole", leash(deadline, current, 1.)?)?;
            match role.as_deref() {
                Some("AXWebArea") => continue,
                Some("AXRadioButton")
                    if string(&target, "AXSubrole", leash(deadline, current, 1.)?)?.as_deref()
                        == Some("AXTabButton") =>
                {
                    selected += usize::from(
                        number(&target, "AXValue", leash(deadline, current, 1.)?)? == Some(1),
                    );
                }
                _ => queue.extend(children(&target, leash(deadline, current, 1.)?)?),
            }
        }
        Ok(selected)
    };
    budgeted(read(), deadline)
}

pub(super) fn press_copy_links(
    pid: i32,
    current: &impl Fn() -> bool,
) -> Result<bool, CopyPathError> {
    require_accessibility()?;
    let deadline = Instant::now() + Duration::from_secs(1);
    let read = || -> Result<bool, AXError> {
        let Some(bar) = element(&app(pid), "AXMenuBar", leash(deadline, current, 0.35)?)? else {
            return Ok(false);
        };
        let mut fallback = None;
        let mut preferred = None;
        for bar_item in children(&bar, leash(deadline, current, 0.35)?)?.take(24) {
            let Some(menu) = children(&bar_item, leash(deadline, current, 0.35)?)?.next() else {
                continue;
            };
            let mut last_save = false;
            for item in children(&menu, leash(deadline, current, 0.35)?)? {
                let is_submenu = children(&item, leash(deadline, current, 0.35)?)?
                    .next()
                    .is_some();
                if is_submenu {
                    if last_save {
                        preferred = Some(item);
                        break;
                    }
                    if string(&item, "AXTitle", leash(deadline, current, 0.35)?)?.as_deref()
                        == Some("Share")
                    {
                        fallback = Some(item.clone());
                    }
                }
                let timeout = leash(deadline, current, 0.35)?;
                last_save = string(&item, "AXMenuItemCmdChar", timeout)?
                    .is_some_and(|key| key.eq_ignore_ascii_case("s"))
                    && number(&item, "AXMenuItemCmdModifiers", timeout)? == Some(0);
            }
            if preferred.is_some() {
                break;
            }
        }
        let Some(share) = preferred.or(fallback) else {
            return Ok(false);
        };
        for attempt in 0..6 {
            if attempt != 0 {
                std::thread::sleep(Duration::from_millis(25));
            }
            let Some(menu) = children(&share, leash(deadline, current, 0.35)?)?.next() else {
                continue;
            };
            let timeout = leash(deadline, current, 0.35)?;
            let Some(item) = children(&menu, timeout)?.next() else {
                continue;
            };
            if number(&item, "AXEnabled", timeout)? != Some(0)
                && children(&item, timeout)?.next().is_none()
            {
                return match press(&item) {
                    AXError::Success => Ok(true),
                    AXError::APIDisabled => Err(AXError::APIDisabled),
                    _ => Ok(false),
                };
            }
        }
        Ok(false)
    };
    budgeted(read(), deadline)
}

fn leash(deadline: Instant, current: &impl Fn() -> bool, cap: f32) -> Result<f32, AXError> {
    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .as_secs_f32();
    if current() && remaining >= 0.001 {
        Ok(remaining.min(cap))
    } else {
        Err(AXError::CannotComplete)
    }
}

fn budgeted<T: Default>(value: Result<T, AXError>, deadline: Instant) -> Result<T, CopyPathError> {
    match value {
        Err(AXError::CannotComplete)
            if deadline.saturating_duration_since(Instant::now()) < Duration::from_millis(1) =>
        {
            Ok(T::default())
        }
        result => result.map_err(read_error),
    }
}

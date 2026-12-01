// Ported from Vorssaint Utils faada18d (GPL-3.0-or-later) for the Finder image save.
// Sources/Vorssaint/Services/Finder/FinderCutPaste.swift.
// Gecko Copy Links from Vorssaint Utils faada18 (GPL-3.0-or-later).
// Sources/Vorssaint/Services/QuickTools/PastePlainService.swift and Sources/Vorssaint/Services/CommandBar/CommandBarMenus.swift.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use islandcast_core::clipboard::{
    Board, Browser, CopyPathError, CopyPathReader, CopyPathTarget, Format, ImageSaveError,
    ImageSaveToken, MAX_FINDER_IMAGE_BYTES, Window, save_png,
};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{AnyThread, msg_send};
use objc2_app_kit::{NSPasteboard, NSWorkspace};
use objc2_foundation::{
    NSAppleEventDescriptor as Descriptor, NSAppleEventSendOptions, NSAppleScript, NSArray, NSDate,
    NSDateFormatter, NSDictionary, NSLocale, NSNumber, NSString, NSTimeZone, NSURL,
};

use super::board::file_url;
use super::{MacBoard, encode_finder_image, finder_accepts_image, front_finder};

const FINDER: &str = "com.apple.finder";

/// Returns the menu bar owner before the launcher takes focus.
pub fn copy_path_target() -> Option<CopyPathTarget> {
    let app = NSWorkspace::sharedWorkspace().menuBarOwningApplication()?;
    let pid = app.processIdentifier();
    if u32::try_from(pid).ok()? == std::process::id() {
        return None;
    }
    Some(CopyPathTarget {
        pid,
        bundle_id: app.bundleIdentifier().map(|value| value.to_string()),
    })
}

/// Native Copy Path reads for use on a worker with a request cancellation check.
#[derive(Debug)]
pub struct MacPathReader<F> {
    current: F,
}

impl<F: Fn() -> bool> MacPathReader<F> {
    /// Returns a worker adapter whose cancellation check becomes false when a new request replaces it.
    pub fn new(current: F) -> Self {
        Self { current }
    }

    fn values(
        &self,
        bundle: &str,
        path: &[Hop],
        from: Retained<Descriptor>,
    ) -> Result<Vec<Retained<Descriptor>>, CopyPathError> {
        if !(self.current)() {
            return Err(CopyPathError::Unavailable);
        }
        let object = object_specifier(from, path).ok_or(CopyPathError::Unavailable)?;
        let result = send(bundle, b"core", b"getd", &object, 5.);
        if !(self.current)() {
            return Err(CopyPathError::Unavailable);
        }
        match result {
            Ok(values) => Ok(values),
            Err(-1743 | -1744) if bundle == FINDER => Err(CopyPathError::FinderAutomation),
            Err(-1743 | -1744) => Err(CopyPathError::BrowserAutomation),
            Err(-1728 | -1719 | -1708) => Ok(Vec::new()),
            Err(_) => Err(CopyPathError::Unavailable),
        }
    }
}

fn finder_urls<E>(
    mut read: impl FnMut(&'static [u8; 4], Retained<Descriptor>) -> Result<Vec<Retained<Descriptor>>, E>,
) -> Result<Vec<String>, E> {
    let selection = read(b"sele", Descriptor::nullDescriptor())?;
    let mut paths = Vec::new();
    for item in selection {
        paths.extend(
            read(b"pURL", item)?
                .iter()
                .filter_map(|value| value.stringValue().map(|value| value.to_string())),
        );
    }
    Ok(paths)
}

/// Reads Finder's selection for Taildrop; a silent or timed-out read is empty for that item.
pub(crate) fn taildrop_finder_selection(
    check_cancelled: impl Fn() -> Result<(), islandcast_core::taildrop::Failure>,
) -> Result<Vec<String>, islandcast_core::taildrop::Failure> {
    use islandcast_core::taildrop::Failure;

    autoreleasepool(|_| {
        finder_urls(|property, container| {
            check_cancelled()?;
            let Some(object) = object_specifier(container, &[Hop::Property(property)]) else {
                return Ok(Vec::new());
            };
            let reply = send(FINDER, b"core", b"getd", &object, 5.);
            check_cancelled()?;
            match reply {
                Ok(values) => Ok(values),
                Err(-1743 | -1744) => Err(Failure::FinderAutomation),
                Err(_) => Ok(Vec::new()),
            }
        })
    })
}

impl<F: Fn() -> bool> CopyPathReader for MacPathReader<F> {
    fn finder_selection(&mut self) -> Result<Vec<String>, CopyPathError> {
        finder_urls(|property, container| {
            self.values(FINDER, &[Hop::Property(property)], container)
        })
    }

    fn finder_folder(&mut self) -> Result<Option<String>, CopyPathError> {
        let result = self.values(
            FINDER,
            &[
                Hop::First(b"brow"),
                Hop::Property(b"fvtg"),
                Hop::Property(b"pURL"),
            ],
            Descriptor::nullDescriptor(),
        )?;
        Ok(first_string(&result))
    }

    fn browser_address(
        &mut self,
        bundle: &str,
        kind: Browser,
    ) -> Result<Option<String>, CopyPathError> {
        let path: &[_] = match kind {
            Browser::Safari => &[Hop::First(b"docu"), Hop::Property(b"pURL")],
            Browser::Chromium => &[
                Hop::First(b"cwin"),
                Hop::Property(b"acTa"),
                Hop::Property(b"URL "),
            ],
        };
        Ok(first_string(&self.values(
            bundle,
            path,
            Descriptor::nullDescriptor(),
        )?))
    }

    fn web_area(&mut self, pid: i32) -> Result<Option<String>, CopyPathError> {
        super::access::web_area(pid, &self.current)
    }

    fn document(&mut self, pid: i32, window: Window) -> Result<Option<String>, CopyPathError> {
        if !(self.current)() {
            return Err(CopyPathError::Unavailable);
        }
        super::access::document(pid, window)
    }

    fn selected_tabs(&mut self, pid: i32) -> Result<usize, CopyPathError> {
        super::access::selected_tabs(pid, &self.current)
    }

    fn browser_copy(&mut self, pid: i32) -> Result<Option<String>, CopyPathError> {
        let board = NSPasteboard::generalPasteboard();
        let original = board.changeCount();
        if !super::access::press_copy_links(pid, &self.current)? {
            return Ok(None);
        }
        let deadline = Instant::now() + Duration::from_secs(1);
        while (self.current)() && Instant::now() < deadline {
            if board.changeCount() != original
                && let Some(text) =
                    board.stringForType(&NSString::from_str("public.utf8-plain-text"))
            {
                return Ok(Some(text.to_string()));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(None)
    }
}

/// A copied image detached from AppKit, ready for a worker.
#[derive(Debug)]
pub struct FinderImage {
    bytes: Vec<u8>,
    format: Format,
}

/// Whether to replay the original paste or start the image save.
#[derive(Debug)]
pub enum FinderImageRead {
    Replay,
    Ready(FinderImage),
}

/// Rechecks Finder, focus and clipboard before passing an intercepted paste to the worker.
pub fn read_finder_image(
    board: &MacBoard,
    token: &ImageSaveToken,
) -> Result<FinderImageRead, ImageSaveError> {
    if front_finder() != Some(token.pid)
        || !finder_accepts_image(token.pid)
        || board.version() != token.version
    {
        return Ok(FinderImageRead::Replay);
    }
    let bytes = board.bounded_bytes(token.index, &token.flavor, MAX_FINDER_IMAGE_BYTES);
    if board.version() != token.version || front_finder() != Some(token.pid) {
        return Ok(FinderImageRead::Replay);
    }
    let Some(bytes) = bytes? else {
        return Ok(FinderImageRead::Replay);
    };
    Ok(FinderImageRead::Ready(FinderImage {
        bytes,
        format: token.flavor.format,
    }))
}

/// Formats the local timestamp to capture at the original paste keypress.
pub fn finder_image_timestamp(unix_millis: i64) -> String {
    let date = NSDate::dateWithTimeIntervalSince1970(unix_millis as f64 / 1_000.);
    let formatter = NSDateFormatter::new();
    formatter.setLocale(Some(&NSLocale::localeWithLocaleIdentifier(
        &NSString::from_str("en_US_POSIX"),
    )));
    formatter.setTimeZone(Some(&NSTimeZone::localTimeZone()));
    formatter.setDateFormat(Some(&NSString::from_str("yyyyMMdd_HHmmss")));
    formatter.stringFromDate(&date).to_string()
}

/// Saves the PNG into Finder's insertion folder and attempts to select it in Finder.
pub fn save_finder_image(
    image: FinderImage,
    keypress_time: &str,
    current: impl Fn() -> bool,
) -> Result<PathBuf, ImageSaveError> {
    autoreleasepool(|_| {
        check_current(&current)?;
        check_front_folder(&current)?;
        check_current(&current)?;
        let png = encode_finder_image(image.format, image.bytes)?;
        check_current(&current)?;
        let folder = insertion_folder()?;
        let path = save_png(&folder, keypress_time, &png, &current)?;
        if current()
            && let Some(url) = file_url(&path)
        {
            let item = Descriptor::descriptorWithFileURL(&url);
            let _ = send(FINDER, b"misc", b"slct", &item, 30.);
        }
        Ok(path)
    })
}

/// Opens a referenced file with the system's default application.
pub fn open_file(path: &Path) -> bool {
    path.exists() && file_url(path).is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url))
}

/// Reveals an existing file in Finder.
pub fn reveal_file(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    let Some(url) = file_url(path) else {
        return false;
    };
    NSWorkspace::sharedWorkspace()
        .activateFileViewerSelectingURLs(&NSArray::<NSURL>::from_slice(&[&url]));
    true
}

/// Opens the matching System Settings pane after a user asks to grant permission.
pub fn open_permission_settings(permission: ClipboardPermission) -> bool {
    let pane = match permission {
        ClipboardPermission::Accessibility => "Privacy_Accessibility",
        ClipboardPermission::Automation => "Privacy_Automation",
    };
    let url = NSString::from_str(&format!(
        "x-apple.systempreferences:com.apple.preference.security?{pane}"
    ));
    NSURL::URLWithString(&url).is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url))
}

/// The privacy settings panes reachable from Clipboard & Files notices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardPermission {
    Accessibility,
    Automation,
}

fn check_current(current: &impl Fn() -> bool) -> Result<(), ImageSaveError> {
    if current() {
        Ok(())
    } else {
        Err(ImageSaveError::Cancelled)
    }
}

fn first_string(values: &[Retained<Descriptor>]) -> Option<String> {
    values.first()?.stringValue().map(|value| value.to_string())
}

fn check_front_folder(current: &impl Fn() -> bool) -> Result<(), ImageSaveError> {
    let target = object_specifier(
        Descriptor::nullDescriptor(),
        &[
            Hop::First(b"brow"),
            Hop::Property(b"fvtg"),
            Hop::Property(b"pURL"),
        ],
    )
    .ok_or(ImageSaveError::FinderSilent)?;
    match send(FINDER, b"core", b"getd", &target, 30.) {
        Ok(values)
            if first_string(&values)
                .as_deref()
                .and_then(is_folder)
                .is_some() =>
        {
            Ok(())
        }
        Ok(_) | Err(-1728 | -1719 | -1708) => {
            check_current(current)?;
            let front = object_specifier(Descriptor::nullDescriptor(), &[Hop::First(b"brow")])
                .ok_or(ImageSaveError::FinderSilent)?;
            match send(FINDER, b"core", b"doex", &front, 30.) {
                Err(-1743 | -1744) => Err(ImageSaveError::Automation),
                Ok(values) => match values.first().map(|value| value.booleanValue()) {
                    Some(0) => Ok(()),
                    Some(_) => Err(ImageSaveError::NoFolder),
                    None => Err(ImageSaveError::FinderSilent),
                },
                Err(_) => Err(ImageSaveError::FinderSilent),
            }
        }
        Err(-1743 | -1744) => Err(ImageSaveError::Automation),
        Err(_) => Err(ImageSaveError::FinderSilent),
    }
}

fn is_folder(value: &str) -> Option<PathBuf> {
    let path = PathBuf::from(islandcast_core::clipboard::local_path(value.trim())?);
    if path
        .components()
        .any(|part| matches!(part.as_os_str().to_str(), Some(".Trash" | ".Trashes")))
    {
        None
    } else {
        Some(path)
    }
}

fn insertion_folder() -> Result<PathBuf, ImageSaveError> {
    let script = NSAppleScript::initWithSource(NSAppleScript::alloc(), &NSString::from_str(
        "with timeout of 30 seconds\n tell application \"Finder\"\n return POSIX path of (insertion location as alias)\n end tell\n end timeout"
    )).ok_or(ImageSaveError::FinderSilent)?;
    let mut error: *mut NSDictionary<NSString, AnyObject> = std::ptr::null_mut();
    // SAFETY: this selector and out-pointer have the documented AppKit ABI and the script source is fixed.
    let result: Option<Retained<Descriptor>> =
        unsafe { msg_send![&*script, executeAndReturnError: &mut error] };
    if let Some(result) = result {
        return result
            .stringValue()
            .and_then(|path| is_folder(&path.to_string()))
            .ok_or(ImageSaveError::NoFolder);
    }
    // SAFETY: the error is an autoreleased Cocoa object in this worker's active pool, or null.
    let status = unsafe { error.as_ref() }
        .and_then(|error| error.objectForKey(&NSString::from_str("NSAppleScriptErrorNumber")))
        .and_then(|value| value.downcast::<NSNumber>().ok())
        .map(|value| value.intValue());
    Err(match status {
        Some(-1743 | -1744) => ImageSaveError::Automation,
        Some(0 | -1728 | -1719 | -1708) => ImageSaveError::NoFolder,
        _ => ImageSaveError::FinderSilent,
    })
}

enum Hop {
    Property(&'static [u8; 4]),
    First(&'static [u8; 4]),
}

fn code(bytes: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*bytes)
}

fn object_specifier(root: Retained<Descriptor>, path: &[Hop]) -> Option<Retained<Descriptor>> {
    path.iter().try_fold(root, |container, step| {
        let record = Descriptor::recordDescriptor();
        let (want, form, selector) = match step {
            Hop::Property(name) => (
                b"prop",
                b"prop",
                Descriptor::descriptorWithTypeCode(code(name)),
            ),
            Hop::First(kind) => (*kind, b"indx", Descriptor::descriptorWithInt32(1)),
        };
        for (key, value) in [
            (b"from", container),
            (b"want", Descriptor::descriptorWithTypeCode(code(want))),
            (b"form", Descriptor::descriptorWithEnumCode(code(form))),
            (b"seld", selector),
        ] {
            record.setDescriptor_forKeyword(&value, code(key));
        }
        record.coerceToDescriptorType(code(b"obj "))
    })
}

fn send(
    bundle: &str,
    class: &[u8; 4],
    id: &[u8; 4],
    object: &Descriptor,
    timeout: f64,
) -> Result<Vec<Retained<Descriptor>>, isize> {
    let target = Descriptor::descriptorWithBundleIdentifier(&NSString::from_str(bundle));
    let event =
        Descriptor::appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
            code(class),
            code(id),
            Some(&target),
            -1,
            0,
        );
    event.setParamDescriptor_forKeyword(object, code(b"----"));
    let reply = event
        .sendEventWithOptions_timeout_error(
            NSAppleEventSendOptions::WaitForReply | NSAppleEventSendOptions::CanInteract,
            timeout,
        )
        .map_err(|error| error.code())?;
    if let Some(error) = reply
        .paramDescriptorForKeyword(code(b"errn"))
        .map(|entry| entry.int32Value())
        && error != 0
    {
        return Err(error as isize);
    }
    let Some(output) = reply.paramDescriptorForKeyword(code(b"----")) else {
        return Ok(Vec::new());
    };
    if output.descriptorType() == code(b"list") {
        Ok((1..=output.numberOfItems())
            .filter_map(|index| output.descriptorAtIndex(index))
            .collect())
    } else {
        Ok(vec![output])
    }
}

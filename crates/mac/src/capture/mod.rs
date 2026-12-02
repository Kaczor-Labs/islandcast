//! Native still capture, Vision, clipboard, eyedropper and file dialogs.

pub mod recording;
mod recording_events;
mod recording_file;
mod screen;
mod surface;
mod text;

use std::ffi::CStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Once};

use block2::RcBlock;
use chrono::Local;
use islandcast_core::capture::{
    Cancellation, Color, Error, Frozen, Image, Observation, System, WindowSharing,
};
use objc2::{MainThreadMarker, Message};
use objc2_app_kit::{
    NSApplication, NSColor, NSColorSampler, NSColorSpace, NSModalResponseOK, NSOpenPanel,
    NSPasteboard, NSPasteboardItem, NSPasteboardTypePNG, NSPasteboardTypeString, NSSavePanel,
    NSWindowSharingType, NSWorkspace,
};
use objc2_foundation::{
    NSData, NSFileManager, NSSearchPathDirectory, NSSearchPathDomainMask, NSString, NSURL,
    ns_string,
};

pub use screen::{pointer, request_screen_access, screen_access};
pub use surface::{
    NoticeInteraction, editor_screen, key_event_source, selection_frame, set_notice_interaction,
    surface,
};
pub use text::SystemText;

/// Native adapter. Supply the IDs of selector/editor surfaces to exclude from every capture.
#[derive(Debug, Default)]
pub struct Mac {
    private_windows: Vec<u32>,
    warm: Arc<Once>,
}

impl Mac {
    /// Set which app windows are always excluded independently of the sharing preference.
    pub fn new(private_windows: Vec<u32>) -> Self {
        Self {
            private_windows,
            warm: Arc::default(),
        }
    }

    /// Keep a shared recognizer warm-up while excluding the windows open for this capture.
    pub fn with_private_windows(&self, private_windows: Vec<u32>) -> Self {
        Self {
            private_windows,
            warm: self.warm.clone(),
        }
    }
}

impl System for Mac {
    fn request_screen_access(&self) -> bool {
        request_screen_access()
    }

    fn editor_seed(&self) -> Result<u64, Error> {
        getrandom::u64().map_err(|_| Error::Capture)
    }

    fn screen(&self, sharing: WindowSharing, cancellation: &Cancellation) -> Result<Image, Error> {
        screen::capture(
            sharing,
            &self.private_windows,
            screen::Target::Pointer(pointer().unwrap_or_default()),
            cancellation,
        )
        .and_then(|(mut displays, _)| {
            displays
                .pop()
                .map(|still| still.image)
                .ok_or(Error::Unavailable)
        })
    }

    fn freeze(&self, sharing: WindowSharing, cancellation: &Cancellation) -> Result<Frozen, Error> {
        let (displays, windows) = screen::capture(
            sharing,
            &self.private_windows,
            screen::Target::All,
            cancellation,
        )?;
        Frozen::new(displays, windows)
    }

    fn warm_recognizer(&self) {
        text::warm(&self.warm);
    }

    fn recognize(
        &self,
        image: &Image,
        cancellation: &Cancellation,
    ) -> Result<Vec<Observation>, Error> {
        text::recognize(image, cancellation, &self.warm)
    }

    fn copy_png(&self, png: &[u8]) -> Result<(), Error> {
        MainThreadMarker::new().ok_or(Error::Clipboard)?;
        // SAFETY: The framework exports this immutable pasteboard type constant.
        let kind = unsafe { NSPasteboardTypePNG };
        let item = NSPasteboardItem::new();
        if !item.setData_forType(&NSData::with_bytes(png), kind) {
            return Err(Error::Clipboard);
        }
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        pasteboard
            .writeObjects(&objc2_foundation::NSArray::from_slice(&[
                objc2::runtime::ProtocolObject::from_ref(&*item),
            ]))
            .then_some(())
            .ok_or(Error::Clipboard)
    }

    fn copy_text(&self, text: &str) -> Result<(), Error> {
        MainThreadMarker::new().ok_or(Error::Clipboard)?;
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        // SAFETY: The framework exports this immutable pasteboard type constant.
        let kind = unsafe { NSPasteboardTypeString };
        pasteboard
            .setString_forType(&NSString::from_str(text), kind)
            .then_some(())
            .ok_or(Error::Clipboard)
    }

    fn open_screen_privacy(&self) {
        if MainThreadMarker::new().is_some()
            && let Some(url) = NSURL::URLWithString(ns_string!(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            ))
        {
            NSWorkspace::sharedWorkspace().openURL(&url);
        }
    }

    fn downloads(&self) -> Option<PathBuf> {
        let urls = NSFileManager::defaultManager().URLsForDirectory_inDomains(
            NSSearchPathDirectory::DownloadsDirectory,
            NSSearchPathDomainMask::UserDomainMask,
        );
        urls.firstObject().as_deref().and_then(file_path)
    }

    fn screenshot_stem(&self) -> String {
        screenshot_stem()
    }
}

/// Local-time screenshot filename without its extension.
pub fn screenshot_stem() -> String {
    Local::now()
        .format("Screenshot %Y-%m-%d at %H.%M.%S")
        .to_string()
}

/// Apply the sharing switch to app windows; capture surfaces remain private.
pub fn apply_window_sharing(sharing: WindowSharing, private_windows: &[u32]) {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    for window in NSApplication::sharedApplication(main).windows().iter() {
        let private =
            u32::try_from(window.windowNumber()).is_ok_and(|id| private_windows.contains(&id));
        let setting = if private || sharing == WindowSharing::Hide {
            NSWindowSharingType::None
        } else {
            NSWindowSharingType::ReadOnly
        };
        window.setSharingType(setting);
    }
}

/// Start the system eyedropper on the main thread; a nil result means the user cancelled.
///
/// # Errors
/// Returns an error when called off the main thread.
pub fn sample_color(
    callback: impl FnOnce(Result<Option<Color>, Error>) + 'static,
) -> Result<(), Error> {
    use std::cell::Cell;

    MainThreadMarker::new().ok_or(Error::Sampler)?;
    let callback = Cell::new(Some(callback));
    let block = RcBlock::new(move |color: *mut NSColor| {
        let Some(callback) = callback.take() else {
            return;
        };
        // SAFETY: AppKit calls this on the main thread with either nil or a live NSColor.
        let color = unsafe { color.as_ref() };
        let result = color
            .map(|color| {
                let srgb = color
                    .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
                    .ok_or(Error::Sampler)?;
                Color::from_srgb([
                    srgb.redComponent(),
                    srgb.greenComponent(),
                    srgb.blueComponent(),
                ])
                .ok_or(Error::Sampler)
            })
            .transpose();
        callback(result);
    });
    // SAFETY: This block is retained and invoked on the main thread, including on cancellation.
    unsafe { NSColorSampler::new().showSamplerWithSelectionHandler(&block) };
    Ok(())
}

/// Ask the user for one directory, allowing directory creation, on the main thread.
pub fn choose_screenshot_folder(
    current: Option<&Path>,
    callback: impl FnOnce(Option<PathBuf>) + 'static,
) {
    let Some(main) = MainThreadMarker::new() else {
        callback(None);
        return;
    };
    let panel = NSOpenPanel::openPanel(main);
    panel.setCanChooseDirectories(true);
    panel.setCanChooseFiles(false);
    panel.setAllowsMultipleSelection(false);
    panel.setCanCreateDirectories(true);
    panel.setLevel(objc2_app_kit::NSStatusWindowLevel + 3);
    panel.setDirectoryURL(current.and_then(|path| file_url(path, true)).as_deref());
    begin_panel(&panel, callback);
}

/// Ask the user for a PNG Save As location; the system confirms existing-file replacement.
pub fn choose_save_as(
    folder: Option<&Path>,
    name: &str,
    callback: impl FnOnce(Option<PathBuf>) + 'static,
) {
    let Some(main) = MainThreadMarker::new() else {
        callback(None);
        return;
    };
    let panel = NSSavePanel::savePanel(main);
    panel.setCanCreateDirectories(true);
    panel.setDirectoryURL(folder.and_then(|path| file_url(path, true)).as_deref());
    panel.setNameFieldStringValue(&NSString::from_str(name));
    panel.setLevel(objc2_app_kit::NSStatusWindowLevel + 3);
    // SAFETY: The framework exports this immutable file type.
    let png = unsafe { objc2_uniform_type_identifiers::UTTypePNG };
    panel.setAllowedContentTypes(&objc2_foundation::NSArray::from_slice(&[png]));
    begin_panel(&panel, callback);
}

fn begin_panel(panel: &NSSavePanel, callback: impl FnOnce(Option<PathBuf>) + 'static) {
    let callback = std::cell::Cell::new(Some(callback));
    let opened = panel.retain();
    let block = RcBlock::new(move |response| {
        if let Some(callback) = callback.take() {
            let path = (response == NSModalResponseOK)
                .then(|| opened.URL())
                .flatten();
            callback(path.as_deref().and_then(file_path));
        }
    });
    panel.beginWithCompletionHandler(&block);
}

fn file_path(url: &NSURL) -> Option<PathBuf> {
    if !url.isFileURL() {
        return None;
    }
    // SAFETY: The URL is live and returns a NUL-terminated file-system representation.
    let bytes = unsafe { CStr::from_ptr(url.fileSystemRepresentation().as_ptr()) }.to_bytes();
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

fn file_url(path: &Path, is_directory: bool) -> Option<objc2::rc::Retained<NSURL>> {
    let bytes = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: The path is NUL terminated and remains alive for the initializer.
    Some(unsafe {
        NSURL::fileURLWithFileSystemRepresentation_isDirectory_relativeToURL(
            std::ptr::NonNull::new(bytes.as_ptr().cast_mut())?,
            is_directory,
            None,
        )
    })
}

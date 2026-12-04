// Ported from Tinycast, Tinycast/Features/Quicklinks/Service/QuicklinkLauncher.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::cmp::Ordering;
use std::path::Path;
use std::sync::Mutex;

use block2::RcBlock;
use islandcast_core::text_items::quicklinks::{Destination, LinkPlatform, OpenError, OpenRequest};
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSPasteboard, NSPasteboardTypeString, NSRunningApplication, NSWorkspace,
    NSWorkspaceOpenConfiguration,
};
use objc2_foundation::{NSArray, NSComparisonResult, NSError, NSString, NSURL};

/// Use AppKit for quicklink opens, copies and Finder reveals on the main thread.
#[derive(Clone, Copy, Debug, Default)]
pub struct MacLinks;

impl LinkPlatform for MacLinks {
    fn path_exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn open(
        &self,
        request: &OpenRequest,
        complete: impl FnOnce(Result<(), OpenError>) + Send + 'static,
    ) {
        Self::open_with_window(request, false, complete);
    }

    fn copy_link(&self, text: &str) -> Result<(), OpenError> {
        let Some(_main_thread) = MainThreadMarker::new() else {
            return Err(OpenError::CopyFailed);
        };
        let board = NSPasteboard::generalPasteboard();
        board.clearContents();
        // SAFETY: AppKit's immutable string type identifier.
        if board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString }) {
            Ok(())
        } else {
            Err(OpenError::CopyFailed)
        }
    }

    fn reveal_path(&self, path: &Path) -> Result<(), OpenError> {
        let Some(_main_thread) = MainThreadMarker::new() else {
            return Err(OpenError::Refused(
                "Finder operations require the main thread".into(),
            ));
        };
        let url = NSURL::from_file_path(path).ok_or(OpenError::Unresolved)?;
        NSWorkspace::sharedWorkspace()
            .activateFileViewerSelectingURLs(&NSArray::from_slice(&[&*url]));
        Ok(())
    }
}

impl MacLinks {
    /// Open with AppKit, optionally passing the source's new-window argument to the handler.
    pub fn open_with_window(
        request: &OpenRequest,
        new_window: bool,
        complete: impl FnOnce(Result<(), OpenError>) + Send + 'static,
    ) {
        if let Destination::Path(path) = &request.destination
            && !path.exists()
        {
            complete(Err(OpenError::MissingPath(path.clone())));
            return;
        }
        let Some(_main_thread) = MainThreadMarker::new() else {
            complete(Err(OpenError::Refused(
                "workspace operations require the main thread".into(),
            )));
            return;
        };
        let url = match &request.destination {
            Destination::Path(path) => NSURL::from_file_path(path),
            Destination::Web(url) | Destination::Network(url) | Destination::DeepLink(url) => {
                NSURL::URLWithString(&NSString::from_str(url))
            }
        };
        let Some(url) = url else {
            complete(Err(OpenError::Unresolved));
            return;
        };

        let workspace = NSWorkspace::sharedWorkspace();
        let configuration = NSWorkspaceOpenConfiguration::new();
        if new_window {
            configuration.setArguments(&NSArray::from_retained_slice(&[NSString::from_str(
                "--new-window",
            )]));
        }
        let application = if let Some(bundle) = &request.bundle_id {
            match workspace.URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle)) {
                Some(application) => Some(application),
                None => {
                    complete(Err(OpenError::MissingHandler(bundle.clone())));
                    return;
                }
            }
        } else {
            None
        };
        let completion = Mutex::new(Some(complete));
        let callback = RcBlock::new(move |_: *mut NSRunningApplication, error: *mut NSError| {
            let complete = completion.lock().ok().and_then(|mut slot| slot.take());
            let Some(complete) = complete else { return };
            // SAFETY: AppKit gives the completion a nullable error valid for the duration of the call.
            let error = unsafe { error.as_ref() };
            complete(error.map_or(Ok(()), |error| {
                Err(OpenError::Refused(error.localizedDescription().to_string()))
            }));
        });
        if let Some(application) = application {
            let urls = NSArray::from_slice(&[&*url]);
            workspace.openURLs_withApplicationAtURL_configuration_completionHandler(
                &urls,
                &application,
                &configuration,
                Some(&callback),
            );
        } else {
            workspace.openURL_configuration_completionHandler(
                &url,
                &configuration,
                Some(&callback),
            );
        }
    }
}

/// Read the current plain-text pasteboard value on the main thread.
pub fn clipboard_text() -> Option<String> {
    let _main_thread = MainThreadMarker::new()?;
    // SAFETY: AppKit's immutable string type identifier.
    NSPasteboard::generalPasteboard()
        .stringForType(unsafe { NSPasteboardTypeString })
        .map(|text| text.to_string())
}

/// Compare quicklink names using macOS's current case-insensitive collation.
pub fn compare_names(left: &str, right: &str) -> Ordering {
    match NSString::from_str(left).localizedCaseInsensitiveCompare(&NSString::from_str(right)) {
        NSComparisonResult::Ascending => Ordering::Less,
        NSComparisonResult::Descending => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

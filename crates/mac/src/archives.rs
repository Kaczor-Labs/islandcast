// Ported from Tinycast, Archives/Service/{ArchivesEnvironment+Live,ArchiveCompressor}.swift,
// fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use std::cell::RefCell;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use islandcast_core::archives::{DEFAULT_EXTENSIONS, Error, Tools};
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSModalPanelWindowLevel, NSModalResponseOK,
    NSOpenPanel, NSRunningApplication, NSWorkspace,
};
use objc2_foundation::{NSBundle, NSError, NSFileManager, NSString, NSURL, ns_string};
use objc2_uniform_type_identifiers::UTType;

pub fn tools() -> Tools<'static> {
    Tools::new(crate::locate_executable, copy_item, move_item)
}

/// Uses the macOS copy and move operations with the host's tool overrides.
pub fn worker_tools(overrides: &std::collections::BTreeMap<String, PathBuf>) -> Tools<'_> {
    Tools::new(crate::locate_executable, copy_item, move_item).with_overrides(overrides)
}

/// Reads Finder's selection through the reader Taildrop uses, like the source's shared
/// Apple Events service: an item whose URL times out is skipped, the rest are kept.
pub fn finder_selection() -> Result<Vec<PathBuf>, Error> {
    use islandcast_core::taildrop::Failure;

    let urls = crate::taildrop_finder_selection(|| Ok(())).map_err(|error| match error {
        Failure::FinderAutomation => Error::FinderAutomation,
        _ => Error::EmptySelection,
    })?;
    let paths: Vec<PathBuf> = urls
        .iter()
        .filter_map(|url| url::Url::parse(url).ok()?.to_file_path().ok())
        .collect();
    if paths.is_empty() {
        Err(Error::EmptySelection)
    } else {
        Ok(paths)
    }
}

pub struct Picker(objc2::rc::Retained<NSOpenPanel>);

impl Picker {
    pub fn cancel(self) {
        // SAFETY: nil is a valid sender, and the panel can only be created on the main thread.
        unsafe { self.0.cancel(None) };
    }
}

pub fn pick_archives(done: impl FnOnce(Vec<PathBuf>) + 'static) -> Option<Picker> {
    let Some(mtm) = MainThreadMarker::new() else {
        done(Vec::new());
        return None;
    };
    let app = NSApplication::sharedApplication(mtm);
    if app.modalWindow().is_some() {
        done(Vec::new());
        return None;
    }
    let previous = (!app.isActive())
        .then(|| NSWorkspace::sharedWorkspace().menuBarOwningApplication())
        .flatten();
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseFiles(true);
    panel.setCanChooseDirectories(false);
    panel.setAllowsMultipleSelection(true);
    panel.setTreatsFilePackagesAsDirectories(false);
    panel.setPrompt(Some(ns_string!("Extract")));
    panel.setLevel(NSModalPanelWindowLevel);
    let pending = RefCell::new(Some(done));
    let selected = panel.clone();
    let restore = app.clone();
    let callback = RcBlock::new(move |response| {
        if let Some(done) = pending.take() {
            let paths = if response == NSModalResponseOK {
                selected
                    .URLs()
                    .iter()
                    .filter_map(|url| url.to_file_path())
                    .collect()
            } else {
                Vec::new()
            };
            if let Some(previous) = &previous
                && restore.isActive()
                && restore.modalWindow().is_none()
            {
                restore.yieldActivationToApplication(previous);
                let _ = previous.activateFromApplication_options(
                    &NSRunningApplication::currentApplication(),
                    NSApplicationActivationOptions::empty(),
                );
            }
            done(paths);
        }
    });
    app.activate();
    panel.beginWithCompletionHandler(&callback);
    Some(Picker(panel))
}

pub fn file_path(url: &str) -> Option<PathBuf> {
    url::Url::parse(url).ok()?.to_file_path().ok()
}

pub fn reveal(path: &Path) {
    if let Some(url) = NSURL::from_file_path(path) {
        NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(
            &objc2_foundation::NSArray::from_retained_slice(&[url]),
        );
    }
}

pub fn set_default_app(claim: bool) -> bool {
    let bundle = NSBundle::mainBundle();
    if bundle.bundleIdentifier().is_none() {
        return false;
    }
    let app = bundle.bundleURL();
    let workspace = NSWorkspace::sharedWorkspace();
    let utility = Path::new("/System/Library/CoreServices/Applications/Archive Utility.app");
    let mut seen = HashSet::new();
    let mut success = true;
    for extension in DEFAULT_EXTENSIONS {
        let Some(kind) = UTType::typeWithFilenameExtension(&NSString::from_str(extension))
            .filter(|kind| !kind.isDynamic() && seen.insert(kind.identifier().to_string()))
        else {
            continue;
        };
        let current = workspace.URLForApplicationToOpenContentType(&kind);
        let owns = current
            .as_ref()
            .is_some_and(|url| url.to_file_path() == app.to_file_path());
        let next = if claim && !owns {
            app.clone()
        } else if !claim && owns {
            let apps = workspace.URLsForApplicationsToOpenContentType(&kind);
            let others: Vec<_> = apps
                .iter()
                .filter(|url| url.to_file_path() != app.to_file_path())
                .collect();
            let next = others
                .iter()
                .find(|url| url.to_file_path().as_deref() == Some(utility))
                .or_else(|| others.first())
                .cloned();
            let Some(next) = next else { continue };
            next
        } else {
            continue;
        };
        let (send, receive) = mpsc::sync_channel(1);
        let callback = RcBlock::new(move |error: *mut NSError| {
            let _ = send.try_send(error.is_null());
        });
        workspace.setDefaultApplicationAtURL_toOpenContentType_completionHandler(
            &next,
            &kind,
            Some(&callback),
        );
        success &= receive
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or(false);
    }
    success
}

fn copy_item(from: &Path, to: &Path) -> io::Result<()> {
    NSFileManager::defaultManager()
        .copyItemAtURL_toURL_error(&*file_url(from)?, &*file_url(to)?)
        .map_err(file_error)
}

fn move_item(from: &Path, to: &Path) -> io::Result<()> {
    NSFileManager::defaultManager()
        .moveItemAtURL_toURL_error(&*file_url(from)?, &*file_url(to)?)
        .map_err(file_error)
}

fn file_url(path: &Path) -> io::Result<objc2::rc::Retained<NSURL>> {
    NSURL::from_file_path(path).ok_or_else(|| io::ErrorKind::InvalidInput.into())
}

fn file_error(error: objc2::rc::Retained<NSError>) -> io::Error {
    if error.domain().to_string() == "NSCocoaErrorDomain" && error.code() == 516 {
        io::ErrorKind::AlreadyExists.into()
    } else {
        io::Error::other(error.localizedDescription().to_string())
    }
}

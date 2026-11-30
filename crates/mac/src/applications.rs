//! Installed application bundles and their Finder icons.

use std::collections::HashSet;

use block2::RcBlock;
use islandcast_core::launcher::Application;
use objc2::AnyThread;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSRunningApplication, NSWorkspace,
    NSWorkspaceOpenConfiguration,
};
use objc2_foundation::{
    NSBundle, NSDictionary, NSDirectoryEnumerationOptions, NSError, NSFileManager, NSPoint, NSRect,
    NSSearchPathDirectory, NSSearchPathDomainMask, NSSize, NSString, NSURL, ns_string,
};

/// A bundle with its display name and, when available, a PNG icon.
#[derive(Debug)]
pub struct InstalledApp {
    application: Application,
    icon: Option<Vec<u8>>,
}

impl InstalledApp {
    /// Transfers the app metadata and PNG bytes to the view.
    pub fn into_parts(self) -> (Application, Option<Vec<u8>>) {
        (self.application, self.icon)
    }
}

/// Finds apps in the system, local and user Applications directories.
pub fn installed_apps() -> Vec<InstalledApp> {
    let manager = NSFileManager::defaultManager();
    let workspace = NSWorkspace::sharedWorkspace();
    let roots = manager.URLsForDirectory_inDomains(
        NSSearchPathDirectory::ApplicationDirectory,
        NSSearchPathDomainMask::SystemDomainMask
            | NSSearchPathDomainMask::LocalDomainMask
            | NSSearchPathDomainMask::UserDomainMask,
    );
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for root in roots.iter() {
        let Some(entries) = manager
            .enumeratorAtURL_includingPropertiesForKeys_options_errorHandler(
                &root,
                None,
                NSDirectoryEnumerationOptions::SkipsPackageDescendants
                    | NSDirectoryEnumerationOptions::SkipsHiddenFiles,
                None,
            )
        else {
            continue;
        };
        for url in entries.iter() {
            if let Some(app) = read_app(&url, &workspace, &mut seen) {
                apps.push(app);
            }
        }
    }
    apps
}

fn read_app(
    url: &NSURL,
    workspace: &NSWorkspace,
    seen: &mut HashSet<String>,
) -> Option<InstalledApp> {
    let path = url.path()?;
    let id = path.to_string();
    let filename = id.rsplit('/').next()?;
    let fallback_name = filename.strip_suffix(".app")?;
    let bundle = NSBundle::bundleWithURL(url)?;
    bundle.bundleIdentifier()?;
    if !seen.insert(id.clone()) {
        return None;
    }
    let name = [
        ns_string!("CFBundleDisplayName"),
        ns_string!("CFBundleName"),
    ]
    .into_iter()
    .find_map(|key| {
        let value = bundle
            .objectForInfoDictionaryKey(key)?
            .downcast::<NSString>()
            .ok()?;
        let value = value.to_string();
        (!value.is_empty()).then_some(value)
    })
    .unwrap_or_else(|| fallback_name.to_owned());
    Some(InstalledApp {
        application: Application::new(id, name),
        icon: icon_png(workspace, &path),
    })
}

fn icon_png(workspace: &NSWorkspace, path: &NSString) -> Option<Vec<u8>> {
    const ICON_POINTS: f64 = 32.0;
    let icon = workspace.iconForFile(path);
    let mut rect = NSRect::new(NSPoint::ZERO, NSSize::new(ICON_POINTS, ICON_POINTS));
    // SAFETY: AppKit can read or adjust the live proposed rectangle. No hints are passed.
    let image = unsafe { icon.CGImageForProposedRect_context_hints(&mut rect, None, None) }?;
    let bitmap = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &image);
    // SAFETY: The empty dictionary contains no invalid encoding options.
    unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }
    .map(|data| data.to_vec())
}

/// Opens the application at a path returned by [`installed_apps`].
pub fn open_application(id: &str) {
    let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(id), true);
    let completion = RcBlock::new(|_: *mut NSRunningApplication, error: *mut NSError| {
        if !error.is_null() {
            eprintln!("Islandcast could not open the selected application");
        }
    });
    NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
        &url,
        &NSWorkspaceOpenConfiguration::new(),
        Some(&completion),
    );
}

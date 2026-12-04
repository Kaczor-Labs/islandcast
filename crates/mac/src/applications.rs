// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Model/SearchScopes.swift, the bundle reading of
// Tinycast/Features/Launcher/Service/AppIndex.swift (`scan`),
// Tinycast/Features/Launcher/Service/AppLauncher.swift and
// Tinycast/Features/Launcher/Service/RunningAppsMonitor.swift. AGPL-3.0-or-later.
//
// Changed in the port: the folders are walked with the standard library and the property
// lists are read directly instead of through `Bundle`. The scopes' own rules are in the core's
// `search_scopes`. Running applications are followed through the workspace's
// launch and quit notifications rather than key-value observing. Restarting waits in the app,
// which owns the clock, so this file only quits, asks and opens.

//! Installed applications: where they are, what they are called, and how to run them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;

use block2::RcBlock;
use islandcast_core::launcher::bundle_names;
use islandcast_core::launcher::index::ScannedBundle;
use islandcast_core::launcher::order::standard_compare;
use islandcast_core::launcher::search_scopes;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSApplicationActivationOptions, NSApplicationActivationPolicy, NSBitmapImageFileType,
    NSBitmapImageRep, NSImage, NSModalResponseOK, NSOpenPanel, NSRunningApplication, NSWorkspace,
    NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidTerminateApplicationNotification,
    NSWorkspaceOpenConfiguration,
};
use objc2_core_graphics::CGImage;
use objc2_foundation::{
    NSArray, NSDate, NSDictionary, NSError, NSLocale, NSNotification, NSPoint, NSRect, NSSize,
    NSString, NSURL, NSURLAddedToDirectoryDateKey, ns_string,
};
use objc2_uniform_type_identifiers::{UTTypeApplicationBundle, UTTypeFolder};

const EMBEDDED_APP_FOLDERS: [&str; 2] =
    ["Contents/Applications", "Contents/Developer/Applications"];

fn home() -> Option<String> {
    std::env::var("HOME").ok().filter(|home| !home.is_empty())
}

/// The path a search scope names on this Mac.
pub fn expand_path(path: &str) -> String {
    search_scopes::expand(path, home().as_deref())
}

/// A path with the home folder written as `~`, the way a subtitle and a search scope show it.
pub fn abbreviate_path(path: &str) -> String {
    search_scopes::abbreviate(path, home().as_deref())
}

/// Asks for folders and applications to look for applications in, and hands back the paths
/// chosen: none if the panel was cancelled.
pub fn choose_search_scopes(callback: impl FnOnce(Vec<String>) + 'static) {
    let Some(main) = MainThreadMarker::new() else {
        callback(Vec::new());
        return;
    };
    let panel = NSOpenPanel::openPanel(main);
    panel.setCanChooseDirectories(true);
    panel.setCanChooseFiles(true);
    // SAFETY: the two types are constants of the system's framework.
    let kinds = unsafe { NSArray::from_slice(&[UTTypeFolder, UTTypeApplicationBundle]) };
    panel.setAllowedContentTypes(&kinds);
    // Otherwise an application is opened like a folder instead of chosen.
    panel.setTreatsFilePackagesAsDirectories(false);
    panel.setAllowsMultipleSelection(true);
    panel.setPrompt(Some(ns_string!("Add")));
    panel.setMessage(Some(ns_string!(
        "Choose folders or applications to include in the launcher."
    )));
    let callback = std::cell::Cell::new(Some(callback));
    let opened = panel.clone();
    let block = RcBlock::new(move |response| {
        let Some(callback) = callback.take() else {
            return;
        };
        let chosen = if response == NSModalResponseOK {
            opened
                .URLs()
                .iter()
                .filter_map(|url| url.path())
                .map(|path| path.to_string())
                .collect()
        } else {
            Vec::new()
        };
        callback(chosen);
    });
    panel.beginWithCompletionHandler(&block);
}

fn is_app(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "app")
}

fn app_bundles(scopes: &[String], metadata: &mut HashMap<PathBuf, BundleMetadata>) -> Vec<PathBuf> {
    let mut result = Vec::new();
    for scope in scopes {
        let url = PathBuf::from(expand_path(scope));
        if is_app(&url) {
            if url.exists() {
                result.extend(with_embedded(url, &HashSet::new(), metadata));
            }
            continue;
        }
        result.extend(app_bundles_under(&url, 1, &HashSet::new(), metadata));
    }
    let mut seen = HashSet::new();
    result.retain(|path| seen.insert(path.clone()));
    result
}

/// An application is never descended into, except for the two folders that hold its own apps.
fn app_bundles_under(
    url: &Path,
    subfolder_depth: usize,
    ancestors: &HashSet<PathBuf>,
    metadata: &mut HashMap<PathBuf, BundleMetadata>,
) -> Vec<PathBuf> {
    if !url.is_dir() {
        return Vec::new();
    }
    // A symlinked folder is listed where it points, and never twice on one branch.
    let Ok(resolved) = std::fs::canonicalize(url) else {
        return Vec::new();
    };
    if ancestors.contains(&resolved) {
        return Vec::new();
    }
    let Ok(listing) = std::fs::read_dir(&resolved) else {
        return Vec::new();
    };
    let mut ancestors = ancestors.clone();
    ancestors.insert(resolved);
    let items: Vec<PathBuf> = listing
        .filter_map(Result::ok)
        .map(|item| item.file_name())
        .filter(|name| !name.to_string_lossy().starts_with('.'))
        .map(|name| url.join(name))
        .collect();
    let mut result = Vec::new();
    for item in newest_first(items, metadata) {
        if is_app(&item) {
            result.extend(with_embedded(item, &ancestors, metadata));
        } else if subfolder_depth > 0 {
            result.extend(app_bundles_under(
                &item,
                subfolder_depth - 1,
                &ancestors,
                metadata,
            ));
        }
    }
    result
}

/// The newest version first, so it becomes the primary installation; ties in Finder's order.
fn newest_first(
    mut items: Vec<PathBuf>,
    metadata: &mut HashMap<PathBuf, BundleMetadata>,
) -> Vec<PathBuf> {
    for item in items.iter().filter(|item| is_app(item)) {
        metadata
            .entry(item.clone())
            .or_insert_with(|| BundleMetadata::read(item));
    }
    let version = |item: &Path| {
        metadata
            .get(item)
            .and_then(|bundle| bundle.version.as_deref())
            .unwrap_or_default()
    };
    items.sort_by(|left, right| {
        standard_compare(version(right), version(left))
            .then_with(|| standard_compare(&file_name(left), &file_name(right)))
    });
    items
}

fn with_embedded(
    app: PathBuf,
    ancestors: &HashSet<PathBuf>,
    metadata: &mut HashMap<PathBuf, BundleMetadata>,
) -> Vec<PathBuf> {
    let embedded: Vec<PathBuf> = EMBEDDED_APP_FOLDERS
        .iter()
        .flat_map(|folder| app_bundles_under(&app.join(folder), 0, ancestors, metadata))
        .collect();
    std::iter::once(app).chain(embedded).collect()
}

/// The file name without `.app`.
fn file_name(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

type Plist = Retained<NSDictionary<NSString, AnyObject>>;

struct BundleMetadata {
    info: Option<Plist>,
    version: Option<String>,
}

impl BundleMetadata {
    fn read(path: &Path) -> Self {
        let info = info(path);
        let version = info
            .as_deref()
            .and_then(|info| string(info, "CFBundleShortVersionString"));
        Self { info, version }
    }
}

fn plist(path: &Path) -> Option<Plist> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    // SAFETY: the file is read as a property list; a file that is not one gives `None`, and
    // every value is checked for its type before it is used.
    #[expect(
        deprecated,
        reason = "the replacement reports an error nobody would read"
    )]
    unsafe {
        NSDictionary::<NSString, AnyObject>::dictionaryWithContentsOfURL(&url)
    }
}

fn info(bundle: &Path) -> Option<Plist> {
    #[cfg(test)]
    tests::INFO_READS.set(tests::INFO_READS.get() + 1);
    plist(&bundle.join("Contents/Info.plist"))
}

fn string(plist: &NSDictionary<NSString, AnyObject>, key: &str) -> Option<String> {
    let value = plist.objectForKey(&NSString::from_str(key))?;
    Some(value.downcast::<NSString>().ok()?.to_string())
}

fn display_name(plist: &NSDictionary<NSString, AnyObject>) -> Option<String> {
    bundle_names::in_info(|key| string(plist, key))
}

/// The user's languages, the most preferred first.
pub fn preferred_languages() -> Vec<String> {
    NSLocale::preferredLanguages()
        .iter()
        .map(|language| language.to_string())
        .collect()
}

/// Every application the search scopes point at, as the index reads it, in scan order.
pub fn scan_applications(scopes: &[String]) -> Vec<ScannedBundle> {
    objc2::rc::autoreleasepool(|_| scan_bundles(scopes))
}

fn scan_bundles(scopes: &[String]) -> Vec<ScannedBundle> {
    let languages = bundle_names::indexed_languages(&preferred_languages());
    let mut paths = HashSet::new();
    let mut result = Vec::new();
    let mut metadata = HashMap::new();
    for url in app_bundles(scopes, &mut metadata) {
        let resolved = std::fs::canonicalize(&url).unwrap_or_else(|_| url.clone());
        let path = resolved.to_string_lossy().into_owned();
        if !paths.insert(path.clone()) {
            continue;
        }
        // The plists and strings read below are autoreleased; each bundle drains its own.
        result.push(autoreleasepool(|_| {
            let BundleMetadata { info, version } = metadata
                .remove(&url)
                .unwrap_or_else(|| BundleMetadata::read(&url));
            let base = file_name(&url);
            let resources = url.join("Contents/Resources");
            let table = plist(&resources.join("InfoPlist.loctable"));
            // Finder's rule: LaunchServices ignores a display name the file name contradicts.
            let names = bundle_names::names(
                &base,
                info.as_deref()
                    .and_then(|info| string(info, "CFBundleDevelopmentRegion"))
                    .as_deref(),
                &languages,
                |code| {
                    let from_table = table.as_deref().and_then(|table| {
                        let translated = table.objectForKey(&NSString::from_str(code))?;
                        let translated = translated.downcast::<NSDictionary>().ok()?;
                        // SAFETY: the keys of a property list dictionary are strings.
                        display_name(unsafe { translated.cast_unchecked::<NSString, AnyObject>() })
                    });
                    let strings = plist(&resources.join(format!("{code}.lproj/InfoPlist.strings")));
                    let from_strings = strings.as_deref().and_then(display_name);
                    from_table.into_iter().chain(from_strings).collect()
                },
            );
            let alternate_names = info
                .as_deref()
                .and_then(|info| info.objectForKey(&NSString::from_str("CFBundleAlternateNames")))
                .and_then(|names| names.downcast::<NSArray>().ok())
                .map(|names| {
                    names
                        .iter()
                        .filter_map(|name| name.downcast::<NSString>().ok())
                        .map(|name| name.to_string())
                        .collect()
                })
                .unwrap_or_default();
            ScannedBundle {
                path,
                bundle_id: info
                    .as_deref()
                    .and_then(|info| string(info, "CFBundleIdentifier")),
                names,
                alternate_names,
                declared_name: info.as_deref().and_then(display_name),
                version: bundle_names::named(version.as_deref()),
                installed_at: installed_at(&url),
            }
        }));
    }
    result
}

fn installed_at(path: &Path) -> Option<f64> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    // SAFETY: reading a Foundation constant.
    let key = unsafe { NSURLAddedToDirectoryDateKey };
    let values = url
        .resourceValuesForKeys_error(&NSArray::from_slice(&[key]))
        .ok()?;
    let date = values.objectForKey(key)?.downcast::<NSDate>().ok()?;
    Some(date.timeIntervalSince1970())
}

/// The Finder icon of the file at `path` as a PNG `pixels` wide and high.
pub fn file_icon_png(path: &str, pixels: f64) -> Option<Vec<u8>> {
    let icon = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path));
    image_png(&icon, NSSize::new(pixels, pixels))
}

pub(crate) fn image_png(image: &NSImage, pixels: NSSize) -> Option<Vec<u8>> {
    let mut rect = NSRect::new(NSPoint::ZERO, pixels);
    // SAFETY: AppKit can read or adjust the live proposed rectangle. No hints are passed.
    let image = unsafe { image.CGImageForProposedRect_context_hints(&mut rect, None, None) }?;
    cg_image_png(&image)
}

pub(crate) fn cg_image_png(image: &CGImage) -> Option<Vec<u8>> {
    let bitmap = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), image);
    // SAFETY: The empty dictionary contains no invalid encoding options.
    unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }
    .map(|data| data.to_vec())
}

fn bundle_path(app: &NSRunningApplication) -> Option<String> {
    let path = app.bundleURL()?.path()?.to_string();
    let resolved = std::fs::canonicalize(&path).map(|path| path.to_string_lossy().into_owned());
    Some(resolved.unwrap_or(path))
}

/// The bundle paths of the applications running now.
pub fn running_applications() -> HashSet<String> {
    NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .filter_map(|app| bundle_path(&app))
        .collect()
}

/// Calls `callback` whenever an application starts or quits, for as long as the app runs.
pub fn on_running_applications_changed(callback: impl Fn() + Clone + 'static) {
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: reading AppKit constants.
    let names = unsafe {
        [
            NSWorkspaceDidLaunchApplicationNotification,
            NSWorkspaceDidTerminateApplicationNotification,
        ]
    };
    for name in names {
        let callback = callback.clone();
        let block = RcBlock::new(move |_: NonNull<NSNotification>| callback());
        // SAFETY: the workspace posts these on the main thread and, with no queue, the block
        // runs right there. The notification centre keeps the observer and the block alive.
        unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block);
        }
    }
}

/// Opens the application at `path` itself, even when another copy of it is already running.
pub fn open_application(path: &str) {
    let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(path), true);
    let configuration = NSWorkspaceOpenConfiguration::new();
    configuration.setAllowsRunningApplicationSubstitution(false);
    let completion = RcBlock::new(|_: *mut NSRunningApplication, error: *mut NSError| {
        if !error.is_null() {
            eprintln!("Islandcast could not open the selected application");
        }
    });
    NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
        &url,
        &configuration,
        Some(&completion),
    );
}

/// What an application's hot key does: bring it forward if it is not in front, hide it if it
/// is, and open it if it is not running.
pub fn toggle_application(bundle_id: &str) {
    let bundle_id = NSString::from_str(bundle_id);
    let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&bundle_id)
        .iter()
        .next();
    if let Some(running) = &running
        && running.isActive()
    {
        running.hide();
        return;
    }
    let workspace = NSWorkspace::sharedWorkspace();
    let url = running
        .as_ref()
        .and_then(|running| running.bundleURL())
        .or_else(|| workspace.URLForApplicationWithBundleIdentifier(&bundle_id));
    if let Some(url) = url {
        // What a click in the Dock does; activating alone does none of it reliably.
        workspace.openApplicationAtURL_configuration_completionHandler(
            &url,
            &NSWorkspaceOpenConfiguration::new(),
            None,
        );
    } else if let Some(running) = running {
        // Running, but its bundle was moved or deleted since it was launched.
        running.unhide();
        running.activateWithOptions(NSApplicationActivationOptions::empty());
    }
}

/// Whether macOS knows an application with this bundle identifier, wherever it is installed.
pub fn is_application_installed(bundle_id: &str) -> bool {
    NSWorkspace::sharedWorkspace()
        .URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle_id))
        .is_some()
}

pub fn show_in_finder(path: &str) {
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    NSWorkspace::sharedWorkspace()
        .activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
}

fn instances(bundle_id: &str, path: &str) -> Vec<Retained<NSRunningApplication>> {
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle_id))
        .iter()
        .filter(|app| bundle_path(app).as_deref() == Some(path))
        .collect()
}

/// Asks the application at `path` to quit, or ends it. False when it was not running.
pub fn quit_application(bundle_id: &str, path: &str, force: bool) -> bool {
    let targets = instances(bundle_id, path);
    for app in &targets {
        if force {
            app.forceTerminate();
        } else {
            app.terminate();
        }
    }
    !targets.is_empty()
}

pub fn is_application_running(bundle_id: &str, path: &str) -> bool {
    instances(bundle_id, path)
        .iter()
        .any(|app| !app.isTerminated())
}

/// What Quit All Applications would quit: every regular application but Finder and Islandcast.
fn quit_all_candidates() -> Vec<Retained<NSRunningApplication>> {
    let own = std::process::id();
    NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .filter(|app| {
            app.activationPolicy() == NSApplicationActivationPolicy::Regular
                && u32::try_from(app.processIdentifier()).ok() != Some(own)
                && app
                    .bundleIdentifier()
                    .is_none_or(|id| id.to_string() != "com.apple.finder")
        })
        .collect()
}

/// The process IDs Quit All Applications would quit now, counted for its confirmation.
pub fn quit_all_targets() -> Vec<i32> {
    quit_all_candidates()
        .iter()
        .map(|app| app.processIdentifier())
        .collect()
}

/// Quits the confirmed `targets` that are still running, so an application opened while the
/// confirmation was up is left alone, as the source keeps the counted list
/// (Tinycast/Features/SystemActions/UI/SystemActionCoordinator.swift:116).
pub(crate) fn quit_all_applications(targets: &[i32]) {
    for app in quit_all_candidates() {
        if targets.contains(&app.processIdentifier()) {
            app.terminate();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;

    use super::*;

    thread_local! {
        pub(super) static INFO_READS: Cell<usize> = const { Cell::new(0) };
    }

    #[test]
    fn scan_reads_each_bundle_info_once_and_keeps_version_order() {
        let folder = tempfile::tempdir().unwrap();
        for (name, version) in [("First", "2.0"), ("Second", "10.0")] {
            let contents = folder.path().join(format!("{name}.app/Contents"));
            fs::create_dir_all(&contents).unwrap();
            fs::write(
                contents.join("Info.plist"),
                format!(
                    "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>\
                     <key>CFBundleIdentifier</key><string>test.apps.{name}</string>\
                     <key>CFBundleShortVersionString</key><string>{version}</string>\
                     </dict></plist>"
                ),
            )
            .unwrap();
        }
        INFO_READS.set(0);
        let bundles = scan_applications(&[folder.path().to_str().unwrap().to_owned()]);
        assert_eq!(bundles.len(), 2);
        assert_eq!(bundles[0].bundle_id.as_deref(), Some("test.apps.Second"));
        assert_eq!(bundles[0].version.as_deref(), Some("10.0"));
        assert_eq!(bundles[1].bundle_id.as_deref(), Some("test.apps.First"));
        assert_eq!(bundles[1].version.as_deref(), Some("2.0"));
        assert_eq!(INFO_READS.get(), 2);
    }
}

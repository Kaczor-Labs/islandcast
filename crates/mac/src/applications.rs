// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Model/SearchScopes.swift, the bundle reading of
// Tinycast/Features/Launcher/Service/AppIndex.swift (`scan`),
// Tinycast/Features/Launcher/Service/AppLauncher.swift and
// Tinycast/Features/Launcher/Service/RunningAppsMonitor.swift. AGPL-3.0-or-later.
//
// Changed in the port: the folders are walked with the standard library and the property
// lists are read directly instead of through `Bundle`. The scopes are the source's defaults;
// they are not yet a setting. Running applications are followed through the workspace's
// launch and quit notifications rather than key-value observing. Restarting waits in the app,
// which owns the clock, so this file only quits, asks and opens.

//! Installed applications: where they are, what they are called, and how to run them.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;

use block2::RcBlock;
use islandcast_core::launcher::bundle_names;
use islandcast_core::launcher::index::ScannedBundle;
use islandcast_core::launcher::order::standard_compare;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSApplicationActivationPolicy, NSBitmapImageFileType, NSBitmapImageRep, NSImage,
    NSRunningApplication, NSWorkspace, NSWorkspaceDidLaunchApplicationNotification,
    NSWorkspaceDidTerminateApplicationNotification, NSWorkspaceOpenConfiguration,
};
use objc2_foundation::{
    NSArray, NSDate, NSDictionary, NSError, NSLocale, NSNotification, NSPoint, NSRect, NSSize,
    NSString, NSURL, NSURLAddedToDirectoryDateKey,
};

/// Where applications are looked for.
const SCOPES: [&str; 8] = [
    "/Applications",
    "/Applications/Utilities",
    "/System/Applications",
    "/System/Applications/Utilities",
    "/System/Library/CoreServices/Applications",
    "/System/Volumes/Preboot/Cryptexes/App/System/Applications",
    "/System/Library/CoreServices/Finder.app",
    "~/Applications",
];

const EMBEDDED_APP_FOLDERS: [&str; 2] =
    ["Contents/Applications", "Contents/Developer/Applications"];

fn home() -> Option<String> {
    std::env::var("HOME").ok().filter(|home| !home.is_empty())
}

fn expand(path: &str) -> PathBuf {
    match (path.strip_prefix('~'), home()) {
        (Some(rest), Some(home)) => PathBuf::from(format!("{home}{rest}")),
        _ => PathBuf::from(path),
    }
}

/// A path with the home folder written as `~`, the way a subtitle shows it.
pub fn abbreviate_path(path: &str) -> String {
    let mut trimmed = path.trim_matches(' ');
    while trimmed.len() > 1 && trimmed.ends_with('/') {
        trimmed = &trimmed[..trimmed.len() - 1];
    }
    match home().and_then(|home| trimmed.strip_prefix(&home).map(str::to_owned)) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => trimmed.to_owned(),
    }
}

fn is_app(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "app")
}

fn app_bundles() -> Vec<PathBuf> {
    let mut result = Vec::new();
    for scope in SCOPES {
        let url = expand(scope);
        if is_app(&url) {
            if url.exists() {
                result.extend(with_embedded(url, &HashSet::new()));
            }
            continue;
        }
        result.extend(app_bundles_under(&url, 1, &HashSet::new()));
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
    for item in newest_first(items) {
        if is_app(&item) {
            result.extend(with_embedded(item, &ancestors));
        } else if subfolder_depth > 0 {
            result.extend(app_bundles_under(&item, subfolder_depth - 1, &ancestors));
        }
    }
    result
}

/// The newest version first, so it becomes the primary installation; ties in Finder's order.
fn newest_first(items: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut versioned: Vec<(PathBuf, String)> = items
        .into_iter()
        .map(|item| {
            let version = if is_app(&item) {
                info(&item).and_then(|info| string(&info, "CFBundleShortVersionString"))
            } else {
                None
            };
            (item, version.unwrap_or_default())
        })
        .collect();
    versioned.sort_by(|left, right| {
        standard_compare(&right.1, &left.1)
            .then_with(|| standard_compare(&file_name(&left.0), &file_name(&right.0)))
    });
    versioned.into_iter().map(|(item, _)| item).collect()
}

fn with_embedded(app: PathBuf, ancestors: &HashSet<PathBuf>) -> Vec<PathBuf> {
    let embedded: Vec<PathBuf> = EMBEDDED_APP_FOLDERS
        .iter()
        .flat_map(|folder| app_bundles_under(&app.join(folder), 0, ancestors))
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

/// Every installed application as the index reads it, in scan order.
pub fn scan_applications() -> Vec<ScannedBundle> {
    let languages = bundle_names::indexed_languages(&preferred_languages());
    let mut paths = HashSet::new();
    let mut result = Vec::new();
    for url in app_bundles() {
        let resolved = std::fs::canonicalize(&url).unwrap_or_else(|_| url.clone());
        let path = resolved.to_string_lossy().into_owned();
        if !paths.insert(path.clone()) {
            continue;
        }
        let info = info(&url);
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
        result.push(ScannedBundle {
            path,
            bundle_id: info
                .as_deref()
                .and_then(|info| string(info, "CFBundleIdentifier")),
            names,
            alternate_names,
            declared_name: info.as_deref().and_then(display_name),
            version: info
                .as_deref()
                .and_then(|info| string(info, "CFBundleShortVersionString"))
                .and_then(|version| bundle_names::named(Some(&version))),
            installed_at: installed_at(&url),
        });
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
    let bitmap = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &image);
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
fn quit_all_targets() -> Vec<Retained<NSRunningApplication>> {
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

pub fn quit_all_target_count() -> usize {
    quit_all_targets().len()
}

pub(crate) fn quit_all_applications() {
    for app in quit_all_targets() {
        app.terminate();
    }
}

// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Service/SettingsPaneScanner.swift. AGPL-3.0-or-later.

/// Reads macOS's installed System Settings extensions. Paths are for icons, bundle IDs for opening.
pub fn scan_system_settings() -> Vec<islandcast_core::launcher::index::Entry> {
    use islandcast_core::launcher::index::{Entry, Kind};

    let Ok(items) = std::fs::read_dir("/System/Library/ExtensionKit/Extensions") else {
        return Vec::new();
    };
    let languages = bundle_names::indexed_languages(&preferred_languages());
    items
        .filter_map(Result::ok)
        .filter_map(|item| {
            let path = item.path();
            if path.extension()?.to_str()? != "appex" {
                return None;
            }
            let info = info(&path)?;
            let settings_pane = [
                ("EXAppExtensionAttributes", "EXExtensionPointIdentifier"),
                ("NSExtension", "NSExtensionPointIdentifier"),
            ]
            .into_iter()
            .any(|(section, key)| {
                info.objectForKey(&NSString::from_str(section))
                    .and_then(|value| value.downcast::<NSDictionary>().ok())
                    .and_then(|dictionary| {
                        // SAFETY: this is a property list dictionary, whose keys are strings.
                        string(
                            unsafe { dictionary.cast_unchecked::<NSString, AnyObject>() },
                            key,
                        )
                    })
                    .as_deref()
                    == Some("com.apple.Settings.extension.ui")
            });
            if !settings_pane {
                return None;
            }
            let bundle_id = string(&info, "CFBundleIdentifier")?;
            let base = display_name(&info)?;
            let resources = path.join("Contents/Resources");
            let table = plist(&resources.join("InfoPlist.loctable"));
            let names = match bundle_id.as_str() {
                "com.apple.Battery-Settings.extension" => vec!["Battery".to_owned()],
                "com.apple.HeadphoneSettings" => vec!["Headphones".to_owned()],
                _ => bundle_names::names(
                    &base,
                    string(&info, "CFBundleDevelopmentRegion").as_deref(),
                    &languages,
                    |code| {
                        let from_table = table.as_deref().and_then(|table| {
                            let translated = table.objectForKey(&NSString::from_str(code))?;
                            let translated = translated.downcast::<NSDictionary>().ok()?;
                            // SAFETY: this is a property list dictionary, whose keys are strings.
                            display_name(unsafe {
                                translated.cast_unchecked::<NSString, AnyObject>()
                            })
                        });
                        let strings =
                            plist(&resources.join(format!("{code}.lproj/InfoPlist.strings")));
                        from_table
                            .into_iter()
                            .chain(strings.as_deref().and_then(display_name))
                            .collect()
                    },
                ),
            };
            let name = names.first().cloned().unwrap_or(base);
            let mut entry = Entry::new(path.to_string_lossy(), name, Kind::SystemSettings);
            entry.bundle_id = Some(bundle_id);
            entry.alternate_titles = names;
            Some(entry)
        })
        .collect()
}

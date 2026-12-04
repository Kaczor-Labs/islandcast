// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/{Model/FileSearchFilter,UI/FileSearchCoordinator,UI/FileSearchPreview,Settings/FileSearchSettingsView}.swift.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use block2::RcBlock;
use islandcast_core::file_search::{Filter, Hit};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSModalResponseOK, NSOpenPanel, NSPasteboard, NSPasteboardItem,
    NSRunningApplication, NSSharingService, NSSharingServicePicker, NSSharingServicePickerDelegate,
    NSWorkspace, NSWorkspaceOpenConfiguration,
};
use objc2_foundation::{
    NSArray, NSError, NSFileManager, NSItemProvider, NSObject, NSObjectProtocol, NSPoint, NSRect,
    NSRectEdge, NSSize, NSString, NSURL, NSURLVolumeLocalizedNameKey,
};
use objc2_uniform_type_identifiers::UTType;

use super::crawler::NoMaterialization;

pub fn home() -> PathBuf {
    NSFileManager::defaultManager()
        .homeDirectoryForCurrentUser()
        .to_file_path()
        .unwrap_or_default()
}

/// Reads the startup volume label for the File Search scope list.
pub fn startup_volume_name() -> Option<String> {
    objc2::rc::autoreleasepool(|_| {
        let root = NSURL::from_directory_path("/")?;
        // SAFETY: The constant is a Foundation resource key. The array holds that same type.
        let key = unsafe { NSURLVolumeLocalizedNameKey };
        root.resourceValuesForKeys_error(&NSArray::<NSString>::from_slice(&[key]))
            .ok()?
            .objectForKey(key)?
            .downcast::<NSString>()
            .ok()
            .map(|name| name.to_string())
    })
}

pub fn icon(path: &Path, pixels: u32) -> Option<Vec<u8>> {
    let _no_downloads = NoMaterialization::enter();
    objc2::rc::autoreleasepool(|_| crate::file_icon_png(path.to_str()?, f64::from(pixels)))
}

/// Test whether the guarded databases can be opened without reading their contents.
pub fn has_full_disk_access(home: &Path) -> bool {
    let guarded = "Library/Application Support/com.apple.TCC/TCC.db";
    [home.join(guarded), Path::new("/").join(guarded)]
        .into_iter()
        .any(|path| File::open(path).is_ok())
}

pub fn open_privacy_settings() {
    let url = NSString::from_str(
        "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles",
    );
    if let Some(url) = NSURL::URLWithString(&url) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

pub fn choose_folders(message: &str) -> Vec<PathBuf> {
    let Some(mtm) = MainThreadMarker::new() else {
        return Vec::new();
    };
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseDirectories(true);
    panel.setCanChooseFiles(false);
    panel.setAllowsMultipleSelection(true);
    panel.setMessage(Some(&NSString::from_str(message)));
    panel.setPrompt(Some(&NSString::from_str("Add")));
    NSApplication::sharedApplication(mtm).activate();
    if panel.runModal() != NSModalResponseOK {
        return Vec::new();
    }
    panel
        .URLs()
        .iter()
        .filter_map(|url| url.to_file_path())
        .collect()
}

pub fn open(hit: &Hit, done: impl Fn(Option<String>) + Send + Sync + 'static) {
    let Some(url) = NSURL::from_path(&hit.path, hit.directory, None) else {
        done(Some("The file path is invalid.".to_owned()));
        return;
    };
    let reply = RcBlock::new(move |_: *mut NSRunningApplication, error: *mut NSError| {
        // SAFETY: Workspace keeps the error alive for the duration of its completion callback.
        let message =
            unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string());
        done(message);
    });
    NSWorkspace::sharedWorkspace().openURL_configuration_completionHandler(
        &url,
        &NSWorkspaceOpenConfiguration::configuration(),
        Some(&reply),
    );
}

pub fn reveal(hit: &Hit) {
    if let Some(url) = NSURL::from_path(&hit.path, hit.directory, None) {
        NSWorkspace::sharedWorkspace()
            .activateFileViewerSelectingURLs(&NSArray::<NSURL>::from_slice(&[&url]));
    }
}

pub fn trash(hit: &Hit) -> Result<(), String> {
    let url = NSURL::from_path(&hit.path, hit.directory, None)
        .ok_or_else(|| "The file path is invalid.".to_owned())?;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|error| error.localizedDescription().to_string())
}

pub fn copy_file(hit: &Hit) -> Option<isize> {
    let url = NSURL::from_path(&hit.path, hit.directory, None)?;
    let item = NSPasteboardItem::new();
    let absolute_url = url.absoluteString()?;
    if !item.setString_forType(&absolute_url, &NSString::from_str("public.file-url"))
        || !item.setString_forType(
            &NSString::from_str(&hit.path.to_string_lossy()),
            &NSString::from_str("public.utf8-plain-text"),
        )
    {
        return None;
    }
    let board = NSPasteboard::generalPasteboard();
    let generation = board.clearContents();
    let objects = NSArray::from_retained_slice(&[ProtocolObject::from_retained(item)]);
    board.writeObjects(&objects).then_some(generation)
}

type ShareCompletion = RefCell<Option<Box<dyn FnOnce(bool)>>>;

define_class!(
    // SAFETY: The picker calls this delegate on the main thread while it is retained.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ShareCompletion]
    #[name = "IslandcastFileShareDelegate"]
    struct ShareDelegate;

    unsafe impl NSObjectProtocol for ShareDelegate {}

    unsafe impl NSSharingServicePickerDelegate for ShareDelegate {
        #[unsafe(method(sharingServicePicker:didChooseSharingService:))]
        fn finished(&self, _: &NSSharingServicePicker, service: Option<&NSSharingService>) {
            if let Some(done) = self.ivars().take() {
                done(service.is_none());
            }
        }
    }
);

/// Retains the operating system's share popover and its delegate while it is visible.
pub struct SharePicker {
    picker: Retained<NSSharingServicePicker>,
    _delegate: Retained<ShareDelegate>,
}

impl SharePicker {
    pub fn show(
        hit: &Hit,
        panel: &crate::Panel,
        done: impl FnOnce(bool) + 'static,
    ) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let view = panel.window.contentView()?;
        let url = NSURL::from_path(&hit.path, hit.directory, None)?;
        // SAFETY: The NSURL is retained for the duration of the initializer.
        let provider =
            unsafe { NSItemProvider::initWithContentsOfURL(NSItemProvider::alloc(), Some(&url)) }?;
        // SAFETY: The picker accepts NSItemProviders. NSObject initializes the delegate after
        // objc2 has initialized its Rust ivar.
        let (picker, delegate): (_, Retained<ShareDelegate>) = unsafe {
            (
                NSSharingServicePicker::initWithItems(
                    NSSharingServicePicker::alloc(),
                    &NSArray::from_slice(&[provider.as_ref()]),
                ),
                msg_send![
                    super(ShareDelegate::alloc(mtm).set_ivars(RefCell::new(Some(Box::new(done))))),
                    init
                ],
            )
        };
        picker.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let bounds = view.bounds();
        picker.showRelativeToRect_ofView_preferredEdge(
            NSRect::new(
                NSPoint::new(bounds.size.width, bounds.size.height / 2.0),
                NSSize::ZERO,
            ),
            &view,
            NSRectEdge::MaxX,
        );
        Some(Self {
            picker,
            _delegate: delegate,
        })
    }
}

impl Drop for SharePicker {
    fn drop(&mut self) {
        self.picker.setDelegate(None);
        self.picker.close();
    }
}

pub(super) struct TypeFilter {
    filter: Filter,
    cache: HashMap<(String, bool), bool>,
}

impl TypeFilter {
    pub fn new(filter: Filter) -> Self {
        Self {
            filter,
            cache: HashMap::new(),
        }
    }

    pub fn accepts(&mut self, name: &str, directory: bool) -> bool {
        if self.filter == Filter::All {
            return true;
        }
        if self.filter == Filter::Folders && !directory {
            return false;
        }
        let extension = Path::new(name)
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("");
        let key = (extension.to_ascii_lowercase(), directory);
        *self
            .cache
            .entry(key)
            .or_insert_with_key(|(extension, directory)| {
                let kind = content_type(extension, *directory);
                let parents: &[&str] = match self.filter {
                    Filter::All => return true,
                    Filter::Folders => &["public.folder"],
                    Filter::Documents => &[
                        "public.text",
                        "public.composite-content",
                        "public.spreadsheet",
                        "public.presentation",
                        "com.adobe.pdf",
                    ],
                    Filter::Images => &["public.image"],
                    Filter::Audio => &["public.audio"],
                    Filter::Video => &["public.movie"],
                    Filter::Archives => &["public.archive"],
                };
                kind.is_some_and(|kind| parents.iter().any(|parent| conforms(&kind, parent)))
            })
    }
}

pub(super) fn type_id(identifier: &str) -> Option<Retained<UTType>> {
    UTType::typeWithIdentifier(&NSString::from_str(identifier))
}

pub(super) fn conforms(kind: &UTType, parent: &str) -> bool {
    type_id(parent).is_some_and(|parent| kind.conformsToType(&parent))
}

pub(super) fn content_type(extension: &str, directory: bool) -> Option<Retained<UTType>> {
    let extension = NSString::from_str(extension);
    if directory {
        let package = type_id("com.apple.package")?;
        UTType::typeWithFilenameExtension_conformingToType(&extension, &package)
            .filter(|kind| kind.isDeclared())
            .or_else(|| type_id("public.folder"))
    } else {
        UTType::typeWithFilenameExtension(&extension)
    }
}

/// The Information block's file system metadata.
#[derive(Debug, Default)]
pub struct Details {
    pub kind: Option<String>,
    pub size: Option<u64>,
    pub created: Option<SystemTime>,
    pub modified: Option<SystemTime>,
}

pub fn details(hit: &Hit) -> Details {
    let _no_downloads = NoMaterialization::enter();
    let extension = hit
        .path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("");
    let kind = content_type(extension, hit.directory)
        .and_then(|kind| kind.localizedDescription())
        .map(|name| {
            let name = name.to_string();
            let mut chars = name.chars();
            chars
                .next()
                .into_iter()
                .flat_map(char::to_uppercase)
                .chain(chars)
                .collect()
        });
    let metadata = fs::metadata(&hit.path).ok();
    Details {
        kind,
        size: metadata
            .as_ref()
            .filter(|_| !hit.directory)
            .map(fs::Metadata::len),
        created: metadata.as_ref().and_then(|meta| meta.created().ok()),
        modified: metadata.and_then(|meta| meta.modified().ok()),
    }
}

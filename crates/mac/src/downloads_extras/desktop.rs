//! Clipboard, Automation, AirDrop and pickers used by launcher commands.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Duration;

use islandcast_core::downloads_extras::Cancellation;
use islandcast_core::downloads_extras::small_tools::{
    ClipboardVisibility, Error, System, air_drop_sent,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSModalPanelWindowLevel, NSModalResponseOK,
    NSOpenPanel, NSPasteboard, NSPasteboardTypeString, NSRunningApplication, NSSharingService,
    NSSharingServiceDelegate, NSSharingServiceNameSendViaAirDrop, NSWorkspace,
};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventSendOptions, NSArray, NSData, NSError, NSObject,
    NSObjectProtocol, NSString, NSURL, ns_string,
};
use objc2_uniform_type_identifiers::UTType;

use super::{process, web};

thread_local! {
    static PICKING: Cell<bool> = const { Cell::new(false) };
}

/// Reads the general pasteboard's string when it has one.
pub fn clipboard_text() -> Option<String> {
    // SAFETY: this is the immutable system constant for plain text.
    let text_type = unsafe { NSPasteboardTypeString };
    NSPasteboard::generalPasteboard()
        .stringForType(text_type)
        .map(|value| value.to_string())
}

/// Writes a single string with an optional concealed clipboard marker.
pub fn copy(value: &str, visibility: ClipboardVisibility) -> Result<(), Error> {
    let board = NSPasteboard::generalPasteboard();
    // SAFETY: this is the immutable system constant for plain text.
    let text_type = unsafe { NSPasteboardTypeString };
    let concealed = ns_string!("org.nspasteboard.ConcealedType");
    board.clearContents();
    if visibility == ClipboardVisibility::Concealed {
        // SAFETY: types are real pasteboard type strings and no owner is needed for immediate data.
        unsafe {
            board.declareTypes_owner(&NSArray::from_slice(&[text_type, concealed]), None);
        }
        if !board.setData_forType(Some(&NSData::new()), concealed) {
            return Err(Error::Clipboard);
        }
    }
    if board.setString_forType(&NSString::from_str(value), text_type) {
        Ok(())
    } else {
        Err(Error::Clipboard)
    }
}

/// The platform implementation for password generation and link shortening.
#[derive(Clone, Copy, Debug, Default)]
pub struct SmallTools;

impl System for SmallTools {
    fn clipboard(&mut self) -> Option<String> {
        clipboard_text()
    }
    fn copy(&mut self, value: &str, visibility: ClipboardVisibility) -> Result<(), Error> {
        copy(value, visibility)
    }

    fn browser_url(&mut self, cancellation: &Cancellation) -> Result<Option<String>, Error> {
        let Some(app) = NSWorkspace::sharedWorkspace().menuBarOwningApplication() else {
            return Ok(None);
        };
        let Some(id) = app.bundleIdentifier().map(|id| id.to_string()) else {
            return Ok(None);
        };
        let path: &[Hop] = match id.as_str() {
            "com.apple.Safari" | "com.apple.SafariTechnologyPreview" => {
                &[Hop::First(*b"docu"), Hop::Property(*b"pURL")]
            }
            "com.google.Chrome"
            | "com.google.Chrome.canary"
            | "com.brave.Browser"
            | "com.microsoft.edgemac"
            | "company.thebrowser.Browser"
            | "com.vivaldi.Vivaldi"
            | "com.operasoftware.Opera"
            | "org.chromium.Chromium" => &[
                Hop::First(*b"cwin"),
                Hop::Property(*b"acTa"),
                Hop::Property(*b"URL "),
            ],
            _ => return Ok(None),
        };
        let values = read_event(
            &id,
            path,
            NSAppleEventDescriptor::nullDescriptor(),
            Error::BrowserAutomation,
            cancellation,
        )?;
        Ok(values
            .first()
            .and_then(|value| value.stringValue())
            .map(|value| value.to_string()))
    }

    fn shorten(
        &mut self,
        request: &str,
        cancellation: &Cancellation,
    ) -> Result<(u16, Vec<u8>), Error> {
        let url = url::Url::parse(request).map_err(|_| Error::NoLink)?;
        if url.scheme() != "https"
            || url.host_str() != Some("tinyurl.com")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
            || url.path() != "/api-create.php"
        {
            return Err(Error::NoLink);
        }
        let reply = web::http(
            request,
            Duration::from_secs(10),
            16 * 1024,
            cancellation,
            &[],
        )
        .map_err(|error| match error {
            web::Error::Process(process::Error::Cancelled) => Error::Cancelled,
            web::Error::Process(process::Error::Timeout) => Error::Timeout,
            _ => Error::Unavailable,
        })?;
        Ok((reply.status, reply.body))
    }
}

#[derive(Clone, Copy)]
enum Hop {
    Property([u8; 4]),
    First([u8; 4]),
}

fn code(text: [u8; 4]) -> u32 {
    u32::from_be_bytes(text)
}

fn read_event(
    bundle: &str,
    path: &[Hop],
    root: Retained<NSAppleEventDescriptor>,
    denied: Error,
    cancellation: &Cancellation,
) -> Result<Vec<Retained<NSAppleEventDescriptor>>, Error> {
    if cancellation.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let mut object = root;
    for hop in path {
        let (want, form, selection) = match hop {
            Hop::Property(name) => (
                *b"prop",
                *b"prop",
                NSAppleEventDescriptor::descriptorWithTypeCode(code(*name)),
            ),
            Hop::First(kind) => (
                *kind,
                *b"indx",
                NSAppleEventDescriptor::descriptorWithInt32(1),
            ),
        };
        let record = NSAppleEventDescriptor::recordDescriptor();
        record.setDescriptor_forKeyword(&object, code(*b"from"));
        record.setDescriptor_forKeyword(
            &NSAppleEventDescriptor::descriptorWithTypeCode(code(want)),
            code(*b"want"),
        );
        record.setDescriptor_forKeyword(
            &NSAppleEventDescriptor::descriptorWithEnumCode(code(form)),
            code(*b"form"),
        );
        record.setDescriptor_forKeyword(&selection, code(*b"seld"));
        let Some(next) = record.coerceToDescriptorType(code(*b"obj ")) else {
            return Ok(Vec::new());
        };
        object = next;
    }
    let target =
        NSAppleEventDescriptor::descriptorWithBundleIdentifier(&NSString::from_str(bundle));
    let event = NSAppleEventDescriptor::appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
        code(*b"core"), code(*b"getd"), Some(&target), -1, 0,
    );
    event.setParamDescriptor_forKeyword(&object, code(*b"----"));
    let reply =
        event.sendEventWithOptions_timeout_error(NSAppleEventSendOptions::DefaultOptions, 5.0);
    if cancellation.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let status = match &reply {
        Ok(reply) => reply
            .paramDescriptorForKeyword(code(*b"errn"))
            .map_or(0, |value| {
                isize::try_from(value.int32Value()).unwrap_or_default()
            }),
        Err(error) => error.code(),
    };
    match status {
        -1743 | -1744 => return Err(denied),
        -1712 => return Err(Error::Timeout),
        0 => {}
        _ => return Ok(Vec::new()),
    }
    let Some(answer) = reply
        .ok()
        .and_then(|reply| reply.paramDescriptorForKeyword(code(*b"----")))
    else {
        return Ok(Vec::new());
    };
    if answer.descriptorType() == code(*b"list") {
        Ok((1..=answer.numberOfItems())
            .filter_map(|index| answer.descriptorAtIndex(index))
            .collect())
    } else {
        Ok(vec![answer])
    }
}

/// Reads the selected Finder paths through the current user's Automation grant.
pub fn finder_selection(cancellation: &Cancellation) -> Result<Vec<PathBuf>, Error> {
    const FINDER: &str = "com.apple.finder";
    let selection = read_event(
        FINDER,
        &[Hop::Property(*b"sele")],
        NSAppleEventDescriptor::nullDescriptor(),
        Error::FinderAutomation,
        cancellation,
    )?;
    let mut files = Vec::new();
    for item in selection {
        let values = read_event(
            FINDER,
            &[Hop::Property(*b"pURL")],
            item,
            Error::FinderAutomation,
            cancellation,
        )?;
        files.extend(values.into_iter().filter_map(|value| {
            let url = value.stringValue()?;
            url::Url::parse(&url.to_string()).ok()?.to_file_path().ok()
        }));
    }
    if files.is_empty() {
        Err(Error::EmptySelection)
    } else {
        Ok(files)
    }
}

type Completion = Box<dyn FnOnce(Result<String, Error>)>;

struct ShareState {
    completion: RefCell<Option<Completion>>,
    selection: Vec<PathBuf>,
    cancellation: Cancellation,
}

define_class!(
    // SAFETY: the object owns its Rust state and AppKit only invokes the delegate on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ShareState]
    struct ShareDelegate;

    // SAFETY: the Objective-C superclass implements NSObjectProtocol.
    unsafe impl NSObjectProtocol for ShareDelegate {}

    // SAFETY: callbacks use the exact AppKit selectors and parameter types.
    unsafe impl NSSharingServiceDelegate for ShareDelegate {
        #[unsafe(method(sharingService:didShareItems:))]
        fn shared(&self, _service: &NSSharingService, _items: &NSArray<AnyObject>) {
            self.finish(air_drop_sent(&self.ivars().selection));
        }

        #[unsafe(method(sharingService:didFailToShareItems:error:))]
        fn failed(
            &self,
            _service: &NSSharingService,
            _items: &NSArray<AnyObject>,
            error: &NSError,
        ) {
            self.finish(Err(if error.code() == 3072 {
                Error::AirDropCancelled
            } else {
                Error::AirDrop
            }));
        }
    }
);

impl ShareDelegate {
    fn finish(&self, result: Result<String, Error>) {
        let completion = self.ivars().completion.borrow_mut().take();
        if let Some(completion) = completion
            && !self.ivars().cancellation.is_cancelled()
        {
            completion(result);
        }
    }
}

/// Retains the active share operation until AppKit reports the result.
pub struct AirDrop {
    service: Retained<NSSharingService>,
    _delegate: Retained<ShareDelegate>,
}

impl std::fmt::Debug for AirDrop {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("AirDrop").finish_non_exhaustive()
    }
}

impl Drop for AirDrop {
    fn drop(&mut self) {
        self.service.setDelegate(None);
    }
}

/// Presents the system AirDrop sheet for a selection on the main thread.
pub fn air_drop(
    selection: Vec<PathBuf>,
    cancellation: Cancellation,
    completion: impl FnOnce(Result<String, Error>) + 'static,
) -> Result<AirDrop, Error> {
    let mtm = MainThreadMarker::new().ok_or(Error::AirDrop)?;
    if cancellation.is_cancelled() {
        return Err(Error::Cancelled);
    }
    if selection.is_empty() {
        return Err(Error::EmptySelection);
    }
    let urls: Vec<Retained<AnyObject>> = selection
        .iter()
        .map(|path| {
            NSURL::from_file_path(path)
                .map(Retained::into_super)
                .map(Retained::into_super)
        })
        .collect::<Option<_>>()
        .ok_or(Error::AirDrop)?;
    let urls = NSArray::from_retained_slice(&urls);
    // SAFETY: this name is a static AppKit constant identifying the AirDrop service.
    let name = unsafe { NSSharingServiceNameSendViaAirDrop };
    let service = NSSharingService::sharingServiceNamed(name).ok_or(Error::AirDrop)?;
    // SAFETY: every item is an NSURL pointing to a local file.
    if !unsafe { service.canPerformWithItems(Some(&urls)) } {
        return Err(Error::AirDrop);
    }
    let delegate = ShareDelegate::alloc(mtm).set_ivars(ShareState {
        completion: RefCell::new(Some(Box::new(completion))),
        selection,
        cancellation,
    });
    // SAFETY: initializing the NSObject superclass of an allocated delegate.
    let delegate: Retained<ShareDelegate> = unsafe { msg_send![super(delegate), init] };
    service.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    // SAFETY: canPerformWithItems accepted the same NSURL array and we are on the main thread.
    NSApplication::sharedApplication(mtm).activate();
    unsafe {
        service.performWithItems(&urls);
    }
    Ok(AirDrop {
        service,
        _delegate: delegate,
    })
}

/// Opens one system file picker for local torrent files.
pub fn choose_torrent_files() -> Vec<PathBuf> {
    picker(Picker::Torrents)
}

/// Opens one system folder picker and permits creating a folder.
pub fn choose_markdown_folder() -> Option<PathBuf> {
    picker(Picker::Folder).into_iter().next()
}

enum Picker {
    Torrents,
    Folder,
}

fn picker(kind: Picker) -> Vec<PathBuf> {
    let Some(mtm) = MainThreadMarker::new() else {
        return Vec::new();
    };
    if PICKING.with(|state| state.replace(true)) {
        return Vec::new();
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            PICKING.with(|state| state.set(false));
        }
    }
    let _reset = Reset;
    let app = NSApplication::sharedApplication(mtm);
    if app.modalWindow().is_some() {
        return Vec::new();
    }
    let previous = (!app.isActive())
        .then(|| NSWorkspace::sharedWorkspace().menuBarOwningApplication())
        .flatten();
    let panel = NSOpenPanel::openPanel(mtm);
    let multiple = matches!(kind, Picker::Torrents);
    panel.setAllowsMultipleSelection(multiple);
    panel.setCanChooseDirectories(!multiple);
    panel.setCanChooseFiles(multiple);
    panel.setCanCreateDirectories(!multiple);
    if multiple {
        let torrent = UTType::importedTypeWithIdentifier(ns_string!("org.bittorrent.torrent"));
        panel.setAllowedContentTypes(&NSArray::from_retained_slice(&[torrent]));
    }
    panel.setLevel(NSModalPanelWindowLevel);
    app.activate();
    panel.makeKeyAndOrderFront(None);
    let response = panel.runModal();
    if let Some(previous) = previous
        && app.isActive()
        && app.modalWindow().is_none()
    {
        app.yieldActivationToApplication(&previous);
        let _ = previous.activateFromApplication_options(
            &NSRunningApplication::currentApplication(),
            NSApplicationActivationOptions::empty(),
        );
    }
    if response == NSModalResponseOK {
        panel
            .URLs()
            .iter()
            .filter_map(|url| url.to_file_path())
            .collect()
    } else {
        Vec::new()
    }
}

/// Reveals an existing output in Finder in response to a user action.
pub fn reveal(path: &Path) {
    if path.exists()
        && let Some(url) = NSURL::from_file_path(path)
    {
        NSWorkspace::sharedWorkspace()
            .activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
    }
}

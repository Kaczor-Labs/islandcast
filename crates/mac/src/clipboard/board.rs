// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Platform/PasteboardFiles.swift and Tinycast/Features/Clipboard/Service/{ClipboardManager,Paster}.swift.

use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use islandcast_core::clipboard::{
    Board, BoardError, BoardItem, BoardWrite, CaptureEnvironment, FileKind, Flavor, Format,
    WriteOrigin,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSAttributedStringAppKitDocumentFormats, NSPasteboard, NSPasteboardItem, NSPasteboardWriting,
    NSWorkspace,
};
use objc2_foundation::{NSArray, NSAttributedString, NSData, NSHomeDirectory, NSString, NSURL};
use objc2_uniform_type_identifiers::UTType;

const INTERNAL_TYPE: &str = "com.islandcast.clipboard.internal";
const TEXT: &str = "public.utf8-plain-text";
const FILE: &str = "public.file-url";
const URL: &str = "public.url";
const TITLE: &str = "public.url-name";
const PNG: &str = "public.png";

/// Main-thread access to the general clipboard, with no native handles in its API.
#[derive(Debug)]
pub struct MacBoard(PhantomData<Rc<()>>);

impl MacBoard {
    /// Returns a board adapter on the main thread.
    pub fn main_thread() -> Option<Self> {
        MainThreadMarker::new().map(|_| Self(PhantomData))
    }

    fn item(index: usize) -> Option<Retained<NSPasteboardItem>> {
        let items = NSPasteboard::generalPasteboard().pasteboardItems()?;
        (index < items.count()).then(|| items.objectAtIndex(index))
    }

    pub(super) fn bounded_bytes(
        &self,
        index: usize,
        flavor: &Flavor,
        maximum: usize,
    ) -> Result<Option<Vec<u8>>, islandcast_core::clipboard::ImageSaveError> {
        let data =
            Self::item(index).and_then(|item| item.dataForType(&NSString::from_str(&flavor.name)));
        let Some(data) = data else {
            return Ok(None);
        };
        if data.len() > maximum {
            return Err(islandcast_core::clipboard::ImageSaveError::TooLarge);
        }
        Ok(Some(data.to_vec()))
    }

    fn write(
        &mut self,
        expected: Option<i64>,
        value: &BoardWrite,
        origin: WriteOrigin,
    ) -> Result<i64, BoardError> {
        let items = native_values(value).ok_or(BoardError::Write)?;
        let mut native: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = Vec::new();
        for values in items {
            let item = NSPasteboardItem::new();
            for (flavor, data) in values {
                if !item.setData_forType(
                    &NSData::with_bytes(data.as_ref()),
                    &NSString::from_str(&flavor),
                ) {
                    return Err(BoardError::Write);
                }
            }
            if origin == WriteOrigin::Internal
                && !item
                    .setData_forType(&NSData::with_bytes(&[]), &NSString::from_str(INTERNAL_TYPE))
            {
                return Err(BoardError::Write);
            }
            native.push(ProtocolObject::from_retained(item));
        }
        let board = NSPasteboard::generalPasteboard();
        if expected.is_some_and(|version| version != board.changeCount() as i64) {
            return Err(BoardError::Changed);
        }
        let cleared = board.clearContents() as i64;
        if !native.is_empty() && !board.writeObjects(&NSArray::from_retained_slice(&native)) {
            return if board.changeCount() as i64 == cleared {
                Err(BoardError::WriteChanged(cleared))
            } else {
                Err(BoardError::Changed)
            };
        }
        Ok(board.changeCount() as i64)
    }
}

impl Board for MacBoard {
    fn version(&self) -> i64 {
        NSPasteboard::generalPasteboard().changeCount() as i64
    }

    fn privacy_marked(&self) -> bool {
        NSPasteboard::generalPasteboard()
            .types()
            .is_some_and(|types| {
                types.iter().any(|name| {
                    matches!(
                        name.to_string().as_str(),
                        INTERNAL_TYPE
                            | "org.nspasteboard.ConcealedType"
                            | "org.nspasteboard.TransientType"
                            | "com.apple.is-sensitive"
                    )
                })
            })
    }

    fn items(&self) -> Vec<BoardItem> {
        NSPasteboard::generalPasteboard()
            .pasteboardItems()
            .map_or_else(Vec::new, |items| {
                items
                    .iter()
                    .map(|item| BoardItem {
                        flavors: item
                            .types()
                            .iter()
                            .map(|name| {
                                let name = name.to_string();
                                let format = classify(&name);
                                Flavor { name, format }
                            })
                            .collect(),
                    })
                    .collect()
            })
    }

    fn text(&self, index: usize, flavor: &Flavor) -> Option<String> {
        let item = Self::item(index)?;
        let flavor = NSString::from_str(&flavor.name);
        item.stringForType(&flavor)
            .map(|value| value.to_string())
            .or_else(|| String::from_utf8(item.dataForType(&flavor)?.to_vec()).ok())
    }

    fn data(&self, index: usize, flavor: &Flavor) -> Option<Vec<u8>> {
        let item = Self::item(index)?;
        Some(
            item.dataForType(&NSString::from_str(&flavor.name))?
                .to_vec(),
        )
    }

    fn rich_text(&self, index: usize, flavor: &Flavor, limit: Option<usize>) -> Option<String> {
        let data = Self::item(index)?.dataForType(&NSString::from_str(&flavor.name))?;
        if limit.is_some_and(|limit| data.len() > limit) {
            return None;
        }
        let object = NSAttributedString::alloc();
        let attributes = None;
        // SAFETY: data outlives the import, no out parameter is requested, and we are on the main thread.
        let attributed = unsafe {
            match flavor.format {
                Format::Rtf => {
                    NSAttributedString::initWithRTF_documentAttributes(object, &data, attributes)
                }
                Format::Rtfd => {
                    NSAttributedString::initWithRTFD_documentAttributes(object, &data, attributes)
                }
                Format::Html => {
                    NSAttributedString::initWithHTML_documentAttributes(object, &data, attributes)
                }
                _ => None,
            }
        }?;
        Some(attributed.string().to_string())
    }

    fn write(&mut self, value: &BoardWrite, origin: WriteOrigin) -> Result<i64, BoardError> {
        self.write(None, value, origin)
    }

    fn replace(
        &mut self,
        version: i64,
        value: &BoardWrite,
        origin: WriteOrigin,
    ) -> Result<i64, BoardError> {
        self.write(Some(version), value, origin)
    }

    fn capture_png(&self, format: Format, bytes: Vec<u8>) -> Option<Vec<u8>> {
        super::encode_capture(format, bytes)
    }

    fn source(&self) -> Option<String> {
        Some(
            NSWorkspace::sharedWorkspace()
                .frontmostApplication()?
                .bundleIdentifier()?
                .to_string(),
        )
    }

    fn media_filename(&self, name: &str) -> bool {
        let Some(extension) = Path::new(name).extension().and_then(|value| value.to_str()) else {
            return false;
        };
        UTType::typeWithFilenameExtension(&NSString::from_str(extension)).is_some_and(|kind| {
            [
                "public.image",
                "public.audiovisual-content",
                "com.adobe.pdf",
            ]
            .iter()
            .any(|parent| conforms(&kind, parent))
        })
    }
}

/// Returns the current home directory with Foundation's user resolution.
pub fn home_directory() -> PathBuf {
    PathBuf::from(NSHomeDirectory().to_string())
}

/// Returns macOS cache and scratch locations that must not become history file rows.
pub fn capture_environment() -> CaptureEnvironment {
    let home = home_directory();
    CaptureEnvironment {
        volatile_roots: vec![
            "/tmp".into(),
            "/var/tmp".into(),
            "/var/folders".into(),
            home.join("Library/Caches"),
        ],
        containers: Some(home.join("Library/Containers")),
    }
}

/// Classifies a referenced path by its extension, preserving the kind of a missing file.
pub fn file_kind(path: &Path) -> FileKind {
    let Some(extension) = path.extension().and_then(|extension| extension.to_str()) else {
        return FileKind::Other;
    };
    let Some(kind) = UTType::typeWithFilenameExtension(&NSString::from_str(extension)) else {
        return FileKind::Other;
    };
    [
        ("public.image", FileKind::Image),
        ("public.movie", FileKind::Movie),
        ("public.audio", FileKind::Audio),
        ("com.adobe.pdf", FileKind::Pdf),
    ]
    .into_iter()
    .find(|(parent, _)| conforms(&kind, parent))
    .map_or(FileKind::Other, |(_, kind)| kind)
}

pub(super) fn file_url(path: &Path) -> Option<Retained<NSURL>> {
    if !path.is_absolute() {
        return None;
    }
    Some(NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?)))
}

type NativeValues<'a> = Vec<Vec<(String, std::borrow::Cow<'a, [u8]>)>>;

fn native_values(value: &BoardWrite) -> Option<NativeValues<'_>> {
    use std::borrow::Cow;
    let text = |value: &str| (TEXT.to_owned(), Cow::Owned(value.as_bytes().to_vec()));
    let file = |path: &Path| {
        Some((
            FILE.to_owned(),
            Cow::Owned(file_url(path)?.dataRepresentation().to_vec()),
        ))
    };
    let values = match value {
        BoardWrite::Text(value) => vec![text(value)],
        BoardWrite::File(path) => vec![file(path)?, text(path.to_str()?)],
        BoardWrite::Image { path, png } => {
            vec![(PNG.into(), Cow::Borrowed(png.as_slice())), file(path)?]
        }
        BoardWrite::Link {
            url,
            url_flavor,
            title,
        } => {
            let mut types = vec![text(url)];
            if *url_flavor {
                types.push((URL.into(), Cow::Borrowed(url.as_bytes())));
            }
            if let Some(title) = title {
                types.push((TITLE.into(), Cow::Borrowed(title.as_bytes())));
            }
            types
        }
        BoardWrite::Restore(items) => {
            return Some(
                items
                    .iter()
                    .map(|item| {
                        item.iter()
                            .map(|(flavor, bytes)| {
                                (flavor.clone(), Cow::Borrowed(bytes.as_slice()))
                            })
                            .collect()
                    })
                    .collect(),
            );
        }
    };
    Some(vec![values])
}

fn classify(name: &str) -> Format {
    match name {
        INTERNAL_TYPE => Format::Internal,
        "org.nspasteboard.ConcealedType"
        | "org.nspasteboard.TransientType"
        | "com.apple.is-sensitive" => Format::Sensitive,
        TEXT
        | "public.utf16-plain-text"
        | "public.utf16-external-plain-text"
        | "NSStringPboardType" => Format::PlainText,
        FILE => Format::FileUrl,
        "NSFilenamesPboardType"
        | "NSFileContentsPboardType"
        | "NSFilesPromisePboardType"
        | "Apple files promise pasteboard type"
        | "com.apple.NSFilePromiseItemMetaData"
        | "com.apple.pasteboard.promised-file-url" => Format::FilePromise,
        URL | "NSURLPboardType" => Format::Url,
        TITLE => Format::UrlTitle,
        PNG => Format::Png,
        "public.tiff" => Format::Tiff,
        "com.adobe.pdf" => Format::Pdf,
        "public.rtf" => Format::Rtf,
        "com.apple.rtfd" | "com.apple.flat-rtfd" => Format::Rtfd,
        "public.html" => Format::Html,
        _ => {
            let Some(kind) = UTType::typeWithIdentifier(&NSString::from_str(name)) else {
                return Format::OtherUndeclared;
            };
            if conforms(&kind, "public.file-url") {
                Format::FileUrl
            } else if conforms(&kind, "public.image") {
                Format::Image
            } else if conforms(&kind, "public.audiovisual-content") {
                Format::Media
            } else if conforms(&kind, "com.adobe.pdf") {
                Format::Pdf
            } else if conforms(&kind, "public.rtf") {
                Format::Rtf
            } else if conforms(&kind, "com.apple.rtfd") || conforms(&kind, "com.apple.flat-rtfd") {
                Format::Rtfd
            } else if kind.isDeclared() {
                Format::OtherDeclared
            } else {
                Format::OtherUndeclared
            }
        }
    }
}

fn conforms(kind: &UTType, parent: &str) -> bool {
    UTType::typeWithIdentifier(&NSString::from_str(parent))
        .is_some_and(|parent| kind.conformsToType(&parent))
}

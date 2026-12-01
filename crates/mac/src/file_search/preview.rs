// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/{Model/FileSearchPreviewKind,UI/FileSearchSurface,UI/QuickLookSurface,UI/PDFSurface,UI/FileSearchMediaPlayer}.swift.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::SystemTime;

use islandcast_core::{Rect, file_search::Hit};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::NSView;
use objc2_av_foundation::{AVLayerVideoGravityResizeAspect, AVPlayer};
use objc2_av_kit::{AVPlayerView, AVPlayerViewControlsStyle};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSURL};
use objc2_pdf_kit::{PDFDisplayMode, PDFDocument, PDFView};
use objc2_quick_look_ui::{QLPreviewView, QLPreviewViewStyle};

use super::crawler::NoMaterialization;
use super::workspace::conforms;
use super::{Details, details};
use objc2_foundation::NSString;
use objc2_uniform_type_identifiers::UTType;

const HEAD_LIMIT: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    QuickLook,
    Pdf,
    Media,
    Text,
}

/// The expensive reads are performed once per selected file, on a worker thread.
#[derive(Debug)]
pub struct Inspection {
    pub details: Details,
    pub kind: Kind,
    pub text: Option<String>,
}

pub fn inspect(hit: &Hit) -> Inspection {
    autoreleasepool(|_| {
        let details = details(hit);
        if hit.directory {
            return Inspection {
                details,
                kind: Kind::QuickLook,
                text: None,
            };
        }
        let extension = hit
            .path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("");
        let declared = UTType::typeWithFilenameExtension(&NSString::from_str(extension));
        let kind = declared.as_ref().map_or(Kind::QuickLook, |kind| {
            if conforms(kind, "com.adobe.pdf") {
                Kind::Pdf
            } else if conforms(kind, "public.movie") || conforms(kind, "public.audio") {
                Kind::Media
            } else {
                Kind::QuickLook
            }
        });
        let sniff = declared.as_ref().is_none_or(|kind| {
            kind.isDynamic() || conforms(kind, "public.mpeg-2-transport-stream")
        });
        let text = sniff.then(|| read_text(&hit.path)).flatten();
        Inspection {
            details,
            kind: if text.is_some() { Kind::Text } else { kind },
            text,
        }
    })
}

fn read_text(path: &Path) -> Option<String> {
    let _no_downloads = NoMaterialization::enter();
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(HEAD_LIMIT as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.contains(&0) {
        return None;
    }
    match std::str::from_utf8(&bytes) {
        Ok(text) => Some(text.to_owned()),
        Err(error) if error.error_len().is_none() && bytes.len() == HEAD_LIMIT => {
            Some(String::from_utf8_lossy(&bytes).into_owned())
        }
        Err(_) => None,
    }
}

pub fn stamp(time: SystemTime) -> String {
    let local: chrono::DateTime<chrono::Local> = time.into();
    let today = chrono::Local::now().date_naive();
    let day = match (today - local.date_naive()).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        -1 => "Tomorrow".into(),
        _ => local.format("%b %-d, %Y").to_string(),
    };
    format!("{day}, {}", local.format("%-I:%M %p"))
}

pub fn built_label(seconds: u64) -> String {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let age = now.saturating_sub(seconds);
    if age < 60 {
        return "just now".into();
    }
    let (count, unit) = if age < 3600 {
        (age / 60, "minute")
    } else if age < 86_400 {
        (age / 3600, "hour")
    } else {
        (age / 86_400, "day")
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

define_class!(
    // SAFETY: The subclass only changes keyboard focus behavior and inherits the AppKit layout.
    #[unsafe(super(PDFView, NSView))]
    #[name = "IslandcastFilePDFPreview"]
    struct PdfView;

    impl PdfView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool { false }
    }
);

define_class!(
    // SAFETY: The subclass only changes keyboard focus behavior and inherits the AppKit layout.
    #[unsafe(super(AVPlayerView, NSView))]
    #[name = "IslandcastFileMediaPreview"]
    struct MediaView;

    impl MediaView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool { false }
    }
);

enum Surface {
    QuickLook(Retained<QLPreviewView>),
    Pdf(Retained<PdfView>),
    Media(Retained<MediaView>),
}

impl Surface {
    fn view(&self) -> &NSView {
        match self {
            Self::QuickLook(view) => view,
            Self::Pdf(view) => view,
            Self::Media(view) => view,
        }
    }

    fn kind(&self) -> Kind {
        match self {
            Self::QuickLook(_) => Kind::QuickLook,
            Self::Pdf(_) => Kind::Pdf,
            Self::Media(_) => Kind::Media,
        }
    }

    fn new(kind: Kind, mtm: MainThreadMarker) -> Option<Self> {
        // SAFETY: All views are created on the main thread before being attached to the panel.
        unsafe {
            match kind {
                Kind::QuickLook => {
                    let view = QLPreviewView::initWithFrame_style(
                        QLPreviewView::alloc(mtm),
                        NSRect::ZERO,
                        QLPreviewViewStyle::Normal,
                    )?;
                    view.setAutostarts(false);
                    view.setShouldCloseWithWindow(false);
                    Some(Self::QuickLook(view))
                }
                Kind::Pdf => {
                    let view: Retained<PdfView> = msg_send![super(PdfView::alloc(mtm).set_ivars(())), initWithFrame: NSRect::ZERO];
                    view.setAutoScales(true);
                    view.setDisplayMode(PDFDisplayMode::SinglePageContinuous);
                    Some(Self::Pdf(view))
                }
                Kind::Media => {
                    let view: Retained<MediaView> = msg_send![super(MediaView::alloc(mtm).set_ivars(())), initWithFrame: NSRect::ZERO];
                    view.setControlsStyle(AVPlayerViewControlsStyle::Inline);
                    view.setShowsFullScreenToggleButton(false);
                    if let Some(gravity) = AVLayerVideoGravityResizeAspect {
                        view.setVideoGravity(gravity);
                    }
                    Some(Self::Media(view))
                }
                Kind::Text => None,
            }
        }
    }

    fn show(&self, url: &NSURL, mtm: MainThreadMarker) {
        // SAFETY: The views and URL are retained and updated only on the main thread.
        unsafe {
            match self {
                Self::QuickLook(view) => view.setPreviewItem(Some(ProtocolObject::from_ref(url))),
                Self::Pdf(view) => {
                    let document = PDFDocument::initWithURL(PDFDocument::alloc(), url);
                    view.setDocument(document.as_deref());
                }
                Self::Media(view) => {
                    stop_player(view);
                    view.setPlayer(Some(&AVPlayer::playerWithURL(url, mtm)));
                }
            }
        }
    }
}

fn stop_player(view: &AVPlayerView) {
    // SAFETY: The retained view and its player are used on the main thread.
    unsafe {
        if let Some(player) = view.player() {
            player.pause();
            player.replaceCurrentItemWithPlayerItem(None);
        }
        view.setPlayer(None);
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: AppKit's main-thread-only view handles keep the objects valid until teardown.
        unsafe {
            match self {
                Self::QuickLook(view) => view.close(),
                Self::Pdf(view) => view.setDocument(None),
                Self::Media(view) => stop_player(view),
            }
        }
        self.view().removeFromSuperview();
    }
}

/// Keeps a native surface across selections when they use the same renderer.
#[derive(Default)]
pub struct Preview {
    surface: Option<Surface>,
    hit: Option<Hit>,
}

impl Preview {
    pub fn clear(&mut self) {
        self.surface = None;
        self.hit = None;
    }

    pub fn set(&mut self, panel: &crate::Panel, frame: Rect, hit: &Hit, kind: Kind) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let Some(content) = panel.window.contentView() else {
            return;
        };
        if self
            .surface
            .as_ref()
            .is_none_or(|surface| surface.kind() != kind)
        {
            self.clear();
            let Some(surface) = Surface::new(kind, mtm) else {
                return;
            };
            content.addSubview(surface.view());
            self.surface = Some(surface);
        }
        let Some(surface) = &self.surface else { return };
        surface.view().setHidden(false);
        let y = if content.isFlipped() {
            frame.y
        } else {
            content.bounds().size.height - frame.y - frame.height
        };
        surface.view().setFrame(NSRect::new(
            NSPoint::new(frame.x, y),
            NSSize::new(frame.width, frame.height),
        ));
        if self.hit.as_ref() != Some(hit)
            && let Some(url) = NSURL::from_path(&hit.path, hit.directory, None)
        {
            surface.show(&url, mtm);
            self.hit = Some(hit.clone());
        }
    }

    pub fn hide(&self) {
        if let Some(surface) = &self.surface {
            surface.view().setHidden(true);
        }
    }
}

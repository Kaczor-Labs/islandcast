// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Platform/Images/{FilePreviewThumbnail,ImageDerivative}.swift.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use block2::RcBlock;
use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2_app_kit::NSWorkspace;
use objc2_core_foundation::CFData;
use objc2_foundation::{NSBundle, NSError, NSFileManager, NSString};
use objc2_image_io::CGImageSource;
use objc2_quick_look_thumbnailing::{
    QLThumbnailGenerationRequest,
    QLThumbnailGenerationRequestRepresentationTypes as Representations, QLThumbnailGenerator,
    QLThumbnailRepresentation,
};

use super::board::file_url;
use super::image::{image_dimensions, image_source, png_bytes, thumbnail};

/// The source icon's side in pixels: drawn at 16 points, twice that on a Retina display.
const ICON_PIXELS: f64 = 32.0;

/// Name, bundle identifier and icon PNG for a clipboard source or application exclusion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplicationInfo {
    pub name: String,
    pub bundle_id: String,
    pub icon: Option<Vec<u8>>,
}

/// Reads a selected application bundle without launching it.
pub fn application_at(path: &Path) -> Option<ApplicationInfo> {
    // Callers run on worker threads with no pool of their own; drain AppKit's objects here.
    autoreleasepool(|_| {
        let url = file_url(path)?;
        let bundle = NSBundle::bundleWithURL(&url)?;
        let bundle_id = bundle.bundleIdentifier()?.to_string();
        let name = NSFileManager::defaultManager()
            .displayNameAtPath(&NSString::from_str(path.to_str()?))
            .to_string();
        Some(ApplicationInfo {
            name,
            bundle_id,
            icon: file_icon(path),
        })
    })
}

/// Looks up an installed clipboard source by its bundle ID.
pub fn application_info(bundle_id: &str) -> Option<ApplicationInfo> {
    let url = NSWorkspace::sharedWorkspace()
        .URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle_id))?;
    application_at(Path::new(&url.path()?.to_string()))
}

/// The native icon as a small PNG, not the multi-size TIFF the icon holds.
pub fn file_icon(path: &Path) -> Option<Vec<u8>> {
    autoreleasepool(|_| crate::file_icon_png(path.to_str()?, ICON_PIXELS))
}

/// Gets a captured image's first-frame dimensions without loading its pixels.
pub fn image_size(path: &Path) -> Option<(u32, u32)> {
    let (width, height) = image_dimensions(image_source(path)?.as_ref())?;
    Some((width as u32, height as u32))
}

/// Renders a thumbnail of an owned image with its orientation applied.
pub fn owned_thumbnail(path: &Path, max_side: u32) -> Option<Vec<u8>> {
    let source = image_source(path)?;
    png_bytes(thumbnail(&source, max_side as usize)?.as_ref())
}

/// Renders a smaller copy of PNG bytes, as a row draws a cached picture at its tile's size.
pub fn png_thumbnail(png: &[u8], max_side: u32) -> Option<Vec<u8>> {
    let data = CFData::from_bytes(png);
    // SAFETY: the source is backed by retained data and no options are passed.
    let source = unsafe { CGImageSource::with_data(&data, None) }?;
    png_bytes(thumbnail(&source, max_side as usize)?.as_ref())
}

/// Cancels a pending native thumbnail request when it is dropped.
#[derive(Debug)]
pub struct FileThumbnail {
    request: Retained<QLThumbnailGenerationRequest>,
    finished: Arc<AtomicBool>,
}

impl Drop for FileThumbnail {
    fn drop(&mut self) {
        if !self.finished.swap(true, Ordering::AcqRel) {
            // SAFETY: this is the retained request submitted to the shared generator.
            unsafe { QLThumbnailGenerator::sharedGenerator().cancelRequest(&self.request) };
        }
    }
}

/// Requests a native file thumbnail and returns its PNG through a worker-safe callback.
pub fn file_thumbnail(
    path: &Path,
    max_side: u32,
    done: impl Fn(Option<Vec<u8>>) + Send + Sync + 'static,
) -> Option<FileThumbnail> {
    let url = file_url(path)?;
    let length = f64::from(max_side);
    let finished = Arc::new(AtomicBool::new(false));
    let callback_finished = Arc::clone(&finished);
    let block = RcBlock::new(
        move |representation: *mut QLThumbnailRepresentation, _: *mut NSError| {
            if callback_finished.swap(true, Ordering::AcqRel) {
                return;
            }
            // SAFETY: Quick Look retains the representation through the completion block call.
            let result = unsafe { representation.as_ref() }.and_then(|representation| {
                // SAFETY: the CGImage is used only while this callback's representation is alive.
                let image = unsafe { representation.CGImage() };
                png_bytes(&image)
            });
            done(result);
        },
    );
    // SAFETY: Quick Look keeps the request and its completion block alive until it replies.
    let request = unsafe {
        let generator = QLThumbnailGenerator::sharedGenerator();
        let request =
            QLThumbnailGenerationRequest::initWithFileAtURL_size_scale_representationTypes(
                QLThumbnailGenerationRequest::alloc(),
                &url,
                objc2_core_foundation::CGSize::new(length, length),
                1.,
                Representations::All,
            );
        generator.generateBestRepresentationForRequest_completionHandler(&request, &block);
        request
    };
    Some(FileThumbnail { request, finished })
}

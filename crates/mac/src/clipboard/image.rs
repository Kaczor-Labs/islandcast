// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/Service/{ClipboardManager,ClipboardTextExtractor}.swift.
// Finder PNG conversion from Vorssaint Utils faada18d (GPL-3.0-or-later).
// Sources/Vorssaint/Services/Finder/FinderCutPaste.swift.

use std::io::ErrorKind;
use std::path::Path;
use std::time::Instant;

use islandcast_core::clipboard::{
    Format, ImageSaveError, MAX_FINDER_IMAGE_BYTES, OCR_MAX_FILE_BYTES, OCR_MAX_PAGES,
    OCR_MAX_PIXELS, OCR_MAX_SIDE, OCR_TIMEOUT, OcrResult, OcrSource,
};
use objc2::AnyThread;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep};
use objc2_core_foundation::{
    CFBoolean, CFData, CFDictionary, CFMutableData, CFNumber, CFRetained, CFString, CFType,
    CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage,
    CGImageAlphaInfo, CGPDFBox, CGPDFPage,
};
use objc2_foundation::{NSArray, NSData, NSDictionary};
use objc2_image_io::{
    CGImageDestination, CGImageSource, kCGImagePropertyPixelHeight, kCGImagePropertyPixelWidth,
    kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
    kCGImageSourceShouldCacheImmediately, kCGImageSourceThumbnailMaxPixelSize,
};
use objc2_pdf_kit::{PDFDisplayBox, PDFDocument, PDFPage};
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
};

const OUTPUT_LIMIT: usize = 32_000;
const STRIP_HEIGHT: usize = 2_048;
const STRIP_OVERLAP: usize = 256;

/// Converts History TIFF captures into PNG. Native PNG bytes can go directly to the store.
pub fn encode_capture(format: Format, bytes: Vec<u8>) -> Option<Vec<u8>> {
    match format {
        Format::Png => Some(bytes),
        Format::Tiff => autoreleasepool(|_| {
            let bitmap = NSBitmapImageRep::imageRepWithData(&NSData::from_vec(bytes))?;
            // SAFETY: ImageIO takes no extra properties and the image rep stays alive.
            Some(
                unsafe {
                    bitmap.representationUsingType_properties(
                        NSBitmapImageFileType::PNG,
                        &NSDictionary::new(),
                    )
                }?
                .to_vec(),
            )
        }),
        _ => None,
    }
}

/// Validates or converts a Finder paste image, preserving first-frame metadata and bounding both representations.
pub fn encode_finder_image(format: Format, bytes: Vec<u8>) -> Result<Vec<u8>, ImageSaveError> {
    if bytes.len() > MAX_FINDER_IMAGE_BYTES {
        return Err(ImageSaveError::TooLarge);
    }
    let data = CFData::from_bytes(&bytes);
    // SAFETY: the source is backed by retained data and no options are passed.
    let source =
        unsafe { CGImageSource::with_data(&data, None) }.ok_or(ImageSaveError::Unreadable)?;
    if format == Format::Png {
        // SAFETY: this ImageIO key takes a CFBoolean, and index zero is the first frame if present.
        let options = unsafe {
            CFDictionary::from_slices(
                &[kCGImageSourceShouldCacheImmediately],
                &[CFBoolean::new(true)],
            )
        };
        // SAFETY: ImageIO checks an invalid frame index and the options have the declared types.
        unsafe { source.image_at_index(0, Some(options.as_opaque())) }
            .ok_or(ImageSaveError::Unreadable)?;
        return Ok(bytes);
    }
    let output = CFMutableData::new(None, 0).ok_or(ImageSaveError::Unreadable)?;
    let png = CFString::from_static_str("public.png");
    // SAFETY: the destination retains the CFMutableData and writes one PNG image to it.
    let destination = unsafe { CGImageDestination::with_data(&output, &png, 1, None) }
        .ok_or(ImageSaveError::Unreadable)?;
    // SAFETY: both ImageIO objects are retained and no property overrides are passed.
    let encoded = unsafe {
        if source.count() == 0 {
            return Err(ImageSaveError::Unreadable);
        }
        destination.add_image_from_source(&source, 0, None);
        destination.finalize()
    };
    if !encoded {
        return Err(ImageSaveError::Unreadable);
    }
    if output.len() > MAX_FINDER_IMAGE_BYTES {
        return Err(ImageSaveError::TooLarge);
    }
    Ok(output.to_vec())
}

/// Recognizes a local image or PDF on the caller's worker, checking cancellation between native operations.
pub fn recognize(source: &OcrSource, current: impl Fn() -> bool) -> OcrResult {
    let deadline = Instant::now() + OCR_TIMEOUT;
    let current = || current() && Instant::now() < deadline;
    match std::fs::metadata(source.path()) {
        Err(error) if error.kind() == ErrorKind::NotFound => return OcrResult::Unavailable,
        Err(_) => return OcrResult::Failed,
        Ok(info) if !info.is_file() || info.len() > OCR_MAX_FILE_BYTES => return OcrResult::NoText,
        Ok(_) => {}
    }
    let result = autoreleasepool(|_| {
        if !current() {
            return None;
        }
        match source {
            OcrSource::Image(path) => scan(downsample(path)?.as_ref(), &current),
            OcrSource::Pdf(path) => read_pdf(path, &current),
        }
    });
    match result {
        Some(text) if text.trim().is_empty() => OcrResult::NoText,
        Some(text) => OcrResult::Text(text),
        None => OcrResult::Failed,
    }
}

fn downsample(path: &Path) -> Option<CFRetained<CGImage>> {
    let source = image_source(path)?;
    let (width, height) = image_dimensions(&source)?;
    let (width, height) = dimensions(width, height, 1.)?;
    thumbnail(&source, width.max(height))
}

pub(super) fn image_source(path: &Path) -> Option<CFRetained<CGImageSource>> {
    let url = super::board::file_url(path)?;
    // SAFETY: NSURL and CFURL are toll-free bridged, and the URL lives through the constructor.
    unsafe { CGImageSource::with_url(url.as_ref(), None) }
}

pub(super) fn image_dimensions(source: &CGImageSource) -> Option<(f64, f64)> {
    // SAFETY: these documented ImageIO keys and types are valid for first-frame properties.
    unsafe {
        let props = source.properties_at_index(0, None)?;
        let props = props.cast_unchecked::<CFString, CFType>();
        let width = props
            .get(kCGImagePropertyPixelWidth)?
            .downcast::<CFNumber>()
            .ok()?
            .as_f64()?;
        let height = props
            .get(kCGImagePropertyPixelHeight)?
            .downcast::<CFNumber>()
            .ok()?
            .as_f64()?;
        Some((width, height))
    }
}

pub(super) fn thumbnail(source: &CGImageSource, max_side: usize) -> Option<CFRetained<CGImage>> {
    // SAFETY: all options are documented ImageIO keys with values of the matching types.
    unsafe {
        let side = CFNumber::new_i64(i64::try_from(max_side).ok()?);
        let yes = CFBoolean::new(true);
        let options = CFDictionary::<CFString, CFType>::from_slices(
            &[
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceCreateThumbnailWithTransform,
                kCGImageSourceThumbnailMaxPixelSize,
                kCGImageSourceShouldCacheImmediately,
            ],
            &[yes, yes, &side, yes],
        );
        source.thumbnail_at_index(0, Some(options.as_opaque()))
    }
}

pub(super) fn png_bytes(image: &CGImage) -> Option<Vec<u8>> {
    let output = CFMutableData::new(None, 0)?;
    let png = CFString::from_static_str("public.png");
    // SAFETY: the destination, image and output buffer stay alive throughout encoding.
    unsafe {
        let destination = CGImageDestination::with_data(&output, &png, 1, None)?;
        destination.add_image(image, None);
        destination.finalize().then(|| output.to_vec())
    }
}

fn dimensions(width: f64, height: f64, max_scale: f64) -> Option<(usize, usize)> {
    if !width.is_finite() || !height.is_finite() || width <= 0. || height <= 0. {
        return None;
    }
    let scale = max_scale
        .min(f64::from(OCR_MAX_SIDE) / width.max(height))
        .min((f64::from(OCR_MAX_PIXELS) / width / height).sqrt());
    Some((
        (width * scale).max(1.) as usize,
        (height * scale).max(1.) as usize,
    ))
}

fn read_pdf(path: &Path, current: &impl Fn() -> bool) -> Option<String> {
    let url = super::board::file_url(path)?;
    // SAFETY: the document and its pages are accessed and released on this same worker.
    let document = unsafe { PDFDocument::initWithURL(PDFDocument::alloc(), &url) }?;
    // SAFETY: these getters only read this worker's document.
    if unsafe { document.isLocked() } {
        return None;
    }
    let mut output = String::new();
    // SAFETY: pageCount is read before iterating, and the document is never mutated.
    for index in 0..unsafe { document.pageCount() }.min(OCR_MAX_PAGES) {
        if !current() {
            return None;
        }
        let text = autoreleasepool(|_| {
            // SAFETY: the page index is within the immutable document's reported page count.
            let page = unsafe { document.pageAtIndex(index) }?;
            // SAFETY: the page lives until rendering and string retrieval finish.
            let text = unsafe { page.string() }
                .map(|text| text.to_string())
                .unwrap_or_default();
            if text.trim().is_empty() {
                render(&page).map_or_else(|| Some(String::new()), |image| scan(&image, current))
            } else {
                Some(text.trim().to_owned())
            }
        });
        if !current() {
            return None;
        }
        if let Some(text) = text {
            append(&mut output, &text);
        }
        if output.len() >= OUTPUT_LIMIT - 4 {
            break;
        }
    }
    Some(output)
}

fn render(page: &PDFPage) -> Option<CFRetained<CGImage>> {
    // SAFETY: these PDFKit getters read an existing page owned by this worker.
    let (page_ref, bounds) =
        unsafe { (page.pageRef()?, page.boundsForBox(PDFDisplayBox::MediaBox)) };
    let (width, height) = dimensions(bounds.size.width, bounds.size.height, 2.)?;
    let rgb = CGColorSpace::new_device_rgb()?;
    // SAFETY: the null buffer asks Core Graphics to allocate; dimensions and stride are bounded.
    let context = unsafe {
        CGBitmapContextCreate(
            std::ptr::null_mut(),
            width,
            height,
            8,
            width * 4,
            Some(&rgb),
            CGImageAlphaInfo::NoneSkipLast.0,
        )
    }?;
    let rect = CGRect::new(CGPoint::ZERO, CGSize::new(width as f64, height as f64));
    let context_ref = Some(&*context);
    CGContext::set_gray_fill_color(context_ref, 1., 1.);
    CGContext::fill_rect(context_ref, rect);
    CGContext::concat_ctm(
        context_ref,
        CGPDFPage::drawing_transform(Some(&page_ref), CGPDFBox::MediaBox, rect, 0, true),
    );
    CGContext::draw_pdf_page(context_ref, Some(&page_ref));
    CGBitmapContextCreateImage(context_ref)
}

fn scan(image: &CGImage, current: &impl Fn() -> bool) -> Option<String> {
    let width = CGImage::width(Some(image));
    let height = CGImage::height(Some(image));
    let mut output = String::new();
    for top in
        (0..height.saturating_sub(STRIP_OVERLAP).max(1)).step_by(STRIP_HEIGHT - STRIP_OVERLAP)
    {
        if !current() {
            return None;
        }
        let strip_height = STRIP_HEIGHT.min(height.saturating_sub(top));
        let rect = CGRect::new(
            CGPoint::new(0., top as f64),
            CGSize::new(width as f64, strip_height as f64),
        );
        let Some(strip) = CGImage::with_image_in_rect(Some(image), rect) else {
            continue;
        };
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        request.setAutomaticallyDetectsLanguage(true);
        request.setMinimumTextHeight(0.);
        // SAFETY: the immutable CGImage outlives the Vision request and the option dictionary is empty.
        let handler = unsafe {
            VNImageRequestHandler::initWithCGImage_options(
                VNImageRequestHandler::alloc(),
                &strip,
                &NSDictionary::new(),
            )
        };
        let as_request: &VNRequest = &request;
        handler
            .performRequests_error(&NSArray::from_slice(&[as_request]))
            .ok()?;
        if !current() {
            return None;
        }
        if let Some(results) = request.results() {
            for observation in results.iter() {
                // SAFETY: the observation was returned by a successful text request.
                let bounds = unsafe { observation.boundingBox() };
                let y = (1. - bounds.origin.y - bounds.size.height / 2.) * strip_height as f64;
                let half = (STRIP_OVERLAP / 2) as f64;
                if (top == 0 || y >= half)
                    && (top + strip_height == height || y < strip_height as f64 - half)
                    && let Some(candidate) = observation.topCandidates(1).firstObject()
                {
                    append(&mut output, &candidate.string().to_string());
                }
            }
        }
        if output.len() >= OUTPUT_LIMIT - 4 {
            break;
        }
    }
    Some(output)
}

fn append(output: &mut String, text: &str) {
    if text.is_empty() || output.len() >= OUTPUT_LIMIT {
        return;
    }
    if !output.is_empty() {
        output.push('\n');
    }
    let end = text.floor_char_boundary((OUTPUT_LIMIT - output.len()).min(text.len()));
    output.push_str(&text[..end]);
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIXEL_PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2,
        0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 144, 48, 14, 0, 0,
        1, 2, 0, 156, 220, 193, 203, 159, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    #[test]
    fn validates_png_and_reencodes_first_frame_locally() {
        let bytes = PIXEL_PNG.to_vec();
        assert_eq!(
            encode_finder_image(Format::Png, bytes.clone()),
            Ok(bytes.clone())
        );
        let converted =
            encode_finder_image(Format::Image, bytes).expect("native PNG encoding succeeds");
        assert!(converted.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(
            encode_finder_image(Format::Png, b"unreadable".to_vec()),
            Err(ImageSaveError::Unreadable)
        );
    }

    #[test]
    fn reads_embedded_pdf_text_without_running_an_application() -> std::io::Result<()> {
        use std::io::Write;
        let mut file = tempfile::Builder::new().suffix(".pdf").tempfile()?;
        let mut document = b"%PDF-1.4\n".to_vec();
        let body = b"BT /F1 14 Tf 40 170 Td (A sample document) Tj ET";
        let stream = format!(
            "<< /Length {} >>\nstream\n{}\nendstream",
            body.len(),
            String::from_utf8_lossy(body)
        );
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
            &stream,
        ];
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(document.len());
            write!(document, "{} 0 obj\n{object}\nendobj\n", index + 1)?;
        }
        let xref = document.len();
        write!(document, "xref\n0 6\n0000000000 65535 f \n")?;
        for offset in offsets {
            writeln!(document, "{offset:010} 00000 n ")?;
        }
        write!(
            document,
            "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        )?;
        file.write_all(&document)?;
        assert_eq!(
            read_pdf(file.path(), &|| true).as_deref(),
            Some("A sample document")
        );
        assert_eq!(read_pdf(file.path(), &|| false), None);
        Ok(())
    }
}

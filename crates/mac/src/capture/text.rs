// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Vorssaint
// Editor text layout ported from Vorssaint Utils,
// Sources/Vorssaint/Services/QuickTools/ScreenshotRenderer.swift (89d2626).

use std::sync::Once;

use islandcast_core::Rect;
use islandcast_core::capture::editor::{Text, TextStyle};
use islandcast_core::capture::{Cancellation, Error, Image, Observation, preferred_languages};
use objc2::AnyThread;
use objc2::rc::autoreleasepool;
use objc2_core_foundation::{
    CFAttributedString, CFData, CFDictionary, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreateImage, CGBitmapInfo, CGColor, CGColorRenderingIntent, CGColorSpace,
    CGContext, CGDataProvider, CGImage, CGImageAlphaInfo, kCGColorSpaceSRGB,
};
use objc2_core_text::{
    CTFont, CTFontUIFontType, CTLine, kCTFontAttributeName, kCTForegroundColorAttributeName,
};
use objc2_foundation::{NSArray, NSDictionary, NSLocale, NSString};
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
};

use super::screen::Bitmap;

pub(super) fn warm(warm: &Once) {
    // An OCR job calling warm() while the preflight is running waits for the same work.
    warm.call_once(|| {
        autoreleasepool(|_| {
            let Some(bitmap) = Bitmap::new(800, 200) else {
                return;
            };
            let context = bitmap.context();
            CGContext::set_rgb_fill_color(Some(context), 1.0, 1.0, 1.0, 1.0);
            CGContext::fill_rect(
                Some(context),
                CGRect::new(CGPoint::ZERO, CGSize::new(800.0, 200.0)),
            );
            if let Some(line) = line(
                "Sample text",
                TextStyle {
                    size: 48.0,
                    rgb: [0.0; 3],
                },
            ) {
                CGContext::set_text_position(Some(context), 40.0, 80.0);
                // SAFETY: Both the retained line and its destination context are live.
                unsafe { line.draw(context) };
            }
            if let Some(image) = CGBitmapContextCreateImage(Some(context)) {
                let _ = recognize_image(&image, &system_languages());
            }
        });
    });
}

pub(super) fn recognize(
    image: &Image,
    cancellation: &Cancellation,
    warmup: &Once,
) -> Result<Vec<Observation>, Error> {
    if cancellation.is_cancelled() {
        return Err(Error::Inactive);
    }
    warm(warmup);
    if cancellation.is_cancelled() {
        return Err(Error::Inactive);
    }
    autoreleasepool(|_| {
        let data = CFData::from_bytes(image.rgba());
        let provider = CGDataProvider::with_cf_data(Some(&data)).ok_or(Error::Recognize)?;
        let (width, height) = image.size();
        // SAFETY: The source provides width * height * 4 bytes, with straight alpha last;
        // the retained provider owns the source bytes and decode is null.
        let image = unsafe {
            let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB)).ok_or(Error::Recognize)?;
            CGImage::new(
                width as usize,
                height as usize,
                8,
                32,
                width as usize * 4,
                Some(&space),
                CGBitmapInfo(CGImageAlphaInfo::Last.0),
                Some(&provider),
                std::ptr::null(),
                false,
                CGColorRenderingIntent::RenderingIntentDefault,
            )
        }
        .ok_or(Error::Recognize)?;
        recognize_image(&image, &system_languages())
    })
}

fn system_languages() -> Vec<String> {
    NSLocale::preferredLanguages()
        .iter()
        .map(|locale| locale.to_string())
        .collect()
}

fn recognize_image(image: &CGImage, preferred: &[String]) -> Result<Vec<Observation>, Error> {
    let request = VNRecognizeTextRequest::new();
    request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    request.setUsesLanguageCorrection(true);
    request.setAutomaticallyDetectsLanguage(true);
    // SAFETY: The request is local, fully configured and has no in-flight recognition.
    if let Ok(supported) = unsafe { request.supportedRecognitionLanguagesAndReturnError() } {
        let supported: Vec<_> = supported.iter().map(|locale| locale.to_string()).collect();
        let hints: Vec<_> = preferred_languages(preferred, &supported)
            .iter()
            .map(|code| NSString::from_str(code))
            .collect();
        if !hints.is_empty() {
            request.setRecognitionLanguages(&NSArray::from_retained_slice(&hints));
        }
    }
    // SAFETY: The handler keeps the immutable image alive through the synchronous request.
    let handler = unsafe {
        VNImageRequestHandler::initWithCGImage_options(
            VNImageRequestHandler::alloc(),
            image,
            &NSDictionary::new(),
        )
    };
    let base: &VNRequest = &request;
    handler
        .performRequests_error(&NSArray::from_slice(&[base]))
        .map_err(|_| Error::Recognize)?;
    let Some(results) = request.results() else {
        return Ok(Vec::new());
    };
    Ok(results
        .iter()
        .filter_map(|result| {
            let best = result.topCandidates(1).firstObject()?;
            // SAFETY: The observation is retained from the successful Vision request.
            let bounds = unsafe { result.boundingBox() };
            Some(Observation {
                text: best.string().to_string(),
                bounds: Rect {
                    x: bounds.origin.x,
                    y: 1.0 - bounds.origin.y - bounds.size.height,
                    width: bounds.size.width,
                    height: bounds.size.height,
                },
            })
        })
        .collect())
}

/// Core Text measurements and rendering for editor labels.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemText;

impl Text for SystemText {
    fn measure(&self, value: &str, style: TextStyle) -> (f64, f64) {
        line(value, style).map_or((0.0, style.size), |line| {
            let (width, ascent, descent) = metrics(&line);
            (width, ascent + descent)
        })
    }

    fn draw(&self, value: &str, style: TextStyle, pixels: (u32, u32)) -> Result<Image, Error> {
        let line = line(value, style).ok_or(Error::Capture)?;
        let (_, ascent, _) = metrics(&line);
        let (width, height) = (pixels.0 as usize, pixels.1 as usize);
        let bitmap = Bitmap::new(width, height).ok_or(Error::Capture)?;
        let context = bitmap.context();
        CGContext::set_text_position(Some(context), 2.0, f64::from(pixels.1) - ascent);
        // SAFETY: The line and context are retained through this synchronous drawing operation.
        unsafe { line.draw(context) };
        bitmap.into_image(1.0)
    }
}

fn metrics(line: &CTLine) -> (f64, f64, f64) {
    let (mut ascent, mut descent) = (0.0, 0.0);
    // SAFETY: The outputs are writable and the optional leading output is null.
    let width =
        unsafe { line.typographic_bounds(&raw mut ascent, &raw mut descent, std::ptr::null_mut()) };
    (width, ascent, descent)
}

fn line(value: &str, style: TextStyle) -> Option<CFRetained<CTLine>> {
    if !style.size.is_finite()
        || style.size <= 0.0
        || style.rgb.iter().any(|value| !(0.0..=1.0).contains(value))
    {
        return None;
    }
    let string = CFString::from_str(value);
    // SAFETY: Core Text receives immutable strings and a finite positive font size. The attributes
    // are a retained string-keyed dictionary with the documented font and color types.
    unsafe {
        let font =
            CTFont::new_ui_font_for_language(CTFontUIFontType::EmphasizedSystem, style.size, None)
                .unwrap_or_else(|| {
                    CTFont::with_name(
                        &CFString::from_str("Helvetica-Bold"),
                        style.size,
                        std::ptr::null(),
                    )
                });
        let [red, green, blue] = style.rgb;
        let color = CGColor::new_srgb(red, green, blue, 1.0);
        let attributes: CFRetained<CFDictionary<CFString, CFType>> = CFDictionary::from_slices(
            &[kCTFontAttributeName, kCTForegroundColorAttributeName],
            &[font.as_ref(), color.as_ref()],
        );
        let string = CFAttributedString::new(None, Some(&string), Some(attributes.as_opaque()))?;
        Some(CTLine::with_attributed_string(&string))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_text_measurement_and_rendering_agree_on_ink() {
        let style = TextStyle {
            size: 36.0,
            rgb: [0.93, 0.26, 0.21],
        };
        let (width, height) = SystemText.measure("Wg", style);
        let image = SystemText
            .draw("Wg", style, (width.ceil() as u32 + 4, height.ceil() as u32))
            .unwrap();
        let visible = image
            .rgba()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[3] > 128)
            .count();
        assert!(visible > 30, "expected visible text, got {visible} pixels");
        assert_eq!(
            image.rgba()[..4],
            [0; 4],
            "the text raster has a transparent background"
        );
    }
}

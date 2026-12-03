// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Vorssaint
// Ported from Vorssaint Utils, Sources/Vorssaint/Services/QuickTools/ScreenshotSupport.swift,
// ScreenshotCapturePolicy.swift and ScreenshotCaptureEngine.swift (89d2626 and 1dca3339).

#[cfg(feature = "storage")]
use std::io::Cursor;
use std::sync::Arc;

use crate::Rect;

use super::{Error, Point};

const DRAG_THRESHOLD: f64 = 4.0;
const MIN_WINDOW_SIDE: f64 = 40.0;
const MIN_ALPHA: f64 = 0.01;
const WINDOW_PIXEL_TOLERANCE: f64 = 1.0;

/// A validated pixel rectangle with a top-left origin.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pixels {
    /// Left edge in pixels.
    pub x: u32,
    /// Top edge in pixels.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// A full-resolution SDR still with straight-alpha sRGB RGBA rows and a capture scale.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    width: u32,
    height: u32,
    scale: f64,
    rgba: Arc<Vec<u8>>,
}

impl Image {
    /// Validate dimensions, buffer length and pixels per point.
    ///
    /// # Errors
    /// Returns an error for invalid dimensions, scale or data length.
    pub fn new(width: u32, height: u32, scale: f64, rgba: Vec<u8>) -> Result<Self, Error> {
        let expected = byte_len(width, height);
        if width == 0
            || height == 0
            || !scale.is_finite()
            || scale <= 0.0
            || expected != Some(rgba.len())
        {
            return Err(Error::Capture);
        }
        Ok(Self {
            width,
            height,
            scale,
            rgba: Arc::new(rgba),
        })
    }

    /// The dimensions in native pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The captured pixels per screen point.
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// Straight-alpha sRGB RGBA bytes in top-to-bottom row order.
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    #[cfg(test)]
    pub(super) fn weak_pixels(&self) -> std::sync::Weak<Vec<u8>> {
        Arc::downgrade(&self.rgba)
    }

    /// Copy the requested native pixel rectangle.
    ///
    /// # Errors
    /// Returns an unavailable target error for an empty or out-of-bounds crop.
    pub fn crop(&self, rect: Pixels) -> Result<Self, Error> {
        let Pixels {
            x,
            y,
            width,
            height,
        } = rect;
        let right = x.checked_add(width).filter(|right| *right <= self.width);
        let bottom = y
            .checked_add(height)
            .filter(|bottom| *bottom <= self.height);
        let (Some(right), Some(bottom)) = (right, bottom) else {
            return Err(Error::Unavailable);
        };
        if width == 0 || height == 0 {
            return Err(Error::Unavailable);
        }
        let mut rgba = Vec::with_capacity(byte_len(width, height).ok_or(Error::Unavailable)?);
        for row in y..bottom {
            let offset = row as usize * self.width as usize;
            rgba.extend_from_slice(
                &self.rgba[(offset + x as usize) * 4..(offset + right as usize) * 4],
            );
        }
        Self::new(width, height, self.scale, rgba)
    }

    pub(super) fn sample_region(&self, rect: Pixels, size: (u32, u32)) -> Result<Self, Error> {
        let (width, height) = size;
        if size == (rect.width, rect.height) {
            return if size == self.size() {
                Ok(self.clone())
            } else {
                self.crop(rect)
            };
        }
        let mut rgba = Vec::with_capacity(byte_len(width, height).ok_or(Error::Capture)?);
        for y in 0..u64::from(height) {
            let source_y = u64::from(rect.y)
                + (y * u64::from(rect.height) + u64::from(rect.height) / 2) / u64::from(height);
            for x in 0..u64::from(width) {
                let source_x = u64::from(rect.x)
                    + (x * u64::from(rect.width) + u64::from(rect.width) / 2) / u64::from(width);
                let offset = (source_y as usize * self.width as usize + source_x as usize) * 4;
                rgba.extend_from_slice(&self.rgba[offset..offset + 4]);
            }
        }
        Self::new(width, height, self.scale, rgba)
    }

    /// Encode full-resolution PNG with density equal to 72 DPI per pixel per point.
    ///
    /// # Errors
    /// Returns an error if PNG encoding fails.
    pub fn png(&self) -> Result<Vec<u8>, Error> {
        let mut bytes = Vec::new();
        self.write_png(&mut bytes)?;
        Ok(bytes)
    }

    /// Encode directly to a writer, preserving the capture's pixel density.
    ///
    /// # Errors
    /// Returns an error if encoding or writing fails.
    pub fn write_png(&self, output: impl std::io::Write) -> Result<(), Error> {
        const INCHES_PER_METRE: f64 = 1.0 / 0.0254;
        let mut encoder = png::Encoder::new(output, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::RelativeColorimetric);
        let density = (72.0 * self.scale * INCHES_PER_METRE).round() as u32;
        encoder.set_pixel_dims(Some(png::PixelDimensions {
            xppu: density,
            yppu: density,
            unit: png::Unit::Meter,
        }));
        let mut writer = encoder.write_header().map_err(|_| Error::Capture)?;
        writer
            .write_image_data(&self.rgba)
            .map_err(|_| Error::Capture)?;
        writer.finish().map_err(|_| Error::Capture)
    }

    #[cfg(feature = "storage")]
    pub(super) fn from_original(bytes: &[u8], scale: f64) -> Result<Self, Error> {
        // This decoder only sees PNGs encoded from validated, in-memory stills above.
        let limits = png::Limits { bytes: usize::MAX };
        let mut reader = png::Decoder::new_with_limits(Cursor::new(bytes), limits)
            .read_info()
            .map_err(|_| Error::Capture)?;
        // Originals were encoded by Image::png and always have four eight-bit channels.
        let mut output = vec![0; reader.output_buffer_size().ok_or(Error::Capture)?];
        let info = reader.next_frame(&mut output).map_err(|_| Error::Capture)?;
        Self::new(info.width, info.height, scale, output)
    }
}

fn byte_len(width: u32, height: u32) -> Option<usize> {
    (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)
}

pub(super) fn valid(rect: Rect) -> bool {
    [
        rect.x,
        rect.y,
        rect.width,
        rect.height,
        right(rect),
        bottom(rect),
    ]
    .iter()
    .all(|value| value.is_finite())
        && rect.width > 0.0
        && rect.height > 0.0
}

pub(super) fn valid_point(point: Point) -> bool {
    point.x.is_finite() && point.y.is_finite()
}

pub(super) fn contains(rect: Rect, point: Point) -> bool {
    point.x >= rect.x && point.x < right(rect) && point.y >= rect.y && point.y < bottom(rect)
}

pub(super) fn covers(outer: Rect, inner: Rect) -> bool {
    valid(outer)
        && valid(inner)
        && inner.x >= outer.x
        && inner.y >= outer.y
        && right(inner) <= right(outer)
        && bottom(inner) <= bottom(outer)
}

pub(super) fn between(start: Point, end: Point) -> Rect {
    Rect {
        x: start.x.min(end.x),
        y: start.y.min(end.y),
        width: (start.x - end.x).abs(),
        height: (start.y - end.y).abs(),
    }
}

pub(super) fn right(rect: Rect) -> f64 {
    rect.x + rect.width
}

pub(super) fn bottom(rect: Rect) -> f64 {
    rect.y + rect.height
}

/// Frozen display in global top-left-origin points, with its native pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayStill {
    /// Stable platform display identifier.
    pub id: u32,
    /// Display frame in screen points.
    pub frame: Rect,
    /// Captured image.
    pub image: Image,
}

impl DisplayStill {
    fn pixels(&self, rect: Rect) -> Result<Pixels, Error> {
        display_pixels(self.frame, self.image.size(), rect)
    }
}

fn display_pixels(frame: Rect, (width, height): (u32, u32), rect: Rect) -> Result<Pixels, Error> {
    let scale_x = f64::from(width) / frame.width;
    let scale_y = f64::from(height) / frame.height;
    let left = ((rect.x - frame.x) * scale_x)
        .floor()
        .clamp(0.0, f64::from(width)) as u32;
    let top = ((rect.y - frame.y) * scale_y)
        .floor()
        .clamp(0.0, f64::from(height)) as u32;
    let right = ((right(rect) - frame.x) * scale_x)
        .ceil()
        .clamp(0.0, f64::from(width)) as u32;
    let bottom = ((bottom(rect) - frame.y) * scale_y)
        .ceil()
        .clamp(0.0, f64::from(height)) as u32;
    if !valid(rect) || !valid(frame) || right <= left || bottom <= top {
        return Err(Error::Unavailable);
    }
    Ok(Pixels {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    })
}

/// Map a drag to native pixels on the starting display. A tap has no crop.
///
/// # Errors
/// Returns an error if the drag's display or location is invalid.
pub fn gesture_pixels(
    frame: Rect,
    size: (u32, u32),
    start: Point,
    end: Point,
) -> Result<Option<Pixels>, Error> {
    if !valid(frame) || !valid_point(start) || !valid_point(end) || !contains(frame, start) {
        return Err(Error::Unavailable);
    }
    let rect = between(start, end);
    if rect.width >= DRAG_THRESHOLD || rect.height >= DRAG_THRESHOLD {
        display_pixels(frame, size, rect).map(Some)
    } else {
        Ok(None)
    }
}

/// A window descriptor read in front-to-back order from the window server.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    /// Stable platform window identifier.
    pub id: u32,
    /// Bounds in screen points.
    pub frame: Rect,
    /// Window server layer.
    pub layer: i32,
    /// Window opacity.
    pub alpha: f64,
    /// Whether the window is visible on screen.
    pub visible: bool,
}

impl Window {
    /// Whether a click can target this window.
    pub fn eligible(self) -> bool {
        self.visible
            && self.layer == 0
            && self.alpha.is_finite()
            && self.alpha > MIN_ALPHA
            && valid(self.frame)
            && self.frame.width >= MIN_WINDOW_SIDE
            && self.frame.height >= MIN_WINDOW_SIDE
    }
}

/// Geometry and candidate images for a window in a frozen selection.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowStills {
    /// Window at selection start.
    pub window: Window,
    /// Window frame when the capture content was enumerated.
    pub before: Option<Rect>,
    /// Window frame after the composited attempt.
    pub after: Option<Rect>,
    /// Window-sized crop of the display composited from this window alone.
    pub composite: Option<Image>,
    /// A fallback isolated window at its native scale.
    pub isolated: Option<Image>,
}

impl WindowStills {
    fn into_image(self) -> Option<Image> {
        let frame = self.window.frame;
        if self
            .before
            .is_some_and(|before| same_window_frame(before, frame))
            && self
                .after
                .is_some_and(|after| same_window_frame(after, frame))
            && let Some(image) = self.composite
            && same_size(&image, frame)
        {
            return Some(image);
        }
        self.isolated.filter(|image| same_size(image, frame))
    }
}

/// Find the display that alone draws the full window, ignoring shared edges.
pub fn covering_display(frame: Rect, displays: &[(u32, Rect)]) -> Option<u32> {
    let mut hits = displays.iter().filter(|(_, display)| {
        frame.x < right(*display)
            && right(frame) > display.x
            && frame.y < bottom(*display)
            && bottom(frame) > display.y
    });
    let (id, display) = hits.next()?;
    (hits.next().is_none() && covers(*display, frame)).then_some(*id)
}

/// Test whether two frame reports agree within half a point on every component.
pub fn same_window_frame(a: Rect, b: Rect) -> bool {
    const FRAME_TOLERANCE: f64 = 0.5;
    (a.x - b.x).abs() <= FRAME_TOLERANCE
        && (a.y - b.y).abs() <= FRAME_TOLERANCE
        && (a.width - b.width).abs() <= FRAME_TOLERANCE
        && (a.height - b.height).abs() <= FRAME_TOLERANCE
}

/// Crop a composited window, accepting packed-at-origin or display-positioned content.
pub fn composited_window(display: &DisplayStill, frame: Rect) -> Option<Image> {
    if !covers(display.frame, frame) {
        return None;
    }
    let pixels = display.pixels(frame).ok()?;
    let packed = Pixels {
        x: 0,
        y: 0,
        ..pixels
    };
    let placed_alpha = alpha_sum(&display.image, pixels);
    let packed_alpha = if packed == pixels {
        0
    } else {
        alpha_sum(&display.image, packed)
    };
    if placed_alpha.max(packed_alpha) == 0 {
        return None;
    }
    let chosen = if packed_alpha > placed_alpha {
        packed
    } else {
        pixels
    };
    let still = display.image.crop(chosen).ok()?;
    same_size(&still, frame).then_some(still)
}

fn alpha_sum(image: &Image, pixels: Pixels) -> u64 {
    let row_width = image.width as usize * 4;
    (pixels.y..pixels.y + pixels.height)
        .map(|row| {
            let start = row as usize * row_width + pixels.x as usize * 4;
            let end = start + pixels.width as usize * 4;
            image.rgba[start..end]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| u64::from(pixel[3]))
                .sum::<u64>()
        })
        .sum()
}

fn same_size(image: &Image, frame: Rect) -> bool {
    let (width, height) = image.size();
    (f64::from(width) - frame.width * image.scale).abs() <= WINDOW_PIXEL_TOLERANCE
        && (f64::from(height) - frame.height * image.scale).abs() <= WINDOW_PIXEL_TOLERANCE
}

/// Displays captured before a selector appears, together with eligible window results.
#[derive(Debug)]
pub struct Frozen {
    displays: Vec<DisplayStill>,
    windows: Vec<(Window, Option<Image>)>,
}

/// A selector action in global, top-left-origin screen points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Selection {
    /// A pointer gesture beginning on a particular display.
    Gesture {
        /// Display that received pointer down.
        display: u32,
        /// Press location.
        start: Point,
        /// Release location.
        end: Point,
    },
    /// Keyboard selection of the display at the current pointer.
    Display(Point),
    /// Cancel with Esc or the secondary button.
    Cancel,
}

impl Frozen {
    /// Build a session snapshot from displays and windows in front-to-back order.
    ///
    /// # Errors
    /// Returns an unavailable target error when no valid display was frozen.
    pub fn new(displays: Vec<DisplayStill>, windows: Vec<WindowStills>) -> Result<Self, Error> {
        let displays: Vec<_> = displays
            .into_iter()
            .filter(|display| valid(display.frame))
            .collect();
        if displays.is_empty() {
            return Err(Error::Unavailable);
        }
        let windows = windows
            .into_iter()
            .filter(|candidate| candidate.window.eligible())
            .map(|candidate| (candidate.window, candidate.into_image()))
            .collect();
        Ok(Self { displays, windows })
    }

    /// Images and geometry for all selector surfaces.
    pub fn displays(&self) -> &[DisplayStill] {
        &self.displays
    }

    /// First display containing the pointer, falling back to the first frozen display.
    pub fn display_at(&self, pointer: Point) -> &DisplayStill {
        self.displays
            .iter()
            .find(|display| contains(display.frame, pointer))
            .unwrap_or(&self.displays[0])
    }

    /// Highlight the frontmost eligible target and report whether it has a still.
    pub fn window_at(&self, pointer: Point) -> Option<(Window, bool)> {
        self.target(pointer)
            .map(|(window, still)| (*window, still.is_some()))
    }

    fn target(&self, pointer: Point) -> Option<&(Window, Option<Image>)> {
        self.windows
            .iter()
            .find(|(window, _)| contains(window.frame, pointer))
    }

    /// Resolve a selection, keeping the selector open for an unavailable window still.
    ///
    /// # Errors
    /// Returns an unavailable target error for invalid geometry or a missing display.
    pub fn select(&self, selection: Selection) -> Result<Option<Image>, Error> {
        match selection {
            Selection::Cancel => Ok(None),
            Selection::Display(pointer) => Ok(Some(self.display_at(pointer).image.clone())),
            Selection::Gesture {
                display,
                start,
                end,
            } => {
                let display = self
                    .displays
                    .iter()
                    .find(|still| still.id == display)
                    .ok_or(Error::Unavailable)?;
                if let Some(pixels) =
                    gesture_pixels(display.frame, display.image.size(), start, end)?
                {
                    return display.image.crop(pixels).map(Some);
                }
                if let Some((_, image)) = self.target(end) {
                    return image.clone().map(Some).ok_or(Error::WindowUnavailable);
                }
                Ok(Some(display.image.clone()))
            }
        }
    }
}

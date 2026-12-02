// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Vorssaint
// Ported from Vorssaint Utils, Sources/Vorssaint/Services/QuickTools/ScreenshotRenderer.swift
// and ScreenshotSupport.swift (89d2626).

use tiny_skia::{
    BlendMode, FillRule, IntSize, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint,
    Rect as SkiaRect, Stroke, Transform,
};

use super::{Blur, Image, Pixels, Shape, Snapshot, Style};
use crate::Rect;
use crate::capture::image::{bottom, right};
use crate::capture::{Error, Point};

const TEXT_INSET: f64 = 2.0;
const HIGHLIGHT_ALPHA: f32 = 0.42;

/// Font size in capture pixels and the selected sRGB color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    /// Font size in pixels.
    pub size: f64,
    /// Straight sRGB channels.
    pub rgb: [f64; 3],
}

/// Text measurement and drawing share the same platform font and are replaceable in tests.
pub trait Text {
    /// Measure a line, excluding horizontal padding, in capture pixels.
    fn measure(&self, text: &str, style: TextStyle) -> (f64, f64);

    /// Rasterize a line on a transparent background with two pixels of horizontal padding.
    ///
    /// # Errors
    /// Returns an error if the requested text raster cannot be rendered.
    fn draw(&self, text: &str, style: TextStyle, pixel_limit: (u32, u32)) -> Result<Image, Error>;
}

pub(super) fn text_bounds(
    value: &str,
    origin: Point,
    scale: f64,
    style: Style,
    text: &impl Text,
) -> Rect {
    let (width, height) = text.measure(
        if value.is_empty() { " " } else { value },
        text_style(style, scale),
    );
    Rect {
        x: origin.x,
        y: origin.y,
        width: width.ceil() + 2.0 * TEXT_INSET,
        height: height.ceil(),
    }
}

fn text_style(style: Style, scale: f64) -> TextStyle {
    TextStyle {
        size: f64::from(style.text_size) * scale,
        rgb: style.color.srgb(),
    }
}

#[derive(Debug)]
pub(super) struct Raster {
    image: Image,
    zoom: f64,
    samples: [Option<Option<Sample>>; 2],
}

impl Raster {
    pub(super) fn new(image: Image, zoom: f64) -> Self {
        Self {
            image,
            zoom,
            samples: [None, None],
        }
    }

    pub(super) fn draw(
        &mut self,
        original: &Image,
        state: &Snapshot,
        editing: Option<u64>,
        seed: u64,
        text: &impl Text,
    ) -> Result<Image, Error> {
        let (width, height) = self.image.size();
        let zoom = self.zoom;
        let scale = original.scale().max(0.1) * zoom;
        let fit_point = |point: Point| Point {
            x: point.x * zoom,
            y: point.y * zoom,
        };
        let fit_rect = |area: Rect| Rect {
            x: area.x * zoom,
            y: area.y * zoom,
            width: area.width * zoom,
            height: area.height * zoom,
        };
        let mut surface = pixmap(&self.image).ok_or(Error::Capture)?;
        for mark in state.marks.iter().filter(|mark| Some(mark.id) != editing) {
            let [red, green, blue] = mark.style.color.srgb().map(|value| value as f32);
            let mut paint = Paint::default();
            paint.set_color(
                tiny_skia::Color::from_rgba(red, green, blue, 1.0).ok_or(Error::Capture)?,
            );
            let stroke = Stroke {
                width: (mark.style.stroke.points() * scale) as f32,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            match &mark.shape {
                Shape::Arrow([tail, tip]) => {
                    if let Some(path) =
                        arrow(fit_point(*tail), fit_point(*tip), f64::from(stroke.width))
                    {
                        surface.fill_path(
                            &path,
                            &paint,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
                Shape::Rectangle(area) | Shape::Ellipse(area) => {
                    if let Some(area) = rect(fit_rect(*area)) {
                        let path = if matches!(mark.shape, Shape::Rectangle(_)) {
                            Some(PathBuilder::from_rect(area))
                        } else {
                            PathBuilder::from_oval(area)
                        };
                        if let Some(path) = path {
                            surface.stroke_path(
                                &path,
                                &paint,
                                &stroke,
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                }
                Shape::Highlighter(area) => {
                    if let Some(area) = rect(fit_rect(*area)) {
                        paint.blend_mode = BlendMode::Multiply;
                        paint.set_color(
                            tiny_skia::Color::from_rgba(red, green, blue, HIGHLIGHT_ALPHA)
                                .ok_or(Error::Capture)?,
                        );
                        surface.fill_rect(area, &paint, Transform::identity(), None);
                    }
                }
                Shape::Blur(area) => {
                    let index = usize::from(mark.style.blur == Blur::Soft);
                    let sample = self.samples[index]
                        .get_or_insert_with(|| sample(original, state.crop, mark.style.blur, seed));
                    replace(
                        &mut surface,
                        fit_rect(*area),
                        sample.as_ref(),
                        mark.style.blur,
                    );
                }
                Shape::Text { bounds, value } if !value.is_empty() => {
                    let bounds = fit_rect(*bounds);
                    let x = bounds.x.round() as i32;
                    let y = bounds.y.round() as i32;
                    let limit = (
                        (f64::from(width) - f64::from(x))
                            .max(0.0)
                            .min(bounds.width.ceil()) as u32,
                        (f64::from(height) - f64::from(y))
                            .max(0.0)
                            .min(bounds.height.ceil()) as u32,
                    );
                    if limit.0 == 0
                        || limit.1 == 0
                        || f64::from(x) + bounds.width < 0.0
                        || f64::from(y) + bounds.height < 0.0
                    {
                        continue;
                    }
                    let line = text.draw(value, text_style(mark.style, scale), limit)?;
                    let glyphs = pixmap(&line).ok_or(Error::Capture)?;
                    surface.draw_pixmap(
                        x,
                        y,
                        glyphs.as_ref(),
                        &PixmapPaint::default(),
                        Transform::identity(),
                        None,
                    );
                }
                Shape::Text { .. } => {}
            }
        }
        let mut rgba = surface.take();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            let alpha = u32::from(pixel[3]);
            if alpha > 0 && alpha < 255 {
                for channel in &mut pixel[..3] {
                    *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        Image::new(width, height, self.image.scale(), rgba)
    }
}

fn rect(rect: Rect) -> Option<SkiaRect> {
    SkiaRect::from_xywh(
        rect.x as f32,
        rect.y as f32,
        rect.width as f32,
        rect.height as f32,
    )
}

fn pixmap(image: &Image) -> Option<Pixmap> {
    let (width, height) = image.size();
    let size = IntSize::from_wh(width, height)?;
    let mut pixels = image.rgba().to_vec();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    Pixmap::from_vec(pixels, size)
}

fn arrow(tail: Point, tip: Point, width: f64) -> Option<tiny_skia::Path> {
    let dx = tip.x - tail.x;
    let dy = tip.y - tail.y;
    let angle = dy.atan2(dx);
    let distance = dx.hypot(dy);
    let length =
        (10.0_f64.max(width * 3.4)).min((distance * 0.72).max((width * 1.2).min(distance)));
    let spread = std::f64::consts::PI / 7.0;
    let wing = |angle: f64| Point {
        x: tip.x - length * angle.cos(),
        y: tip.y - length * angle.sin(),
    };
    let left = wing(angle - spread);
    let right = wing(angle + spread);
    let base = Point {
        x: f64::midpoint(left.x, right.x),
        y: f64::midpoint(left.y, right.y),
    };
    let half = width / 2.0;
    let side = Point {
        x: -angle.sin() * half,
        y: angle.cos() * half,
    };
    let offset =
        |point: Point, direction: f64| (point.x + side.x * direction, point.y + side.y * direction);
    let (x, y) = offset(tail, 1.0);
    let mut path = PathBuilder::new();
    path.move_to(x as f32, y as f32);
    let (base_left_x, base_left_y) = offset(base, 1.0);
    let (base_right_x, base_right_y) = offset(base, -1.0);
    let (tail_right_x, tail_right_y) = offset(tail, -1.0);
    for (x, y) in [
        (base_left_x, base_left_y),
        (left.x, left.y),
        (tip.x, tip.y),
        (right.x, right.y),
        (base_right_x, base_right_y),
        (tail_right_x, tail_right_y),
    ] {
        path.line_to(x as f32, y as f32);
    }
    // A cubic spanning the rear half of the rounded tail.
    let tangent = 4.0 / 3.0 * half;
    let back = (angle.cos() * tangent, angle.sin() * tangent);
    path.cubic_to(
        (tail_right_x - back.0) as f32,
        (tail_right_y - back.1) as f32,
        (x - back.0) as f32,
        (y - back.1) as f32,
        x as f32,
        y as f32,
    );
    path.close();
    path.finish()
}

#[derive(Debug)]
struct Sample {
    width: usize,
    height: usize,
    pixels: Vec<[u8; 4]>,
}

fn sample(image: &Image, region: Pixels, style: Blur, mut noise: u64) -> Option<Sample> {
    let (width, height) = (region.width as usize, region.height as usize);
    let stride = image.size().0 as usize;
    let offset = region.y as usize * stride + region.x as usize;
    let block = (width.min(height) / 55).max(10);
    let step = if style == Blur::Pixelate {
        block
    } else {
        (block / 4).max(1)
    };
    let (columns, rows) = ((width / step).max(1), (height / step).max(1));
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(columns.checked_mul(rows)?).ok()?;
    for y in 0..rows {
        let mut random = 0;
        for x in 0..columns {
            if x % 8 == 0 {
                noise = noise.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut value = noise;
                value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                random = value ^ (value >> 31);
            }
            let shift = i32::from((random >> ((x % 8) * 8)) as u8) % 19 - 9;
            let top = y * height / rows;
            let bottom = (y + 1) * height / rows;
            let left = x * width / columns;
            let right = (x + 1) * width / columns;
            let mut sum = [0_u64; 4];
            for row in top..bottom {
                let start = (offset + row * stride + left) * 4;
                let end = (offset + row * stride + right) * 4;
                for pixel in image.rgba()[start..end].as_chunks::<4>().0 {
                    let alpha = u64::from(pixel[3]);
                    for channel in 0..3 {
                        sum[channel] += (u64::from(pixel[channel]) * alpha + 127) / 255;
                    }
                    sum[3] += alpha;
                }
            }
            let count = ((right - left) * (bottom - top)) as u64;
            let mut color = sum.map(|value| (value / count) as u8);
            let alpha = i32::from(color[3]);
            for channel in &mut color[..3] {
                *channel = (i32::from(*channel) + shift).clamp(0, alpha) as u8;
            }
            pixels.push(color);
        }
    }
    let sample = Sample {
        width: columns,
        height: rows,
        pixels,
    };
    if style == Blur::Soft {
        smooth(sample, 0.8 * block as f64 / step as f64)
    } else {
        Some(sample)
    }
}

fn smooth(mut sample: Sample, sigma: f64) -> Option<Sample> {
    let radius = (sigma * 3.0).ceil() as i32;
    let weights: Vec<_> = (-radius..=radius)
        .map(|offset| {
            let scaled = f64::from(offset) / sigma;
            (-scaled * scaled / 2.0).exp()
        })
        .collect();
    let sum: f64 = weights.iter().sum();
    let mut scratch = Vec::new();
    scratch.try_reserve_exact(sample.pixels.len()).ok()?;
    for vertical in [false, true] {
        scratch.clear();
        for y in 0..sample.height {
            for x in 0..sample.width {
                let mut result = [0.0; 4];
                for (offset, weight) in (-radius..=radius).zip(&weights) {
                    let point = |index: usize, limit: usize| {
                        (index as i64 + i64::from(offset)).clamp(0, limit as i64 - 1) as usize
                    };
                    let index = if vertical {
                        point(y, sample.height) * sample.width + x
                    } else {
                        y * sample.width + point(x, sample.width)
                    };
                    for (result, color) in result.iter_mut().zip(sample.pixels[index]) {
                        *result += f64::from(color) * weight;
                    }
                }
                scratch.push(result.map(|value| (value / sum).round() as u8));
            }
        }
        std::mem::swap(&mut sample.pixels, &mut scratch);
    }
    Some(sample)
}

fn replace(surface: &mut Pixmap, area: Rect, sample: Option<&Sample>, style: Blur) {
    let (width, height) = (surface.width() as usize, surface.height() as usize);
    let left = area.x.floor().clamp(0.0, width as f64) as usize;
    let top = area.y.floor().clamp(0.0, height as f64) as usize;
    let right = right(area).ceil().clamp(0.0, width as f64) as usize;
    let bottom = bottom(area).ceil().clamp(0.0, height as f64) as usize;
    for y in top..bottom {
        for x in left..right {
            let rgba = sample.map_or([0, 0, 0, 255], |sample| {
                if style == Blur::Pixelate {
                    sample.pixels
                        [y * sample.height / height * sample.width + x * sample.width / width]
                } else {
                    interpolate(sample, x, y, width, height)
                }
            });
            let index = (y * width + x) * 4;
            surface.data_mut()[index..index + 4].copy_from_slice(&rgba);
        }
    }
}

fn interpolate(sample: &Sample, x: usize, y: usize, width: usize, height: usize) -> [u8; 4] {
    let coordinate = |value: usize, small: usize, large: usize| {
        let position = ((value as f64 + 0.5) * small as f64 / large as f64 - 0.5)
            .clamp(0.0, (small - 1) as f64);
        let index = position.floor() as usize;
        (index, (index + 1).min(small - 1), position.fract())
    };
    let (x0, x1, dx) = coordinate(x, sample.width, width);
    let (y0, y1, dy) = coordinate(y, sample.height, height);
    let [top_left, top_right, bottom_left, bottom_right] = [
        y0 * sample.width + x0,
        y0 * sample.width + x1,
        y1 * sample.width + x0,
        y1 * sample.width + x1,
    ]
    .map(|index| sample.pixels[index]);
    std::array::from_fn(|channel| {
        let mix = |left: u8, right: u8| f64::from(left) * (1.0 - dx) + f64::from(right) * dx;
        (mix(top_left[channel], top_right[channel]) * (1.0 - dy)
            + mix(bottom_left[channel], bottom_right[channel]) * dy)
            .round() as u8
    })
}

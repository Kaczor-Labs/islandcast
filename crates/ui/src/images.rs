// `tile` is ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// c2690533874e22df6bef89e8288b2e4e246bc258 (v0.17.0), Tinycast/DesignSystem/IconTile.swift and
// Theme.swift (`Theme.IconTile`, `IconCache.appIconBody`). AGPL-3.0-or-later.
//
// Changed in the port: the corners are circular, not continuous.

//! The pictures the views show: SF Symbols and file icons, drawn by the app and kept here.

use std::sync::Arc;

use gpui_kit::component::{Icon, Sizable};
use gpui_kit::{
    AnyElement, App, Hsla, Image, ImageFormat, RenderImage, Rgba as Color, SvgRenderer, div, img,
    linear_color_stop, linear_gradient, prelude::*, px,
};
use islandcast_core::cache::BoundedCache;
use islandcast_core::{IconStyle, IconTint, Ramp, Rgba};

use crate::theme;

/// The share of a tile the glyph fits in.
const GLYPH_RATIO: f32 = 0.6;
/// The rim's width, as a share of the tile.
const EDGE_RATIO: f32 = 0.02;
/// An app icon's body on its canvas, 824 of 1024, so a tile in a row of apps is their size.
const APP_ICON_BODY: f32 = 824.0 / 1024.0;
/// The pictures one view keeps; past it the oldest go.
const MAX_PICTURES: usize = 1_024;

/// Decodes PNG bytes into pixels the caller owns, so it can give them back with [`release`]:
/// gpui's own cache never lets go of an `Image` drawn with `img`.
pub fn decode_png(png: Vec<u8>) -> Option<Arc<RenderImage>> {
    // No SVG is decoded here, so the renderer needs no assets.
    Image::from_bytes(ImageFormat::Png, png)
        .to_image_data(SvgRenderer::new(Arc::new(())))
        .ok()
}

/// Gives a picture's pixels back, with its copy in every window's atlas.
pub fn release(picture: Arc<RenderImage>, cx: &mut App) {
    // Deferred: a window being drawn is not among those the atlas copy is dropped from.
    cx.defer(move |cx| cx.drop_image(picture, None));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Medium,
    Semibold,
}

/// How a symbol is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    /// In the app's appearance, at the symbol's own size.
    Plain,
    /// As a tile's glyph: in the light appearance and cut to its ink, to be scaled to fit.
    Tile,
}

/// One picture the app is asked to draw.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Request {
    Symbol {
        name: String,
        /// The point size, in tenths.
        size: u32,
        weight: Weight,
        /// A vertical gradient; a plain colour is the same at both ends.
        ink: Ramp,
        glyph: Glyph,
    },
    /// The Finder icon of the file at this path, `points` wide and high.
    FileIcon { path: String, points: u32 },
}

/// A drawn picture and the size to show it at, in points.
#[derive(Clone, Debug)]
pub struct Picture {
    pub png: Vec<u8>,
    pub width: f32,
    pub height: f32,
}

type Loader = Box<dyn Fn(&Request) -> Option<Picture>>;
type Drawn = Option<(Arc<RenderImage>, f32, f32)>;

/// Draws each picture once and keeps it until [`Images::clear`].
pub struct Images {
    loader: Loader,
    loaded: BoundedCache<Request, Drawn>,
    /// Pictures the cap pushed out, given back at the next `clear`.
    evicted: Vec<Arc<RenderImage>>,
    style: IconStyle,
}

impl Images {
    pub fn new(loader: impl Fn(&Request) -> Option<Picture> + 'static) -> Self {
        Self {
            loader: Box::new(loader),
            loaded: BoundedCache::new(MAX_PICTURES),
            evicted: Vec::new(),
            style: IconStyle::STANDARD,
        }
    }

    /// Gives back every picture drawn so far; they are drawn again when next asked for.
    pub fn clear(&mut self, cx: &mut App) {
        let drawn = self.loaded.clear().into_iter().flatten();
        let pictures: Vec<_> = drawn.map(|(picture, ..)| picture).collect();
        for picture in pictures.into_iter().chain(self.evicted.drain(..)) {
            release(picture, cx);
        }
    }

    /// Tiles painted in the system's icon style instead of the colourful standard one.
    pub fn with_icon_style(mut self, style: IconStyle) -> Self {
        self.style = style;
        self
    }

    /// No pictures at all, for a test that only checks behaviour.
    pub fn none() -> Self {
        Self::new(|_| None)
    }

    fn get(&mut self, request: Request) -> Drawn {
        if let Some(drawn) = self.loaded.get(&request) {
            return drawn.clone();
        }
        let drawn = (self.loader)(&request)
            .and_then(|picture| Some((decode_png(picture.png)?, picture.width, picture.height)));
        let evicted = self.loaded.insert(request, drawn.clone());
        self.evicted
            .extend(evicted.into_iter().flatten().map(|(picture, ..)| picture));
        drawn
    }

    /// A system glyph centred in a square `slot` points wide.
    pub fn symbol(
        &mut self,
        name: &str,
        size: f32,
        weight: Weight,
        color: Hsla,
        slot: f32,
    ) -> AnyElement {
        let cell = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(slot));
        // Tinycast bundles this glyph because Bluetooth is not an SF Symbol.
        if name == "bluetooth" {
            return cell
                .child(
                    Icon::default()
                        .data(include_bytes!("../assets/bluetooth.svg"))
                        .with_size(px(size))
                        .text_color(color),
                )
                .into_any_element();
        }
        let request = Request::Symbol {
            name: name.to_owned(),
            size: (size * 10.0).round() as u32,
            weight,
            ink: Ramp {
                top: rgba(color),
                bottom: rgba(color),
            },
            glyph: Glyph::Plain,
        };
        let picture = self.get(request);
        cell.children(picture.map(|(image, width, height)| img(image).w(px(width)).h(px(height))))
            .into_any_element()
    }

    /// A symbol on a tile `side` points wide that fills its frame: a Settings page's icon or a
    /// feature switch's.
    pub fn tile(&mut self, symbol: &str, tint: IconTint, side: f32) -> AnyElement {
        self.tile_in(symbol, tint, side, 1.0)
    }

    /// A tile in a `frame` points wide, the size of an app icon's body there, for a row that
    /// may sit among applications.
    pub fn row_tile(&mut self, symbol: &str, tint: IconTint, frame: f32) -> AnyElement {
        self.tile_in(symbol, tint, frame, APP_ICON_BODY)
    }

    fn tile_in(&mut self, symbol: &str, tint: IconTint, frame: f32, extent: f32) -> AnyElement {
        let paint = self.style.paint(tint);
        let side = frame * extent;
        let radius = side * 0.26;
        let edge = (side * EDGE_RATIO).max(0.5);
        let ground = || vertical(paint.ground.top, paint.ground.bottom);
        let rim = linear_gradient(
            180.0,
            linear_color_stop(theme::white(0.26), 0.0),
            linear_color_stop(theme::white(0.03), 0.6),
        );
        let glyph = self.glyph(symbol, paint.ink, side * GLYPH_RATIO);
        let tile = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(side))
            .rounded(px(radius))
            .bg(ground())
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(radius))
                    .bg(rim)
                    .p(px(edge))
                    .child(div().size_full().rounded(px(radius - edge)).bg(ground())),
            )
            .child(glyph);
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(frame))
            .child(tile)
            .into_any_element()
    }

    /// A symbol scaled to fit a square `fit` points wide, in `ink`.
    fn glyph(&mut self, name: &str, ink: Ramp, fit: f32) -> AnyElement {
        // Tinycast bundles this glyph because Bluetooth is not an SF Symbol.
        if name == "bluetooth" {
            return Icon::default()
                .data(include_bytes!("../assets/bluetooth.svg"))
                .with_size(px(fit))
                .text_color(color(ink.top))
                .into_any_element();
        }
        let request = Request::Symbol {
            name: name.to_owned(),
            size: (fit * 10.0).round() as u32,
            weight: Weight::Semibold,
            ink,
            glyph: Glyph::Tile,
        };
        let picture = self.get(request);
        div()
            .relative()
            .children(picture.map(|(image, width, height)| {
                let scale = fit / width.max(height);
                img(image).w(px(width * scale)).h(px(height * scale))
            }))
            .into_any_element()
    }

    /// A file's Finder icon, `points` wide and high.
    pub fn file_icon(&mut self, path: &str, points: f32) -> AnyElement {
        let request = Request::FileIcon {
            path: path.to_owned(),
            points: points.round() as u32,
        };
        let picture = self.get(request);
        div()
            .flex_none()
            .size(px(points))
            .children(picture.map(|(image, ..)| img(image).size(px(points))))
            .into_any_element()
    }
}

fn rgba(color: Hsla) -> Rgba {
    let rgba = color.to_rgb();
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    [
        channel(rgba.r),
        channel(rgba.g),
        channel(rgba.b),
        channel(rgba.a),
    ]
}

fn color([red, green, blue, alpha]: Rgba) -> Color {
    let channel = |value: u8| f32::from(value) / 255.0;
    Color {
        r: channel(red),
        g: channel(green),
        b: channel(blue),
        a: channel(alpha),
    }
}

fn vertical(top: Rgba, bottom: Rgba) -> gpui_kit::Background {
    linear_gradient(
        180.0,
        linear_color_stop(color(top), 0.0),
        linear_color_stop(color(bottom), 1.0),
    )
}

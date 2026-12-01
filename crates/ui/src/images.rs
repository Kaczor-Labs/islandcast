// `tile` and the tints are ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5, Tinycast/DesignSystem/IconTile.swift (the regular
// material on a dark surface). AGPL-3.0-or-later.

//! The pictures the views show: SF Symbols and file icons, drawn by the app and kept here.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::component::{Icon, Sizable};
use gpui_kit::{
    AnyElement, Hsla, Image, ImageFormat, div, img, linear_color_stop, linear_gradient, prelude::*,
    px, rgb,
};
use islandcast_core::IconTint;

use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Medium,
    Semibold,
}

/// One picture the app is asked to draw.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Request {
    Symbol {
        name: String,
        /// The point size, in tenths.
        size: u32,
        weight: Weight,
        /// Red, green, blue and alpha, each 0–255.
        color: [u8; 4],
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

type Loader = std::rc::Rc<dyn Fn(&Request) -> Option<Picture>>;

/// Draws each picture once and keeps it for the life of the view.
pub struct Images {
    loader: Loader,
    loaded: HashMap<Request, Option<(Arc<Image>, f32, f32)>>,
}

impl Images {
    pub fn new(loader: impl Fn(&Request) -> Option<Picture> + 'static) -> Self {
        Self {
            loader: std::rc::Rc::new(loader),
            loaded: HashMap::new(),
        }
    }

    /// Uses the same renderer with a view-local transient cache.
    pub fn isolated(&self) -> Self {
        Self {
            loader: self.loader.clone(),
            loaded: HashMap::new(),
        }
    }

    pub fn clear(&mut self) {
        self.loaded.clear();
    }

    /// No pictures at all, for a test that only checks behaviour.
    pub fn none() -> Self {
        Self::new(|_| None)
    }

    fn get(&mut self, request: Request) -> Option<(Arc<Image>, f32, f32)> {
        let loader = &self.loader;
        self.loaded
            .entry(request)
            .or_insert_with_key(|request| {
                let picture = loader(request)?;
                let image = Arc::new(Image::from_bytes(ImageFormat::Png, picture.png));
                Some((image, picture.width, picture.height))
            })
            .clone()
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
        let rgba = color.to_rgb();
        let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        let request = Request::Symbol {
            name: name.to_owned(),
            size: (size * 10.0).round() as u32,
            weight,
            color: [
                channel(rgba.r),
                channel(rgba.g),
                channel(rgba.b),
                channel(rgba.a),
            ],
        };
        let picture = self.get(request);
        cell.children(picture.map(|(image, width, height)| img(image).w(px(width)).h(px(height))))
            .into_any_element()
    }

    /// A symbol on a tinted tile `side` points wide, the icon of everything that is not an
    /// application.
    pub fn tile(&mut self, symbol: &str, tint: IconTint, side: f32) -> AnyElement {
        let (top, bottom) = tint_fill(tint);
        let glyph = self.symbol(
            symbol,
            side * 0.6 * 0.82,
            Weight::Semibold,
            theme::white(1.0),
            side,
        );
        div()
            .flex_none()
            .size(px(side))
            .rounded(px(side * 0.26))
            .bg(linear_gradient(
                180.0,
                linear_color_stop(rgb(top), 0.0),
                linear_color_stop(rgb(bottom), 1.0),
            ))
            .border(px((side * 0.02).max(0.5)))
            .border_color(theme::white(0.14))
            .child(glyph)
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

/// A tile's gradient, top and bottom.
fn tint_fill(tint: IconTint) -> (u32, u32) {
    match tint {
        IconTint::Gray => (0x00A9_A9AF, 0x0077_777D),
        IconTint::Graphite => (0x0055_555B, 0x001F_1F22),
        IconTint::Blue => (0x004A_A3FF, 0x000B_6BF5),
        IconTint::Orange => (0x00FF_AD42, 0x00FF_8600),
        IconTint::Red => (0x00FF_6A60, 0x00EE_3B31),
        IconTint::Indigo => (0x0085_83FF, 0x0054_51E0),
        IconTint::Pink => (0x00FF_6B87, 0x00F5_2E57),
        IconTint::Cyan => (0x005C_C8F7, 0x001B_9BE0),
    }
}

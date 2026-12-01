//! The pictures the views show: SF Symbols and file icons, drawn by the app and kept here.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::{AnyElement, Hsla, Image, ImageFormat, div, img, prelude::*, px};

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

type Loader = Box<dyn Fn(&Request) -> Option<Picture>>;

/// Draws each picture once and keeps it for the life of the view.
pub struct Images {
    loader: Loader,
    loaded: HashMap<Request, Option<(Arc<Image>, f32, f32)>>,
}

impl Images {
    pub fn new(loader: impl Fn(&Request) -> Option<Picture> + 'static) -> Self {
        Self {
            loader: Box::new(loader),
            loaded: HashMap::new(),
        }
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

    /// An SF Symbol centred in a square `slot` points wide.
    pub fn symbol(
        &mut self,
        name: &str,
        size: f32,
        weight: Weight,
        color: Hsla,
        slot: f32,
    ) -> AnyElement {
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
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(slot))
            .children(picture.map(|(image, width, height)| img(image).w(px(width)).h(px(height))))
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

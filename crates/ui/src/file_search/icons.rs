// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/UI/FileSearchList.swift and Tinycast/Platform/Images/FileIconStamp.swift.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, Image, ImageFormat, ObjectFit, div, img,
    prelude::*, px,
};

use crate::theme::{self, radius, size};

const POINTS: f32 = size::RESULT_ROW_ICON;
const PIXELS: u32 = POINTS as u32 * 2;
const MAX_ICONS: usize = 8 * 1024 * 1024 / (PIXELS as usize * PIXELS as usize * 4);

type Loader = Arc<dyn Fn(&Path, u32) -> Option<Vec<u8>> + Send + Sync>;

/// Transient file-result icons. A close invalidates anything still being decoded.
pub struct FileIcons {
    load: Loader,
    images: HashMap<PathBuf, Option<Arc<Image>>>,
    generation: u64,
}

impl FileIcons {
    pub fn new(load: impl Fn(&Path, u32) -> Option<Vec<u8>> + Send + Sync + 'static) -> Self {
        Self {
            load: Arc::new(load),
            images: HashMap::new(),
            generation: 0,
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if !self.images.is_empty() {
            self.images.clear();
            self.generation = self.generation.wrapping_add(1);
            cx.notify();
        }
    }

    fn request(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.images.contains_key(&path) {
            return;
        }
        if self.images.len() >= MAX_ICONS {
            self.clear(cx);
        }
        self.images.insert(path.clone(), None);
        let load = self.load.clone();
        let work_path = path.clone();
        let generation = self.generation;
        let task = cx.background_spawn(async move { load(&work_path, PIXELS) });
        cx.spawn(async move |view, cx| {
            let image = task
                .await
                .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
            view.update(cx, |view, cx| {
                if view.generation == generation {
                    view.images.insert(path, image);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}

pub(crate) fn icon(cache: Option<&Entity<FileIcons>>, path: &Path, cx: &mut App) -> AnyElement {
    let image = cache.and_then(|cache| {
        let state = cache.read(cx);
        if let Some(image) = state.images.get(path) {
            return image.clone();
        }
        let cache = cache.downgrade();
        let path = path.to_owned();
        cx.defer(move |cx| {
            cache.update(cx, |cache, cx| cache.request(path, cx)).ok();
        });
        None
    });
    div()
        .flex_none()
        .size(px(POINTS))
        .rounded(px(radius::ROW))
        .when(image.is_none(), |tile| tile.bg(theme::control_surface()))
        .children(image.map(|image| img(image).size_full().object_fit(ObjectFit::Contain)))
        .into_any_element()
}

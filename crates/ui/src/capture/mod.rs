//! The frozen selector, screenshot editor and island feedback.

use std::sync::Arc;

use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};

mod editor;
mod notice;
mod recording;
mod selector;

pub use editor::{Edit, EditorView};
pub use notice::{Feedback, NoticeAction, NoticeView};
pub use recording::{
    RecordingStatus, StopRecording, TRIMMER_HEIGHT, TrimAction, Trimmer, VIDEO_HEIGHT, VIDEO_WIDTH,
};
pub use selector::{Pick, Selector};

fn picture(image: &islandcast_core::capture::Image) -> Arc<RenderImage> {
    let (width, height) = image.size();
    let mut bytes = image.rgba().to_vec();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let pixels = RgbaImage::from_raw(width, height, bytes)
        .expect("capture images always contain width × height RGBA pixels");
    Arc::new(RenderImage::new([Frame::new(pixels)]))
}

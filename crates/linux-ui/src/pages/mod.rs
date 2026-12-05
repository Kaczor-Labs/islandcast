pub mod ai_usage;
pub mod clipboard;
pub mod day;
pub mod emoji;
pub mod launcher;
pub mod now_playing;
pub mod overview;
pub mod pill;
pub mod settings;
pub mod system;
pub mod timer_alarm;
pub mod waiting;

use gtk4::prelude::*;

use crate::island::surface::SurfaceMode;
use crate::style::{Finish, apply_finish_class};

pub fn apply_surface_classes(
    widget: &impl IsA<gtk4::Widget>,
    finish: Finish,
    surface: SurfaceMode,
    is_bar: bool,
) {
    apply_finish_class(widget, finish);
    for cls in ["bar-tint", "bar-solid", "pane-tint", "pane-solid"] {
        widget.remove_css_class(cls);
    }
    let class = match (is_bar, surface) {
        (true, SurfaceMode::Glass) => "bar-tint",
        (true, SurfaceMode::Solid) => "bar-solid",
        (false, SurfaceMode::Glass) => "pane-tint",
        (false, SurfaceMode::Solid) => "pane-solid",
    };
    widget.add_css_class(class);
}

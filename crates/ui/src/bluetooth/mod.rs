//! The island's notice for a Bluetooth accessory whose battery runs low.

use gpui_kit::{div, prelude::*, px};
use islandcast_core::bluetooth::LowBattery;

use crate::images::{Images, Weight};
use crate::{form::text, theme};

/// The words the notice shows.
pub fn title(notice: &LowBattery) -> String {
    format!("{} battery {}%", notice.name, notice.level)
}

/// The pill's width while it shows the notice, in points.
pub fn pill_width(notice: &LowBattery) -> f64 {
    (50.0 + 7.0 * title(notice).chars().count() as f64)
        .clamp(islandcast_core::island::PILL_WIDTH, 460.0)
}

pub(crate) fn activity(notice: &LowBattery, images: &mut Images) -> gpui_kit::Div {
    let color = theme::text_primary();
    div()
        .flex()
        .items_center()
        .size_full()
        .overflow_hidden()
        .px(px(theme::spacing::MD))
        .gap(px(theme::spacing::SM))
        .child(images.symbol("battery.25percent", 12.0, Weight::Regular, color, 14.0))
        .child(
            text(title(notice), theme::font::BAR, color)
                .min_w_0()
                .text_ellipsis(),
        )
}

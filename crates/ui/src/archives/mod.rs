// Ported from Tinycast, Archives/UI/ArchivesSettingsView.swift and Archives/ArchivesAddon.swift,
// fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

mod question;
mod settings;

use gpui_kit::component::{Sizable, spinner::Spinner};
use gpui_kit::{div, prelude::*, px};

use crate::{form::text, theme};

pub use question::{Prompt, QuestionView};
pub use settings::{Change, SettingsSection, Snapshot};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub symbol: &'static str,
    pub running: bool,
    pub failed: bool,
}

pub(crate) fn activity(notice: &Notice, images: &mut crate::images::Images) -> gpui_kit::Div {
    let color = if notice.failed {
        gpui_kit::rgb(0xff9a94).into()
    } else {
        theme::text_primary()
    };
    let icon = images.symbol(
        notice.symbol,
        12.0,
        crate::images::Weight::Regular,
        color,
        14.0,
    );
    div()
        .flex()
        .items_center()
        .size_full()
        .overflow_hidden()
        .px(px(theme::spacing::MD))
        .gap(px(theme::spacing::SM))
        .child(icon)
        .child(
            text(notice.text.clone(), theme::font::BAR, color)
                .min_w_0()
                .text_ellipsis(),
        )
        .when(notice.running, |row| row.child(Spinner::new().small()))
}

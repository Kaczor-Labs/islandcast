// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/DesignSystem/SettingsComponents.swift (`SettingsRow`, `SettingsFeatureToggleLabel`,
// `SettingsFilterField`, `settingsEnabled` and the field well `AliasField` and
// `ShortcutRecorder` share). AGPL-3.0-or-later.
//
// Changed in the port: the source's pages are SwiftUI grouped forms, which macOS draws. gpui has
// no such form, so `page` and `section` draw one: a titled group of rows on a faint card with
// hairlines between the rows. Their sizes are the system's, written out in `metrics`.

//! The grouped form every Settings page is built from.

use gpui_kit::component::Sizable;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::switch::Switch;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, Hsla, ScrollHandle, SharedString, Window, div,
    prelude::*, px,
};

use crate::theme::{self, spacing};

/// The sizes of a grouped form on macOS, in points.
pub mod metrics {
    /// Space around a page's sections and between them.
    pub const PAGE_PADDING: f32 = 20.0;
    pub const SECTION_SPACING: f32 = 20.0;
    /// A section's title, set in from the card's edge like the rows' text.
    pub const HEADER_FONT: f32 = 13.0;
    pub const HEADER_BOTTOM: f32 = 8.0;
    pub const CARD_RADIUS: f32 = 10.0;
    pub const ROW_PADDING: f32 = 10.0;
    pub const ROW_MIN_HEIGHT: f32 = 38.0;
    pub const TITLE_FONT: f32 = 13.0;
    pub const SUBTITLE_FONT: f32 = 11.0;
    /// `Theme.Size.settingsRowIcon`.
    pub const ROW_ICON: f32 = 20.0;
    /// `SettingsListMetrics.iconSize`: a row's icon scaled so its body matches an app icon's.
    pub const LIST_ICON: f32 = 24.0;
    /// `SettingsListMetrics.featureIconSize`.
    pub const FEATURE_ICON: f32 = 30.0;
    /// `Theme.Size.shortcutRecorder` by the recorder's fixed height.
    pub const FIELD_WIDTH: f32 = 120.0;
    pub const FIELD_HEIGHT: f32 = 24.0;
    /// `Theme.Radius.menu`, the field well's corner.
    pub const FIELD_RADIUS: f32 = 6.0;
    /// `Theme.Size.recorderKeyCap` and `Theme.Radius.recorderKeyCap`.
    pub const RECORDER_KEY_CAP: f32 = 16.0;
    pub const RECORDER_KEY_CAP_RADIUS: f32 = 4.0;
    /// `LauncherItemsTable.rowHeight`.
    pub const TABLE_ROW_HEIGHT: f32 = 45.0;
    /// What `settingsEnabled` dims a disabled control to.
    pub const DISABLED_OPACITY: f32 = 0.45;
}

/// One line of text in the system font.
pub fn text(value: impl Into<SharedString>, size: f32, color: Hsla) -> gpui_kit::Div {
    div()
        .text_size(px(size))
        .line_height(px((size * 1.3).round()))
        .text_color(color)
        .whitespace_nowrap()
        .child(value.into())
}

/// A page: its sections in a column that scrolls.
pub fn page(
    id: impl Into<ElementId>,
    scroll: &ScrollHandle,
    sections: Vec<AnyElement>,
) -> AnyElement {
    div()
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(metrics::SECTION_SPACING))
                .p(px(metrics::PAGE_PADDING))
                .children(sections),
        )
        .into_any_element()
}

/// A titled group of rows on one card, with a hairline between each two rows.
pub fn section(header: Option<&str>, rows: Vec<AnyElement>) -> AnyElement {
    let last = rows.len().saturating_sub(1);
    let rows = rows.into_iter().enumerate().map(|(index, row)| {
        div()
            .flex()
            .flex_col()
            .child(row)
            .when(index < last, |this| {
                this.child(
                    div()
                        .mx(px(metrics::ROW_PADDING))
                        .h(px(theme::size::HAIRLINE))
                        .bg(theme::separator()),
                )
            })
    });
    div()
        .flex()
        .flex_col()
        .children(header.map(|title| {
            text(
                title.to_owned(),
                metrics::HEADER_FONT,
                theme::text_primary(),
            )
            .font_weight(FontWeight::SEMIBOLD)
            .pl(px(metrics::ROW_PADDING))
            .pb(px(metrics::HEADER_BOTTOM))
        }))
        .child(
            div()
                .flex()
                .flex_col()
                .rounded(px(metrics::CARD_RADIUS))
                .bg(theme::card_fill())
                .border_1()
                .border_color(theme::white(0.06))
                .overflow_hidden()
                .children(rows),
        )
        .into_any_element()
}

/// A row: an icon, a title over an optional subtitle, and a control at the trailing edge.
#[derive(Default)]
pub struct Row {
    title: SharedString,
    subtitle: Option<SharedString>,
    icon: Option<AnyElement>,
    trailing: Vec<AnyElement>,
    title_weight: Option<FontWeight>,
    subtitle_size: f32,
    label_opacity: f32,
    height: Option<f32>,
}

impl Row {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            subtitle_size: metrics::SUBTITLE_FONT,
            label_opacity: 1.0,
            ..Self::default()
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn icon(mut self, icon: AnyElement) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Adds a control at the trailing edge, after the ones already there.
    pub fn trailing(mut self, control: impl IntoElement) -> Self {
        self.trailing.push(control.into_any_element());
        self
    }

    /// A feature switch's label: a semibold title over a larger subtitle.
    pub fn feature(mut self) -> Self {
        self.title_weight = Some(FontWeight::SEMIBOLD);
        self.subtitle_size = 12.0;
        self
    }

    /// Dims the icon and the text, as a row hidden from the launcher is.
    pub fn label_opacity(mut self, opacity: f32) -> Self {
        self.label_opacity = opacity;
        self
    }

    /// A fixed height, for a row in a table.
    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    pub fn build(self) -> AnyElement {
        let label = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(spacing::XXS))
            .opacity(self.label_opacity)
            .child(
                text(self.title, metrics::TITLE_FONT, theme::text_primary())
                    .overflow_hidden()
                    .text_ellipsis()
                    .when_some(self.title_weight, |this, weight| this.font_weight(weight)),
            )
            .children(self.subtitle.map(|subtitle| {
                text(subtitle, self.subtitle_size, theme::text_secondary())
                    .overflow_hidden()
                    .text_ellipsis()
            }));
        div()
            .flex()
            .items_center()
            .gap(px(spacing::LG))
            .px(px(metrics::ROW_PADDING))
            .map(|this| match self.height {
                Some(height) => this.h(px(height)),
                None => this.min_h(px(metrics::ROW_MIN_HEIGHT)).py(px(spacing::MD)),
            })
            .children(
                self.icon
                    .map(|icon| div().flex_none().opacity(self.label_opacity).child(icon)),
            )
            .child(label)
            .child(div().flex_1().min_w(px(spacing::LG)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(spacing::MD))
                    .children(self.trailing),
            )
            .into_any_element()
    }
}

/// The switch a setting is turned on and off with.
pub fn switch(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    Switch::new(id)
        .checked(checked)
        .small()
        .accessibility_label(label)
        .on_click(move |checked, window, cx| on_change(*checked, window, cx))
        .into_any_element()
}

/// The checkbox a list row is shown in the launcher with.
pub fn checkbox(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    Checkbox::new(id)
        .checked(checked)
        .accessibility_label(label)
        .on_click(move |checked, window, cx| on_change(*checked, window, cx))
        .into_any_element()
}

/// The well a shortcut recorder and an alias field sit in: a fixed width, so a column of them
/// stays aligned as they fill in.
pub fn field_well(filled: bool) -> gpui_kit::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .w(px(metrics::FIELD_WIDTH))
        .h(px(metrics::FIELD_HEIGHT))
        .px(px(spacing::SM + 1.0))
        .rounded(px(metrics::FIELD_RADIUS))
        .when(filled, |this| this.bg(theme::card_fill()))
        .border_1()
        .border_color(theme::white(0.10))
        .overflow_hidden()
        .text_size(px(theme::font::KEY_CAP))
}

/// A recorded shortcut's keys, as the recorder draws them: at full size when they fit the
/// well, else packed tighter.
pub fn recorder_key_caps(caps: &[String]) -> gpui_kit::Div {
    /// What a glyph of the key cap font takes, near enough to choose between the two sizes.
    const GLYPH_WIDTH: f32 = 6.5;
    const COMPACT_KEY_CAP: f32 = 12.0;
    let extent = |spacing: f32, minimum: f32| {
        let keys: f32 = caps
            .iter()
            .map(|cap| (cap.chars().count() as f32 * GLYPH_WIDTH + spacing * 2.0).max(minimum))
            .sum();
        keys + spacing * caps.len().saturating_sub(1) as f32
    };
    let room = metrics::FIELD_WIDTH - 2.0 * (spacing::SM + 1.0);
    let (spacing, minimum) = if extent(spacing::XS, metrics::RECORDER_KEY_CAP) <= room {
        (spacing::XS, metrics::RECORDER_KEY_CAP)
    } else {
        (spacing::XXS, COMPACT_KEY_CAP)
    };
    div()
        .flex()
        .items_center()
        .gap(px(spacing))
        .children(caps.iter().map(|cap| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .min_w(px(minimum))
                .h(px(metrics::RECORDER_KEY_CAP))
                .px(px(spacing))
                .rounded(px(metrics::RECORDER_KEY_CAP_RADIUS))
                .bg(theme::white(0.08))
                .text_size(px(theme::font::KEY_CAP))
                .text_color(theme::text_secondary())
                .child(SharedString::from(cap.clone()))
        }))
}

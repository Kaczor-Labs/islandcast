// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/DesignSystem/SettingsComponents.swift (`SettingsRow`, `SettingsFeatureToggleLabel`,
// `SettingsFilterField`, `settingsEnabled` and the field well `AliasField` and
// `ShortcutRecorder` share). AGPL-3.0-or-later.
//
// Changed in the port: the source's pages are SwiftUI grouped forms, which macOS draws. gpui has
// no such form, so `page` and `section` draw one: a titled group of rows on a faint card with
// hairlines between the rows. Their sizes are the system's, written out in `metrics`.
//
// `Mark` is ported from Tinycast/Features/Settings/SettingsScrollTarget.swift at the same commit
// (`SearchPill`, `SettingsSectionHeader`, `SettingsRowTitle`, `settingsScrollTarget`). Changed in
// the port: a page does not name each row's target. `section` and `Row` find themselves in the
// one mark the window shows, by the header or the title they draw, and the jump to the marked
// name is made in one frame, where the source animates it.

//! The grouped form every Settings page is built from.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::Disableable;
use gpui_kit::base::{Switch, SwitchThumb, SwitchTrack, TestSupportExt, spring};
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::searchable_list::{SearchableListDelegate, SearchableListItem};
use gpui_kit::component::select::{Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::{ActiveTheme, Icon, IconName, IndexPath, Sizable};
use gpui_kit::{
    Animation, AnimationExt, AnyElement, AnyWindowHandle, App, Bounds, Context, ElementId, Entity,
    EventEmitter, FontWeight, Global, Hsla, MouseButton, Pixels, ScrollHandle, SharedString,
    Window, canvas, div, point, prelude::*, px,
};

use crate::images::{Images, Weight};
use crate::theme::{self, spacing};

/// The sizes of a grouped form on macOS, in points.
pub mod metrics {
    /// Space around a page's sections and between them.
    pub const PAGE_PADDING: f32 = 20.0;
    pub const SECTION_SPACING: f32 = 29.0;
    /// The widest a page's column of sections gets; a wider window centres it.
    pub const CONTENT_WIDTH: f32 = 704.0;
    /// A section's title, set in from the card's edge like the rows' text.
    pub const HEADER_FONT: f32 = 13.0;
    pub const HEADER_BOTTOM: f32 = 9.0;
    pub const CARD_RADIUS: f32 = 10.0;
    pub const ROW_PADDING: f32 = 10.0;
    pub const FEATURE_ROW_PADDING: f32 = 8.5;
    pub const ROW_MIN_HEIGHT: f32 = 36.0;
    /// The card draws its own border, so the content inset is separate from row padding.
    pub const CARD_BUTTON_ROW_HEIGHT: f32 = 44.0;
    /// A switch's track, and the capsule that travels in it.
    pub const SWITCH_WIDTH: f32 = 36.0;
    pub const SWITCH_HEIGHT: f32 = 16.0;
    pub const SWITCH_THUMB_WIDTH: f32 = 21.0;
    pub const SWITCH_THUMB_HEIGHT: f32 = 12.0;
    /// The round control at a pop-up's trailing edge.
    pub const POPUP_CONTROL: f32 = 20.0;
    /// From the value to the control, and from the control to the row's trailing edge.
    pub const POPUP_SPACING: f32 = 12.0;
    pub const POPUP_TRAILING: f32 = 3.5;
    pub const TITLE_FONT: f32 = 13.0;
    pub const SUBTITLE_FONT: f32 = 11.0;
    /// `Theme.Size.settingsRowIcon`.
    pub const ROW_ICON: f32 = 20.0;
    /// `SettingsListMetrics.iconSize`: a row's icon scaled so its body matches an app icon's.
    pub const LIST_ICON: f32 = 25.0;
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

/// The title of the notice `access_notice` draws.
pub const ACCESS_NOTICE: &str = "Needs Accessibility access";

/// How long a search result's pill stays lit, and how long it then takes to fade.
pub const MARK_DWELL: Duration = Duration::from_millis(2000);
pub const MARK_FADE: Duration = Duration::from_millis(600);
/// The pill's fill is the theme's primary colour at this opacity.
const MARK_OPACITY: f32 = 0.35;

/// The name a search result lands on: a section's header or a row's title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marked {
    Section(&'static str),
    Row(&'static str),
}

/// The pulse a search result leaves on arrival: a pill behind the name it matched, which the
/// page scrolls to the middle of its view once.
#[derive(Clone, Debug)]
pub struct Mark {
    window: AnyWindowHandle,
    marked: Marked,
    is_fading: bool,
    seek: Rc<Cell<Seek>>,
}

/// Where the page's jump to the marked name stands.
#[derive(Clone, Copy, Debug)]
enum Seek {
    Wanted,
    Found(Bounds<Pixels>),
    Done,
}

struct Shown(Option<Mark>);

impl Global for Shown {}

impl Mark {
    /// A mark for the page drawn in `window`, not yet scrolled to.
    pub fn new(window: AnyWindowHandle, marked: Marked) -> Self {
        Self {
            window,
            marked,
            is_fading: false,
            seek: Rc::new(Cell::new(Seek::Wanted)),
        }
    }

    /// The same mark on its way out.
    #[must_use]
    pub fn fading(mut self) -> Self {
        self.is_fading = true;
        self
    }

    /// Shows `mark` in place of the one shown before; `None` puts the pulse out.
    pub fn show(mark: Option<Self>, cx: &mut App) {
        cx.set_global(Shown(mark));
    }

    fn shown<'a>(window: &Window, cx: &'a App) -> Option<&'a Self> {
        let mark = cx.try_global::<Shown>()?.0.as_ref()?;
        (mark.window == window.window_handle()).then_some(mark)
    }

    /// The name lit in `window`, and whether its pill is fading.
    #[cfg(test)]
    pub(crate) fn lit(window: &Window, cx: &App) -> Option<(Marked, bool)> {
        Self::shown(window, cx).map(|mark| (mark.marked, mark.is_fading))
    }
}

/// A section's header or a row's title, with the pill behind it while a search result marks it.
#[derive(IntoElement)]
struct Name {
    kind: NameKind,
    title: SharedString,
    label: gpui_kit::Div,
}

#[derive(Clone, Copy)]
enum NameKind {
    Header,
    RowTitle,
}

impl RenderOnce for Name {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let is_named = |mark: &&Mark| match (mark.marked, self.kind) {
            (Marked::Section(marked), NameKind::Header)
            | (Marked::Row(marked), NameKind::RowTitle) => marked == self.title.as_ref(),
            _ => false,
        };
        let Some(mark) = Mark::shown(window, cx).filter(is_named) else {
            return self.label.into_any_element();
        };
        // Outside the label's own box on every side, so the pill can't shift the name.
        let pill = div()
            .absolute()
            .top(px(-spacing::XXS))
            .bottom(px(-spacing::XXS))
            .left(px(-spacing::SM))
            .right(px(-spacing::SM))
            .rounded_full()
            .bg(cx.theme().primary.opacity(MARK_OPACITY));
        let pill = if mark.is_fading {
            pill.with_animation(
                "settings-mark-fade",
                Animation::new(MARK_FADE).with_easing(gpui_kit::quadratic),
                |pill, delta| pill.opacity(1.0 - delta),
            )
            .into_any_element()
        } else {
            pill.into_any_element()
        };
        let seek = mark.seek.clone();
        let measure = matches!(seek.get(), Seek::Wanted).then(|| {
            canvas(
                move |bounds, _, _| seek.set(Seek::Found(bounds)),
                |_, (), _, _| {},
            )
            .absolute()
            .size_full()
        });
        // A row of its own, so the pill hugs the name and not the column the name sits in.
        div()
            .flex()
            .child(
                div()
                    .relative()
                    .min_w_0()
                    .child(pill)
                    .children(measure)
                    .child(self.label),
            )
            .into_any_element()
    }
}

/// A row's title where a page draws it by hand, so a search result can still land on it.
pub fn row_title(title: &'static str) -> AnyElement {
    Name {
        kind: NameKind::RowTitle,
        title: title.into(),
        label: text(title, metrics::TITLE_FONT, theme::text_primary()),
    }
    .into_any_element()
}

/// A page: its sections in a column that scrolls.
pub fn page(
    id: impl Into<ElementId>,
    scroll: &ScrollHandle,
    sections: Vec<AnyElement>,
) -> AnyElement {
    Page {
        id: id.into(),
        scroll: scroll.clone(),
        sections,
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct Page {
    id: ElementId,
    scroll: ScrollHandle,
    sections: Vec<AnyElement>,
}

impl RenderOnce for Page {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let seek = Mark::shown(window, cx).map(|mark| mark.seek.clone());
        let scroll = self.scroll.clone();
        div()
            .when_some(seek, |page, seek| {
                // The marked name has been laid out by now, so its place on the page is known.
                page.on_children_prepainted(move |_, window, _| {
                    let Seek::Found(name) = seek.get() else {
                        return;
                    };
                    seek.set(Seek::Done);
                    let offset = scroll.offset();
                    let centred = offset.y + scroll.bounds().center().y - name.center().y;
                    let lowest = -scroll.max_offset().y;
                    scroll.set_offset(point(offset.x, centred.clamp(lowest, px(0.0))));
                    window.request_animation_frame();
                })
            })
            .id(self.id)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .flex()
                    .justify_center()
                    .p(px(metrics::PAGE_PADDING))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .max_w(px(metrics::CONTENT_WIDTH))
                            .gap(px(metrics::SECTION_SPACING))
                            .children(self.sections),
                    ),
            )
            .test_support()
    }
}

/// Rows with a hairline between each two, for a view that joins another section's card.
pub fn rows(rows: Vec<AnyElement>) -> AnyElement {
    let last = rows.len().saturating_sub(1);
    div()
        .flex()
        .flex_col()
        .children(rows.into_iter().enumerate().map(|(index, row)| {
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
        }))
        .into_any_element()
}

/// A titled group of rows on one card, with a hairline between each two rows.
pub fn section(header: Option<&str>, rows: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .children(header.map(|title| {
            let title = SharedString::from(title.to_owned());
            div()
                .pl(px(metrics::ROW_PADDING))
                .pb(px(metrics::HEADER_BOTTOM))
                .child(Name {
                    kind: NameKind::Header,
                    label: text(title.clone(), metrics::HEADER_FONT, theme::text_primary())
                        .font_weight(FontWeight::SEMIBOLD),
                    title,
                })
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
                .child(self::rows(rows)),
        )
        .into_any_element()
}

/// The id over a part whose switch is off, so every element in it has this id in its path.
pub const GATED_OFF: &str = "gated-off";

/// `settingsEnabled`: what a switch that is off governs stays on the page, dimmed and deaf to the
/// pointer, so the switch itself is the one live control. Scrolling still reaches the page.
pub fn gated(on: bool, part: AnyElement) -> AnyElement {
    if on {
        return part;
    }
    div()
        .id(GATED_OFF)
        .relative()
        .opacity(metrics::DISABLED_OPACITY)
        .child(part)
        .child(div().absolute().inset_0().block_mouse_except_scroll())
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
    padding: f32,
    label_opacity: f32,
    height: Option<f32>,
}

impl Row {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            padding: metrics::ROW_PADDING,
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

    /// A feature switch's label: a semibold title, in a row as tall as the source's.
    pub fn feature(mut self) -> Self {
        self.title_weight = Some(FontWeight::SEMIBOLD);
        self.padding = metrics::FEATURE_ROW_PADDING;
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
            .child(Name {
                kind: NameKind::RowTitle,
                label: text(
                    self.title.clone(),
                    metrics::TITLE_FONT,
                    theme::text_primary(),
                )
                .overflow_hidden()
                .text_ellipsis()
                .when_some(self.title_weight, |this, weight| this.font_weight(weight)),
                title: self.title,
            })
            .children(self.subtitle.map(|subtitle| {
                text(subtitle, metrics::SUBTITLE_FONT, theme::text_secondary())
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
                None => this.min_h(px(metrics::ROW_MIN_HEIGHT)).py(px(self.padding)),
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
                    .gap(px(spacing::LG))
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
) -> Toggle {
    Toggle {
        id: id.into(),
        label: label.into(),
        checked,
        disabled: false,
        on_change: Rc::new(on_change),
    }
}

type ToggleHandler = dyn Fn(bool, &mut Window, &mut App);

/// A switch in the system's shape: a short track with a capsule for a thumb. GPUI Kit's own
/// switch has a round thumb in a narrower track, so this draws one on the Kit's switch behaviour
/// and in the Kit's colours.
#[derive(IntoElement)]
pub struct Toggle {
    id: ElementId,
    label: SharedString,
    checked: bool,
    disabled: bool,
    on_change: Rc<ToggleHandler>,
}

impl Toggle {
    /// Off for the pointer and the keyboard, as a control a switch that is off governs is.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let inset = (metrics::SWITCH_HEIGHT - metrics::SWITCH_THUMB_HEIGHT) / 2.0;
        let travel = metrics::SWITCH_WIDTH - metrics::SWITCH_THUMB_WIDTH - 2.0 * inset;
        let focus = window
            .use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let offset = spring(
            (self.id.clone(), "thumb"),
            px(if self.checked { travel } else { 0.0 }),
            cx.theme().motion_tokens().spring_move,
            window,
            cx,
        );
        let tokens = &cx.theme().tokens;
        let track = if self.checked {
            tokens.primary
        } else {
            tokens.switch
        };
        let thumb = tokens.switch_thumb;
        // Always a border, so the focus ring tints it and moves nothing.
        let ring = if focus.is_focused(window) {
            cx.theme().ring
        } else {
            cx.theme().transparent
        };
        let on_change = self.on_change;
        Switch::new(self.id.clone())
            .checked(self.checked)
            .disabled(self.disabled)
            .accessibility_label(self.label)
            .on_change(move |next, _, window, cx| on_change(next, window, cx))
            .track_focus(&focus)
            .flex_none()
            .child(
                SwitchTrack::new((self.id, "track"))
                    .checked(self.checked)
                    .flex()
                    .flex_none()
                    .items_center()
                    .w(px(metrics::SWITCH_WIDTH))
                    .h(px(metrics::SWITCH_HEIGHT))
                    .px(px(inset - 1.0))
                    .rounded_full()
                    .bg(track)
                    .border_1()
                    .border_color(ring)
                    .child(
                        SwitchThumb::new(self.checked)
                            .relative()
                            .left(offset)
                            .w(px(metrics::SWITCH_THUMB_WIDTH))
                            .h(px(metrics::SWITCH_THUMB_HEIGHT))
                            .rounded_full()
                            .bg(thumb),
                    ),
            )
    }
}

#[derive(Clone)]
pub(crate) struct Choice<T> {
    value: T,
    label: SharedString,
}

impl<T> Choice<T> {
    pub(crate) fn new(value: T, label: impl Into<SharedString>) -> Self {
        Self {
            value,
            label: label.into(),
        }
    }
}

impl<T: Clone + PartialEq> SelectItem for Choice<T> {
    type Value = T;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &T {
        &self.value
    }
}

pub(crate) type Picker<T> = Entity<SelectState<Vec<Choice<T>>>>;

pub(crate) fn picker<T, V, E>(
    items: Vec<Choice<T>>,
    selected: &T,
    change: fn(T) -> E,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Picker<T>
where
    T: Clone + PartialEq + 'static,
    V: EventEmitter<E> + 'static,
    E: 'static,
{
    let index = items.iter().position(|item| item.value() == selected);
    let picker = cx.new(|cx| SelectState::new(items, index.map(IndexPath::new), window, cx));
    cx.subscribe(
        &picker,
        move |_, _, event: &SelectEvent<Vec<Choice<T>>>, cx| {
            if let SelectEvent::Confirm(Some(value)) = event {
                cx.emit(change(value.clone()));
            }
        },
    )
    .detach();
    picker
}

/// A pop-up button as a grouped form draws it: the chosen value at the row's trailing edge with
/// a round up-and-down control after it, and no box around the two. `menu_width` is the width of
/// the list it opens, which the value's own width would make too narrow. One that is not
/// `enabled` opens for neither the pointer nor the keyboard.
pub fn popup<D>(
    state: &Entity<SelectState<D>>,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    menu_width: f32,
    enabled: bool,
) -> gpui_kit::Div
where
    D: SearchableListDelegate + 'static,
    <D::Item as SearchableListItem>::Value: PartialEq + Clone,
{
    // The Kit draws the arrows 12 points wide; the disc behind them is centred on them.
    const ARROWS: f32 = 12.0;
    let inset = (metrics::POPUP_CONTROL - ARROWS) / 2.0;
    let disc = div()
        .absolute()
        .top_0()
        .bottom_0()
        .right(px(metrics::POPUP_TRAILING))
        .flex()
        .items_center()
        .child(
            div()
                .size(px(metrics::POPUP_CONTROL))
                .rounded_full()
                .bg(theme::control_surface()),
        );
    let select = Select::new(state)
        .id(id)
        .accessibility_label(label)
        .appearance(false)
        .disabled(!enabled)
        .icon(Icon::new(IconName::ChevronsUpDown).ml(px(metrics::POPUP_SPACING)))
        .menu_width(px(menu_width))
        .small()
        .pl_0()
        .pr(px(inset))
        .h(px(metrics::POPUP_CONTROL))
        .text_size(px(metrics::TITLE_FONT));
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .pr(px(metrics::POPUP_TRAILING))
        .child(disc)
        .child(select)
}

/// The one notice a page shows while a switch that is on waits for Accessibility access: a
/// section of its own at the top of the page, however many switches wait.
pub fn access_notice(
    id: impl Into<ElementId>,
    on_grant: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    grant_notice(
        id,
        ACCESS_NOTICE,
        "The switches that are on start working once you grant it.",
        on_grant,
        cx,
    )
}

/// A notice that something waits for Accessibility access, in a page's own words.
pub fn grant_notice(
    id: impl Into<ElementId>,
    title: &'static str,
    subtitle: &'static str,
    on_grant: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let warning = Icon::new(IconName::TriangleAlert)
        .small()
        .text_color(cx.theme().warning);
    let row = Row::new(title)
        .subtitle(subtitle)
        .icon(warning.into_any_element())
        .trailing(
            Button::new(id)
                .label("Grant Access…")
                .small()
                .outline()
                .on_click(move |_, window, cx| on_grant(window, cx)),
        );
    section(None, vec![row.build()])
}

/// A row that is one button at its leading edge. The button's label is the row's title, so a
/// search result can land on it.
pub fn button_row(
    id: impl Into<ElementId>,
    title: &'static str,
    enabled: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let label = Name {
        kind: NameKind::RowTitle,
        label: text(title, metrics::TITLE_FONT, theme::text_primary()),
        title: title.into(),
    };
    div()
        .flex()
        .items_center()
        .min_h(px(metrics::ROW_MIN_HEIGHT))
        .px(px(metrics::ROW_PADDING))
        .py(px(spacing::SM))
        .child(
            Button::new(id)
                .small()
                .outline()
                .disabled(!enabled)
                .child(label)
                .on_click(move |_, window, cx| on_click(window, cx)),
        )
        .into_any_element()
}

/// The filter row above a long list, shaped like a search field rather than a form text field.
/// `clear` is the id of the mark that empties it.
pub fn filter_field(
    id: impl Into<ElementId>,
    clear: impl Into<ElementId>,
    label: impl Into<SharedString>,
    filter: &Entity<InputState>,
    enabled: bool,
    images: &mut Images,
    cx: &App,
) -> AnyElement {
    let glass = images.symbol(
        "magnifyingglass",
        12.0,
        Weight::Regular,
        theme::text_secondary(),
        16.0,
    );
    let has_query = !filter.read(cx).value().is_empty();
    let clear = (has_query && enabled).then(|| {
        let glyph = images.symbol(
            "xmark.circle.fill",
            12.0,
            Weight::Regular,
            theme::text_tertiary(),
            16.0,
        );
        let filter = filter.clone();
        div()
            .id(clear)
            .flex_none()
            .aria_label("Clear search")
            .on_click(move |_, window, cx| {
                filter.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                    cx.emit(InputEvent::Change);
                });
            })
            .child(glyph)
            .test_support()
    });
    div()
        .flex()
        .items_center()
        .gap(px(spacing::SM))
        .min_h(px(metrics::ROW_MIN_HEIGHT))
        .px(px(metrics::ROW_PADDING))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(glass)
        .child(
            Input::new(filter)
                .id(id)
                .aria_label(label)
                .appearance(false)
                .disabled(!enabled)
                .flex_1()
                .h(px(metrics::FIELD_HEIGHT))
                .px(px(0.0))
                .text_size(px(metrics::TITLE_FONT)),
        )
        .children(clear)
        .into_any_element()
}

/// The checkbox a list row is shown in the launcher with.
pub fn checkbox(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Checkbox {
    Checkbox::new(id)
        .checked(checked)
        .accessibility_label(label)
        // `launcherVisibilityHelp`: hiding a row from the launcher never unbinds its shortcut.
        .tooltip("Show in launcher. Its shortcut works either way.")
        .on_click(move |checked, window, cx| on_change(*checked, window, cx))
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

/// What an alias field shows while nobody types in it: the alias, or the prompt for one.
pub fn alias_label(alias: &str) -> gpui_kit::Div {
    let label = if alias.is_empty() {
        text("Add Alias", theme::font::KEY_CAP, theme::text_secondary())
    } else {
        text(
            alias.to_owned(),
            theme::font::KEY_CAP,
            theme::text_primary(),
        )
    };
    label.flex_1().min_w_0().overflow_hidden().text_ellipsis()
}

/// The field an alias is typed in, sized to sit in a `field_well`.
pub fn alias_editor(state: &Entity<InputState>) -> Input {
    Input::new(state)
        .appearance(false)
        .flex_1()
        .h(px(metrics::FIELD_HEIGHT - 2.0))
        .px(px(0.0))
        .text_size(px(theme::font::KEY_CAP))
}

/// What a shortcut recorder shows: that it is listening, its keys, or the prompt to record some.
pub fn recorder_label(caps: Option<&[String]>, listening: bool) -> AnyElement {
    let slot = div().flex().flex_1().items_center();
    let prompt = |prompt: &'static str| text(prompt, theme::font::KEY_CAP, theme::text_secondary());
    // The keys sit in the middle of the well, the prompts at its leading edge.
    match caps {
        _ if listening => slot.child(prompt("Waiting for a shortcut…")),
        Some(caps) => slot.justify_center().child(recorder_key_caps(caps)),
        None => slot.child(prompt("Record Hotkey")),
    }
    .into_any_element()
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

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{Context, TestAppContext, WindowOptions};

    use super::*;

    struct Host {
        scroll: ScrollHandle,
    }

    const ROWS: [&str; 6] = ["One", "Two", "Three", "Four", "Five", "Six"];

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            // Six sections of twenty rows: far taller than any window.
            let sections = ROWS
                .into_iter()
                .map(|header| {
                    let rows = (0..20)
                        .map(|index| Row::new(format!("{header} {index}")).build())
                        .chain([Row::new(header).build()])
                        .collect();
                    section(Some(header), rows)
                })
                .collect();
            page("host-page", &self.scroll, sections)
        }
    }

    #[gpui_kit::test]
    fn a_page_scrolls_the_marked_name_to_the_middle_of_its_view_once(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let scroll = ScrollHandle::new();
        let (handle, _host) = cx
            .update(|cx| {
                let scroll = scroll.clone();
                gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
                    cx.new(|_| Host { scroll })
                })
            })
            .expect("the window opens");
        let frame = |cx: &mut TestAppContext| {
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .expect("the window is open");
        };
        frame(cx);
        assert_eq!(scroll.offset().y, px(0.0));

        // The row named "Five" is the last of the fifth section, far below the fold.
        cx.update(|cx| Mark::show(Some(Mark::new(handle, Marked::Row("Five"))), cx));
        frame(cx);
        frame(cx);
        let jumped = scroll.offset().y;
        assert!(jumped < px(0.0), "the page stayed at its top");
        assert!(
            jumped > -scroll.max_offset().y,
            "a name in the middle hit the end"
        );

        // The jump is made once: the user's own scrolling is left alone afterwards.
        scroll.set_offset(point(px(0.0), px(0.0)));
        frame(cx);
        frame(cx);
        assert_eq!(scroll.offset().y, px(0.0));

        // A header of the same name is another place, higher up the page.
        cx.update(|cx| Mark::show(Some(Mark::new(handle, Marked::Section("Five"))), cx));
        frame(cx);
        frame(cx);
        let header = scroll.offset().y;
        assert!(header < px(0.0) && header > jumped);

        // A name that is not on the page moves nothing.
        cx.update(|cx| Mark::show(Some(Mark::new(handle, Marked::Row("Absent"))), cx));
        frame(cx);
        frame(cx);
        assert_eq!(scroll.offset().y, header);
    }
}

// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Settings/SettingsRootView.swift, SettingsSidebarView.swift and
// SettingsDetailView.swift. AGPL-3.0-or-later.
//
// Changed in the port: the source is a SwiftUI split view in a titled window, which macOS draws:
// the sidebar list, the toolbar with its back and forward buttons and the page's title. Here
// one gpui view draws them, in a window that grows out of the island pill and has no title bar
// of its own, so the close button is drawn too. The sidebar's search is not ported.

//! The Settings window: a sidebar of pages and the page chosen in it.

use gpui_kit::base::TestSupportExt;
use gpui_kit::{
    AnyElement, AnyView, AnyWindowHandle, Context, EventEmitter, FontWeight, KeystrokeEvent,
    ScrollHandle, SharedString, Subscription, Window, div, prelude::*, px, rgb,
};
use islandcast_core::settings::navigation::Navigation;
use islandcast_core::settings::tab::{Section, Tab};
use islandcast_core::settings::{SIDEBAR_WIDTH, WINDOW_HEIGHT, WINDOW_WIDTH};

use crate::form::{metrics, text};
use crate::images::{Images, Weight};
use crate::theme::{self, spacing};

pub mod about;
pub mod backup;
pub mod capture;
pub mod display_sound;
pub mod downloads_extras;
pub mod emoji;
pub mod general;
pub mod hyper_key;
pub mod island;
pub mod keyboard_mouse;
pub mod text_items;
pub mod window_management;

pub mod clipboard;

#[cfg(test)]
mod tests;

/// The window's size in points.
pub const WINDOW: (f32, f32) = (WINDOW_WIDTH as f32, WINDOW_HEIGHT as f32);

/// The band a title bar and its toolbar would take.
const TOOLBAR_HEIGHT: f32 = 52.0;
const SIDEBAR_ROW_HEIGHT: f32 = 30.0;
const SIDEBAR_ROW_RADIUS: f32 = 8.0;
const SIDEBAR_PADDING: f32 = 10.0;
const SIDEBAR_HEADER_FONT: f32 = 11.0;
const TITLE_FONT: f32 = 15.0;
const TRAFFIC_LIGHT: f32 = 12.0;
const TRAFFIC_LIGHT_SPACING: f32 = 8.0;
/// The toolbar's back and forward buttons.
const NAVIGATION_BUTTON: f32 = 28.0;
const NAVIGATION_GLYPH: f32 = 14.0;

/// The user asked for the window to be put away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Close;

/// The Settings window's retained state.
pub struct Settings {
    navigation: Navigation,
    panes: Vec<(Tab, AnyView)>,
    images: Images,
    window: AnyWindowHandle,
    sidebar_scroll: ScrollHandle,
    /// The page whose sidebar row was last brought into view.
    revealed: Option<Tab>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<Close> for Settings {}

impl Settings {
    /// `panes` holds the view each page shows; a page without one shows nothing.
    pub fn new(
        panes: Vec<(Tab, AnyView)>,
        images: Images,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let this = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            this.update(cx, |view, cx| view.keystroke(event, window, cx))
                .ok();
        });
        let activation = cx.observe_window_activation(window, |_, window, cx| {
            if !window.is_window_active() {
                crate::display_sound::shortcuts::cancel(cx);
            }
        });
        Self {
            navigation: Navigation::new(Tab::General),
            panes,
            images,
            window: window.window_handle(),
            sidebar_scroll: ScrollHandle::new(),
            revealed: None,
            _subscriptions: [keys, activation],
        }
    }

    pub fn tab(&self) -> Tab {
        self.navigation.tab()
    }

    /// A window being opened starts a session on `tab`, or on General; an open one moves to
    /// `tab` and remembers where it was.
    pub fn present(&mut self, tab: Option<Tab>, is_open: bool, cx: &mut Context<Self>) {
        if is_open {
            if let Some(tab) = tab {
                self.navigation.select(tab);
            }
        } else {
            self.navigation = Navigation::new(tab.unwrap_or(Tab::General));
        }
        cx.notify();
    }

    fn select(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.navigation.select(tab);
        crate::display_sound::shortcuts::cancel(cx);
        cx.notify();
    }

    fn keystroke(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        if window.window_handle() != self.window {
            return;
        }
        let stroke = &event.keystroke;
        let command_only = stroke.modifiers.platform
            && !stroke.modifiers.shift
            && !stroke.modifiers.alt
            && !stroke.modifiers.control;
        if command_only && stroke.key == "w" {
            cx.stop_propagation();
            cx.emit(Close);
        }
    }

    fn traffic_lights(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = |color: gpui_kit::Hsla| {
            div()
                .flex_none()
                .size(px(TRAFFIC_LIGHT))
                .rounded_full()
                .bg(color)
        };
        div()
            .flex()
            .items_center()
            .gap(px(TRAFFIC_LIGHT_SPACING))
            .child(
                light(rgb(0x00FF_5F57).into())
                    .id("settings-close")
                    .cursor_pointer()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Close)))
                    .test_support(),
            )
            // A window that grows out of the pill is neither minimized nor zoomed.
            .child(light(theme::white(0.16)))
            .child(light(theme::white(0.16)))
            .into_any_element()
    }

    fn sidebar_row(&mut self, tab: Tab, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.navigation.tab() == tab;
        let icon = self
            .images
            .tile(tab.system_image(), tab.tint(), metrics::ROW_ICON);
        div()
            .id(SharedString::from(format!("settings-tab-{}", tab.slug())))
            .flex()
            .items_center()
            .gap(px(spacing::MD))
            .h(px(SIDEBAR_ROW_HEIGHT))
            .px(px(spacing::MD))
            .rounded(px(SIDEBAR_ROW_RADIUS))
            .map(|this| {
                if selected {
                    this.bg(theme::selection())
                } else {
                    this.hover(|style| style.bg(theme::row_hover()))
                }
            })
            .child(icon)
            .child(text(
                tab.title(),
                metrics::TITLE_FONT,
                theme::text_primary(),
            ))
            .on_click(cx.listener(move |view, _, _, cx| view.select(tab, cx)))
            .test_support()
            .into_any_element()
    }

    fn sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // One flat list, so the scroll handle can bring a page's row into view: with every
        // page the app has, the sidebar is taller than the window.
        let mut list = div()
            .id("settings-sidebar")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.sidebar_scroll)
            .px(px(SIDEBAR_PADDING))
            .pb(px(SIDEBAR_PADDING))
            .gap(px(spacing::XXS));
        // A section with no pages is not drawn, as in the source's sidebar.
        let sections = Section::ALL
            .into_iter()
            .filter(|section| !section.tabs().is_empty());
        let current = self.navigation.tab();
        let mut children = 0;
        for (position, section) in sections.enumerate() {
            list = list.child(
                text(
                    section.title(),
                    SIDEBAR_HEADER_FONT,
                    theme::text_secondary(),
                )
                .font_weight(FontWeight::SEMIBOLD)
                .px(px(spacing::MD))
                .pb(px(spacing::XS))
                .when(position > 0, |header| {
                    header.mt(px(spacing::XL - spacing::XXS))
                }),
            );
            children += 1;
            for &tab in section.tabs() {
                if tab == current && self.revealed != Some(current) {
                    self.sidebar_scroll.scroll_to_item(children);
                    self.revealed = Some(current);
                }
                list = list.child(self.sidebar_row(tab, cx));
                children += 1;
            }
        }
        let list = list.test_support();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(SIDEBAR_WIDTH as f32))
            .h_full()
            .bg(theme::black(0.18))
            .border_r_1()
            .border_color(theme::separator())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(TOOLBAR_HEIGHT))
                    .px(px(metrics::PAGE_PADDING))
                    .child(self.traffic_lights(cx)),
            )
            .child(list)
            .into_any_element()
    }

    fn navigation_button(
        &mut self,
        id: &'static str,
        symbol: &str,
        enabled: bool,
        cx: &mut Context<Self>,
        act: fn(&mut Navigation),
    ) -> AnyElement {
        let color = if enabled {
            theme::text_secondary()
        } else {
            theme::white(0.22)
        };
        let glyph = self.images.symbol(
            symbol,
            NAVIGATION_GLYPH,
            Weight::Medium,
            color,
            NAVIGATION_BUTTON,
        );
        div()
            .id(id)
            .flex_none()
            .size(px(NAVIGATION_BUTTON))
            .rounded(px(SIDEBAR_ROW_RADIUS))
            .when(enabled, |this| {
                this.hover(|style| style.bg(theme::row_hover()))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        act(&mut view.navigation);
                        cx.notify();
                    }))
            })
            .child(glyph)
            .test_support()
            .into_any_element()
    }

    fn toolbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let back = self.navigation_button(
            "settings-back",
            "chevron.backward",
            self.navigation.can_go_back(),
            cx,
            Navigation::go_back,
        );
        let forward = self.navigation_button(
            "settings-forward",
            "chevron.forward",
            self.navigation.can_go_forward(),
            cx,
            Navigation::go_forward,
        );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(spacing::XL))
            .h(px(TOOLBAR_HEIGHT))
            .px(px(metrics::PAGE_PADDING - spacing::MD))
            .child(div().flex().items_center().child(back).child(forward))
            .child(
                text(
                    self.navigation.tab().title(),
                    TITLE_FONT,
                    theme::text_primary(),
                )
                .font_weight(FontWeight::SEMIBOLD),
            )
            .into_any_element()
    }
}

impl Render for Settings {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.navigation.tab();
        let pane = self
            .panes
            .iter()
            .find(|(owner, _)| *owner == tab)
            .map(|(_, pane)| pane.clone());
        div()
            .size_full()
            .flex()
            // The window's surface: the blur shows through faintly, as a sidebar's material does.
            .bg(theme::black(0.34))
            .text_color(theme::text_primary())
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.toolbar(cx))
                    .child(div().flex_1().min_h_0().children(pane)),
            )
    }
}

// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Settings/SettingsRootView.swift, SettingsSidebarView.swift and
// SettingsDetailView.swift. AGPL-3.0-or-later.
//
// Changed in the port: the source is a SwiftUI split view, which macOS draws: the sidebar list,
// the toolbar with its back and forward buttons and the page's title. Here one gpui view draws
// them at the sizes macOS gives them, under the title bar of the same kind of window; the three
// window buttons are the system's. The search field is GPUI Kit's and always shown above the
// list, where the source's is the system's; a breadcrumb too long for its row is cut at its end,
// not in its middle.

//! The Settings window: a sidebar of pages and the page chosen in it.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, TitleBar};
use gpui_kit::{
    AnyElement, AnyView, AnyWindowHandle, Context, Entity, EventEmitter, Focusable, FontWeight,
    KeystrokeEvent, MouseButton, ScrollHandle, SharedString, Subscription, Task, Window, div,
    prelude::*, px, transparent_black,
};
use islandcast_core::settings::anchor::{ScrollRequest, Target};
use islandcast_core::settings::navigation::Navigation;
use islandcast_core::settings::search::{self, Entry};
use islandcast_core::settings::tab::{Section, Tab};
use islandcast_core::settings::{SIDEBAR_WIDTH, WINDOW_HEIGHT, WINDOW_WIDTH};

use crate::form::{self, Mark, Marked, metrics, text};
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
pub mod mac_tools;
pub mod text_items;
pub mod window_management;

pub mod clipboard;

#[cfg(test)]
mod switches_off;
#[cfg(test)]
mod tests;

/// The window's size in points when it first opens, which is also the smallest it gets.
pub const WINDOW: (f32, f32) = (WINDOW_WIDTH as f32, WINDOW_HEIGHT as f32);
/// Where the first of the system's three window buttons sits, from the window's top left
/// corner: centred in the toolbar's band.
pub const TRAFFIC_LIGHTS: (f32, f32) = (19.0, 19.0);

/// The band the title bar and its toolbar take, across the sidebar too.
const TOOLBAR_HEIGHT: f32 = 52.0;
const SIDEBAR_ROW_HEIGHT: f32 = 32.0;
const SIDEBAR_ROW_RADIUS: f32 = 10.0;
const SIDEBAR_PADDING: f32 = 10.0;
/// From a row's edge to its icon, and from the icon to the title.
const SIDEBAR_ROW_INSET: f32 = 6.0;
const SIDEBAR_HEADER_FONT: f32 = 11.0;
/// A group's title, set in from the rows' edge: the band it takes above the first group and
/// above every later one, and the room under its text.
const SIDEBAR_HEADER_INSET: f32 = 4.0;
const SIDEBAR_FIRST_HEADER_HEIGHT: f32 = 28.0;
const SIDEBAR_HEADER_HEIGHT: f32 = 32.0;
const SIDEBAR_HEADER_BOTTOM: f32 = 3.0;
/// The search field: a capsule under the title bar's band.
const SEARCH_FIELD_TOP: f32 = 9.0;
const SEARCH_FIELD_HEIGHT: f32 = 28.0;
const SEARCH_GLYPH: f32 = 13.0;
/// A search result's row: a title over its breadcrumb.
const RESULT_ROW_HEIGHT: f32 = 40.0;
const EMPTY_GLYPH: f32 = 28.0;
const TITLE_FONT: f32 = 15.0;
/// The toolbar's back and forward buttons, two halves of one capsule, and the hairline between
/// them.
const NAVIGATION_BUTTON: f32 = 36.0;
const NAVIGATION_GLYPH: f32 = 14.0;
const NAVIGATION_DIVIDER_HEIGHT: f32 = 20.0;
/// From the sidebar's edge to the capsule, and from the capsule to the title.
const TOOLBAR_LEADING: f32 = 8.0;
const TOOLBAR_SPACING: f32 = 12.0;

/// The user asked for the window to be put away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Close;

/// Every shortcut recorder should stop: the page changed or the window lost focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndRecording;

/// The Settings window's retained state.
pub struct Settings {
    navigation: Navigation,
    panes: Vec<(Tab, AnyView)>,
    images: Images,
    window: AnyWindowHandle,
    sidebar_scroll: ScrollHandle,
    /// The page whose sidebar row was last brought into view.
    revealed: Option<Tab>,
    search: Entity<InputState>,
    results_scroll: ScrollHandle,
    /// The id of the search result picked last, which its row shows as selected.
    highlighted: Option<String>,
    /// Puts a result's pulse out when its time is up. Replacing it cancels the one before.
    pulse: Option<Task<()>>,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<Close> for Settings {}
impl EventEmitter<EndRecording> for Settings {}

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
        let activation = cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.end_recordings(cx);
            }
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let typed = cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            navigation: Navigation::new(Tab::General),
            panes,
            images,
            window: window.window_handle(),
            sidebar_scroll: ScrollHandle::new(),
            revealed: None,
            search,
            results_scroll: ScrollHandle::new(),
            highlighted: None,
            pulse: None,
            _subscriptions: [keys, activation, typed],
        }
    }

    pub fn tab(&self) -> Tab {
        self.navigation.tab()
    }

    /// A window being opened starts a session on `tab`, or on General; an open one moves to
    /// `tab` and remembers where it was.
    pub fn present(
        &mut self,
        tab: Option<Tab>,
        is_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_open {
            if let Some(tab) = tab {
                self.navigation.select(tab);
            }
        } else {
            self.navigation = Navigation::new(tab.unwrap_or(Tab::General));
            self.clear_search(window, cx);
        }
        self.end_pulse(cx);
        self.end_recordings(cx);
        cx.notify();
    }

    /// A recorder whose row is no longer on screen must not go on taking keys.
    fn end_recordings(&mut self, cx: &mut Context<Self>) {
        crate::display_sound::shortcuts::cancel(cx);
        cx.emit(EndRecording);
    }

    fn select(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.navigation.select(tab);
        self.end_pulse(cx);
        self.end_recordings(cx);
        cx.notify();
    }

    /// A search result navigates and, unless it is a page, asks the page to reveal one place.
    fn choose(&mut self, entry: Entry, cx: &mut Context<Self>) {
        self.highlighted = Some(entry.id());
        self.end_recordings(cx);
        match entry.target() {
            Some(target) => {
                let request = self.navigation.reveal(target);
                self.begin_pulse(request, cx);
            }
            None => {
                self.navigation.select(entry.tab());
                self.end_pulse(cx);
            }
        }
        cx.notify();
    }

    /// Lights the place a result asked for, then fades the light and releases the request.
    fn begin_pulse(&mut self, request: ScrollRequest, cx: &mut Context<Self>) {
        let target = request.target();
        self.navigation.begin_flash(target);
        let mark = Mark::new(
            self.window,
            match target {
                Target::Section(anchor) => Marked::Section(anchor.title()),
                Target::Row(_, title) => Marked::Row(title),
            },
        );
        Mark::show(Some(mark.clone()), cx);
        self.pulse = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(form::MARK_DWELL).await;
            let fading = this.update(cx, |_, cx| {
                Mark::show(Some(mark.fading()), cx);
                cx.notify();
            });
            if fading.is_err() {
                return;
            }
            cx.background_executor().timer(form::MARK_FADE).await;
            this.update(cx, |view, cx| {
                view.navigation.end_flash(target);
                view.navigation.clear(request);
                Mark::show(None, cx);
                cx.notify();
            })
            .ok();
        }));
    }

    /// The window is being put away: a result's light and its timer go with it.
    pub fn put_away(&mut self, cx: &mut Context<Self>) {
        self.end_pulse(cx);
        self.end_recordings(cx);
    }

    /// Any other navigation puts the pulse out, so a stale light can't outlive its page.
    fn end_pulse(&mut self, cx: &mut Context<Self>) {
        self.pulse = None;
        if let Some(target) = self.navigation.flashing() {
            self.navigation.end_flash(target);
        }
        if let Some(request) = self.navigation.scroll_request() {
            self.navigation.clear(request);
        }
        Mark::show(None, cx);
    }

    fn query(&self, cx: &Context<Self>) -> SharedString {
        self.search.read(cx).value()
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.highlighted = None;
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
        } else if command_only && stroke.key == "f" {
            cx.stop_propagation();
            self.search.update(cx, |input, cx| input.focus(window, cx));
        } else if !stroke.modifiers.modified()
            && !self.query(cx).is_empty()
            && self.search.focus_handle(cx).is_focused(window)
        {
            // The field keeps the caret while the list below it is walked, as a search field's
            // results are.
            match stroke.key.as_str() {
                "escape" => self.clear_search(window, cx),
                "down" => self.step(1, cx),
                "up" => self.step(-1, cx),
                "enter" => self.step(0, cx),
                _ => return,
            }
            cx.stop_propagation();
        }
    }

    /// Moves the highlight through the results and opens the one it lands on. From no
    /// highlight, any step lands on the first result.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let results = search::results(&self.query(cx), search::RESULT_LIMIT);
        let current = self
            .highlighted
            .as_deref()
            .and_then(|id| results.iter().position(|entry| entry.id() == id));
        let index = match current {
            Some(index) => index
                .saturating_add_signed(by)
                .min(results.len().saturating_sub(1)),
            None => 0,
        };
        if let Some(&entry) = results.get(index) {
            // The header is the list's first child.
            self.results_scroll.scroll_to_item(index + 1);
            self.choose(entry, cx);
        }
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
            .flex_none()
            .gap(px(spacing::MD))
            .h(px(SIDEBAR_ROW_HEIGHT))
            .px(px(SIDEBAR_ROW_INSET))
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

    /// The pages, grouped, as the sidebar shows them while nothing is searched for.
    fn browse(&mut self, cx: &mut Context<Self>) -> AnyElement {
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
            .pb(px(SIDEBAR_PADDING));
        // A section with no pages is not drawn, as in the source's sidebar.
        let sections = Section::ALL
            .into_iter()
            .filter(|section| !section.tabs().is_empty());
        let current = self.navigation.tab();
        let mut children = 0;
        for (position, section) in sections.enumerate() {
            list = list.child(Self::list_header(section.title(), position == 0));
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
        list.test_support().into_any_element()
    }

    fn list_header(title: &'static str, first: bool) -> gpui_kit::Div {
        let height = if first {
            SIDEBAR_FIRST_HEADER_HEIGHT
        } else {
            SIDEBAR_HEADER_HEIGHT
        };
        div()
            .flex()
            .flex_none()
            .items_end()
            .h(px(height))
            .px(px(SIDEBAR_HEADER_INSET))
            .pb(px(SIDEBAR_HEADER_BOTTOM))
            .child(
                text(title, SIDEBAR_HEADER_FONT, theme::text_secondary())
                    .font_weight(FontWeight::SEMIBOLD),
            )
    }

    fn result_row(&mut self, entry: Entry, cx: &mut Context<Self>) -> AnyElement {
        let id = entry.id();
        let selected = self.highlighted.as_deref() == Some(id.as_str());
        let tab = entry.tab();
        let icon = self
            .images
            .tile(tab.system_image(), tab.tint(), metrics::ROW_ICON);
        div()
            .id(SharedString::from(format!("settings-result-{id}")))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(spacing::MD))
            .h(px(RESULT_ROW_HEIGHT))
            .px(px(SIDEBAR_ROW_INSET))
            .rounded(px(SIDEBAR_ROW_RADIUS))
            .map(|this| {
                if selected {
                    this.bg(theme::selection())
                } else {
                    this.hover(|style| style.bg(theme::row_hover()))
                }
            })
            .child(icon)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(px(spacing::XXS))
                    .child(
                        text(entry.title(), metrics::TITLE_FONT, theme::text_primary())
                            .overflow_hidden()
                            .text_ellipsis(),
                    )
                    .child(
                        text(
                            entry.breadcrumb(),
                            metrics::SUBTITLE_FONT,
                            theme::text_secondary(),
                        )
                        .overflow_hidden()
                        .text_ellipsis(),
                    ),
            )
            .on_click(cx.listener(move |view, _, _, cx| view.choose(entry, cx)))
            .test_support()
            .into_any_element()
    }

    /// What the query finds, in place of the pages.
    fn found(&mut self, query: &str, cx: &mut Context<Self>) -> AnyElement {
        let results = search::results(query, search::RESULT_LIMIT);
        if results.is_empty() {
            let glass = self.images.symbol(
                "magnifyingglass",
                EMPTY_GLYPH,
                Weight::Regular,
                theme::text_tertiary(),
                EMPTY_GLYPH + spacing::MD,
            );
            let line = |value: String, size: f32, color| {
                div()
                    .w_full()
                    .text_size(px(size))
                    .text_color(color)
                    .text_center()
                    .child(value)
            };
            return div()
                .id("settings-search-empty")
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(spacing::SM))
                .px(px(SIDEBAR_PADDING + spacing::MD))
                .child(glass)
                .child(
                    line(
                        format!("No Results for “{query}”"),
                        TITLE_FONT,
                        theme::text_primary(),
                    )
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .child(line(
                    "Check the spelling or try a new search.".to_owned(),
                    metrics::SUBTITLE_FONT,
                    theme::text_secondary(),
                ))
                .test_support()
                .into_any_element();
        }
        div()
            .id("settings-search-results")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.results_scroll)
            .px(px(SIDEBAR_PADDING))
            .pb(px(SIDEBAR_PADDING))
            .child(Self::list_header("Results", true))
            .children(
                results
                    .into_iter()
                    .map(|entry| self.result_row(entry, cx))
                    .collect::<Vec<_>>(),
            )
            .test_support()
            .into_any_element()
    }

    fn search_field(&mut self) -> AnyElement {
        let glass = self.images.symbol(
            "magnifyingglass",
            SEARCH_GLYPH,
            Weight::Regular,
            theme::text_secondary(),
            SEARCH_GLYPH + spacing::XS,
        );
        let field = Input::new(&self.search)
            .id("settings-search")
            .aria_label("Search Settings")
            .prefix(glass)
            .cleanable(true)
            .small()
            .rounded_full();
        div()
            .flex_none()
            .px(px(SIDEBAR_PADDING))
            // The field's own `h` sizes only a field of several lines.
            .child(Styled::h(field, px(SEARCH_FIELD_HEIGHT)))
            .into_any_element()
    }

    fn sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.query(cx);
        let list = if query.trim().is_empty() {
            self.browse(cx)
        } else {
            self.found(&query, cx)
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(SIDEBAR_WIDTH as f32))
            .h_full()
            .pt(px(TOOLBAR_HEIGHT + SEARCH_FIELD_TOP))
            .bg(theme::black(0.18))
            .border_r_1()
            .border_color(theme::separator())
            .child(self.search_field())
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
            // A press on a button is the button's; without this the title bar under it would
            // start moving the window.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .when(enabled, |this| {
                this.hover(|style| style.bg(theme::row_hover()))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        act(&mut view.navigation);
                        view.end_pulse(cx);
                        view.end_recordings(cx);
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
        let navigation = div()
            .flex()
            .flex_none()
            .items_center()
            .rounded_full()
            .bg(theme::row_hover())
            .overflow_hidden()
            .child(back)
            .child(
                div()
                    .flex_none()
                    .w(px(theme::size::HAIRLINE))
                    .h(px(NAVIGATION_DIVIDER_HEIGHT))
                    .bg(theme::separator()),
            )
            .child(forward);
        let title = text(
            self.navigation.tab().title(),
            TITLE_FONT,
            theme::text_primary(),
        )
        .font_weight(FontWeight::SEMIBOLD);
        // The Kit's title bar moves the window and zooms it on a double click. It spans the
        // sidebar too, whose top is the band the window buttons sit in.
        div()
            .id("settings-title-bar")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .child(
                TitleBar::new()
                    .h(px(TOOLBAR_HEIGHT))
                    .pl_0()
                    .border_b_0()
                    .bg(transparent_black())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h_full()
                            .pl(px(SIDEBAR_WIDTH as f32 + TOOLBAR_LEADING))
                            .gap(px(TOOLBAR_SPACING))
                            .child(navigation)
                            .child(title),
                    ),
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
            .relative()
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
                    .pt(px(TOOLBAR_HEIGHT))
                    .child(div().flex_1().min_h_0().children(pane)),
            )
            .child(self.toolbar(cx))
    }
}

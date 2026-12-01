// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/UI/FileSearch{Screen,List,Preview}.swift.
// Tinycast/Features/FileSearch/UI/PlainTextSurface.swift.

mod icons;
mod settings;

pub use icons::FileIcons;
pub(crate) use icons::icon as file_icon;
pub use settings::{FolderPurpose, Settings, SettingsRequest, SettingsValues};

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext, Context, Entity, EventEmitter, Keystroke,
    MouseButton, MouseMoveEvent, Pixels, Point, ScrollHandle, SharedString, Subscription, Window,
    canvas, div, point, prelude::*, px,
};
use islandcast_core::Rect;
use islandcast_core::file_search::{self, Action, Filter, Hit, Status};
use islandcast_core::launcher::menu::{FavoriteActions, MenuAction, SearchQuery};
use islandcast_core::launcher::shortcut::{Modifiers, PaletteShortcut};

use crate::images::{Images, Weight};
use crate::theme::{self, font, radius, size, spacing};

const ROW_HEIGHT: f32 = size::RESULT_ROW_ICON + spacing::SM * 2.0;
const LIST_WIDTH: f32 = 290.0;
const HEADER_HEIGHT: f32 = size::HEADER_PADDING + size::HEADER_HEIGHT;
const PREVIEW_WIDTH: f32 =
    islandcast_core::launcher::PANEL_WIDTH as f32 - LIST_WIDTH - spacing::XL * 2.0;

fn label(value: impl Into<SharedString>, size: f32) -> gpui_kit::Div {
    div()
        .text_size(px(size))
        .text_color(theme::text_primary())
        .child(value.into())
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum RowStyle {
    Search,
    Launcher(Option<char>),
}

pub(crate) fn file_row(
    icon: AnyElement,
    hit: &Hit,
    style: RowStyle,
    selected: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let path = hit.path.to_string_lossy().into_owned();
    let parent = hit.path.parent().and_then(std::path::Path::file_name);
    div()
        .id(SharedString::from(path))
        .h(px(ROW_HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(spacing::LG))
        .px(px(spacing::MD))
        .rounded(px(radius::ROW))
        .when(selected, |row| row.bg(theme::selection()))
        .when(!selected, |row| {
            row.hover(|style| style.bg(theme::row_hover()))
        })
        .child(icon)
        .child(
            div()
                .flex()
                .min_w_0()
                .items_center()
                .when(matches!(style, RowStyle::Search) && hit.directory, |row| {
                    row.children(parent.map(|name| {
                        label(format!("{}/", name.to_string_lossy()), font::ROW_TITLE)
                            .flex_none()
                            .text_color(theme::text_secondary())
                    }))
                })
                .child(
                    label(hit.name.clone(), font::ROW_TITLE)
                        .min_w_0()
                        .truncate(),
                ),
        )
        .when(matches!(style, RowStyle::Launcher(_)), |row| {
            let end = match style {
                RowStyle::Launcher(Some(digit)) => format!("⌘{digit}"),
                _ if hit.directory => "Folder".into(),
                _ => "File".into(),
            };
            row.child(
                label(hit.parent.clone(), font::ROW_TRAILING)
                    .min_w_0()
                    .truncate()
                    .text_color(theme::text_secondary()),
            )
            .child(div().flex_1())
            .child(
                label(end, font::ROW_TRAILING)
                    .flex_none()
                    .text_color(theme::text_secondary()),
            )
        })
}

#[derive(Default)]
pub(crate) struct DragGesture(Option<(std::path::PathBuf, Point<Pixels>)>);

impl DragGesture {
    pub(crate) fn press(&mut self, hit: &Hit, point: Point<Pixels>) {
        self.0 = Some((hit.path.clone(), point));
    }

    pub(crate) fn moved(&mut self, hit: &Hit, event: &MouseMoveEvent) -> bool {
        if event.pressed_button != Some(MouseButton::Left) {
            self.0 = None;
            return false;
        }
        if self.0.as_ref().is_some_and(|(path, start)| {
            path == &hit.path
                && ((event.position.x - start.x).abs() >= px(4.)
                    || (event.position.y - start.y).abs() >= px(4.))
        }) {
            self.0 = None;
            return true;
        }
        false
    }
}

#[derive(Clone, Debug)]
pub enum Request {
    Search(String, Filter),
    Inspect(Option<Hit>),
    Action(Hit, Action),
    Drag(Hit),
    Privacy,
    /// The Back control.
    Close,
    /// Escape with nothing left to clear; the general Escape setting decides.
    Escape,
}

#[derive(Clone, Debug, Default)]
pub struct Inspection {
    pub kind: Option<String>,
    pub size: Option<String>,
    pub created: Option<String>,
    pub modified: Option<String>,
    pub text: Option<String>,
}

type FrameListener = Rc<dyn Fn(Option<Rect>, &mut App)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    Actions,
    Filter,
}

pub struct Screen {
    input: Entity<InputState>,
    menu_input: Entity<InputState>,
    window: AnyWindowHandle,
    images: Images,
    icons: Option<Entity<FileIcons>>,
    scroll: ScrollHandle,
    filter: Filter,
    query: String,
    selection: usize,
    drag: DragGesture,
    results: Vec<Hit>,
    favorite_keys: Vec<String>,
    target: Option<String>,
    inspection: Inspection,
    status: Status,
    indexed: bool,
    pending: bool,
    menu: Option<Menu>,
    menu_selection: usize,
    menu_scroll: ScrollHandle,
    on_frame: FrameListener,
    _subscriptions: [Subscription; 3],
    _icons_changed: Option<Subscription>,
}

impl EventEmitter<Request> for Screen {}

impl Screen {
    pub fn new(
        query: String,
        target: Option<String>,
        images: Images,
        on_frame: FrameListener,
        icons: Option<Entity<FileIcons>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("Search files and folders…");
            input.set_value(query.as_str(), window, cx);
            input.focus(window, cx);
            input
        });
        let menu_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search for actions…"));
        let typed = cx.subscribe(&input, |view, input, event, cx| {
            if matches!(event, InputEvent::Change) {
                let query = input.read(cx).value().to_string();
                if query != view.query {
                    view.query = query;
                    view.search(cx);
                }
            }
        });
        let menu_typed = cx.subscribe(&menu_input, |view, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                view.menu_selection = view.actions(cx).1.unwrap_or(0);
                view.menu_scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        });
        let weak = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let handled = weak
                .update(cx, |view, cx| {
                    window.window_handle() == view.window && view.key(&event.keystroke, window, cx)
                })
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        });
        let icons_changed = icons
            .as_ref()
            .map(|icons| cx.observe(icons, |_, _, cx| cx.notify()));
        Self {
            input,
            menu_input,
            window: window.window_handle(),
            images,
            icons,
            scroll: ScrollHandle::new(),
            filter: Filter::All,
            query,
            selection: 0,
            drag: DragGesture::default(),
            results: Vec::new(),
            favorite_keys: Vec::new(),
            target,
            inspection: Inspection::default(),
            status: Status::Off,
            indexed: false,
            pending: true,
            menu: None,
            menu_selection: 0,
            menu_scroll: ScrollHandle::new(),
            on_frame,
            _subscriptions: [typed, menu_typed, keys],
            _icons_changed: icons_changed,
        }
    }

    pub fn set_status(&mut self, status: Status, indexed: bool, cx: &mut Context<Self>) {
        self.status = status;
        self.indexed = indexed;
        cx.notify();
    }

    pub fn set_favorites(&mut self, keys: Vec<String>, cx: &mut Context<Self>) {
        self.favorite_keys = keys;
        cx.notify();
    }

    pub fn query(&self) -> (&str, Filter) {
        (&self.query, self.filter)
    }

    pub fn set_results(&mut self, results: Vec<Hit>, cx: &mut Context<Self>) {
        let selected = self.selected().cloned();
        self.pending = false;
        self.results = results;
        self.selection = self.selection.min(self.results.len().saturating_sub(1));
        if selected.as_ref() != self.selected() {
            self.inspect(cx);
        }
        cx.notify();
    }

    pub fn set_inspection(&mut self, hit: &Hit, inspection: Inspection, cx: &mut Context<Self>) {
        if self.selected() == Some(hit) {
            self.inspection = inspection;
            cx.notify();
        }
    }

    pub fn remove(&mut self, hit: &Hit, cx: &mut Context<Self>) {
        // Built beside the current rows, so `set_results` sees the old selection and
        // clears the preview when the last row goes.
        let results = self
            .results
            .iter()
            .filter(|entry| entry.path != hit.path)
            .cloned()
            .collect();
        self.set_results(results, cx);
    }

    fn selected(&self) -> Option<&Hit> {
        self.results.get(self.selection)
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        self.selection = 0;
        self.pending = true;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.inspect(cx);
        cx.emit(Request::Search(self.query.clone(), self.filter));
        cx.notify();
    }

    fn inspect(&mut self, cx: &mut Context<Self>) {
        self.inspection = Inspection::default();
        cx.emit(Request::Inspect(self.selected().cloned()));
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        if self.selection != row {
            self.selection = row;
            self.inspect(cx);
            cx.notify();
        }
    }

    fn activate(&mut self, action: Action, cx: &mut Context<Self>) {
        if action == Action::Open && self.status == Status::NeedsAccess {
            cx.emit(Request::Privacy);
        } else if let Some(hit) = self.selected().cloned() {
            cx.emit(Request::Action(hit, action));
        }
    }

    fn toggle_menu(&mut self, menu: Menu, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu == Some(menu) {
            self.close_menu(window, cx);
            return;
        }
        if menu == Menu::Actions && self.selected().is_none() {
            return;
        }
        self.menu = Some(menu);
        self.menu_scroll.set_offset(point(px(0.), px(0.)));
        self.menu_selection = if menu == Menu::Filter {
            Filter::ALL
                .iter()
                .position(|filter| *filter == self.filter)
                .unwrap_or(0)
        } else {
            0
        };
        self.menu_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        if menu == Menu::Actions {
            self.menu_input
                .update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn actions(
        &self,
        cx: &App,
    ) -> (
        Vec<islandcast_core::launcher::menu::MenuItem>,
        Option<usize>,
    ) {
        let Some(hit) = self.selected() else {
            return (Vec::new(), None);
        };
        let is_favorite = hit
            .favorite_key()
            .is_some_and(|key| self.favorite_keys.contains(&key));
        let content = file_search::actions(
            hit,
            FavoriteActions {
                is_favorite,
                ..Default::default()
            },
            self.target.as_deref(),
        );
        let (content, best) =
            content.matching(&SearchQuery::new(&self.menu_input.read(cx).value()));
        (content.items, best)
    }

    fn menu_item(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.menu {
            Some(Menu::Filter) => {
                if let Some(&filter) = Filter::ALL.get(index) {
                    self.close_menu(window, cx);
                    if self.filter != filter {
                        self.filter = filter;
                        self.search(cx);
                    }
                }
            }
            Some(Menu::Actions) => {
                let action = self.actions(cx).0.get(index).map(|item| item.action);
                self.close_menu(window, cx);
                match action {
                    Some(MenuAction::File(action)) => self.activate(action, cx),
                    Some(MenuAction::ToggleFavorite) => self.activate(Action::Favorite, cx),
                    _ => {}
                }
            }
            None => {}
        }
    }

    fn key(&mut self, stroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.input.read(cx).is_composing() || self.menu_input.read(cx).is_composing() {
            return false;
        }
        let mods = stroke.modifiers;
        match stroke.key.as_str() {
            "escape" => {
                if self.menu == Some(Menu::Actions) && !self.menu_input.read(cx).value().is_empty()
                {
                    self.menu_input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                } else if self.menu.is_some() {
                    self.close_menu(window, cx);
                } else if !self.query.is_empty() {
                    // Setting the value does not report a change, so search for it here.
                    self.input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    self.query.clear();
                    self.search(cx);
                } else {
                    cx.emit(Request::Escape);
                }
            }
            "enter" if mods.platform => self.activate(Action::Reveal, cx),
            "enter" if self.menu.is_some() => self.menu_item(self.menu_selection, window, cx),
            "enter" => self.activate(Action::Open, cx),
            "down" | "up" => {
                let delta = if stroke.key == "down" { 1 } else { -1 };
                if let Some(menu) = self.menu {
                    let count = if menu == Menu::Filter {
                        Filter::ALL.len()
                    } else {
                        self.actions(cx).0.len()
                    };
                    self.menu_selection = self
                        .menu_selection
                        .saturating_add_signed(delta)
                        .min(count.saturating_sub(1));
                    self.menu_scroll.scroll_to_item(self.menu_selection);
                    cx.notify();
                } else if !self.results.is_empty() {
                    let row = self
                        .selection
                        .saturating_add_signed(delta)
                        .min(self.results.len() - 1);
                    self.select(row, cx);
                    self.scroll.scroll_to_item(row + 1);
                }
            }
            "k" if mods.platform => self.toggle_menu(Menu::Actions, window, cx),
            "p" if mods.platform => self.toggle_menu(Menu::Filter, window, cx),
            _ => {
                let Some(action) = PaletteShortcut::resolve(
                    Modifiers {
                        command: mods.platform,
                        option: mods.alt,
                        shift: mods.shift,
                        control: mods.control,
                    },
                    false,
                    |key| stroke.key.starts_with(key) && stroke.key.len() == 1,
                )
                .and_then(Action::shortcut) else {
                    return false;
                };
                self.close_menu(window, cx);
                self.activate(action, cx);
            }
        }
        true
    }

    fn result_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let offset = -f32::from(self.scroll.offset().y);
        let viewport = f32::from(self.scroll.bounds().size.height);
        let rows = self
            .results
            .iter()
            .enumerate()
            .map(|(index, hit)| {
                // Keep the scroll geometry, but only ask AppKit for icons within the visible band.
                let top = index as f32 * ROW_HEIGHT;
                if top < offset - ROW_HEIGHT * 2. || top > offset + viewport.max(300.0) + ROW_HEIGHT
                {
                    return div().flex_none().h(px(ROW_HEIGHT)).into_any_element();
                }
                file_row(
                    file_icon(self.icons.as_ref(), &hit.path, cx),
                    hit,
                    RowStyle::Search,
                    index == self.selection,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, event: &gpui_kit::MouseDownEvent, _, cx| {
                        view.select(index, cx);
                        if let Some(hit) = view.results.get(index) {
                            view.drag.press(hit, event.position);
                        }
                    }),
                )
                .on_mouse_move(cx.listener(move |view, event, _, cx| {
                    if let Some(hit) = view.results.get(index)
                        && view.drag.moved(hit, event)
                    {
                        cx.emit(Request::Drag(hit.clone()));
                    }
                }))
                .on_click(
                    cx.listener(move |view, event: &gpui_kit::ClickEvent, _, cx| {
                        if event.click_count() == 2 {
                            view.activate(Action::Open, cx);
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |view, _, window, cx| {
                        view.select(index, cx);
                        view.toggle_menu(Menu::Actions, window, cx);
                    }),
                )
                .into_any_element()
            })
            .collect::<Vec<_>>();
        div()
            .id("file-search-results")
            .w(px(LIST_WIDTH))
            .h_full()
            .flex_none()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .px(px(spacing::MD))
                    .child(
                        label(
                            if self.query.trim().is_empty() {
                                "Recent"
                            } else {
                                "Results"
                            },
                            font::SECTION_HEADER,
                        )
                        .px(px(spacing::MD))
                        .py(px(spacing::XS))
                        .text_color(theme::text_secondary()),
                    )
                    .children(rows),
            )
            .into_any_element()
    }

    fn message(&self) -> AnyElement {
        let (title, detail) = match &self.status {
            Status::NeedsAccess => (
                "Full Disk Access required",
                Some("Press Return to open Privacy & Security, then turn on Islandcast under Full Disk Access.".to_owned()),
            ),
            Status::Building(items) if !self.indexed => (
                "Indexing your disk…", Some(format!("{items} items so far. Results appear when it finishes.")),
            ),
            Status::Failed if !self.indexed => (
                "Couldn’t build the file index", Some("Try Rebuild Index in Settings › File Search.".into()),
            ),
            _ if self.pending => ("", None),
            _ if self.query.trim().is_empty() => ("Type to search files and folders", None),
            _ => (self.filter.empty_message(), None),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(spacing::SM))
            .items_center()
            .justify_center()
            .child(label(title, font::ROW_TITLE).text_color(theme::text_secondary()))
            .children(
                detail.map(|detail| {
                    label(detail, font::ROW_TRAILING).text_color(theme::text_tertiary())
                }),
            )
            .into_any_element()
    }

    fn preview(&mut self) -> AnyElement {
        let Some(hit) = self.selected().cloned() else {
            return div().into_any_element();
        };
        let on_frame = self.on_frame.clone();
        let native = !hit.directory && self.inspection.text.is_none() && self.menu.is_none();
        let stage = div()
            .h(px(PREVIEW_WIDTH * 9.0 / 16.0))
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius::CARD))
            .overflow_hidden();
        let stage = if hit.directory {
            stage.child(self.images.symbol(
                "folder.fill",
                42.0,
                Weight::Regular,
                theme::text_tertiary(),
                50.0,
            ))
        } else if let Some(text) = &self.inspection.text {
            stage.child(
                div()
                    .id("file-search-text-preview")
                    .size_full()
                    .overflow_y_scroll()
                    .p(px(3.0))
                    .font_family("Menlo")
                    .text_size(px(11.0))
                    .child(text.clone()),
            )
        } else {
            stage
        };
        let entries = [
            ("Name", Some(hit.name)),
            ("Where", Some(hit.parent)),
            (
                "Type",
                self.inspection
                    .kind
                    .clone()
                    .or_else(|| Some(if hit.directory { "Folder" } else { "File" }.into())),
            ),
            ("Size", self.inspection.size.clone()),
            ("Created", self.inspection.created.clone()),
            ("Modified", self.inspection.modified.clone()),
        ];
        div()
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .px(px(spacing::XL))
            .pt(px(spacing::XL))
            .child(
                stage.relative().child(
                    canvas(
                        move |bounds, _, cx| {
                            let frame = native.then_some(Rect {
                                x: f64::from(f32::from(bounds.origin.x)),
                                y: f64::from(f32::from(bounds.origin.y)),
                                width: f64::from(f32::from(bounds.size.width)),
                                height: f64::from(f32::from(bounds.size.height)),
                            });
                            on_frame(frame, cx);
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                ),
            )
            .child(
                div()
                    .id("file-search-information")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .pt(px(spacing::MD))
                    .child(
                        label("Information", font::SECTION_HEADER)
                            .text_color(theme::text_secondary()),
                    )
                    .children(entries.into_iter().enumerate().filter_map(
                        |(index, (name, value))| {
                            Some(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(spacing::LG))
                                    .justify_between()
                                    .py(px(spacing::XS))
                                    .when(index != 0, |row| {
                                        row.border_t_1().border_color(theme::separator())
                                    })
                                    .child(
                                        label(name, font::KEY_CAP)
                                            .flex_none()
                                            .text_color(theme::text_secondary()),
                                    )
                                    .child(label(value?, font::KEY_CAP).min_w_0().truncate()),
                            )
                        },
                    )),
            )
            .into_any_element()
    }

    fn menu_view(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu?;
        let entries = match menu {
            Menu::Filter => Filter::ALL
                .into_iter()
                .map(|filter| {
                    (
                        filter.title().to_owned(),
                        (filter == self.filter).then_some("✓"),
                        false,
                        false,
                    )
                })
                .collect(),
            Menu::Actions => self
                .actions(cx)
                .0
                .into_iter()
                .map(|item| {
                    (
                        item.title,
                        item.shortcut,
                        item.is_destructive,
                        item.starts_section,
                    )
                })
                .collect::<Vec<_>>(),
        };
        let header = self.selected().map(|hit| hit.name.clone());
        Some(
            div()
                .id("file-search-menu")
                .occlude()
                .absolute()
                .right(px(spacing::MD))
                .w(px(size::ACTION_MENU_WIDTH))
                .flex()
                .flex_col()
                .when(menu == Menu::Filter, |menu| menu.top(px(HEADER_HEIGHT)))
                .when(menu == Menu::Actions, |menu| {
                    menu.bottom(px(size::BOTTOM_BAR_HEIGHT))
                })
                .rounded(px(radius::MENU_PANEL))
                .bg(theme::menu_surface())
                .border_1()
                .border_color(theme::white(0.12))
                .shadow_lg()
                .p(px(spacing::XS))
                .when(menu == Menu::Actions, |menu| {
                    menu.children(header.map(|title| {
                        label(title, font::SECTION_HEADER)
                            .truncate()
                            .p(px(spacing::SM))
                            .text_color(theme::text_secondary())
                    }))
                })
                .child(
                    div()
                        .id("file-search-menu-rows")
                        .max_h(px(270.0))
                        .overflow_y_scroll()
                        .track_scroll(&self.menu_scroll)
                        .children(entries.into_iter().enumerate().map(
                            |(index, (title, chord, danger, section))| {
                                div()
                                    .id(index)
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .h(px(size::MENU_ROW_HEIGHT))
                                    .px(px(spacing::MD))
                                    .rounded(px(radius::ROW))
                                    .when(index == self.menu_selection, |row| {
                                        row.bg(theme::selection())
                                    })
                                    .when(section, |row| row.mt(px(spacing::XS)))
                                    .child(label(title, font::MENU_ROW).when(danger, |label| {
                                        label.text_color(theme::destructive())
                                    }))
                                    .children(chord.map(|chord| {
                                        label(chord, font::KEY_CAP)
                                            .text_color(theme::text_secondary())
                                    }))
                                    .on_mouse_move(cx.listener(move |view, _, _, cx| {
                                        if view.menu_selection != index {
                                            view.menu_selection = index;
                                            cx.notify();
                                        }
                                    }))
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.menu_item(index, window, cx)
                                    }))
                            },
                        )),
                )
                .when(menu == Menu::Actions, |menu| {
                    menu.child(
                        Input::new(&self.menu_input)
                            .id("file-search-action-query")
                            .aria_label("Search for actions")
                            .appearance(false)
                            .h(px(size::MENU_ROW_HEIGHT))
                            .text_size(px(font::MENU_ROW)),
                    )
                })
                .into_any_element(),
        )
    }
}

impl Render for Screen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = match self.selected() {
            _ if self.status == Status::NeedsAccess => Some("Open Privacy Settings"),
            Some(hit) if hit.directory => Some("Open Folder"),
            Some(_) => Some("Open File"),
            None => None,
        };
        if self.results.is_empty() {
            (self.on_frame)(None, cx);
        }
        div()
            .id("file-search-screen")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(HEADER_HEIGHT))
                    .gap(px(spacing::MD))
                    .px(px(size::HEADER_GUTTER))
                    .child(
                        Button::new("file-search-back")
                            .ghost()
                            .compact()
                            .label("‹")
                            .accessibility_label("Back to launcher")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Request::Close))),
                    )
                    .child(
                        Input::new(&self.input)
                            .id("file-search-query")
                            .aria_label("Search files and folders")
                            .appearance(false)
                            .flex_1()
                            .h(px(size::HEADER_HEIGHT))
                            .text_size(px(font::SEARCH_FIELD)),
                    )
                    .child(
                        Button::new("file-search-filter")
                            .ghost()
                            .compact()
                            .label(self.filter.title())
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.toggle_menu(Menu::Filter, window, cx)
                            })),
                    ),
            )
            .child(if self.results.is_empty() {
                div().flex_1().min_h_0().child(self.message())
            } else {
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.result_list(cx))
                    .child(
                        div()
                            .flex_none()
                            .w(px(size::HAIRLINE))
                            .bg(theme::separator()),
                    )
                    .child(self.preview())
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .items_center()
                    .gap(px(spacing::XS))
                    .h(px(size::BOTTOM_BAR_HEIGHT))
                    .px(px(spacing::MD))
                    .children(title.map(|title| {
                        Button::new("file-search-open")
                            .ghost()
                            .compact()
                            .label(format!("{title}  ↵"))
                            .on_click(cx.listener(|view, _, _, cx| view.activate(Action::Open, cx)))
                    }))
                    .when(self.selected().is_some(), |row| {
                        row.child(
                            Button::new("file-search-actions")
                                .ghost()
                                .compact()
                                .label("Actions  ⌘K")
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.toggle_menu(Menu::Actions, window, cx)
                                })),
                        )
                    }),
            )
            .children(self.menu_view(cx))
    }
}

#[cfg(test)]
mod tests;

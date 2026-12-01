// Ported from Tinycast, Tinycast/Features/Quicklinks/UI/QuicklinkListScreen.swift and
// Tinycast/Features/Snippets/UI/SnippetsScreen.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

mod editor;

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::{
    App, Context, Entity, KeystrokeEvent, ScrollHandle, Subscription, Window, div, prelude::*, px,
};
use islandcast_core::fuzzy;
use islandcast_core::text_items::{
    placeholders::{Argument, Arguments},
    quicklinks, snippets,
};

use crate::form::{self, Row};
use crate::images::Images;
use crate::theme::{self, font, size, spacing};
use islandcast_core::IconTint;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LibraryKind {
    Quicklinks,
    Snippets,
}

impl LibraryKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Quicklinks => "Quicklinks",
            Self::Snippets => "Snippets",
        }
    }

    pub fn add(self) -> &'static str {
        match self {
            Self::Quicklinks => "Create Quicklink",
            Self::Snippets => "Create Snippet",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Item {
    Link(quicklinks::Quicklink),
    Snippet(snippets::Snippet),
}

impl Item {
    pub fn key(&self) -> String {
        match self {
            Self::Link(link) => format!("quicklink:{}", link.id.as_str()),
            Self::Snippet(snippet) => format!("snippet:{}", snippet.id.path().display()),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Link(link) => &link.draft.name,
            Self::Snippet(snippet) => &snippet.draft.name,
        }
    }

    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::Link(link) => Some(&link.draft.link),
            Self::Snippet(snippet) => snippet.draft.keyword.as_deref(),
        }
    }

    pub fn enabled(&self) -> bool {
        match self {
            Self::Link(link) => link.enabled,
            Self::Snippet(snippet) => snippet.draft.enabled,
        }
    }

    pub fn pinned(&self) -> bool {
        match self {
            Self::Link(link) => link.draft.pinned,
            Self::Snippet(snippet) => snippet.draft.pinned,
        }
    }

    pub fn icon(&self, images: &mut Images, side: f32) -> gpui_kit::AnyElement {
        let (symbol, tint) = match self {
            Self::Link(link) => (link.icon(), IconTint::Blue),
            Self::Snippet(_) => ("curlybraces", IconTint::Orange),
        };
        images.tile(symbol, tint, side)
    }
}

/// The app publishes the same library to the launcher and Settings.
#[derive(Default)]
pub struct Library {
    pub links: Vec<Item>,
    pub snippets: Vec<Item>,
    pub quicklinks: quicklinks::Preferences,
    pub snippets_enabled: bool,
    pub snippets_in_launcher: bool,
    pub needs_accessibility: bool,
    pub snippet_folder: PathBuf,
    pub custom_folder: bool,
    pub copy_by_default: bool,
    pub new_window: bool,
    pub link_error: Option<String>,
    pub snippet_error: Option<String>,
    pub applications: Vec<(String, String)>,
}

impl Library {
    pub fn items(&self, kind: LibraryKind) -> &[Item] {
        match kind {
            LibraryKind::Quicklinks => &self.links,
            LibraryKind::Snippets => &self.snippets,
        }
    }
}

#[derive(Clone, Copy)]
pub enum ItemAction {
    Open,
    DefaultHandler,
    Copy,
    Paste,
    Edit,
    Duplicate,
    Pin,
    Reveal,
    Delete,
    Toggle,
    Shortcut,
}

pub enum Request {
    Back,
    Browse(LibraryKind),
    Create(LibraryKind),
    Item(Item, ItemAction),
    SaveLink(Option<quicklinks::Id>, quicklinks::Draft),
    SaveSnippet(Option<snippets::Snippet>, snippets::Draft),
    Submit(Arguments),
    Confirm,
    LinkEnabled(bool),
    LinkRoot(bool),
    PassSelection(bool),
    ConfirmDelete(bool),
    NewWindow(bool),
    SnippetsEnabled(bool),
    SnippetsRoot(bool),
    CopyByDefault(bool),
    Accessibility,
    Import,
    Export,
    ChooseFolder,
    DefaultFolder,
    RevealFolder,
    Reload,
    Settings(LibraryKind),
}

pub type Dispatch = Rc<dyn Fn(Request, &mut App)>;

pub enum Screen {
    Browse(LibraryKind),
    EditLink(Option<quicklinks::Quicklink>),
    EditSnippet(Option<snippets::Snippet>),
    Arguments(String, Vec<Argument>, Arguments, &'static str),
    Confirm(String, String, &'static str),
    Notice(String, String, Option<&'static str>),
}

pub struct TextItems {
    library: Entity<Library>,
    dispatch: Dispatch,
    images: Images,
    page: Page,
    scroll: ScrollHandle,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

enum Page {
    Browse(LibraryKind, Entity<InputState>, usize),
    Edit(editor::Editor),
    Arguments(String, Vec<editor::ArgumentField>, &'static str),
    Confirm(String, String, Option<&'static str>),
}

impl TextItems {
    pub fn new(
        screen: Screen,
        library: Entity<Library>,
        dispatch: Dispatch,
        images: Images,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions = vec![cx.observe(&library, |_, _, cx| cx.notify())];
        let page = match screen {
            Screen::Browse(kind) => {
                let prompt = match kind {
                    LibraryKind::Quicklinks => "Search quicklinks…",
                    LibraryKind::Snippets => "Search snippets…",
                };
                let input = editor::input("", prompt, window, cx);
                input.update(cx, |input, cx| input.focus(window, cx));
                subscriptions.push(cx.subscribe(&input, |view, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        if let Page::Browse(_, _, selected) = &mut view.page {
                            *selected = 0;
                        }
                        view.scroll.set_offset(Default::default());
                        cx.notify();
                    }
                }));
                Page::Browse(kind, input, 0)
            }
            Screen::EditLink(row) => Page::Edit(editor::Editor::link(row, window, cx)),
            Screen::EditSnippet(row) => Page::Edit(editor::Editor::snippet(row, window, cx)),
            Screen::Arguments(title, fields, values, verb) => {
                Page::Arguments(title, editor::arguments(fields, &values, window, cx), verb)
            }
            Screen::Confirm(title, message, verb) => Page::Confirm(title, message, Some(verb)),
            Screen::Notice(title, message, verb) => Page::Confirm(title, message, verb),
        };
        let this = cx.weak_entity();
        let handle = window.window_handle();
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            if handle == window.window_handle() {
                this.update(cx, |view, cx| view.key(event, cx)).ok();
            }
        }));
        Self {
            library,
            dispatch,
            images,
            page,
            scroll: ScrollHandle::new(),
            error: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn set_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }

    fn key(&mut self, event: &KeystrokeEvent, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.key == "escape" {
            cx.stop_propagation();
            (self.dispatch)(Request::Back, cx);
            return;
        }
        let request = match &mut self.page {
            Page::Browse(kind, query, selected) => {
                let library = self.library.read(cx);
                let value = query.read(cx).value();
                let mut rows = matches(library, *kind, &value);
                let len = rows.clone().count();
                match stroke.key.as_str() {
                    "down" | "up" => {
                        *selected = if stroke.key == "down" {
                            (*selected + 1).min(len.saturating_sub(1))
                        } else {
                            selected.saturating_sub(1)
                        };
                        drop(rows);
                        self.scroll.scroll_to_item(*selected);
                        cx.notify();
                        cx.stop_propagation();
                        None
                    }
                    "enter" => rows.nth(*selected).cloned().map(|row| {
                        let action = if stroke.modifiers.platform && *kind == LibraryKind::Snippets
                        {
                            if library.copy_by_default {
                                ItemAction::Paste
                            } else {
                                ItemAction::Copy
                            }
                        } else {
                            ItemAction::Open
                        };
                        Request::Item(row, action)
                    }),
                    _ => None,
                }
            }
            Page::Edit(editor) if stroke.key == "enter" && stroke.modifiers.platform => {
                Some(editor.request(cx))
            }
            Page::Arguments(_, fields, _) if stroke.key == "enter" => {
                Some(Request::Submit(editor::values(fields, cx)))
            }
            Page::Confirm(_, _, verb) if stroke.key == "enter" => Some(if verb.is_some() {
                Request::Confirm
            } else {
                Request::Back
            }),
            _ => None,
        };
        if let Some(request) = request {
            cx.stop_propagation();
            (self.dispatch)(request, cx);
        }
    }
}

fn matches<'a>(
    library: &'a Library,
    kind: LibraryKind,
    query: &str,
) -> impl Iterator<Item = &'a Item> + Clone {
    let query = fuzzy::normalized(query.trim());
    library.items(kind).iter().filter(move |row| {
        row.enabled()
            && (fuzzy::normalized(row.name()).contains(&query)
                || matches!(row, Item::Snippet(_))
                    && row
                        .detail()
                        .is_some_and(|keyword| fuzzy::normalized(keyword).contains(&query)))
    })
}

pub(crate) fn button(
    id: impl Into<gpui_kit::ElementId>,
    title: &'static str,
    dispatch: &Dispatch,
    request: impl Fn() -> Request + 'static,
) -> Button {
    let dispatch = dispatch.clone();
    Button::new(id)
        .label(title)
        .small()
        .ghost()
        .on_click(move |_, _, cx| dispatch(request(), cx))
}

fn actions(row: &Item, copy_by_default: bool) -> Vec<(&'static str, ItemAction)> {
    let mut actions = match row {
        Item::Link(link) => {
            let mut actions = vec![("Open Quicklink", ItemAction::Open)];
            if link.draft.bundle_id.is_some() {
                actions.push(("Open with Default App", ItemAction::DefaultHandler));
            }
            actions.extend([
                ("Edit Quicklink", ItemAction::Edit),
                ("Duplicate Quicklink", ItemAction::Duplicate),
                ("Copy Link", ItemAction::Copy),
            ]);
            actions
        }
        Item::Snippet(_) => {
            let mut actions = if copy_by_default {
                vec![
                    ("Copy Snippet", ItemAction::Copy),
                    ("Paste Snippet", ItemAction::Paste),
                ]
            } else {
                vec![
                    ("Paste Snippet", ItemAction::Paste),
                    ("Copy Snippet", ItemAction::Copy),
                ]
            };
            actions.push(("Edit Snippet", ItemAction::Edit));
            actions
        }
    };
    actions.push((
        if row.pinned() {
            "Unpin from Top"
        } else {
            "Pin to Top"
        },
        ItemAction::Pin,
    ));
    if matches!(row, Item::Snippet(_))
        || matches!(row, Item::Link(link)
        if !link.draft.link.contains(['{', '}'])
            && (link.draft.link.starts_with('/') || link.draft.link.starts_with("~/")))
    {
        actions.push(("Show in Finder", ItemAction::Reveal));
    }
    actions.push(("Delete", ItemAction::Delete));
    actions
}

impl Render for TextItems {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, body, primary) = match &self.page {
            Page::Browse(kind, input, selected) => {
                let library = self.library.read(cx);
                let query = input.read(cx).value();
                let rows = matches(library, *kind, &query)
                    .enumerate()
                    .map(|(index, row)| {
                        let key = row.key();
                        let selected = index == *selected;
                        let dispatch = self.dispatch.clone();
                        let values = actions(row, library.copy_by_default);
                        let menu_row = row.clone();
                        let open_row = row.clone();
                        let open = dispatch.clone();
                        let mut label = Row::new(row.name().to_owned())
                            .icon(row.icon(&mut self.images, size::RESULT_ROW_ICON))
                            .height(form::metrics::ROW_MIN_HEIGHT);
                        if let Some(detail) = row.detail() {
                            label = label.subtitle(detail.to_owned());
                        }
                        label = label.trailing(
                            Button::new(format!("{key}-actions"))
                                .small()
                                .ghost()
                                .label("Actions")
                                .dropdown_menu(move |menu, _, _| {
                                    values.iter().fold(menu, |menu, (label, action)| {
                                        let (dispatch, row, action) =
                                            (dispatch.clone(), menu_row.clone(), *action);
                                        menu.item(PopupMenuItem::new(*label).on_click(
                                            move |_, _, cx| {
                                                dispatch(Request::Item(row.clone(), action), cx);
                                            },
                                        ))
                                    })
                                }),
                        );
                        div()
                            .id(key)
                            .rounded(px(theme::radius::ROW))
                            .when(selected, |row| row.bg(theme::selection()))
                            .hover(|row| row.bg(theme::row_hover()))
                            .on_click(move |_, _, cx| {
                                open(Request::Item(open_row.clone(), ItemAction::Open), cx)
                            })
                            .child(label.build())
                    })
                    .collect::<Vec<_>>();
                let empty = rows.is_empty();
                let kind = *kind;
                let content = div()
                    .flex()
                    .flex_col()
                    .gap(px(spacing::MD))
                    .child(Input::new(input).appearance(false))
                    .child(
                        div()
                            .id("text-item-rows")
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .flex()
                            .flex_col()
                            .children(rows)
                            .when(empty, |empty| empty.child(Row::new("No results").build())),
                    );
                (
                    kind.title().into(),
                    content.into_any_element(),
                    Some(button(
                        "add-text-item",
                        kind.add(),
                        &self.dispatch,
                        move || Request::Create(kind),
                    )),
                )
            }
            Page::Edit(editor) => {
                let library = self.library.read(cx);
                let dispatch = self.dispatch.clone();
                let editor_for_save = editor.clone();
                let save = Button::new("save-text-item")
                    .label("Save")
                    .small()
                    .primary()
                    .on_click(move |_, _, cx| dispatch(editor_for_save.request(cx), cx));
                (
                    editor.title().into(),
                    editor.render(library, cx),
                    Some(save),
                )
            }
            Page::Arguments(title, fields, verb) => {
                let saved = fields.clone();
                let dispatch = self.dispatch.clone();
                let submit = Button::new("submit-arguments")
                    .label(*verb)
                    .small()
                    .primary()
                    .on_click(move |_, _, cx| {
                        dispatch(Request::Submit(editor::values(&saved, cx)), cx)
                    });
                (
                    title.clone(),
                    editor::render_arguments(fields),
                    Some(submit),
                )
            }
            Page::Confirm(title, message, verb) => {
                let body = div()
                    .text_size(px(font::ROW_TITLE))
                    .text_color(theme::text_secondary())
                    .child(message.clone());
                let primary = verb.map(|verb| {
                    button("confirm-text-item", verb, &self.dispatch, || {
                        Request::Confirm
                    })
                });
                (title.clone(), body.into_any_element(), primary)
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .p(px(size::HEADER_GUTTER))
            .gap(px(spacing::LG))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(size::HEADER_HEIGHT))
                    .gap(px(spacing::MD))
                    .child(button("back-text-items", "Back", &self.dispatch, || {
                        Request::Back
                    }))
                    .child(form::text(title, font::SEARCH_FIELD, theme::text_primary())),
            )
            .child(
                div()
                    .id("text-items-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .children(self.error.as_ref().map(|error| {
                div()
                    .text_color(theme::destructive())
                    .text_size(px(font::ROW_TITLE))
                    .child(error.clone())
            }))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .items_center()
                    .h(px(size::BAR_BUTTON_HEIGHT))
                    .children(primary),
            )
    }
}

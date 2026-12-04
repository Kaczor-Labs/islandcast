// Ported from Tinycast, Tinycast/Features/Quicklinks/UI/QuicklinkListScreen.swift and
// Tinycast/Features/Snippets/UI/SnippetsScreen.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

mod browser;
mod editor;

use std::rc::Rc;
use std::{collections::BTreeMap, path::PathBuf};

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::InputEvent;
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::{
    App, Context, Entity, KeystrokeEvent, ScrollHandle, Subscription, Window, div, prelude::*, px,
};
use islandcast_core::launcher::command::Command;
use islandcast_core::launcher::index::{Entry, Kind};
use islandcast_core::text_items::{
    placeholders::{Argument, Arguments},
    quicklinks, snippets,
};

use crate::form;
use crate::images::Images;
use crate::launcher::{back_button, frosted, key_caps, page_header};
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
    pub fn kind(&self) -> LibraryKind {
        match self {
            Self::Link(_) => LibraryKind::Quicklinks,
            Self::Snippet(_) => LibraryKind::Snippets,
        }
    }

    pub fn menu(&self, copy_by_default: bool) -> TextItemMenu {
        match self {
            Self::Link(link) => {
                let home = std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .unwrap_or_default();
                let revealable = !link.draft.link.contains(['{', '}'])
                    && matches!(quicklinks::Destination::resolve(&link.draft.link, &home),
                        Some(quicklinks::Destination::Path(path)) if path.exists());
                TextItemMenu::Quicklink {
                    alternate_app: link.draft.bundle_id.is_some(),
                    pinned: link.draft.pinned,
                    revealable,
                }
            }
            Self::Snippet(snippet) => TextItemMenu::Snippet {
                copy_by_default,
                pinned: snippet.draft.pinned,
            },
        }
    }

    /// The row this item adds to the launcher. Return there always inserts a snippet, so its
    /// menu leads with Paste, and its keyword finds it (Tinycast/Features/Launcher/Service/AppIndex.swift:544).
    pub fn entry(&self) -> Entry {
        let kind = match self {
            Self::Link(_) => Kind::Quicklink,
            Self::Snippet(_) => Kind::Snippet,
        };
        let mut entry = Entry::new(self.key(), self.name(), kind);
        entry.text_item_menu = Some(self.menu(false));
        if let Self::Snippet(snippet) = self {
            entry.alternate_titles.extend(snippet.draft.keyword.clone());
        }
        entry
    }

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
            Self::Snippet(_) => ("curlybraces", IconTint::Brown),
        };
        images.row_tile(symbol, tint, side)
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
    pub shortcuts: BTreeMap<String, quicklinks::Shortcut>,
    pub aliases: BTreeMap<String, String>,
    pub hidden_commands: Vec<Command>,
    pub link_dates: BTreeMap<String, String>,
}

impl Library {
    pub fn items(&self, kind: LibraryKind) -> &[Item] {
        match kind {
            LibraryKind::Quicklinks => &self.links,
            LibraryKind::Snippets => &self.snippets,
        }
    }

    /// Settings lists snippets by name whatever their pin, as
    /// Tinycast/Features/Snippets/Settings/SnippetsSettingsView.swift:143-147 does; pins lead only in
    /// the browser.
    pub fn settings_items(&self, kind: LibraryKind) -> Vec<&Item> {
        let mut items: Vec<_> = self.items(kind).iter().collect();
        if kind == LibraryKind::Snippets {
            items.sort_by_cached_key(|item| islandcast_core::fuzzy::normalized(item.name()));
        }
        items
    }
}

pub use islandcast_core::text_items::launcher::ItemAction;
use islandcast_core::text_items::launcher::TextItemMenu;

pub enum Request {
    Back,
    Browse(LibraryKind),
    Create(LibraryKind),
    /// The Create Snippet command, which starts from the text selected in the app in front.
    CreateSnippetFromSelection,
    Item(Item, ItemAction),
    OpenBrowserLink(quicklinks::Id, quicklinks::Handler, Arguments),
    RecordCommand(Command),
    CommandVisibility(Command, bool),
    Alias(String, String),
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

pub fn shortcut_caps(shortcut: quicklinks::Shortcut) -> Vec<String> {
    use islandcast_core::chord::{Chord, Modifiers};
    Chord {
        key_code: shortcut.key_code,
        modifiers: Modifiers {
            command: shortcut.command,
            option: shortcut.option,
            control: shortcut.control,
            shift: shortcut.shift,
            function: false,
        },
    }
    .keycaps()
}

pub fn shortcut_label(shortcut: quicklinks::Shortcut) -> String {
    shortcut_caps(shortcut).join("")
}

pub type Dispatch = Rc<dyn Fn(Request, &mut App)>;

pub enum Screen {
    Browse(LibraryKind),
    EditLink(Option<quicklinks::Quicklink>),
    EditSnippet(Option<snippets::Snippet>),
    /// A new snippet whose template starts as the given text.
    CreateSnippet(String),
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
    Browse(browser::Browser),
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
        let mut subscriptions =
            vec![
                cx.observe_in(&library, window, |view, library, window, cx| {
                    if let Page::Browse(browser) = &mut view.page {
                        browser.follow(&library, window, cx);
                    }
                    cx.notify();
                }),
            ];
        let page = match screen {
            Screen::Browse(kind) => {
                let prompt = match kind {
                    LibraryKind::Quicklinks => "Search quicklinks…",
                    LibraryKind::Snippets => "Search snippets…",
                };
                let input = editor::input("", prompt, window, cx);
                input.update(cx, |input, cx| input.focus(window, cx));
                subscriptions.push(cx.subscribe_in(
                    &input,
                    window,
                    |view, _, event, window, cx| {
                        if matches!(event, InputEvent::Change) {
                            if let Page::Browse(browser) = &mut view.page {
                                browser.select(0, &view.library, window, cx);
                            }
                            view.scroll.set_offset(Default::default());
                            cx.notify();
                        }
                    },
                ));
                Page::Browse(browser::Browser::new(kind, input, &library, window, cx))
            }
            Screen::EditLink(row) => Page::Edit(editor::Editor::link(row, window, cx)),
            Screen::EditSnippet(row) => Page::Edit(editor::Editor::snippet(row, window, cx)),
            Screen::CreateSnippet(body) => {
                Page::Edit(editor::Editor::new_snippet(body, window, cx))
            }
            Screen::Arguments(title, fields, values, verb) => {
                let snippet = verb != "Open Quicklink";
                let fields = editor::arguments(fields, &values, snippet, window, cx);
                Page::Arguments(title, fields, verb)
            }
            Screen::Confirm(title, message, verb) => Page::Confirm(title, message, Some(verb)),
            Screen::Notice(title, message, verb) => Page::Confirm(title, message, verb),
        };
        let this = cx.weak_entity();
        let handle = window.window_handle();
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            if handle == window.window_handle() {
                this.update(cx, |view, cx| view.key(event, window, cx)).ok();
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

    /// The library this page is browsing, so a second press of its shortcut can close it.
    pub fn browsing(&self) -> Option<LibraryKind> {
        match &self.page {
            Page::Browse(browser) => Some(browser.kind()),
            _ => None,
        }
    }

    pub fn set_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }

    fn set_browser_actions(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Page::Browse(browser) = &mut self.page {
            browser.set_actions(open, &self.library, &self.dispatch, window, cx);
        }
    }

    fn key(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        // Keys that confirm or cancel an input method's candidate stay with it
        // (Tinycast/Palette/RootPaletteView.swift:541, :603-609, :623-626).
        let composing = match &self.page {
            Page::Browse(browser) => browser.composing(cx),
            Page::Arguments(_, fields, _) => editor::composing(fields, cx),
            _ => false,
        };
        if composing {
            return;
        }
        if let Page::Browse(browser) = &self.page {
            if stroke.key == "k" && stroke.modifiers.platform {
                let open = !browser.actions_open();
                self.set_browser_actions(open, window, cx);
                cx.stop_propagation();
                return;
            }
            if browser.actions_open() {
                return;
            }
            if stroke.key == "tab"
                && !stroke.modifiers.platform
                && !stroke.modifiers.control
                && !stroke.modifiers.alt
                && browser.cycle_argument_focus(stroke.modifiers.shift, window, cx)
            {
                cx.stop_propagation();
                return;
            }
        }
        if stroke.key == "escape" {
            cx.stop_propagation();
            if let Page::Browse(browser) = &mut self.page
                && (browser.leave_argument(window, cx) || browser.clear_query(window, cx))
            {
                return;
            }
            (self.dispatch)(Request::Back, cx);
            return;
        }
        if matches!(stroke.key.as_str(), "enter" | "space")
            && match &self.page {
                Page::Browse(browser) => browser.argument_option_focused(window),
                Page::Arguments(_, fields, _) => editor::option_focused(fields, window),
                _ => false,
            }
        {
            return;
        }
        let request = match &mut self.page {
            Page::Browse(browser) => {
                if let Some(selected) = browser.navigate(stroke, &self.library, window, cx) {
                    self.scroll.scroll_to_item(selected);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                let library = self.library.read(cx);
                let request = browser.request_for_key(stroke, library, cx);
                if matches!(request, Some(Request::OpenBrowserLink(..)))
                    && let Some(field) = browser.blank_required_field(library, cx)
                {
                    cx.stop_propagation();
                    field.update(cx, |input, cx| input.focus(window, cx));
                    return;
                }
                request
            }
            Page::Edit(editor) if stroke.key == "enter" && stroke.modifiers.platform => {
                cx.stop_propagation();
                editor.can_save(cx).then(|| editor.request(cx))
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

impl Render for TextItems {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dispatch = self.dispatch.clone();
        let header = page_header().child(
            back_button(&mut self.images, "back-text-items")
                .on_click(move |_, _, cx| dispatch(Request::Back, cx)),
        );
        let (header, body, primary) = match &self.page {
            Page::Browse(browser) => {
                let (header, content, primary) = browser.render(
                    header,
                    &self.library,
                    &mut self.images,
                    &self.scroll,
                    window,
                    cx,
                );
                (header, content, Some(primary))
            }
            Page::Edit(editor) => {
                let library = self.library.read(cx);
                let dispatch = self.dispatch.clone();
                let editor_for_save = editor.clone();
                let label = match editor {
                    editor::Editor::Link { .. } => "Save Quicklink",
                    editor::Editor::Snippet { .. } => "Save Snippet",
                };
                let save = Button::new("save-text-item")
                    .label(label)
                    .small()
                    .ghost()
                    .disabled(!editor.can_save(cx))
                    .child(key_caps("⌘↵"))
                    .on_click(move |_, _, cx| dispatch(editor_for_save.request(cx), cx));
                (
                    header.into_any_element(),
                    editor.render(library, cx),
                    Some(
                        frosted(div())
                            .rounded_full()
                            .p(px(spacing::XS))
                            .child(save)
                            .into_any_element(),
                    ),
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
                    header
                        .child(form::text(
                            title.clone(),
                            font::SEARCH_FIELD,
                            theme::text_primary(),
                        ))
                        .into_any_element(),
                    editor::render_arguments(fields),
                    Some(submit.into_any_element()),
                )
            }
            Page::Confirm(title, message, verb) => {
                let body = div()
                    .text_size(px(font::ROW_TITLE))
                    .text_color(theme::text_secondary())
                    .child(message.clone());
                let primary = verb.map(|verb| {
                    let button = button("confirm-text-item", verb, &self.dispatch, || {
                        Request::Confirm
                    });
                    if verb == "Delete" {
                        button.danger()
                    } else {
                        button.primary()
                    }
                    .into_any_element()
                });
                (
                    header
                        .child(form::text(
                            title.clone(),
                            font::SEARCH_FIELD,
                            theme::text_primary(),
                        ))
                        .into_any_element(),
                    body.into_any_element(),
                    primary,
                )
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .id("text-items-content")
                    .flex_1()
                    .min_h_0()
                    .px(px(spacing::MD))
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
                    .h(px(size::BOTTOM_BAR_HEIGHT))
                    .px(px(spacing::MD))
                    .children(primary),
            )
    }
}

#[cfg(test)]
mod tests;

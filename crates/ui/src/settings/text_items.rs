// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Quicklinks/Settings/QuicklinksSettingsView.swift and
// Tinycast/Features/Snippets/Settings/SnippetsSettingsView.swift. AGPL-3.0-or-later.
//
// Changed in the port: both pages are one view.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Disableable, IndexPath, Sizable};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, Hsla, ScrollHandle, SharedString, Subscription,
    Window, div, prelude::*,
};
use islandcast_core::fuzzy;
use islandcast_core::launcher::command::Command;
use islandcast_core::settings::tab::Tab;

use crate::form::{self, Row};
use crate::images::{Images, Weight};
use crate::text_items::{Dispatch, Item, ItemAction, Library, LibraryKind, Request, shortcut_caps};
use crate::theme;

/// `SnippetDefaultAction.title`, pasting first.
const DEFAULT_ACTIONS: [&str; 2] = ["Paste", "Copy to Clipboard"];

/// A push button of a Settings row.
fn button(
    id: impl Into<gpui_kit::ElementId>,
    title: &'static str,
    dispatch: &Dispatch,
    request: impl Fn() -> Request + 'static,
) -> Button {
    let dispatch = dispatch.clone();
    Button::new(id)
        .label(title)
        .small()
        .outline()
        .on_click(move |_, _, cx| dispatch(request(), cx))
}

type FeatureSwitch = (
    &'static str,
    &'static str,
    &'static str,
    bool,
    fn(bool) -> Request,
);

pub struct TextItemsSettings {
    kind: LibraryKind,
    library: Entity<Library>,
    dispatch: Dispatch,
    images: Images,
    filter: Entity<InputState>,
    scroll: ScrollHandle,
    alias: Entity<InputState>,
    editing: Option<String>,
    default_action: Entity<SelectState<Vec<SharedString>>>,
    _subscriptions: [Subscription; 4],
}

impl TextItemsSettings {
    pub fn new(
        kind: LibraryKind,
        library: Entity<Library>,
        dispatch: Dispatch,
        images: Images,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search quicklinks…"));
        let copies = library.read(cx).copy_by_default;
        let default_action = cx.new(|cx| {
            let titles = DEFAULT_ACTIONS.map(SharedString::from).to_vec();
            SelectState::new(
                titles,
                Some(IndexPath::new(usize::from(copies))),
                window,
                cx,
            )
        });
        let observed = cx.observe_in(&library, window, |view, library, window, cx| {
            let index = IndexPath::new(usize::from(library.read(cx).copy_by_default));
            view.default_action.update(cx, |select, cx| {
                if select.selected_index(cx) != Some(index) {
                    select.set_selected_index(Some(index), window, cx);
                }
            });
            cx.notify();
        });
        let picked = cx.subscribe(
            &default_action,
            |view, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                if let SelectEvent::Confirm(Some(title)) = event {
                    let copies = title.as_ref() == DEFAULT_ACTIONS[1];
                    (view.dispatch)(Request::CopyByDefault(copies), cx);
                }
            },
        );
        let typed = cx.subscribe(&filter, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let alias = cx.new(|cx| InputState::new(window, cx).placeholder("Add Alias"));
        let alias_edited =
            cx.subscribe_in(&alias, window, |view, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    view.commit_alias(cx);
                    window.blur(cx);
                }
                InputEvent::Blur => view.commit_alias(cx),
                _ => {}
            });
        Self {
            kind,
            library,
            dispatch,
            images,
            filter,
            scroll: ScrollHandle::new(),
            alias,
            editing: None,
            default_action,
            _subscriptions: [observed, typed, alias_edited, picked],
        }
    }

    fn switch(
        &self,
        id: &'static str,
        title: &'static str,
        description: &'static str,
        (checked, on): (bool, bool),
        request: fn(bool) -> Request,
    ) -> AnyElement {
        let dispatch = self.dispatch.clone();
        Row::new(title)
            .subtitle(description)
            .gated_switch(
                on,
                form::switch(id, title, checked, move |value, _, cx| {
                    dispatch(request(value), cx);
                }),
            )
            .build()
    }

    /// `FeatureSwitchSection`: the feature's switch under its page's icon, then the switch that
    /// lists its items in the launcher.
    fn feature_switches(
        &mut self,
        tab: Tab,
        enable: FeatureSwitch,
        in_launcher: (&'static str, bool, fn(bool) -> Request),
    ) -> AnyElement {
        let (id, title, description, enabled, request) = enable;
        let dispatch = self.dispatch.clone();
        let feature = Row::new(title)
            .subtitle(description)
            .feature()
            .icon(
                self.images
                    .tile(tab.system_image(), tab.tint(), form::metrics::FEATURE_ICON),
            )
            .trailing(form::switch(id, title, enabled, move |value, _, cx| {
                dispatch(request(value), cx);
            }));
        let (id, shown, request) = in_launcher;
        let dispatch = self.dispatch.clone();
        let listed = Row::new("Show in launcher").gated_switch(
            enabled,
            form::switch(id, "Show in launcher", shown, move |value, _, cx| {
                dispatch(request(value), cx)
            }),
        );
        form::section(None, vec![feature.build(), listed.build()])
    }

    /// A plain mark a row's item is edited or deleted with.
    fn mark(
        &mut self,
        id: String,
        symbol: &str,
        color: Hsla,
        label: String,
        help: &'static str,
        request: impl Fn() -> Request + 'static,
    ) -> AnyElement {
        let dispatch = self.dispatch.clone();
        div()
            .id(SharedString::from(id))
            .flex_none()
            .cursor_pointer()
            .aria_label(label)
            .tooltip(move |window, cx| Tooltip::new(help).build(window, cx))
            .on_click(move |_, _, cx| dispatch(request(), cx))
            .child(
                self.images
                    .symbol(symbol, 13.0, Weight::Regular, color, 16.0),
            )
            .test_support()
            .into_any_element()
    }

    fn commit_alias(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.editing.take() {
            let value = self.alias.read(cx).value().to_string();
            (self.dispatch)(Request::Alias(key, value), cx);
            cx.notify();
        }
    }

    fn alias_field(
        &self,
        key: &str,
        library: &Library,
        enabled: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let value = library.aliases.get(key).cloned().unwrap_or_default();
        let well = form::field_well(true).id(SharedString::from(format!("alias-{key}")));
        if self.editing.as_deref() == Some(key) {
            return well
                .child(form::alias_editor(&self.alias))
                .into_any_element();
        }
        let label = form::alias_label(&value);
        if !enabled {
            return well
                .opacity(form::metrics::DISABLED_OPACITY)
                .child(label)
                .into_any_element();
        }
        let key = key.to_owned();
        well.cursor_text()
            .on_click(cx.listener(move |view, _, window, cx| {
                view.commit_alias(cx);
                view.editing = Some(key.clone());
                view.alias.update(cx, |input, cx| {
                    input.set_value(value.clone(), window, cx);
                    input.focus(window, cx);
                });
                cx.notify();
            }))
            .child(label)
            .test_support()
            .into_any_element()
    }

    fn shortcut(
        &self,
        key: &str,
        library: &Library,
        enabled: bool,
        request: impl Fn() -> Request + 'static,
    ) -> AnyElement {
        let caps = library.shortcuts.get(key).copied().map(shortcut_caps);
        let well = form::field_well(true)
            .id(SharedString::from(format!("{key}-shortcut")))
            .child(form::recorder_label(caps.as_deref(), false));
        if !enabled {
            return well
                .opacity(form::metrics::DISABLED_OPACITY)
                .into_any_element();
        }
        let dispatch = self.dispatch.clone();
        well.cursor_pointer()
            .on_click(move |_, _, cx| dispatch(request(), cx))
            .test_support()
            .into_any_element()
    }

    fn commands(
        &mut self,
        commands: &[Command],
        library: &Library,
        on: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        form::section(
            Some("Commands"),
            commands
                .iter()
                .copied()
                .map(|command| {
                    let dispatch = self.dispatch.clone();
                    let visible = !library.hidden_commands.contains(&command);
                    Row::new(command.name())
                        .icon(self.images.row_tile(
                            command.sf_symbol(),
                            command.tint(),
                            form::metrics::LIST_ICON,
                        ))
                        .label_opacity(if visible {
                            1.0
                        } else {
                            form::metrics::DISABLED_OPACITY
                        })
                        .trailing(self.alias_field(command.id(), library, true, cx))
                        .trailing(self.shortcut(command.id(), library, true, move || {
                            Request::RecordCommand(command)
                        }))
                        .trailing(
                            form::checkbox(
                                format!("show-{}", command.id()),
                                format!("Show {} in launcher", command.name()),
                                visible,
                                move |visible, _, cx| {
                                    dispatch(Request::CommandVisibility(command, visible), cx)
                                },
                            )
                            .disabled(!on),
                        )
                        .build()
                })
                .collect(),
        )
    }

    fn rows(
        &mut self,
        library: &Library,
        needle: &str,
        on: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let items = library.settings_items(self.kind);
        let (edit_help, delete_help) = match self.kind {
            LibraryKind::Quicklinks => ("Edit Quicklink", "Delete Quicklink"),
            LibraryKind::Snippets => ("Edit Snippet", "Delete Snippet"),
        };
        let danger = cx.theme().danger;
        items
            .into_iter()
            .filter(|item| {
                fuzzy::normalized(item.name()).contains(needle)
                    || item
                        .detail()
                        .is_some_and(|detail| fuzzy::normalized(detail).contains(needle))
            })
            .map(|item| {
                let key = item.key();
                let mut row = Row::new(item.name().to_owned())
                    .icon(match item {
                        Item::Snippet(_) => self.images.row_tile(
                            "text.quote",
                            Tab::Snippets.tint(),
                            form::metrics::LIST_ICON,
                        ),
                        Item::Link(_) => item.icon(&mut self.images, form::metrics::LIST_ICON),
                    })
                    .height(form::metrics::TABLE_ROW_HEIGHT);
                if let Item::Snippet(snippet) = item {
                    let file = snippet
                        .id
                        .path()
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy();
                    let metadata = snippet
                        .draft
                        .keyword
                        .as_ref()
                        .map_or_else(|| file.to_string(), |keyword| format!("{keyword} · {file}"));
                    row = row.subtitle(metadata);
                }
                if let Item::Link(link) = item {
                    if link.draft.pinned {
                        row = row.trailing(self.images.symbol(
                            "pin.fill",
                            11.0,
                            crate::images::Weight::Regular,
                            crate::theme::text_secondary(),
                            13.0,
                        ));
                    }
                    if !link.draft.show_in_root {
                        row = row.trailing(self.images.symbol(
                            "eye.slash",
                            11.0,
                            crate::images::Weight::Regular,
                            crate::theme::text_secondary(),
                            13.0,
                        ));
                    }
                    row = row.trailing(self.alias_field(
                        &key,
                        library,
                        link.enabled && link.draft.show_in_root,
                        cx,
                    ));
                }
                let row_item = item.clone();
                row = row.trailing(self.shortcut(&key, library, item.enabled(), move || {
                    Request::Item(row_item.clone(), ItemAction::Shortcut)
                }));
                let edit = item.clone();
                let delete = item.clone();
                row = row
                    .trailing(self.mark(
                        format!("{key}-edit"),
                        "pencil",
                        theme::text_primary(),
                        format!("Edit {}", item.name()),
                        edit_help,
                        move || Request::Item(edit.clone(), ItemAction::Edit),
                    ))
                    .trailing(self.mark(
                        format!("{key}-delete"),
                        "trash",
                        danger,
                        format!("Delete {}", item.name()),
                        delete_help,
                        move || Request::Item(delete.clone(), ItemAction::Delete),
                    ));
                if matches!(item, Item::Link(_)) {
                    let item = item.clone();
                    let dispatch = self.dispatch.clone();
                    row = row.trailing(
                        form::checkbox(
                            format!("{key}-enabled"),
                            "Enabled",
                            item.enabled(),
                            move |_, _, cx| {
                                dispatch(Request::Item(item.clone(), ItemAction::Toggle), cx)
                            },
                        )
                        .disabled(!on),
                    );
                }
                row.build()
            })
            .collect()
    }
}

impl Render for TextItemsSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.library.clone();
        let library = model.read(cx);
        let mut sections = Vec::new();
        match self.kind {
            LibraryKind::Quicklinks => {
                let preferences = library.quicklinks;
                sections.push(self.feature_switches(
                    Tab::Quicklinks,
                    (
                        "quicklinks-enabled",
                        "Enable quicklinks",
                        "Open saved links and searches from the launcher.",
                        preferences.enabled,
                        Request::LinkEnabled,
                    ),
                    (
                        "quicklinks-in-launcher",
                        preferences.show_in_launcher,
                        Request::LinkRoot,
                    ),
                ));
                if let Some(error) = &library.link_error {
                    sections.push(form::section(None, vec![Row::new("Changes can't be saved: the database couldn't be opened. Its file is untouched.")
                        .subtitle(error.clone()).build()]));
                }
                let mut governed = Vec::new();
                governed.push(self.commands(
                    &[
                        Command::CreateQuicklink,
                        Command::SearchQuicklinks,
                        Command::ImportQuicklinks,
                        Command::ExportQuicklinks,
                    ],
                    library,
                    preferences.enabled,
                    cx,
                ));
                let query = self.filter.read(cx).value();
                let mut rows = vec![];
                if !library.links.is_empty() {
                    rows.push(form::filter_field(
                        "quicklinks-filter",
                        "clear-quicklinks-filter",
                        "Search quicklinks",
                        &self.filter,
                        preferences.enabled,
                        &mut self.images,
                        cx,
                    ));
                }
                let matched = self.rows(
                    library,
                    &fuzzy::normalized(query.trim()),
                    preferences.enabled,
                    cx,
                );
                if matched.is_empty() {
                    let message = if library.links.is_empty() {
                        "No quicklinks yet.".to_owned()
                    } else {
                        format!("No quicklink matches “{query}”.")
                    };
                    rows.push(Row::new(message).build());
                }
                rows.extend(matched);
                let dispatch = self.dispatch.clone();
                rows.push(form::button_row(
                    "add-quicklink",
                    "Add Quicklink",
                    preferences.enabled,
                    move |_, cx| dispatch(Request::Create(LibraryKind::Quicklinks), cx),
                ));
                governed.push(form::section(None, rows));
                sections.extend(
                    governed
                        .into_iter()
                        .map(|part| form::gated(preferences.enabled, part)),
                );
                sections.push(form::section(
                    Some("Behaviour"),
                    vec![
                        self.switch(
                            "new-window",
                            "Open in a new window",
                            "Where the app supports it.",
                            (library.new_window, preferences.enabled),
                            Request::NewWindow,
                        ),
                        self.switch(
                            "pass-selection",
                            "Pass selected text as argument",
                            "Fills the first argument when a shortcut opens the quicklink.",
                            (preferences.pass_selected_text, preferences.enabled),
                            Request::PassSelection,
                        ),
                        self.switch(
                            "confirm-delete",
                            "Confirm before deleting",
                            "From the launcher's Actions menu.",
                            (preferences.confirm_browser_delete, preferences.enabled),
                            Request::ConfirmDelete,
                        ),
                    ],
                ));
                sections.push(form::gated(
                    preferences.enabled,
                    form::section(
                        Some("Import & Export"),
                        vec![
                            Row::new("Import quicklinks")
                                .subtitle("From a JSON file; duplicates are skipped.")
                                .trailing(
                                    button(
                                        "import-quicklinks",
                                        "Import…",
                                        &self.dispatch,
                                        || Request::Import,
                                    )
                                    .disabled(!preferences.enabled),
                                )
                                .build(),
                            Row::new("Export quicklinks")
                                .subtitle("To a JSON file.")
                                .trailing(
                                    button(
                                        "export-quicklinks",
                                        "Export…",
                                        &self.dispatch,
                                        || Request::Export,
                                    )
                                    .disabled(library.links.is_empty() || !preferences.enabled),
                                )
                                .build(),
                        ],
                    ),
                ));
            }
            LibraryKind::Snippets => {
                sections.push(self.feature_switches(
                    Tab::Snippets,
                    (
                        "snippets-enabled",
                        "Enable snippets",
                        "Expand templates from the launcher or by keyword.",
                        library.snippets_enabled,
                        Request::SnippetsEnabled,
                    ),
                    (
                        "snippets-in-launcher",
                        library.snippets_in_launcher,
                        Request::SnippetsRoot,
                    ),
                ));
                let mut governed = Vec::new();
                if library.snippets_enabled && library.needs_accessibility {
                    let dispatch = self.dispatch.clone();
                    sections.push(form::grant_notice(
                        "snippet-accessibility",
                        "Keyword expansion needs Accessibility access",
                        "Launcher search still works.",
                        move |_, cx| dispatch(Request::Accessibility, cx),
                        cx,
                    ));
                }
                let action = form::popup(
                    &self.default_action,
                    "snippet-default-action",
                    "Default action",
                    form::metrics::FIELD_WIDTH * 1.5,
                    library.snippets_enabled,
                );
                governed.push(form::section(
                    None,
                    vec![
                        Row::new("Default action")
                            .subtitle("↵ does this, and Paste takes its shortcut.")
                            .trailing(action)
                            .build(),
                    ],
                ));
                governed.push(self.commands(
                    &[Command::SearchSnippets, Command::CreateSnippet],
                    library,
                    library.snippets_enabled,
                    cx,
                ));
                let on = library.snippets_enabled;
                let mut rows = self.rows(library, "", on, cx);
                if rows.is_empty() {
                    rows.push(Row::new("No snippets yet.").build());
                }
                rows.push(
                    Row::new("New Snippet")
                        .trailing(
                            button("add-snippet", "Add…", &self.dispatch, || {
                                Request::Create(LibraryKind::Snippets)
                            })
                            .disabled(!on),
                        )
                        .build(),
                );
                let mut folder = Row::new("Snippets Folder")
                    .subtitle(library.snippet_folder.display().to_string());
                if library.custom_folder {
                    folder = folder.trailing(
                        button(
                            "default-snippet-folder",
                            "Use Default",
                            &self.dispatch,
                            || Request::DefaultFolder,
                        )
                        .disabled(!on),
                    );
                }
                rows.push(
                    folder
                        .trailing(
                            button("choose-snippet-folder", "Choose…", &self.dispatch, || {
                                Request::ChooseFolder
                            })
                            .disabled(!on),
                        )
                        .trailing(
                            button(
                                "reveal-snippet-folder",
                                "Open Folder",
                                &self.dispatch,
                                || Request::RevealFolder,
                            )
                            .disabled(!on),
                        )
                        .build(),
                );
                governed.push(form::section(Some("Library"), rows));
                sections.extend(
                    governed
                        .into_iter()
                        .map(|part| form::gated(library.snippets_enabled, part)),
                );
                if let Some(error) = &library.snippet_error {
                    sections.push(form::section(
                        None,
                        vec![
                            Row::new("Couldn’t load the snippet library")
                                .subtitle(error.clone())
                                .trailing(button(
                                    "reload-snippets",
                                    "Retry",
                                    &self.dispatch,
                                    || Request::Reload,
                                ))
                                .build(),
                        ],
                    ));
                }
            }
        }
        div()
            .size_full()
            .child(form::page("text-item-settings", &self.scroll, sections))
    }
}

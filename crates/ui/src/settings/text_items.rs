// Ported from Tinycast, Tinycast/Features/Quicklinks/Settings/QuicklinksSettingsView.swift and
// Tinycast/Features/Snippets/Settings/SnippetsSettingsView.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, ScrollHandle, Subscription, Window, div, prelude::*,
};
use islandcast_core::fuzzy;
use islandcast_core::launcher::command::Command;

use crate::form::{self, Row};
use crate::images::Images;
use crate::text_items::{Dispatch, Item, ItemAction, Library, LibraryKind, Request, button};

pub struct TextItemsSettings {
    kind: LibraryKind,
    library: Entity<Library>,
    dispatch: Dispatch,
    images: Images,
    filter: Entity<InputState>,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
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
        let observed = cx.observe(&library, |_, _, cx| cx.notify());
        let typed = cx.subscribe(&filter, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            kind,
            library,
            dispatch,
            images,
            filter,
            scroll: ScrollHandle::new(),
            _subscriptions: [observed, typed],
        }
    }

    fn switch(
        &self,
        id: &'static str,
        title: &'static str,
        description: &'static str,
        enabled: bool,
        request: fn(bool) -> Request,
    ) -> AnyElement {
        let dispatch = self.dispatch.clone();
        Row::new(title)
            .subtitle(description)
            .trailing(form::switch(id, title, enabled, move |value, _, cx| {
                dispatch(request(value), cx);
            }))
            .build()
    }

    fn commands(&mut self, commands: &[(Command, fn() -> Request)]) -> AnyElement {
        form::section(
            Some("Commands"),
            commands
                .iter()
                .map(|(command, request)| {
                    let invoke = *request;
                    Row::new(command.name())
                        .icon(self.images.tile(
                            command.sf_symbol(),
                            command.tint(),
                            form::metrics::LIST_ICON,
                        ))
                        .trailing(button(command.id(), "Run", &self.dispatch, invoke))
                        .build()
                })
                .collect(),
        )
    }

    fn rows(&mut self, items: &[Item], needle: &str) -> Vec<AnyElement> {
        items
            .iter()
            .filter(|item| {
                fuzzy::normalized(item.name()).contains(needle)
                    || item
                        .detail()
                        .is_some_and(|detail| fuzzy::normalized(detail).contains(needle))
            })
            .map(|item| {
                let key = item.key();
                let mut row = Row::new(item.name().to_owned())
                    .icon(item.icon(&mut self.images, form::metrics::LIST_ICON))
                    .height(form::metrics::TABLE_ROW_HEIGHT);
                if let Some(detail) = item.detail() {
                    row = row.subtitle(detail.to_owned());
                }
                if item.pinned() {
                    row = row.trailing(form::text(
                        "Pinned",
                        form::metrics::SUBTITLE_FONT,
                        crate::theme::text_secondary(),
                    ));
                }
                if let Item::Link(link) = item {
                    if !link.draft.show_in_root {
                        row = row.trailing(form::text(
                            "Hidden from Search",
                            form::metrics::SUBTITLE_FONT,
                            crate::theme::text_secondary(),
                        ));
                    }
                    let shortcut = link.bindings.shortcut;
                    let title = shortcut.map_or_else(
                        || "Record Shortcut".into(),
                        |shortcut| {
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
                            .join("")
                        },
                    );
                    let dispatch = self.dispatch.clone();
                    let row_item = item.clone();
                    row = row.trailing(
                        Button::new(format!("{key}-shortcut"))
                            .small()
                            .ghost()
                            .label(title)
                            .on_click(move |_, _, cx| {
                                dispatch(Request::Item(row_item.clone(), ItemAction::Shortcut), cx)
                            }),
                    );
                }
                let edit = item.clone();
                let delete = item.clone();
                row = row
                    .trailing(button(
                        format!("{key}-edit"),
                        "Edit",
                        &self.dispatch,
                        move || Request::Item(edit.clone(), ItemAction::Edit),
                    ))
                    .trailing(button(
                        format!("{key}-delete"),
                        "Delete",
                        &self.dispatch,
                        move || Request::Item(delete.clone(), ItemAction::Delete),
                    ));
                if matches!(item, Item::Link(_)) {
                    let item = item.clone();
                    let dispatch = self.dispatch.clone();
                    row = row.trailing(form::switch(
                        format!("{key}-enabled"),
                        "Enabled",
                        item.enabled(),
                        move |_, _, cx| {
                            dispatch(Request::Item(item.clone(), ItemAction::Toggle), cx)
                        },
                    ));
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
                sections.push(form::section(
                    None,
                    vec![
                        self.switch(
                            "quicklinks-enabled",
                            "Enable quicklinks",
                            "Open saved links and searches from the launcher.",
                            preferences.enabled,
                            Request::LinkEnabled,
                        ),
                        self.switch(
                            "quicklinks-in-launcher",
                            "Show in launcher",
                            "List quicklinks alongside apps and commands.",
                            preferences.show_in_launcher,
                            Request::LinkRoot,
                        ),
                    ],
                ));
                if let Some(error) = &library.link_error {
                    sections.push(form::section(None, vec![Row::new("Changes can't be saved: the database couldn't be opened. Its file is untouched.")
                        .subtitle(error.clone()).build()]));
                }
                if preferences.enabled {
                    sections.push(self.commands(&[
                        (Command::CreateQuicklink, || {
                            Request::Create(LibraryKind::Quicklinks)
                        }),
                        (Command::SearchQuicklinks, || {
                            Request::Browse(LibraryKind::Quicklinks)
                        }),
                        (Command::ImportQuicklinks, || Request::Import),
                        (Command::ExportQuicklinks, || Request::Export),
                    ]));
                    let query = self.filter.read(cx).value();
                    let mut rows = vec![];
                    if !library.links.is_empty() {
                        rows.push(
                            Row::new("Search quicklinks")
                                .trailing(Input::new(&self.filter).small())
                                .build(),
                        );
                    }
                    let matched = self.rows(&library.links, &fuzzy::normalized(query.trim()));
                    if matched.is_empty() {
                        let message = if library.links.is_empty() {
                            "No quicklinks yet.".to_owned()
                        } else {
                            format!("No quicklink matches “{query}”.")
                        };
                        rows.push(Row::new(message).build());
                    }
                    rows.extend(matched);
                    rows.push(
                        Row::new("Add Quicklink")
                            .trailing(button("add-quicklink", "Add…", &self.dispatch, || {
                                Request::Create(LibraryKind::Quicklinks)
                            }))
                            .build(),
                    );
                    sections.push(form::section(None, rows));
                    sections.push(form::section(
                        Some("Behaviour"),
                        vec![
                            self.switch(
                                "new-window",
                                "Open in a new window",
                                "Where the app supports it.",
                                library.new_window,
                                Request::NewWindow,
                            ),
                            self.switch(
                                "pass-selection",
                                "Pass selected text as argument",
                                "Fills the first argument when a shortcut opens the quicklink.",
                                preferences.pass_selected_text,
                                Request::PassSelection,
                            ),
                            self.switch(
                                "confirm-delete",
                                "Confirm before deleting",
                                "From the launcher's Actions menu.",
                                preferences.confirm_browser_delete,
                                Request::ConfirmDelete,
                            ),
                        ],
                    ));
                    sections.push(form::section(
                        Some("Import & Export"),
                        vec![
                            Row::new("Import quicklinks")
                                .subtitle("From a JSON file; duplicates are skipped.")
                                .trailing(button(
                                    "import-quicklinks",
                                    "Import…",
                                    &self.dispatch,
                                    || Request::Import,
                                ))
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
                                    .disabled(library.links.is_empty()),
                                )
                                .build(),
                        ],
                    ));
                }
            }
            LibraryKind::Snippets => {
                sections.push(form::section(
                    None,
                    vec![
                        self.switch(
                            "snippets-enabled",
                            "Enable snippets",
                            "Expand templates from the launcher or by keyword.",
                            library.snippets_enabled,
                            Request::SnippetsEnabled,
                        ),
                        self.switch(
                            "snippets-in-launcher",
                            "Show in launcher",
                            "List snippets alongside apps and commands.",
                            library.snippets_in_launcher,
                            Request::SnippetsRoot,
                        ),
                    ],
                ));
                if library.snippets_enabled {
                    if library.needs_accessibility {
                        sections.push(form::section(
                            None,
                            vec![
                                Row::new("Keyword expansion needs Accessibility access")
                                    .subtitle("Launcher search still works.")
                                    .trailing(button(
                                        "snippet-accessibility",
                                        "Grant Access…",
                                        &self.dispatch,
                                        || Request::Accessibility,
                                    ))
                                    .build(),
                            ],
                        ));
                    }
                    let dispatch = self.dispatch.clone();
                    let default = if library.copy_by_default {
                        "Copy Snippet"
                    } else {
                        "Paste Snippet"
                    };
                    let action = Button::new("snippet-default-action")
                        .label(default)
                        .small()
                        .outline()
                        .dropdown_menu(move |menu, _, _| {
                            [("Paste Snippet", false), ("Copy Snippet", true)]
                                .into_iter()
                                .fold(menu, |menu, (label, copy)| {
                                    let dispatch = dispatch.clone();
                                    menu.item(PopupMenuItem::new(label).on_click(
                                        move |_, _, cx| dispatch(Request::CopyByDefault(copy), cx),
                                    ))
                                })
                        });
                    sections.push(form::section(
                        None,
                        vec![
                            Row::new("Default action")
                                .subtitle("↵ does this, and Paste takes its shortcut.")
                                .trailing(action)
                                .build(),
                        ],
                    ));
                    sections.push(self.commands(&[
                        (Command::SearchSnippets, || {
                            Request::Browse(LibraryKind::Snippets)
                        }),
                        (Command::CreateSnippet, || {
                            Request::Create(LibraryKind::Snippets)
                        }),
                    ]));
                    let mut rows = self.rows(&library.snippets, "");
                    if rows.is_empty() {
                        rows.push(Row::new("No snippets yet.").build());
                    }
                    rows.push(
                        Row::new("New Snippet")
                            .trailing(button("add-snippet", "Add…", &self.dispatch, || {
                                Request::Create(LibraryKind::Snippets)
                            }))
                            .build(),
                    );
                    let mut folder = Row::new("Snippets Folder")
                        .subtitle(library.snippet_folder.display().to_string());
                    if library.custom_folder {
                        folder = folder.trailing(button(
                            "default-snippet-folder",
                            "Use Default",
                            &self.dispatch,
                            || Request::DefaultFolder,
                        ));
                    }
                    rows.push(
                        folder
                            .trailing(button(
                                "choose-snippet-folder",
                                "Choose…",
                                &self.dispatch,
                                || Request::ChooseFolder,
                            ))
                            .trailing(button(
                                "reveal-snippet-folder",
                                "Open Folder",
                                &self.dispatch,
                                || Request::RevealFolder,
                            ))
                            .build(),
                    );
                    sections.push(form::section(Some("Library"), rows));
                }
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

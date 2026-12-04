// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/Settings/FileSearchSettingsView.swift.

use std::collections::HashSet;

use gpui_kit::base::Disableable;
use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, ScrollHandle, SharedString, Subscription, Window,
    div, prelude::*, px,
};
use islandcast_core::chord::{self, Capture, Chord};
use islandcast_core::file_search::{DEFAULT_IGNORES, DEFAULT_SCOPES, Preferences, Status};
use islandcast_core::launcher::command::Command;
use islandcast_core::launcher::palette::Effect;
use islandcast_core::settings::anchor::Anchor;

use crate::form::{self, Row, metrics};
use crate::images::Images;
use crate::launcher::Launcher;
use crate::theme::{self, font, spacing};

const COMMAND: Command = Command::SearchFiles;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderPurpose {
    Scope,
    Ignore,
}

#[derive(Clone, Debug)]
pub enum SettingsRequest {
    Preferences(Preferences),
    Privacy,
    Rebuild,
    Refresh,
    ChooseFolders(FolderPurpose),
    Record(bool),
    Shortcut(Option<Chord>),
}

#[derive(Clone, Debug, Default)]
pub struct SettingsValues {
    pub preferences: Preferences,
    pub granted: bool,
    pub status: Status,
    pub built_label: Option<String>,
    pub shortcut: Option<Chord>,
    pub shortcut_note: Option<SharedString>,
    pub missing: HashSet<String>,
    pub volume_name: Option<String>,
}

pub struct Settings {
    launcher: Entity<Launcher>,
    values: SettingsValues,
    images: Images,
    pattern: Entity<InputState>,
    alias: Entity<InputState>,
    saved_alias: String,
    recording: bool,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 4],
}

impl EventEmitter<SettingsRequest> for Settings {}

impl Settings {
    pub fn new(
        launcher: Entity<Launcher>,
        values: SettingsValues,
        images: Images,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let saved_alias = launcher
            .read(cx)
            .palette()
            .aliases
            .alias(COMMAND.id())
            .unwrap_or_default()
            .to_owned();
        let alias = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("Add Alias");
            input.set_value(saved_alias.as_str(), window, cx);
            input
        });
        let pattern =
            cx.new(|cx| InputState::new(window, cx).placeholder("node_modules, *.tmp or ~/Movies"));
        let edited = cx.subscribe_in(&alias, window, |view, _, event, window, cx| {
            if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                view.commit_alias(window, cx);
            }
        });
        let pattern_enter = cx.subscribe_in(&pattern, window, |view, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                view.add_pattern(window, cx);
            }
            cx.notify();
        });
        let launcher_changed = cx.observe_in(&launcher, window, |view, launcher, window, cx| {
            let saved = launcher
                .read(cx)
                .palette()
                .aliases
                .alias(COMMAND.id())
                .unwrap_or_default();
            if saved != view.saved_alias {
                view.saved_alias = saved.to_owned();
                view.alias.update(cx, |alias, cx| {
                    alias.set_value(view.saved_alias.as_str(), window, cx)
                });
            }
            cx.notify();
        });
        let resigned = cx.observe_window_activation(window, |view, window, cx| {
            if window.is_window_active() {
                cx.emit(SettingsRequest::Refresh);
            } else {
                view.stop_recording(cx);
            }
        });
        Self {
            launcher,
            values,
            images,
            pattern,
            alias,
            saved_alias,
            recording: false,
            scroll: ScrollHandle::new(),
            _subscriptions: [edited, pattern_enter, launcher_changed, resigned],
        }
    }

    pub fn set_values(&mut self, values: SettingsValues, cx: &mut Context<Self>) {
        self.values = values;
        cx.notify();
    }

    pub fn stop_recording(&mut self, cx: &mut Context<Self>) {
        if self.recording {
            self.recording = false;
            cx.emit(SettingsRequest::Record(false));
            cx.notify();
        }
    }

    pub fn key_pressed(&mut self, chord: Chord, cx: &mut Context<Self>) {
        if !self.recording {
            return;
        }
        match chord::capture(chord) {
            Capture::Ignore => return,
            Capture::Cancel => {}
            Capture::Clear => cx.emit(SettingsRequest::Shortcut(None)),
            Capture::Bind(chord) => cx.emit(SettingsRequest::Shortcut(Some(chord))),
        }
        self.stop_recording(cx);
    }

    fn edit(&mut self, change: impl FnOnce(&mut Preferences), cx: &mut Context<Self>) {
        let mut prefs = self.values.preferences.clone();
        change(&mut prefs);
        if prefs != self.values.preferences {
            self.values.preferences = prefs.clone();
            cx.emit(SettingsRequest::Preferences(prefs));
            cx.notify();
        }
    }

    fn commit_alias(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.values.preferences.enabled {
            return;
        }
        let value = self.alias.read(cx).value();
        if value == self.saved_alias.as_str() {
            return;
        }
        self.saved_alias = self.launcher.update(cx, |launcher, cx| {
            let aliases = &mut launcher.palette_mut().aliases;
            let before = aliases.revision();
            aliases.set_alias(&value, COMMAND.id());
            let saved = aliases.alias(COMMAND.id()).unwrap_or_default().to_owned();
            if aliases.revision() != before {
                cx.emit(Effect::Save);
                cx.notify();
            }
            saved
        });
        self.alias.update(cx, |input, cx| {
            if input.value() != self.saved_alias.as_str() {
                input.set_value(self.saved_alias.as_str(), window, cx);
            }
        });
    }

    fn add_pattern(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.values.preferences.enabled {
            return;
        }
        let pattern = self.pattern.read(cx).value();
        self.edit(|prefs| prefs.add_ignore(&pattern), cx);
        self.pattern
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    fn command(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let launcher = self.launcher.read(cx);
        let enabled = self.values.preferences.enabled;
        let visible = launcher.palette().visibility.is_item_visible(COMMAND.id());
        let chord = self.values.shortcut.map(|chord| chord.keycaps().join(""));
        let shortcut_title = if self.recording {
            "Waiting for a shortcut…".to_owned()
        } else {
            chord.unwrap_or_else(|| "Record Shortcut".into())
        };
        let toggle = self.launcher.clone();
        let checkbox = form::checkbox(
            "file-search-command-visible",
            "Show Search Files in launcher",
            visible,
            move |visible, _, cx| {
                if !enabled {
                    return;
                }
                toggle.update(cx, |launcher, cx| {
                    launcher
                        .palette_mut()
                        .visibility
                        .set_item_visible(visible, COMMAND.id());
                    cx.emit(Effect::Save);
                    cx.notify();
                });
            },
        )
        .disabled(!enabled);
        let mut row = Row::new(COMMAND.name())
            .icon(
                self.images
                    .row_tile(COMMAND.sf_symbol(), COMMAND.tint(), metrics::LIST_ICON),
            )
            .label_opacity(if enabled && visible {
                1.0
            } else {
                metrics::DISABLED_OPACITY
            })
            .trailing(
                form::field_well(!self.saved_alias.is_empty())
                    .px(px(0.))
                    .child(
                        Input::new(&self.alias)
                            .id("file-search-command-alias")
                            .aria_label("Alias")
                            .appearance(false)
                            .disabled(!enabled)
                            .size_full()
                            .px(px(spacing::SM))
                            .text_size(px(font::KEY_CAP)),
                    ),
            )
            .trailing(
                Button::new("file-search-record")
                    .ghost()
                    .compact()
                    .disabled(!enabled)
                    .label(shortcut_title)
                    .on_click(cx.listener(|view, _, _, cx| {
                        if view.recording {
                            view.stop_recording(cx);
                        } else {
                            view.recording = true;
                            cx.emit(SettingsRequest::Record(true));
                            cx.notify();
                        }
                    }))
                    .into_any_element(),
            )
            .trailing(checkbox);
        if let Some(note) = &self.values.shortcut_note {
            row = row.subtitle(note.clone());
        }
        form::section(
            Some(Anchor::FILE_SEARCH_COMMANDS.title()),
            vec![row.build()],
        )
    }

    fn scopes(&self, cx: &mut Context<Self>) -> AnyElement {
        let prefs = &self.values.preferences;
        let enabled = prefs.enabled;
        let mut rows: Vec<_> = prefs
            .scopes
            .iter()
            .map(|scope| {
                let id = SharedString::from(format!("remove-file-search-scope-{scope}"));
                let path = scope.clone();
                let label = if scope == "/" {
                    self.values.volume_name.as_deref().unwrap_or("Macintosh HD")
                } else {
                    scope
                };
                let mut row = Row::new(label.to_owned()).trailing(
                    Button::new(id)
                        .ghost()
                        .compact()
                        .label("Remove")
                        .accessibility_label(format!("Remove {scope}"))
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.edit(|prefs| prefs.scopes.retain(|scope| *scope != path), cx)
                        }))
                        .into_any_element(),
                );
                if self.values.missing.contains(scope) {
                    row = row.subtitle("Folder is missing");
                }
                row.build()
            })
            .collect();
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(spacing::SM))
                .p(px(metrics::ROW_PADDING))
                .child(
                    Button::new("file-search-add-scope")
                        .ghost()
                        .compact()
                        .label("Add…")
                        .disabled(!enabled)
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(SettingsRequest::ChooseFolders(FolderPurpose::Scope))
                        })),
                )
                .when(prefs.scopes != DEFAULT_SCOPES, |row| {
                    row.child(
                        Button::new("file-search-restore-scopes")
                            .ghost()
                            .compact()
                            .label("Restore Defaults")
                            .disabled(!enabled)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.edit(
                                    |prefs| {
                                        prefs.scopes = DEFAULT_SCOPES
                                            .iter()
                                            .map(ToString::to_string)
                                            .collect();
                                    },
                                    cx,
                                )
                            })),
                    )
                })
                .into_any_element(),
        );
        let mut rows: Vec<_> = rows
            .into_iter()
            .map(|row| form::gated(enabled, row))
            .collect();
        rows.push(
            Row::new("Include hidden files")
                .subtitle("Files and folders whose names start with a dot, like ~/.config.")
                .gated_switch(
                    enabled,
                    form::switch(
                        "file-search-hidden",
                        "Include hidden files",
                        prefs.include_hidden,
                        {
                            let view = cx.weak_entity();
                            move |value, _, cx| {
                                if enabled {
                                    view.update(cx, |view, cx| {
                                        view.edit(|prefs| prefs.include_hidden = value, cx)
                                    })
                                    .ok();
                                }
                            }
                        },
                    ),
                )
                .build(),
        );
        form::section(Some(Anchor::FILE_SEARCH_SCOPES.title()), rows)
    }

    fn ignores(&self, cx: &mut Context<Self>) -> AnyElement {
        let prefs = &self.values.preferences;
        let patterns = prefs.ignore_patterns();
        let enabled = prefs.enabled;
        let mut rows: Vec<_> = patterns
            .iter()
            .map(|pattern| {
                let id = SharedString::from(format!("remove-file-search-ignore-{pattern}"));
                let value = pattern.clone();
                Row::new(pattern.clone())
                    .trailing(
                        Button::new(id)
                            .ghost()
                            .compact()
                            .label("Remove")
                            .accessibility_label(format!("Remove {pattern}"))
                            .disabled(!enabled)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.edit(|prefs| prefs.remove_ignore(&value), cx)
                            }))
                            .into_any_element(),
                    )
                    .build()
            })
            .collect();
        let valid = !self.pattern.read(cx).value().trim().is_empty();
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(spacing::SM))
                .p(px(metrics::ROW_PADDING))
                .child(
                    Input::new(&self.pattern)
                        .id("file-search-ignore-pattern")
                        .aria_label("Ignore pattern")
                        .disabled(!enabled)
                        .flex_1()
                        .small(),
                )
                .child(
                    Button::new("file-search-add-ignore")
                        .ghost()
                        .compact()
                        .label("Add")
                        .disabled(!enabled || !valid)
                        .on_click(cx.listener(|view, _, window, cx| view.add_pattern(window, cx))),
                )
                .child(
                    Button::new("file-search-ignore-folder")
                        .ghost()
                        .compact()
                        .label("Add Folder…")
                        .disabled(!enabled)
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(SettingsRequest::ChooseFolders(FolderPurpose::Ignore))
                        })),
                )
                .when(patterns != DEFAULT_IGNORES, |row| {
                    row.child(
                        Button::new("file-search-restore-ignores")
                            .ghost()
                            .compact()
                            .label("Restore Defaults")
                            .disabled(!enabled)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.edit(
                                    |prefs| {
                                        prefs.added_ignores.clear();
                                        prefs.removed_defaults.clear();
                                    },
                                    cx,
                                )
                            })),
                    )
                })
                .into_any_element(),
        );
        form::section(Some(Anchor::FILE_SEARCH_IGNORES.title()), rows)
    }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let prefs = &self.values.preferences;
        let enabled = prefs.enabled;
        let enabled_toggle = Row::new("Enable File Search")
            .subtitle("Indexes your disk for instant results. Needs Full Disk Access.")
            .trailing(form::switch(
                "file-search-enabled",
                "Enable File Search",
                enabled,
                {
                    let weak = weak.clone();
                    move |value, _, cx| {
                        weak.update(cx, |view, cx| view.edit(|prefs| prefs.enabled = value, cx))
                            .ok();
                    }
                },
            ))
            .build();
        let show = Row::new("Show in launcher")
            .gated_switch(
                enabled,
                form::switch(
                    "file-search-in-launcher",
                    "Show in launcher",
                    prefs.show_in_launcher,
                    move |value, _, cx| {
                        if enabled {
                            weak.update(cx, |view, cx| {
                                view.edit(|prefs| prefs.show_in_launcher = value, cx)
                            })
                            .ok();
                        }
                    },
                ),
            )
            .build();
        let granted = self.values.granted;
        let access = Row::new("Full Disk Access")
            .subtitle(if granted {
                "Islandcast can index every folder."
            } else {
                "File Search can’t index without it."
            })
            .trailing(
                form::text(
                    if granted { "Granted" } else { "Required" },
                    metrics::TITLE_FONT,
                    theme::text_secondary(),
                )
                .into_any_element(),
            )
            .trailing(
                Button::new("file-search-privacy")
                    .ghost()
                    .compact()
                    .label(if granted {
                        "Open…"
                    } else {
                        "Open Privacy Settings…"
                    })
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsRequest::Privacy)))
                    .into_any_element(),
            )
            .build();
        let index_summary = match self.values.status {
            Status::Off => "Not indexed".into(),
            Status::NeedsAccess => "Waiting for Full Disk Access".into(),
            Status::Building(items) => format!("Indexing… {items} items"),
            Status::Ready { items, .. } => self.values.built_label.as_ref().map_or_else(
                || format!("{items} items"),
                |built| format!("{items} items · Built {built}"),
            ),
            Status::Failed => "The last build failed".into(),
        };
        let index = Row::new("Indexed Items")
            .subtitle(index_summary)
            .trailing(
                Button::new("file-search-rebuild")
                    .ghost()
                    .compact()
                    .label("Rebuild Index")
                    .disabled(!enabled || !self.values.status.can_rebuild())
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsRequest::Rebuild)))
                    .into_any_element(),
            )
            .build();
        let sections = vec![
            form::section(
                Some(Anchor::FILE_SEARCH.title()),
                vec![enabled_toggle, show],
            ),
            form::section(Some(Anchor::FILE_SEARCH_ACCESS.title()), vec![access]),
            form::gated(
                enabled,
                form::section(Some(Anchor::FILE_SEARCH_INDEX.title()), vec![index]),
            ),
            form::gated(enabled, self.command(cx)),
            self.scopes(cx),
            form::gated(enabled, self.ignores(cx)),
        ];
        form::page("settings-file-search", &self.scroll, sections)
    }
}

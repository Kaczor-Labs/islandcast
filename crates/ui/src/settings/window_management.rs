// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/Settings/WindowManagementSettingsView.swift @ 970bf4e4f14d59c050b678f71b70496bb18601b2
// Tinycast/Features/WindowManagement/Settings/CustomWindowSizesSection.swift @ 970bf4e4f14d59c050b678f71b70496bb18601b2

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable, Sizable, WindowExt};
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, MouseButton, ScrollHandle, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use islandcast_core::launcher::index::Kind;
use islandcast_core::launcher::palette::Effect;
use islandcast_core::settings::tab::Tab;
use islandcast_core::window_management::{
    ActionId, BuiltIn, CommandGroup, CustomSize, Settings, Shortcut, SizeDraft, SizeId,
};

use crate::form::{self, Row, metrics, text};
use crate::images::{Images, Weight};
use crate::launcher::Launcher;
use crate::theme::{self, font, spacing};
use crate::window_management::{SizeEditor, launcher_icon};

/// A change requested by the Window Management pane.
#[derive(Clone, Debug)]
pub enum Change {
    Enabled(bool),
    Gap(i32),
    WrapsDisplays(bool),
    KeepsProportions(bool),
    Recording(Option<ActionId>),
    Shortcut(ActionId, Option<Shortcut>),
    SaveSize(Option<SizeId>, SizeDraft),
    DeleteSize(SizeId),
    OpenAccessibilitySettings,
    RefreshModifierShortcuts,
}

type EditorReference = fn() -> Option<(f64, f64)>;

/// Current information from the app's window management store.
#[derive(Default)]
pub struct Values {
    settings: Settings,
    sizes: Vec<CustomSize>,
    shortcuts: Vec<(ActionId, Shortcut)>,
    registration_notes: Vec<(ActionId, SharedString)>,
    reference: Option<EditorReference>,
}

impl Values {
    pub fn new(
        settings: Settings,
        sizes: Vec<CustomSize>,
        shortcuts: Vec<(ActionId, Shortcut)>,
    ) -> Self {
        Self {
            settings,
            sizes,
            shortcuts,
            ..Self::default()
        }
    }

    pub fn with_registration_notes(mut self, notes: Vec<(ActionId, SharedString)>) -> Self {
        self.registration_notes = notes;
        self
    }

    pub fn with_reference(mut self, reference: EditorReference) -> Self {
        self.reference = Some(reference);
        self
    }
}

/// Window Management, its placement options and each command's alias, shortcut and visibility.
pub struct WindowManagement {
    launcher: Entity<Launcher>,
    values: Values,
    images: Rc<RefCell<Images>>,
    scroll: ScrollHandle,
    alias: Entity<InputState>,
    editing_alias: Option<ActionId>,
    recording: Option<ActionId>,
    conflict: Option<SharedString>,
    error: Option<SharedString>,
    editor: Option<gpui_kit::WeakEntity<SizeEditor>>,
    _subscriptions: [Subscription; 4],
}

impl EventEmitter<Change> for WindowManagement {}

impl WindowManagement {
    pub fn new(
        launcher: Entity<Launcher>,
        values: Values,
        images: Images,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let alias = cx.new(|cx| InputState::new(window, cx).placeholder("Add Alias"));
        let aliased = cx.subscribe_in(&alias, window, |view, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                view.commit_alias(cx);
                window.blur(cx);
            }
            InputEvent::Blur => view.commit_alias(cx),
            _ => {}
        });
        let changed = cx.observe(&launcher, |_, _, cx| cx.notify());
        let resigned = cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.stop_recording(cx);
            } else if view.values.shortcuts.iter().any(|(action, shortcut)| {
                matches!(shortcut, Shortcut::Modifier { .. })
                    && view
                        .values
                        .registration_notes
                        .iter()
                        .any(|(id, _)| id == action)
            }) {
                cx.emit(Change::RefreshModifierShortcuts);
            }
        });
        let page = cx.weak_entity();
        let handle = window.window_handle();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let stroke = &event.keystroke;
            if window.window_handle() == handle
                && stroke.key == "escape"
                && !stroke.modifiers.modified()
            {
                page.update(cx, |page, cx| {
                    if page.editing_alias.take().is_some() {
                        cx.stop_propagation();
                        window.blur(cx);
                        cx.notify();
                    }
                })
                .ok();
            }
        });
        Self {
            launcher,
            values,
            images: Rc::new(RefCell::new(images)),
            scroll: ScrollHandle::new(),
            alias,
            editing_alias: None,
            recording: None,
            conflict: None,
            error: None,
            editor: None,
            _subscriptions: [aliased, changed, resigned, keys],
        }
    }

    pub fn set_values(&mut self, values: Values, cx: &mut Context<Self>) {
        self.values = values;
        cx.notify();
    }

    pub fn stop_recording(&mut self, cx: &mut Context<Self>) {
        self.record(None, cx);
    }

    pub fn recording(&self) -> Option<ActionId> {
        self.recording
    }

    pub fn set_conflict(&mut self, error: SharedString, cx: &mut Context<Self>) {
        self.conflict = Some(error);
        cx.notify();
    }

    pub fn clear_conflict(&mut self, cx: &mut Context<Self>) {
        self.conflict = None;
        cx.notify();
    }

    pub fn set_error(&mut self, error: Option<SharedString>, cx: &mut Context<Self>) {
        self.error = error;
        cx.notify();
    }

    pub fn size_saved(
        &mut self,
        error: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(error) = error {
            if let Some(editor) = &self.editor {
                editor
                    .update(cx, |editor, cx| editor.set_error(error, cx))
                    .ok();
            }
        } else {
            self.editor = None;
            window.close_dialog(cx);
        }
    }

    fn record(&mut self, action: Option<ActionId>, cx: &mut Context<Self>) {
        if self.recording != action {
            self.recording = action;
            self.conflict = None;
            cx.emit(Change::Recording(action));
            cx.notify();
        }
    }

    fn edit_launcher(
        &self,
        edit: impl FnOnce(&mut islandcast_core::launcher::palette::Palette),
        cx: &mut Context<Self>,
    ) {
        self.launcher.update(cx, |launcher, cx| {
            edit(launcher.palette_mut());
            cx.emit(Effect::Save);
            cx.notify();
        });
    }

    fn commit_alias(&mut self, cx: &mut Context<Self>) {
        if let Some(action) = self.editing_alias.take() {
            let alias = self.alias.read(cx).value();
            self.edit_launcher(
                |palette| palette.aliases.set_alias(&alias, &action.to_string()),
                cx,
            );
            cx.notify();
        }
    }

    fn open_alias(&mut self, action: ActionId, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing_alias == Some(action) {
            return;
        }
        self.commit_alias(cx);
        let value = self
            .launcher
            .read(cx)
            .palette()
            .aliases
            .alias(&action.to_string())
            .unwrap_or_default()
            .to_owned();
        self.alias.update(cx, |input, cx| {
            input.set_value(value, window, cx);
            input.focus(window, cx);
        });
        self.editing_alias = Some(action);
        cx.notify();
    }

    fn alias_field(
        &mut self,
        action: ActionId,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.editing_alias == Some(action) && enabled {
            return Input::new(&self.alias)
                .small()
                .w(px(metrics::FIELD_WIDTH))
                .into_any_element();
        }
        let id = action.to_string();
        let alias = self
            .launcher
            .read(cx)
            .palette()
            .aliases
            .alias(&id)
            .map(str::to_owned);
        let group = SharedString::from(format!("alias-{id}"));
        let clear = (enabled && alias.is_some()).then(|| {
            let glyph = self.images.borrow_mut().symbol(
                "xmark.circle.fill",
                11.0,
                Weight::Regular,
                theme::text_tertiary(),
                14.0,
            );
            div()
                .id("clear-alias")
                .absolute()
                .right(px(spacing::SM))
                .invisible()
                .group_hover(group.clone(), |style| style.visible())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.edit_launcher(
                            |palette| palette.aliases.set_alias("", &action.to_string()),
                            cx,
                        );
                    }),
                )
                .child(glyph)
        });
        let well = form::field_well(alias.is_some())
            .id(group.clone())
            .group(group)
            .relative()
            .child(
                text(
                    alias.unwrap_or_else(|| "Add Alias".into()),
                    font::KEY_CAP,
                    theme::text_secondary(),
                )
                .overflow_hidden()
                .text_ellipsis(),
            )
            .children(clear);
        if enabled {
            well.cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _, window, cx| view.open_alias(action, window, cx)),
                )
                .into_any_element()
        } else {
            well.opacity(metrics::DISABLED_OPACITY).into_any_element()
        }
    }

    fn recorder(&mut self, action: ActionId, cx: &mut Context<Self>) -> AnyElement {
        let id = action.to_string();
        let group = SharedString::from(format!("recorder-{id}"));
        let current = self
            .values
            .shortcuts
            .iter()
            .find(|(owner, _)| *owner == action)
            .map(|(_, key)| *key);
        let waiting = self.recording == Some(action);
        let needs_access = matches!(current, Some(Shortcut::Modifier { .. }))
            && self
                .values
                .registration_notes
                .iter()
                .any(|(id, _)| *id == action);
        let warning = needs_access.then(|| {
            let this = cx.weak_entity();
            let symbol = self.images.borrow_mut().symbol(
                "exclamationmark.triangle.fill",
                11.0,
                Weight::Regular,
                theme::text_secondary(),
                13.0,
            );
            div()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    Button::new("modifier-accessibility")
                        .ghost()
                        .xsmall()
                        .accessibility_label("Open Accessibility settings")
                        .child(symbol)
                        .on_click(move |_, _, cx| {
                            this.update(cx, |_, cx| cx.emit(Change::OpenAccessibilitySettings))
                                .ok();
                        }),
                )
        });
        let content = match current {
            _ if waiting && (self.conflict.is_some() || current.is_none()) => text(
                self.conflict
                    .clone()
                    .unwrap_or_else(|| "Waiting for a shortcut…".into()),
                font::KEY_CAP,
                theme::text_secondary(),
            )
            .overflow_hidden()
            .text_ellipsis()
            .into_any_element(),
            Some(shortcut) => {
                let clear = self.images.borrow_mut().symbol(
                    "xmark.circle.fill",
                    11.0,
                    Weight::Regular,
                    theme::text_tertiary(),
                    14.0,
                );
                let caps = shortcut.keycaps();
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(form::recorder_key_caps(&caps))
                    .child(
                        div()
                            .id("clear-shortcut")
                            .absolute()
                            .right_0()
                            .rounded_full()
                            .bg(theme::menu_surface())
                            .invisible()
                            .group_hover(group.clone(), |style| style.visible())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.emit(Change::Shortcut(action, None));
                                }),
                            )
                            .child(clear)
                            .test_support(),
                    )
                    .into_any_element()
            }
            None => {
                text("Record Hotkey", font::KEY_CAP, theme::text_secondary()).into_any_element()
            }
        };
        form::field_well(true)
            .id(SharedString::from(format!("record-{id}")))
            .group(group)
            .cursor_pointer()
            .when(waiting, |this| this.border_color(theme::white(0.45)))
            .children(warning)
            .child(content)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    let next = (view.recording != Some(action)).then_some(action);
                    view.record(next, cx);
                }),
            )
            // A right click inside the field keeps it recording, as in the source
            // (Tinycast/Features/WindowManagement/UI/ShortcutCaptureSession.swift:109).
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .test_support()
            .into_any_element()
    }

    fn edit_size(&mut self, size: Option<CustomSize>, window: &mut Window, cx: &mut Context<Self>) {
        let reference = self.values.reference.and_then(|reference| reference());
        let action = size.as_ref().map(|size| size.id);
        let page = cx.weak_entity();
        let images = self.images.clone();
        let editor = cx.new(|cx| SizeEditor::new(size, reference, images, window, cx));
        cx.subscribe(&editor, move |_, _, draft: &SizeDraft, cx| {
            cx.emit(Change::SaveSize(action, draft.clone()));
        })
        .detach();
        self.editor = Some(editor.downgrade());
        window.open_dialog(cx, move |dialog, _, _| {
            let title = if action.is_some() {
                "Edit Custom Size"
            } else {
                "New Custom Size"
            };
            let submit = editor.downgrade();
            dialog
                .width(px(480.))
                .title(title)
                .child(editor.clone())
                .on_ok(move |_, _, cx| {
                    submit.update(cx, |editor, cx| editor.save(cx)).ok();
                    // The app closes the dialog after it has saved the draft.
                    false
                })
                .on_close({
                    let page = page.clone();
                    move |_, _, cx| {
                        page.update(cx, |page, _| page.editor = None).ok();
                    }
                })
        });
    }

    fn size_buttons(&mut self, size: CustomSize, cx: &mut Context<Self>) -> (Button, Button) {
        let edit_icon = self.images.borrow_mut().symbol(
            "pencil",
            13.0,
            Weight::Regular,
            theme::text_secondary(),
            16.0,
        );
        let delete_icon = self.images.borrow_mut().symbol(
            "trash",
            13.0,
            Weight::Regular,
            theme::destructive(),
            16.0,
        );
        let id = size.id;
        let name = size.draft.name.clone();
        let page = cx.weak_entity();
        let edit = Button::new("edit-size")
            .ghost()
            .xsmall()
            .child(edit_icon)
            .accessibility_label(format!("Edit {name}"))
            .on_click(move |_, window, cx| {
                page.update(cx, |page, cx| {
                    page.edit_size(Some(size.clone()), window, cx)
                })
                .ok();
            });
        let page = cx.weak_entity();
        let delete = Button::new("delete-size")
            .ghost()
            .xsmall()
            .child(delete_icon)
            .accessibility_label(format!("Delete {name}"))
            .on_click(move |_, window, cx| {
                let (page, name) = (page.clone(), name.clone());
                window.open_alert_dialog(cx, move |alert, _, _| {
                    let page = page.clone();
                    alert
                        .confirm()
                        .title(format!("Delete “{name}”?"))
                        .description("Its shortcut and launcher references go with it.")
                        .ok_text("Delete")
                        .ok_variant(ButtonVariant::Danger)
                        .cancel_text("Cancel")
                        .on_ok(move |_, _, cx| {
                            page.update(cx, |_, cx| cx.emit(Change::DeleteSize(id)))
                                .ok();
                            true
                        })
                });
            });
        (edit, delete)
    }

    fn command_row(
        &mut self,
        action: ActionId,
        name: &str,
        size: Option<CustomSize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = action.to_string();
        let visibility = &self.launcher.read(cx).palette().visibility;
        let shown = visibility.is_item_visible(&key);
        let alias_enabled = shown && visibility.is_kind_enabled(Kind::WindowCommand);
        let (symbol, tint) = launcher_icon(&key);
        let icon = self
            .images
            .borrow_mut()
            .row_tile(symbol, tint, metrics::LIST_ICON);
        let mut row = Row::new(name.to_owned())
            .icon(icon)
            .trailing(self.alias_field(action, alias_enabled, cx))
            .trailing(self.recorder(action, cx));
        if let Some(note) = self
            .values
            .registration_notes
            .iter()
            .find_map(|(id, note)| (*id == action).then_some(note.clone()))
        {
            row = row.subtitle(note);
        } else if let Some(size) = &size {
            row = row.subtitle(size.summary());
        }
        if let Some(size) = size {
            let on = self.values.settings.enabled;
            let (edit, delete) = self.size_buttons(size, cx);
            row = row
                .trailing(edit.disabled(!on))
                .trailing(delete.disabled(!on));
        }
        let launcher = self.launcher.downgrade();
        let checkbox = form::checkbox("show-entry", format!("Show {name} in launcher"), shown, {
            let key = key.clone();
            move |shown, _, cx| {
                launcher
                    .update(cx, |launcher, cx| {
                        launcher
                            .palette_mut()
                            .visibility
                            .set_item_visible(shown, &key);
                        cx.emit(Effect::Save);
                        cx.notify();
                    })
                    .ok();
            }
        })
        .disabled(!self.values.settings.enabled);
        div()
            .id(SharedString::from(key))
            .child(row.trailing(checkbox).build())
            .into_any_element()
    }

    fn options(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let gap = i32::from(self.values.settings.gap);
        let on = self.values.settings.enabled;
        let button = |label, id, step, disabled: bool| {
            let page = cx.weak_entity();
            Button::new(id)
                .label(label)
                .xsmall()
                .outline()
                .disabled(disabled || !on)
                .on_click(move |_, _, cx| {
                    page.update(cx, |_, cx| cx.emit(Change::Gap(gap + step)))
                        .ok();
                })
        };
        let stepper = div()
            .flex()
            .items_center()
            .gap(px(spacing::SM))
            .child(text(
                format!("{gap} pt"),
                metrics::TITLE_FONT,
                theme::text_secondary(),
            ))
            .child(button("−", "decrease-window-gap", -2, gap <= 0))
            .child(button("+", "increase-window-gap", 2, gap >= 64));
        form::section(
            Some("Options"),
            vec![
                form::gated(
                    on,
                    Row::new("Gap between windows")
                        .subtitle("Between tiled windows and screen edges.")
                        .trailing(stepper)
                        .build(),
                ),
                Row::new("Wrap around displays")
                    .subtitle("Moving past the last display returns to the first.")
                    .gated_switch(
                        on,
                        form::switch(
                            "wrap-window-displays",
                            "Wrap around displays",
                            self.values.settings.wraps_displays,
                            {
                                let page = cx.weak_entity();
                                move |enabled, _, cx| {
                                    page.update(cx, |_, cx| {
                                        cx.emit(Change::WrapsDisplays(enabled))
                                    })
                                    .ok();
                                }
                            },
                        ),
                    )
                    .build(),
                Row::new("Keep aspect ratio")
                    .subtitle("Off keeps a window's size when it moves to another display.")
                    .gated_switch(
                        on,
                        form::switch(
                            "keep-window-proportions",
                            "Keep aspect ratio",
                            self.values.settings.keeps_proportions,
                            {
                                let page = cx.weak_entity();
                                move |enabled, _, cx| {
                                    page.update(cx, |_, cx| {
                                        cx.emit(Change::KeepsProportions(enabled))
                                    })
                                    .ok();
                                }
                            },
                        ),
                    )
                    .build(),
            ],
        )
    }
}

impl Render for WindowManagement {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.values.settings.enabled;
        let shown = self
            .launcher
            .read(cx)
            .palette()
            .visibility
            .is_kind_enabled(Kind::WindowCommand);
        let page = cx.weak_entity();
        let enable = Row::new("Enable window management")
            .feature()
            .subtitle("Moves the last window you used. Needs Accessibility.")
            .icon(self.images.borrow_mut().tile(
                Tab::WindowManagement.system_image(),
                Tab::WindowManagement.tint(),
                metrics::FEATURE_ICON,
            ))
            .trailing(form::switch(
                "enable-window-management",
                "Enable window management",
                enabled,
                move |enabled, _, cx| {
                    page.update(cx, |_, cx| cx.emit(Change::Enabled(enabled)))
                        .ok();
                },
            ));
        let launcher = self.launcher.downgrade();
        let show = Row::new("Show in launcher").gated_switch(
            enabled,
            form::switch(
                "show-window-management",
                "Show in launcher",
                shown,
                move |shown, _, cx| {
                    launcher
                        .update(cx, |launcher, cx| {
                            launcher
                                .palette_mut()
                                .visibility
                                .set_kind_enabled(shown, Kind::WindowCommand);
                            cx.emit(Effect::Save);
                            cx.notify();
                        })
                        .ok();
                },
            ),
        );
        let mut rows = vec![enable.build(), show.build()];
        if let Some(error) = self.error.clone() {
            rows.push(Row::new(error).build());
        }
        let mut sections = vec![form::section(None, rows), self.options(cx)];
        let mut governed = Vec::new();
        let mut rows = Vec::new();
        for size in self.values.sizes.clone() {
            let name = size.draft.name.clone();
            rows.push(self.command_row(ActionId::Custom(size.id), &name, Some(size), cx));
        }
        let page = cx.weak_entity();
        rows.push(form::button_row(
            "new-custom-size",
            "New Custom Size",
            enabled,
            move |window, cx| {
                page.update(cx, |page, cx| page.edit_size(None, window, cx))
                    .ok();
            },
        ));
        governed.push(form::section(Some("Custom Sizes"), rows));
        for group in CommandGroup::ALL {
            let rows = BuiltIn::ALL
                .into_iter()
                .filter(|command| command.group() == group)
                .map(|command| {
                    self.command_row(ActionId::BuiltIn(command), command.title(), None, cx)
                })
                .collect();
            governed.push(form::section(Some(group.title()), rows));
        }
        sections.extend(governed.into_iter().map(|part| form::gated(enabled, part)));
        div()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|page, _, _, cx| page.stop_recording(cx)),
            )
            // The source ends recording on a right click too.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|page, _, _, cx| page.stop_recording(cx)),
            )
            .child(form::page(
                "settings-window-management",
                &self.scroll,
                sections,
            ))
    }
}

#[cfg(test)]
mod tests;

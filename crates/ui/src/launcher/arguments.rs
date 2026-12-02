// Ported from Tinycast v0.17.0, Tinycast/Features/Quicklinks/UI/QuicklinkArgumentsAccessory.swift,
// AGPL-3.0-or-later.

use std::collections::BTreeMap;

use gpui_kit::component::IconName;
use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, Keystroke, Window, div, prelude::*, px,
};
use islandcast_core::launcher::palette::{Effect, Environment, Palette};
use islandcast_core::text_items::launcher::ItemAction;
use islandcast_core::text_items::placeholders::{Argument, Arguments};

use super::{Input, InputState, Launcher, Weight, font, size, spacing, theme};

struct Field {
    argument: Argument,
    input: Entity<InputState>,
}

struct Strip {
    symbol: String,
    fields: Vec<Field>,
}

#[derive(Default)]
pub(super) struct RootArguments {
    selected: Option<String>,
    had_query: bool,
    drafts: BTreeMap<String, Strip>,
}

impl Launcher {
    pub(super) fn sync_root_arguments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_query = !self.palette.query().is_empty();
        if self.palette.is_compact() || (!has_query && self.root_arguments.had_query) {
            self.root_arguments.drafts.clear();
        }
        self.root_arguments.had_query = has_query;
        let environment = Environment {
            now: (self.clock)(),
            running: &self.running,
            version: &self.version,
        };
        let entry = if self.palette.is_compact() {
            None
        } else {
            self.palette
                .selected_entry(environment)
                .filter(|entry| !entry.arguments.is_empty())
        };
        self.root_arguments.selected = entry.map(|entry| entry.id.clone());
        if let Some(entry) = entry {
            let drafts = &mut self.root_arguments.drafts;
            if drafts.get(&entry.id).is_some_and(|strip| {
                strip.symbol != entry.symbol.as_deref().unwrap_or("link")
                    || !strip
                        .fields
                        .iter()
                        .map(|field| &field.argument)
                        .eq(&entry.arguments)
            }) {
                drafts.remove(&entry.id);
            }
            drafts.entry(entry.id.clone()).or_insert_with(|| Strip {
                symbol: entry.symbol.as_deref().unwrap_or("link").to_owned(),
                fields: entry
                    .arguments
                    .iter()
                    .map(|argument| Field {
                        argument: argument.clone(),
                        input: cx.new(|cx| {
                            InputState::new(window, cx).placeholder(argument.name.clone())
                        }),
                    })
                    .collect(),
            });
        }
    }

    /// Gets the values for the same quicklink that dispatched the action.
    pub fn quicklink_arguments(&self, id: &str, cx: &App) -> Arguments {
        self.root_arguments
            .drafts
            .get(id)
            .into_iter()
            .flat_map(|strip| &strip.fields)
            .filter_map(|field| {
                let value = field.input.read(cx).value();
                (!value.trim().is_empty() && field.allows_choice(&value))
                    .then(|| (field.argument.name.clone(), value.to_string()))
            })
            .collect()
    }

    pub(super) fn invalid_choice_for_open(
        &self,
        effects: &[Effect],
        cx: &App,
    ) -> Option<Entity<InputState>> {
        effects.iter().find_map(|effect| {
            let Effect::TextItem(id, ItemAction::Open | ItemAction::DefaultHandler) = effect else {
                return None;
            };
            let strip = self.root_arguments.drafts.get(id)?;
            strip.fields.iter().find_map(|field| {
                let value = field.input.read(cx).value();
                (!value.trim().is_empty() && !field.allows_choice(&value))
                    .then(|| field.input.clone())
            })
        })
    }

    pub(super) fn argument_strip(&mut self) -> Option<AnyElement> {
        let strip = self.root_arguments.active()?;
        let glyph = self.images.symbol(
            &strip.symbol,
            font::MENU_SYMBOL,
            Weight::Medium,
            theme::text_secondary(),
            size::MENU_ICON,
        );
        Some(
            div()
                .flex()
                .min_w_0()
                .overflow_hidden()
                .items_center()
                .gap(px(spacing::SM))
                .child(glyph)
                .children(strip.fields.iter().map(Field::render))
                .into_any_element(),
        )
    }

    /// Return and the footer's primary button: an unfilled required field blocks the launch
    /// and takes the caret instead (Tinycast/Palette/RootPaletteView.swift:1052-1057,1591-1601).
    pub(super) fn activate_or_focus_missing(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let missing = self.root_arguments.active().and_then(|strip| {
            strip
                .fields
                .iter()
                .find(|field| {
                    let value = field.input.read(cx).value();
                    if value.trim().is_empty() {
                        field.argument.required
                    } else {
                        !field.allows_choice(&value)
                    }
                })
                .map(|field| field.input.clone())
        });
        match missing {
            Some(input) => input.update(cx, |input, cx| input.focus(window, cx)),
            None => self.act(window, cx, Palette::activate_selection),
        }
    }

    pub(super) fn root_argument_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let strip = self.root_arguments.active()?;
        let focused = strip
            .fields
            .iter()
            .position(|field| field.input.read(cx).focus_handle(cx).is_focused(window));
        let editing = focused.map_or(&self.input, |index| &strip.fields[index].input);
        if editing.read(cx).is_composing() {
            return Some(false);
        }
        if focused.is_some() && matches!(key.key.as_str(), "left" | "right" | "up" | "down") {
            return Some(false);
        }
        let field = match key.key.as_str() {
            "escape" if focused.is_some() => &self.input,
            "tab" => {
                let next = match (focused, key.modifiers.shift) {
                    (None, false) => Some(0),
                    (None, true) => strip.fields.len().checked_sub(1),
                    (Some(index), false) => Some(index + 1),
                    (Some(index), true) => index.checked_sub(1),
                };
                next.and_then(|index| strip.fields.get(index))
                    .map_or(&self.input, |field| &field.input)
            }
            "enter" if key.modifiers == Default::default() => {
                self.activate_or_focus_missing(window, cx);
                return Some(true);
            }
            _ => return None,
        };
        field.update(cx, |input, cx| input.focus(window, cx));
        Some(true)
    }
}

impl Field {
    fn allows_choice(&self, value: &str) -> bool {
        self.argument.options.is_empty()
            || self.argument.options.iter().any(|option| option == value)
    }

    fn render(&self) -> impl IntoElement {
        div()
            .flex()
            .flex_none()
            .items_center()
            .child(
                Input::new(&self.input)
                    .small()
                    .w(px(106.0))
                    .aria_label(self.argument.name.clone()),
            )
            .when(!self.argument.options.is_empty(), |field| {
                let input = self.input.clone();
                let options = self.argument.options.clone();
                field.child(
                    Button::new(format!("quicklink-options-{}", self.argument.name))
                        .xsmall()
                        .ghost()
                        .icon(IconName::ChevronDown)
                        .accessibility_label(format!("Options for {}", self.argument.name))
                        .dropdown_menu(move |menu, _, _| {
                            options.iter().fold(menu, |menu, option| {
                                let (input, value) = (input.clone(), option.clone());
                                menu.item(PopupMenuItem::new(option.clone()).on_click(
                                    move |_, window, cx| {
                                        input.update(cx, |input, cx| {
                                            input.set_value(value.clone(), window, cx);
                                            input.focus(window, cx);
                                        });
                                    },
                                ))
                            })
                        }),
                )
            })
    }
}

impl RootArguments {
    fn active(&self) -> Option<&Strip> {
        self.drafts.get(self.selected.as_deref()?)
    }
}

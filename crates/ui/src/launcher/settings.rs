// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Settings/ApplicationsSettingsView.swift, LauncherItemsSection.swift
// and LauncherItemsTable.swift, Tinycast/Features/SystemActions/Settings/
// SystemActionsSettingsView.swift, and `AliasField` and `SettingsFilterField` of
// Tinycast/DesignSystem/SettingsComponents.swift. AGPL-3.0-or-later.
//
// Changed in the port: the source hosts each row in an AppKit table that reuses a screenful of
// cells; here only the rows in view are built. Each source row has a text field of its own; here
// one field moves to the row being edited. A category switched off shows no list at all. Search
// scopes and per-item shortcuts are not ported.

//! The Settings pages that list what the launcher finds: Applications and System Actions.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    AnyElement, AnyWindowHandle, Context, Entity, KeystrokeEvent, MouseButton, ScrollHandle,
    SharedString, Subscription, Window, div, point, prelude::*, px,
};
use islandcast_core::IconTint;
use islandcast_core::launcher::index::{Entry, Kind};
use islandcast_core::launcher::palette::Effect;

use super::{Launcher, icon};
use crate::form::{self, Row, metrics, text};
use crate::images::{Images, Weight};
use crate::theme::{self, font, spacing};

#[cfg(test)]
mod tests;

/// Rows built beyond each edge of what is in view, so a fast scroll does not show a gap.
const OVERSCAN_ROWS: usize = 8;
/// The height the page is taken to have before it was laid out once.
const UNMEASURED_VIEWPORT: f32 = 700.0;
/// Where the first table row starts in the page: the switch's section, the list's header and
/// the filter row above it. Overscan covers what this is off by.
const TABLE_TOP: f32 = 170.0;

/// What one of the pages is called and asks for.
struct Wording {
    page: &'static str,
    switch_id: &'static str,
    switch: &'static str,
    symbol: &'static str,
    tint: IconTint,
    header: &'static str,
    prompt: &'static str,
}

fn wording(kind: Kind) -> Wording {
    match kind {
        Kind::SystemAction => Wording {
            page: "settings-system-actions",
            switch_id: "enable-system-actions",
            switch: "Enable System Actions",
            symbol: "bolt.fill",
            tint: IconTint::Orange,
            header: "System Actions",
            prompt: "Search system actions…",
        },
        Kind::Application | Kind::Command => Wording {
            page: "settings-applications",
            switch_id: "enable-applications",
            switch: "Enable Applications",
            symbol: "square.grid.2x2.fill",
            tint: IconTint::Cyan,
            header: "Applications",
            prompt: "Search applications…",
        },
        Kind::SystemSettings => Wording {
            page: "settings-system-settings",
            switch_id: "enable-system-settings",
            switch: "Enable System Settings",
            symbol: "gearshape.fill",
            tint: IconTint::Gray,
            header: "System Settings",
            prompt: "Search System Settings…",
        },
    }
}

/// One category's page: its switch, and its items with an alias and a checkbox each.
pub struct Items {
    launcher: Entity<Launcher>,
    kind: Kind,
    filter: Entity<InputState>,
    alias: Entity<InputState>,
    /// The preference key of the item whose alias is being edited.
    editing: Option<String>,
    scroll: ScrollHandle,
    images: Images,
    window: AnyWindowHandle,
    _subscriptions: [Subscription; 4],
}

impl Items {
    pub fn new(
        launcher: Entity<Launcher>,
        kind: Kind,
        images: Images,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(wording(kind).prompt));
        let alias = cx.new(|cx| InputState::new(window, cx).placeholder("Add Alias"));
        let filtered = cx.subscribe(&filter, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let aliased = cx.subscribe_in(&alias, window, |view, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                view.commit(cx);
                window.blur(cx);
            }
            // The one other commit path: the keyboard landing anywhere else.
            InputEvent::Blur => view.commit(cx),
            InputEvent::Change => cx.notify(),
            InputEvent::Focus => {}
        });
        let this = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            this.update(cx, |view, cx| view.keystroke(event, window, cx))
                .ok();
        });
        // The launcher's menus hide items and switch categories too.
        let changed = cx.observe(&launcher, |_, _, cx| cx.notify());
        Self {
            launcher,
            kind,
            filter,
            alias,
            editing: None,
            scroll: ScrollHandle::new(),
            images,
            window: window.window_handle(),
            _subscriptions: [filtered, aliased, keys, changed],
        }
    }

    /// The items the page lists now, as indices into the index's entries.
    fn items(&self, cx: &Context<Self>) -> Vec<usize> {
        let query = self.filter.read(cx).value();
        self.launcher.read(cx).settings_items(self.kind, &query)
    }

    fn stored_alias(&self, key: &str, cx: &Context<Self>) -> String {
        let launcher = self.launcher.read(cx);
        launcher
            .palette()
            .aliases
            .alias(key)
            .unwrap_or_default()
            .to_owned()
    }

    fn set_alias(&mut self, alias: &str, key: &str, cx: &mut Context<Self>) {
        self.launcher.update(cx, |launcher, cx| {
            let aliases = &mut launcher.palette_mut().aliases;
            let before = aliases.revision();
            aliases.set_alias(alias, key);
            if aliases.revision() != before {
                cx.emit(Effect::Save);
                cx.notify();
            }
        });
    }

    /// Stores the draft as the edited item's alias; a blank draft removes the alias.
    fn commit(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.editing.take() else {
            return;
        };
        let draft = self.alias.read(cx).value();
        self.set_alias(&draft, &key, cx);
        cx.notify();
    }

    /// Moves the field to this item, storing what the item it leaves was given.
    fn edit(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.as_deref() == Some(key.as_str()) {
            return;
        }
        self.commit(cx);
        let alias = self.stored_alias(&key, cx);
        self.alias.update(cx, |input, cx| {
            input.set_value(alias, window, cx);
            input.focus(window, cx);
        });
        self.editing = Some(key);
        cx.notify();
    }

    fn clear(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.as_deref() == Some(key) {
            self.alias
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.set_alias("", key, cx);
        cx.notify();
    }

    fn keystroke(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        if window.window_handle() != self.window {
            return;
        }
        let Some(editing) = self.editing.clone() else {
            return;
        };
        let stroke = &event.keystroke;
        let modifiers = stroke.modifiers;
        if modifiers.platform || modifiers.alt || modifiers.control {
            return;
        }
        match stroke.key.as_str() {
            // Escape puts the stored alias back.
            "escape" if !modifiers.shift => {
                cx.stop_propagation();
                self.editing = None;
                window.blur(cx);
                cx.notify();
            }
            // Tab goes on to the alias of the item below.
            "tab" if !modifiers.shift => {
                let items = self.items(cx);
                let launcher = self.launcher.read(cx);
                let entries = launcher.palette().index.entries();
                let below = items
                    .iter()
                    .position(|&item| entries[item].preference_key() == editing)
                    .and_then(|row| Some((row + 1, items.get(row + 1)?)))
                    .map(|(row, &item)| (row, entries[item].preference_key().to_owned()));
                if let Some((row, key)) = below {
                    cx.stop_propagation();
                    self.reveal(row);
                    self.edit(key, window, cx);
                }
            }
            _ => {}
        }
    }

    /// Scrolls just far enough for the table's row to be in view.
    fn reveal(&self, row: usize) {
        if self.kind != Kind::Application {
            return;
        }
        let viewport = f32::from(self.scroll.bounds().size.height);
        if viewport <= 0.0 {
            return;
        }
        let top = TABLE_TOP + row as f32 * metrics::TABLE_ROW_HEIGHT;
        let bottom = top + metrics::TABLE_ROW_HEIGHT + metrics::PAGE_PADDING;
        let offset = self.scroll.offset();
        let scrolled = -f32::from(offset.y);
        if bottom > scrolled + viewport {
            self.scroll
                .set_offset(point(offset.x, px(viewport - bottom)));
        } else if top - TABLE_TOP < scrolled && top < scrolled {
            self.scroll.set_offset(point(offset.x, px(-top)));
        }
    }

    fn clear_button(
        &mut self,
        id: SharedString,
        key: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let glyph = self.images.symbol(
            "xmark.circle.fill",
            11.0,
            Weight::Regular,
            theme::text_tertiary(),
            14.0,
        );
        div()
            .id(id)
            .flex_none()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    view.clear(&key, window, cx);
                }),
            )
            .child(glyph)
            .test_support()
            .into_any_element()
    }

    fn alias_field(&mut self, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let key = entry.preference_key().to_owned();
        let editing = self.editing.as_deref() == Some(key.as_str());
        let alias = if editing {
            self.alias.read(cx).value().to_string()
        } else {
            self.stored_alias(&key, cx)
        };
        let well = form::field_well(true)
            .id(SharedString::from(format!("alias-{key}")))
            .gap(px(spacing::XS));
        let well = if editing {
            well
                // The page takes a click outside a field as leaving it; this one is inside.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // A click anywhere else stores the alias, whatever that click lands on.
                .on_mouse_down_out(cx.listener(|view, _, window, cx| {
                    view.commit(cx);
                    window.blur(cx);
                }))
                .child(
                    Input::new(&self.alias)
                        .id("alias-editor")
                        .aria_label(format!("Alias for {}", entry.name))
                        .appearance(false)
                        .flex_1()
                        .h(px(metrics::FIELD_HEIGHT - 2.0))
                        .px(px(0.0))
                        .text_size(px(font::KEY_CAP)),
                )
        } else {
            let edited = key.clone();
            let label = if alias.is_empty() {
                text("Add Alias", font::KEY_CAP, theme::text_secondary())
            } else {
                text(alias.clone(), font::KEY_CAP, theme::text_primary())
            };
            well.cursor_text()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _, window, cx| {
                        cx.stop_propagation();
                        view.edit(edited.clone(), window, cx);
                    }),
                )
                .child(label.flex_1().min_w_0().overflow_hidden().text_ellipsis())
        };
        let clear = (!alias.is_empty())
            .then(|| self.clear_button(format!("clear-alias-{key}").into(), key, cx));
        well.children(clear).test_support().into_any_element()
    }

    fn row(&mut self, entry: &Entry, is_visible: bool, cx: &mut Context<Self>) -> Row {
        let key = entry.preference_key().to_owned();
        let launcher = self.launcher.downgrade();
        let checkbox = form::checkbox(
            SharedString::from(format!("show-{key}")),
            format!("Show {} in launcher", entry.name),
            is_visible,
            move |visible, _, cx| {
                launcher
                    .update(cx, |launcher, cx| {
                        let visibility = &mut launcher.palette_mut().visibility;
                        visibility.set_item_visible(visible, &key);
                        cx.emit(Effect::Save);
                        cx.notify();
                    })
                    .ok();
            },
        );
        Row::new(entry.name.clone())
            .label_opacity(if is_visible {
                1.0
            } else {
                metrics::DISABLED_OPACITY
            })
            .icon(icon(&mut self.images, entry, metrics::LIST_ICON))
            .trailing(self.alias_field(entry, cx))
            .trailing(checkbox)
    }

    /// The rows in view, each at its place in a block as tall as the whole table.
    fn table(
        &mut self,
        rows: Vec<(Entry, bool)>,
        first: usize,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let built = rows
            .into_iter()
            .enumerate()
            .map(|(offset, (entry, is_visible))| {
                let row = first + offset;
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(row as f32 * metrics::TABLE_ROW_HEIGHT))
                    .h(px(metrics::TABLE_ROW_HEIGHT))
                    .when(row > 0, |this| {
                        this.child(
                            div()
                                .absolute()
                                .top_0()
                                .left(px(metrics::ROW_PADDING))
                                .right(px(metrics::ROW_PADDING))
                                .h(px(theme::size::HAIRLINE))
                                .bg(theme::separator()),
                        )
                    })
                    .child(
                        self.row(&entry, is_visible, cx)
                            .height(metrics::TABLE_ROW_HEIGHT)
                            .build(),
                    )
            });
        div()
            .relative()
            .h(px(count as f32 * metrics::TABLE_ROW_HEIGHT))
            .children(built.collect::<Vec<_>>())
            .into_any_element()
    }

    fn filter_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let glass = self.images.symbol(
            "magnifyingglass",
            12.0,
            Weight::Regular,
            theme::text_secondary(),
            16.0,
        );
        let has_query = !self.filter.read(cx).value().is_empty();
        let filter = self.filter.clone();
        let clear = has_query.then(|| {
            let glyph = self.images.symbol(
                "xmark.circle.fill",
                12.0,
                Weight::Regular,
                theme::text_tertiary(),
                16.0,
            );
            div()
                .id("clear-filter")
                .flex_none()
                .on_click(move |_, window, cx| {
                    filter.update(cx, |input, cx| {
                        input.set_value("", window, cx);
                        cx.emit(InputEvent::Change);
                    });
                })
                .child(glyph)
                .test_support()
        });
        div()
            .flex()
            .items_center()
            .gap(px(spacing::SM))
            .min_h(px(metrics::ROW_MIN_HEIGHT))
            .px(px(metrics::ROW_PADDING))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(glass)
            .child(
                Input::new(&self.filter)
                    .id("items-filter")
                    .aria_label(wording(self.kind).prompt)
                    .appearance(false)
                    .flex_1()
                    .h(px(metrics::FIELD_HEIGHT))
                    .px(px(0.0))
                    .text_size(px(metrics::TITLE_FONT)),
            )
            .children(clear)
            .into_any_element()
    }

    fn list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let items = self.items(cx);
        let count = items.len();
        // Only an application list is long enough to need its rows built as they come in view.
        let (first, shown) = if self.kind == Kind::Application {
            let viewport = match f32::from(self.scroll.bounds().size.height) {
                height if height > 0.0 => height,
                _ => UNMEASURED_VIEWPORT,
            };
            let scrolled = (-f32::from(self.scroll.offset().y) - TABLE_TOP).max(0.0);
            let first = (scrolled / metrics::TABLE_ROW_HEIGHT) as usize;
            let in_view = (viewport / metrics::TABLE_ROW_HEIGHT).ceil() as usize + 1;
            let first = first.saturating_sub(OVERSCAN_ROWS).min(count);
            (first, (in_view + 2 * OVERSCAN_ROWS).min(count - first))
        } else {
            (0, count)
        };
        let rows: Vec<(Entry, bool)> = {
            let launcher = self.launcher.read(cx);
            let palette = launcher.palette();
            let entries = palette.index.entries();
            items[first..first + shown]
                .iter()
                .map(|&item| {
                    let entry = entries[item].clone();
                    let is_visible = palette.visibility.is_item_visible(entry.preference_key());
                    (entry, is_visible)
                })
                .collect()
        };
        let filter = self.filter_row(cx);
        let body = if count == 0 {
            let query = self.filter.read(cx).value();
            let message: SharedString = if query.is_empty() {
                "Nothing here yet.".into()
            } else {
                format!("No matches for “{query}”.").into()
            };
            vec![
                filter,
                div()
                    .flex()
                    .justify_center()
                    .py(px(spacing::XL))
                    .child(text(message, metrics::TITLE_FONT, theme::text_secondary()))
                    .into_any_element(),
            ]
        } else if self.kind == Kind::Application {
            vec![filter, self.table(rows, first, count, cx)]
        } else {
            let mut body = vec![filter];
            for (entry, is_visible) in rows {
                body.push(self.row(&entry, is_visible, cx).build());
            }
            body
        };
        form::section(Some(wording(self.kind).header), body)
    }
}

impl Render for Items {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wording = wording(self.kind);
        let kind = self.kind;
        let is_enabled = self
            .launcher
            .read(cx)
            .palette()
            .visibility
            .is_kind_enabled(kind);
        let launcher = self.launcher.downgrade();
        let switch = Row::new(wording.switch)
            .subtitle("Disables the feature and its associated shortcuts.")
            .feature()
            .icon(
                self.images
                    .tile(wording.symbol, wording.tint, metrics::FEATURE_ICON),
            )
            .trailing(form::switch(
                wording.switch_id,
                wording.switch,
                is_enabled,
                move |enabled, _, cx| {
                    launcher
                        .update(cx, |launcher, cx| {
                            let visibility = &mut launcher.palette_mut().visibility;
                            visibility.set_kind_enabled(enabled, kind);
                            cx.emit(Effect::Save);
                            cx.notify();
                        })
                        .ok();
                },
            ));
        let mut sections = vec![form::section(None, vec![switch.build()])];
        if is_enabled {
            sections.push(self.list(cx));
        }
        div()
            .size_full()
            // A click outside a field takes the keyboard out of it, which stores an alias.
            .on_mouse_down(MouseButton::Left, |_, window, cx| window.blur(cx))
            .child(form::page(wording.page, &self.scroll, sections))
    }
}

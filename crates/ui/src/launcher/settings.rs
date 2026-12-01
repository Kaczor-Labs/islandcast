// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Settings/ApplicationsSettingsView.swift, SearchScopesSection.swift,
// LauncherItemsSection.swift and LauncherItemsTable.swift, Tinycast/Features/SystemActions/
// Settings/SystemActionsSettingsView.swift, `AliasField`, `SettingsScopeRow` and
// `SettingsFilterField` of Tinycast/DesignSystem/SettingsComponents.swift, and, for an
// application's hot key,
// Tinycast/Features/HotKeys/UI/ShortcutRecorder.swift and the commit rules of
// Tinycast/Features/HotKeys/Service/ShortcutCaptureSession.swift. AGPL-3.0-or-later.
//
// Changed in the port: the source hosts each row in an AppKit table that reuses a screenful of
// cells; here only the rows in view are built. Each source row has a text field of its own; here
// one field moves to the row being edited. A category switched off shows no list at all. The
// panel that adds a search scope is the app's to open, so the page asks for it. The source says what a recorder is waiting for, and who holds a chord
// it refused, in a callout beside the field; here the field's own edge and text do. A hot key
// is a chord: the source's modifier-only hot keys and its Copy Deeplink menu are not ported.

//! The Settings pages that list what the launcher finds: Applications and System Actions.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use gpui_kit::base::Disableable;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Sizable};
use gpui_kit::{
    AnyElement, AnyWindowHandle, Context, Entity, EventEmitter, KeystrokeEvent, MouseButton,
    ScrollHandle, SharedString, Subscription, Task, Window, div, point, prelude::*, px,
};
use islandcast_core::IconTint;
use islandcast_core::chord::{self, Capture, Chord};
use islandcast_core::launcher::app_hotkeys::AppHotkeys;
use islandcast_core::launcher::index::{Entry, Kind};
use islandcast_core::launcher::palette::Effect;
use islandcast_core::launcher::search_scopes;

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
/// What the Search Scopes section takes above the table besides its rows: the space before it,
/// its header and its row of buttons. Near enough, as `TABLE_TOP` is.
const SCOPES_CHROME: f32 = 104.0;
const SCOPE_ROW_HEIGHT: f32 = metrics::TABLE_ROW_HEIGHT + 1.0;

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
        Kind::Application
        | Kind::Command
        | Kind::WindowCommand
        | Kind::Quicklink
        | Kind::Snippet => Wording {
            page: "settings-applications",
            switch_id: "enable-applications",
            switch: "Enable Applications",
            symbol: "square.grid.2x2.fill",
            tint: IconTint::Cyan,
            header: "Applications",
            prompt: "Search applications…",
        },
    }
}

/// How long a refused chord's owner stays in the recorder before it waits again.
const CONFLICT_DWELL: Duration = Duration::from_millis(1500);

/// What the recorder of an application's hot key asks the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotkeyChange {
    /// A recorder started or stopped waiting. Every hot key is paused while one waits, so the
    /// chord in force reaches the recorder instead of running.
    Recording(bool),
    /// Give the application this chord, or take its hot key away. The app answers a chord with
    /// [`Items::stop_recording`] once it is stored, or with [`Items::refuse`].
    Set {
        bundle_id: String,
        chord: Option<Chord>,
    },
}

/// What the Search Scopes section asks the app to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopesChange {
    /// Ask for folders and applications to add, and hand them to [`Items::add_scopes`].
    Add,
    /// The list changed: read the applications again.
    Changed,
}

/// The home folder a scope's `~` stands for.
fn home() -> Option<String> {
    std::env::var("HOME").ok().filter(|home| !home.is_empty())
}

/// One category's page: its switch, and its items with an alias and a checkbox each. An
/// application also has the recorder of its hot key.
pub struct Items {
    launcher: Entity<Launcher>,
    kind: Kind,
    filter: Entity<InputState>,
    alias: Entity<InputState>,
    /// The preference key of the item whose alias is being edited.
    editing: Option<String>,
    /// The bundle identifier of the application whose hot key is being recorded.
    recording: Option<String>,
    /// Who holds the chord the recorder just refused, and the wait that takes the note away.
    conflict: Option<(SharedString, Task<()>)>,
    /// The search scopes that were last looked for on disk, and the ones that were not there.
    /// Refreshed when the list changes or Settings regains focus.
    missing_scopes: Option<(Vec<String>, HashSet<String>)>,
    scroll: ScrollHandle,
    images: Images,
    window: AnyWindowHandle,
    _subscriptions: [Subscription; 5],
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
        let activated = cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                // Leaving Settings ends a recording, so the shortcuts it paused listen again
                // (Tinycast/Features/HotKeys/Service/ShortcutCaptureSession.swift:118-135).
                view.stop_recording(cx);
            } else if view.missing_scopes.take().is_some() {
                cx.notify();
            }
        });
        Self {
            launcher,
            kind,
            filter,
            alias,
            editing: None,
            recording: None,
            conflict: None,
            missing_scopes: None,
            scroll: ScrollHandle::new(),
            images,
            window: window.window_handle(),
            _subscriptions: [filtered, aliased, keys, changed, activated],
        }
    }

    /// The page's scroll position, for a caller that brings the list into view.
    pub fn scroll_handle(&self) -> &ScrollHandle {
        &self.scroll
    }

    fn scopes(&self, cx: &Context<Self>) -> Vec<String> {
        self.launcher.read(cx).palette().search_scopes.clone()
    }

    fn set_scopes(&mut self, scopes: Vec<String>, cx: &mut Context<Self>) {
        self.launcher.update(cx, |launcher, cx| {
            launcher.palette_mut().search_scopes = scopes;
            cx.emit(Effect::Save);
            cx.notify();
        });
        cx.emit(ScopesChange::Changed);
        cx.notify();
    }

    /// Adds the paths the user chose to the search scopes. One already listed is not added
    /// twice.
    pub fn add_scopes(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let current = self.scopes(cx);
        let scopes =
            search_scopes::normalize(current.iter().cloned().chain(paths), home().as_deref());
        if scopes != current {
            self.set_scopes(scopes, cx);
        }
    }

    /// The scopes that are not on disk, cached between refreshes.
    fn missing(&mut self, scopes: &[String]) -> &HashSet<String> {
        let is_current = self
            .missing_scopes
            .as_ref()
            .is_some_and(|(known, _)| known == scopes);
        if !is_current {
            let home = home();
            let missing = scopes
                .iter()
                .filter(|scope| !Path::new(&search_scopes::expand(scope, home.as_deref())).exists())
                .cloned()
                .collect();
            self.missing_scopes = Some((scopes.to_vec(), missing));
        }
        &self.missing_scopes.get_or_insert_default().1
    }

    /// One search scope: its Finder icon and path, a warning if it is gone, and its remove
    /// button.
    fn scope_row(&mut self, scope: &str, is_missing: bool, cx: &mut Context<Self>) -> AnyElement {
        let path = search_scopes::expand(scope, home().as_deref());
        let mut row = Row::new(scope.to_owned())
            .icon(self.images.file_icon(&path, metrics::LIST_ICON))
            .height(metrics::TABLE_ROW_HEIGHT);
        if is_missing {
            let warning = self.images.symbol(
                "exclamationmark.triangle.fill",
                13.0,
                Weight::Regular,
                cx.theme().warning,
                16.0,
            );
            row = row.label_opacity(metrics::DISABLED_OPACITY).trailing(
                div()
                    .id(SharedString::from(format!("missing-scope-{scope}")))
                    .tooltip(|window, cx| {
                        Tooltip::new("This location no longer exists.").build(window, cx)
                    })
                    .child(warning)
                    .test_support(),
            );
        }
        let glyph = self.images.symbol(
            "xmark.circle.fill",
            13.0,
            Weight::Regular,
            theme::text_tertiary(),
            16.0,
        );
        let removed = scope.to_owned();
        row.trailing(
            div()
                .id(SharedString::from(format!("remove-scope-{scope}")))
                .flex_none()
                .cursor_pointer()
                .aria_label(SharedString::from(format!("Remove {scope}")))
                .on_click(cx.listener(move |view, _, _, cx| {
                    let mut scopes = view.scopes(cx);
                    scopes.retain(|scope| *scope != removed);
                    view.set_scopes(scopes, cx);
                }))
                .child(glyph)
                .test_support(),
        )
        .build()
    }

    /// The folders and single applications the launcher looks for applications in.
    fn scopes_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let scopes = self.scopes(cx);
        let missing = self.missing(&scopes).clone();
        let mut rows: Vec<AnyElement> = scopes
            .iter()
            .map(|scope| self.scope_row(scope, missing.contains(scope), cx))
            .collect();
        let restore = (scopes != search_scopes::DEFAULTS).then(|| {
            Button::new("restore-search-scopes")
                .label("Restore Defaults")
                .small()
                .outline()
                .on_click(cx.listener(|view, _, _, cx| {
                    view.set_scopes(search_scopes::defaults(), cx);
                }))
        });
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(spacing::LG))
                .min_h(px(metrics::CARD_BUTTON_ROW_HEIGHT))
                .px(px(metrics::ROW_PADDING))
                .py(px(spacing::SM))
                .child(
                    Button::new("add-search-scope")
                        .label("Add…")
                        .small()
                        .outline()
                        .tooltip("Add a folder or application to search.")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ScopesChange::Add))),
                )
                .children(restore)
                .into_any_element(),
        );
        form::section(Some("Search Scopes"), rows)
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

    /// Moves the recording to this application, or ends it with `None`.
    fn record(&mut self, bundle_id: Option<String>, cx: &mut Context<Self>) {
        if self.recording == bundle_id {
            return;
        }
        let (was_recording, records) = (self.recording.is_some(), bundle_id.is_some());
        self.recording = bundle_id;
        self.conflict = None;
        if was_recording != records {
            cx.emit(HotkeyChange::Recording(records));
        }
        cx.notify();
    }

    /// Stops a recording that is under way: the chord was stored, or the window is put away.
    pub fn stop_recording(&mut self, cx: &mut Context<Self>) {
        self.record(None, cx);
    }

    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// The chord just pressed is held by `owner`. The recorder says so for a moment and keeps
    /// waiting for another.
    pub fn refuse(&mut self, owner: &str, cx: &mut Context<Self>) {
        if self.recording.is_none() {
            return;
        }
        let dwell = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CONFLICT_DWELL).await;
            this.update(cx, |view, cx| {
                view.conflict = None;
                cx.notify();
            })
            .ok();
        });
        self.conflict = Some((format!("Used by {owner}").into(), dwell));
        cx.notify();
    }

    /// A key was pressed in the window. Returns whether a recorder took it: while one records
    /// it takes every key, so nothing is typed elsewhere.
    pub fn key_pressed(&mut self, chord: Chord, cx: &mut Context<Self>) -> bool {
        let Some(bundle_id) = self.recording.clone() else {
            return false;
        };
        match chord::capture(chord) {
            Capture::Ignore => {}
            Capture::Cancel => self.record(None, cx),
            Capture::Clear => {
                cx.emit(HotkeyChange::Set {
                    bundle_id,
                    chord: None,
                });
                self.record(None, cx);
            }
            Capture::Bind(chord) => cx.emit(HotkeyChange::Set {
                bundle_id,
                chord: Some(chord),
            }),
        }
        true
    }

    /// The recorder of an application's hot key. Deliberately not a focusable control.
    fn recorder(&mut self, entry: &Entry, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bundle_id = AppHotkeys::key(entry)?.to_owned();
        let recording = self.recording.as_deref() == Some(bundle_id.as_str());
        let caps = self.launcher.read(cx).hotkey_caps(entry);
        let conflict = self
            .conflict
            .as_ref()
            .filter(|_| recording)
            .map(|(owner, _)| owner.clone());
        let group = SharedString::from(format!("recorder-{bundle_id}"));
        let content = match (conflict, caps) {
            (Some(owner), _) => text(owner, font::KEY_CAP, theme::text_secondary())
                .overflow_hidden()
                .text_ellipsis()
                .into_any_element(),
            (None, Some(caps)) => {
                let clear = self.images.symbol(
                    "xmark.circle.fill",
                    11.0,
                    Weight::Regular,
                    theme::text_tertiary(),
                    metrics::RECORDER_KEY_CAP,
                );
                let cleared = bundle_id.clone();
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(form::recorder_key_caps(&caps))
                    .child(
                        div()
                            .id(SharedString::from(format!("clear-hotkey-{bundle_id}")))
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
                                    cx.emit(HotkeyChange::Set {
                                        bundle_id: cleared.clone(),
                                        chord: None,
                                    });
                                }),
                            )
                            .child(clear)
                            .test_support(),
                    )
                    .into_any_element()
            }
            (None, None) => text(
                if recording {
                    "Waiting for a shortcut…"
                } else {
                    "Record Hotkey"
                },
                font::KEY_CAP,
                theme::text_secondary(),
            )
            .into_any_element(),
        };
        let well = form::field_well(true)
            .id(SharedString::from(format!("record-hotkey-{bundle_id}")))
            .group(group)
            .cursor_pointer()
            .when(recording, |this| {
                this.border_color(theme::white(0.45))
                    // A click anywhere else ends the recording and then does what it was for,
                    // so one click can move the recording to another row.
                    .on_mouse_down_out(cx.listener(|view, _, _, cx| view.record(None, cx)))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, _, _, cx| {
                    // The page's own handler would read this click as one outside a field.
                    cx.stop_propagation();
                    view.record((!recording).then(|| bundle_id.clone()), cx);
                }),
            )
            .child(content)
            .test_support();
        Some(well.into_any_element())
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
                    self.reveal(row, cx);
                    self.edit(key, window, cx);
                }
            }
            _ => {}
        }
    }

    /// Scrolls just far enough for the table's row to be in view.
    fn reveal(&self, row: usize, cx: &Context<Self>) {
        if self.kind != Kind::Application {
            return;
        }
        let viewport = f32::from(self.scroll.bounds().size.height);
        if viewport <= 0.0 {
            return;
        }
        let above = self.table_top(cx);
        let top = above + row as f32 * metrics::TABLE_ROW_HEIGHT;
        let bottom = top + metrics::TABLE_ROW_HEIGHT + metrics::PAGE_PADDING;
        let offset = self.scroll.offset();
        let scrolled = -f32::from(offset.y);
        if bottom > scrolled + viewport {
            self.scroll
                .set_offset(point(offset.x, px(viewport - bottom)));
        } else if top < scrolled {
            self.scroll.set_offset(point(offset.x, px(-top)));
        }
    }

    fn table_top(&self, cx: &Context<Self>) -> f32 {
        let scopes = self.scopes(cx).len() as f32;
        TABLE_TOP + SCOPES_CHROME + scopes * SCOPE_ROW_HEIGHT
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
                        .disabled(!self.is_enabled(cx))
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
        let on = self.is_enabled(cx);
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
        )
        .disabled(!on);
        let row = Row::new(entry.name.clone())
            .label_opacity(if is_visible {
                1.0
            } else {
                metrics::DISABLED_OPACITY
            })
            .icon(icon(&mut self.images, entry, metrics::LIST_ICON))
            .trailing(self.alias_field(entry, cx));
        let recorder = self
            .recorder(entry, cx)
            .or_else(|| crate::display_sound::shortcuts::field(entry, is_visible, cx));
        let row = match recorder {
            Some(field) => row.trailing(field),
            None => row,
        };
        row.trailing(checkbox)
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
        form::filter_field(
            "items-filter",
            "clear-filter",
            wording(self.kind).prompt,
            &self.filter,
            self.is_enabled(cx),
            &mut self.images,
            cx,
        )
    }

    /// Whether the page's feature switch is on.
    fn is_enabled(&self, cx: &gpui_kit::App) -> bool {
        self.launcher
            .read(cx)
            .palette()
            .visibility
            .is_kind_enabled(self.kind)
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
            // The scopes sit above the table: their header, a row each and the row of buttons.
            let scrolled = (-f32::from(self.scroll.offset().y) - self.table_top(cx)).max(0.0);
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
        // Rows are built as they come in view: a recording row scrolled or filtered away must
        // release the keyboard.
        if let Some(recording) = &self.recording
            && !rows
                .iter()
                .any(|(entry, _)| AppHotkeys::key(entry) == Some(recording.as_str()))
        {
            let this = cx.weak_entity();
            cx.defer(move |cx| {
                this.update(cx, |view, cx| view.record(None, cx)).ok();
            });
        }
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

impl EventEmitter<HotkeyChange> for Items {}

impl EventEmitter<ScopesChange> for Items {}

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
        if kind == Kind::Application {
            sections.push(self.scopes_section(cx));
        }
        sections.push(form::gated(is_enabled, self.list(cx)));
        div()
            .size_full()
            // A click outside a field takes the keyboard out of it, which stores an alias.
            .on_mouse_down(MouseButton::Left, |_, window, cx| window.blur(cx))
            .child(form::page(wording.page, &self.scroll, sections))
    }
}

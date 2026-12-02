// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/Settings/ClipboardSettingsView.swift and
// Tinycast/Features/Launcher/Settings/DisabledApplicationsSection.swift.
// The Clipboard & Files page from Vorssaint Utils 89d2626 (GPL-3.0-or-later).
//
// Changed in the port: both pages are one gpui view built from the grouped form in `form`. The
// page holds no setting: the app pushes `Values` and carries out each `Change`.

//! The Clipboard page and the Clipboard & Files page.

use std::collections::BTreeSet;

use gpui_kit::base::Disableable;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonVariant};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme, Icon, IconName, IndexPath, Sizable, WindowExt};
use gpui_kit::{
    AnyElement, Context, ElementId, Entity, EventEmitter, MouseButton, ScrollHandle, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use islandcast_core::IconTint;
use islandcast_core::chord::{self, Capture, Chord, Modifiers};
use islandcast_core::clipboard::{
    Command, LinkRules, PasteAction, Retention, Settings, Shortcut, Storage, Switch,
};

use islandcast_core::taildrop::{self, Device};

use crate::form::{self, Row, metrics, text};
use crate::images::{Images, Weight};
use crate::theme::{self, font, spacing};

#[cfg(test)]
mod tests;

/// Which of the two pages a view is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Clipboard: the history and its command.
    History,
    /// Clipboard & Files: the six switches, their commands and the link rules.
    Files,
}

/// An application whose copies are not recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Excluded {
    pub bundle_id: String,
    pub name: String,
    /// Where the application is, for its icon.
    pub path: Option<String>,
}

/// What the pages show. The app owns every value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Values {
    pub settings: Settings,
    pub excluded: Vec<Excluded>,
    /// The commands whose shortcut macOS did not take.
    pub refused: BTreeSet<Command>,
    /// Whether Islandcast has Accessibility access.
    pub is_trusted: bool,
    /// Where History keeps what it records.
    pub storage: Storage,
}

/// A change the user asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    HistoryEnabled(bool),
    Retention(Retention),
    IndexText(bool),
    DefaultAction(PasteAction),
    /// Stop excluding the application with this bundle identifier.
    Include(String),
    /// Choose an application to exclude.
    Exclude,
    Clear,
    Switch(Switch, bool),
    Links(LinkRules),
    /// Open the system's Accessibility settings.
    GrantAccess,
    Alias(Command, String),
    /// A recorded shortcut, or `None` to remove the one there is.
    Shortcut(Command, Option<Shortcut>),
    /// A recorder started or stopped listening for keys.
    Recording(bool),
    ShowInLauncher(Command, bool),
    TaildropEnabled(bool),
    TaildropAlias(SharedString, String),
    TaildropShortcut(SharedString, Option<Chord>),
    TaildropVisibility(SharedString, bool),
}

/// The chord a stored shortcut is, for the caps the recorder draws.
pub fn chord_of(shortcut: Shortcut) -> Chord {
    let held = |bit: u32| shortcut.modifiers & (1 << bit) != 0;
    Chord {
        key_code: shortcut.key_code,
        modifiers: Modifiers {
            command: held(8),
            shift: held(9),
            option: held(11),
            control: held(12),
            function: held(17),
        },
    }
}

/// The form a chord is stored and registered in.
pub fn shortcut_of(chord: Chord) -> Shortcut {
    Shortcut {
        key_code: chord.key_code,
        modifiers: chord.modifiers.carbon(),
    }
}

const RULES: [(&str, &str, &str); 3] = [
    (
        "Extra parameters to remove",
        "Names separated by commas.",
        "ref, source",
    ),
    (
        "Parameters to keep",
        "Never removed, even when listed elsewhere.",
        "utm_source, utm_*",
    ),
    (
        "Per-site rules",
        "One site and its parameters, as host=name,name; separate sites with semicolons.",
        "example.com=ref,source",
    ),
];
const RULE_FIELD_WIDTH: f32 = 220.0;

type Choices = Entity<SelectState<Vec<SharedString>>>;

#[derive(Clone, Debug, PartialEq, Eq)]
enum RowCommand {
    Clipboard(Command),
    Taildrop(SharedString),
}

impl RowCommand {
    fn element(&self, control: &'static str) -> ElementId {
        match self {
            Self::Clipboard(command) => (control, *command as usize).into(),
            Self::Taildrop(id) => SharedString::from(format!("{control}-{id}")).into(),
        }
    }

    fn shortcut_change(&self, chord: Option<Chord>) -> Change {
        match self {
            Self::Clipboard(command) => Change::Shortcut(*command, chord.map(shortcut_of)),
            Self::Taildrop(id) => Change::TaildropShortcut(id.clone(), chord),
        }
    }
}

pub struct Page {
    archives: Option<gpui_kit::AnyView>,
    kind: Kind,
    values: Values,
    retention: Choices,
    default_action: Choices,
    alias: Entity<InputState>,
    /// The command whose alias is being edited.
    editing: Option<RowCommand>,
    /// The command whose recorder is listening.
    recording: Option<RowCommand>,
    taildrop_devices: Vec<Device>,
    taildrop_refused: BTreeSet<String>,
    rules: [Entity<InputState>; 3],
    scroll: ScrollHandle,
    images: Images,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Change> for Page {}

impl Page {
    pub fn attach_archives(&mut self, view: gpui_kit::AnyView) {
        self.archives = Some(view);
    }

    pub fn new(
        kind: Kind,
        values: Values,
        images: Images,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut choices = |titles: Vec<SharedString>, selected: usize, cx: &mut Context<Self>| {
            cx.new(|cx| SelectState::new(titles, Some(IndexPath::new(selected)), window, cx))
        };
        let retentions: Vec<SharedString> = Retention::ALL
            .iter()
            .map(|retention| retention.title().into())
            .collect();
        let actions: Vec<SharedString> = PasteAction::ALL
            .iter()
            .map(|action| action.title().into())
            .collect();
        let retention = choices(retentions, retention_index(&values), cx);
        let default_action = choices(actions, action_index(&values), cx);
        let alias = cx.new(|cx| InputState::new(window, cx).placeholder("Add Alias"));
        let rules = RULES
            .map(|(_, _, example)| cx.new(|cx| InputState::new(window, cx).placeholder(example)));
        let mut subscriptions = vec![
            cx.subscribe(
                &retention,
                |_, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                    let SelectEvent::Confirm(Some(title)) = event else {
                        return;
                    };
                    let picked = Retention::ALL
                        .into_iter()
                        .find(|retention| retention.title() == title.as_ref());
                    if let Some(retention) = picked {
                        cx.emit(Change::Retention(retention));
                    }
                },
            ),
            cx.subscribe(
                &default_action,
                |_, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                    let SelectEvent::Confirm(Some(title)) = event else {
                        return;
                    };
                    let picked = PasteAction::ALL
                        .into_iter()
                        .find(|action| action.title() == title.as_ref());
                    if let Some(action) = picked {
                        cx.emit(Change::DefaultAction(action));
                    }
                },
            ),
            cx.subscribe_in(&alias, window, |view, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    view.commit_alias(cx);
                    window.blur(cx);
                }
                // The one other commit path: the keyboard landing anywhere else.
                InputEvent::Blur => view.commit_alias(cx),
                InputEvent::Change => cx.notify(),
                InputEvent::Focus => {}
            }),
            // Keys stop arriving when the window is no longer the key one, so a recording ends.
            cx.observe_window_activation(window, |view, window, cx| {
                if !window.is_window_active() {
                    view.set_recording(None, cx);
                }
            }),
        ];
        for rule in &rules {
            subscriptions.push(cx.subscribe(rule, |view, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let [extra, keep, sites] = view
                        .rules
                        .each_ref()
                        .map(|rule| rule.read(cx).value().to_string());
                    let links = LinkRules { extra, keep, sites };
                    if links != view.values.settings.links {
                        view.values.settings.links = links.clone();
                        cx.emit(Change::Links(links));
                    }
                }
            }));
        }
        let mut page = Self {
            archives: None,
            kind,
            values: Values::default(),
            retention,
            default_action,
            alias,
            editing: None,
            recording: None,
            taildrop_devices: Vec::new(),
            taildrop_refused: BTreeSet::new(),
            rules,
            scroll: ScrollHandle::new(),
            images,
            _subscriptions: subscriptions,
        };
        page.set_values(values, window, cx);
        page
    }

    pub fn values(&self) -> &Values {
        &self.values
    }

    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// Shows what the app now holds.
    pub fn set_values(&mut self, values: Values, window: &mut Window, cx: &mut Context<Self>) {
        if retention_index(&values) != retention_index(&self.values) {
            let index = IndexPath::new(retention_index(&values));
            self.retention.update(cx, |select, cx| {
                select.set_selected_index(Some(index), window, cx);
            });
        }
        if action_index(&values) != action_index(&self.values) {
            let index = IndexPath::new(action_index(&values));
            self.default_action.update(cx, |select, cx| {
                select.set_selected_index(Some(index), window, cx);
            });
        }
        let links = &values.settings.links;
        for (rule, wanted) in self
            .rules
            .iter()
            .zip([&links.extra, &links.keep, &links.sites])
        {
            rule.update(cx, |input, cx| {
                if input.value() != wanted.as_str() {
                    input.set_value(wanted.clone(), window, cx);
                }
            });
        }
        self.values = values;
        cx.notify();
    }

    fn set_recording(&mut self, command: Option<RowCommand>, cx: &mut Context<Self>) {
        if self.recording == command {
            return;
        }
        let was = self.recording.is_some();
        self.recording = command;
        let recording = self.recording.is_some();
        if was != recording {
            cx.emit(Change::Recording(recording));
        }
        cx.notify();
    }

    /// Stops a recording that is under way, as when the window is put away.
    pub fn stop_recording(&mut self, cx: &mut Context<Self>) {
        self.set_recording(None, cx);
    }

    /// A key was pressed in the window. Returns whether a recorder took it: while one records
    /// it takes every key, so nothing is typed elsewhere.
    pub fn key_pressed(&mut self, chord: Chord, cx: &mut Context<Self>) -> bool {
        let Some(command) = &self.recording else {
            return false;
        };
        match chord::capture(chord) {
            Capture::Ignore => {}
            Capture::Cancel => self.set_recording(None, cx),
            Capture::Clear => {
                cx.emit(command.shortcut_change(None));
                self.set_recording(None, cx);
            }
            Capture::Bind(chord) => {
                cx.emit(command.shortcut_change(Some(chord)));
                self.set_recording(None, cx);
            }
        }
        true
    }

    pub fn set_taildrop_devices(
        &mut self,
        devices: Vec<Device>,
        refused: BTreeSet<String>,
        cx: &mut Context<Self>,
    ) {
        if self.taildrop_devices == devices && self.taildrop_refused == refused {
            return;
        }
        self.taildrop_devices = devices;
        self.taildrop_refused = refused;
        if let Some(RowCommand::Taildrop(id)) = &self.recording
            && !self
                .taildrop_devices
                .iter()
                .any(|device| device.id() == id.as_ref())
        {
            self.stop_recording(cx);
        }
        if let Some(RowCommand::Taildrop(id)) = &self.editing
            && !self
                .taildrop_devices
                .iter()
                .any(|device| device.id() == id.as_ref())
        {
            self.commit_alias(cx);
        }
        cx.notify();
    }

    fn stored_alias(&self, command: &RowCommand) -> &str {
        match command {
            RowCommand::Clipboard(command) => self
                .values
                .settings
                .commands
                .get(command)
                .map(|settings| settings.alias.as_str()),
            RowCommand::Taildrop(id) => self
                .values
                .settings
                .taildrop
                .commands
                .get(id.as_ref())
                .map(|settings| settings.alias.as_str()),
        }
        .unwrap_or_default()
    }

    /// Stores the draft as the edited command's alias; a blank draft removes the alias.
    fn commit_alias(&mut self, cx: &mut Context<Self>) {
        let Some(command) = self.editing.take() else {
            return;
        };
        let draft = self.alias.read(cx).value().trim().to_owned();
        if draft != self.stored_alias(&command) {
            cx.emit(match command {
                RowCommand::Clipboard(command) => Change::Alias(command, draft),
                RowCommand::Taildrop(id) => Change::TaildropAlias(id, draft),
            });
        }
        cx.notify();
    }

    fn edit_alias(&mut self, command: RowCommand, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.as_ref() == Some(&command) {
            return;
        }
        self.commit_alias(cx);
        let alias = self.stored_alias(&command).to_owned();
        self.alias.update(cx, |input, cx| {
            input.set_value(alias, window, cx);
            input.focus(window, cx);
        });
        self.editing = Some(command);
        cx.notify();
    }

    fn alias_field(
        &mut self,
        command: RowCommand,
        title: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let well = form::field_well(true).id(command.element("alias"));
        if self.editing.as_ref() == Some(&command) {
            return well
                // The page takes a click outside a field as leaving it; this one is inside.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    form::alias_editor(&self.alias)
                        .id("alias-editor")
                        .aria_label(format!("Alias for {title}")),
                )
                .test_support()
                .into_any_element();
        }
        let alias = self.stored_alias(&command);
        well.cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    view.edit_alias(command.clone(), window, cx);
                }),
            )
            .child(form::alias_label(alias))
            .test_support()
            .into_any_element()
    }

    fn recorder(&mut self, command: RowCommand, cx: &mut Context<Self>) -> AnyElement {
        let is_recording = self.recording.as_ref() == Some(&command);
        let shortcut = match &command {
            RowCommand::Clipboard(command) => self.values.settings.shortcut(*command).map(chord_of),
            RowCommand::Taildrop(id) => self
                .values
                .settings
                .taildrop
                .commands
                .get(id.as_ref())
                .and_then(|settings| settings.shortcut),
        };
        let caps = shortcut.map(|chord| chord.keycaps());
        let content = form::recorder_label(caps.as_deref(), is_recording);
        let clear = (caps.is_some() && !is_recording).then(|| {
            let clear_command = command.clone();
            let clear = self.images.symbol(
                "xmark.circle.fill",
                11.0,
                Weight::Regular,
                theme::text_tertiary(),
                metrics::RECORDER_KEY_CAP,
            );
            div()
                .id(command.element("clear-shortcut"))
                .absolute()
                .right(px(spacing::SM))
                .rounded_full()
                .bg(theme::menu_surface())
                .invisible()
                .group_hover("recorder", |style| style.visible())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(clear_command.shortcut_change(None));
                    }),
                )
                .child(clear)
                .test_support()
        });
        form::field_well(true)
            .id(command.element("record-shortcut"))
            .group("recorder")
            .relative()
            .cursor_pointer()
            // As on the General page: the field's own edge says it is waiting.
            .when(is_recording, |this| this.border_color(theme::white(0.45)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, _, _, cx| {
                    // The page's own handler would read this click as one outside the field.
                    cx.stop_propagation();
                    let recording =
                        (view.recording.as_ref() != Some(&command)).then(|| command.clone());
                    view.set_recording(recording, cx);
                }),
            )
            .child(content)
            .children(clear)
            .test_support()
            .into_any_element()
    }

    /// A command's row: its name, alias, shortcut and whether the launcher lists it.
    fn command_row(
        &mut self,
        command: RowCommand,
        title: &str,
        with_icon: bool,
        on: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (shown, refused) = match &command {
            RowCommand::Clipboard(command) => (
                self.values
                    .settings
                    .commands
                    .get(command)
                    .is_none_or(|settings| settings.show_in_launcher),
                self.values.refused.contains(command),
            ),
            RowCommand::Taildrop(id) => (
                self.values
                    .settings
                    .taildrop
                    .commands
                    .get(id.as_ref())
                    .is_none_or(|settings| settings.show_in_launcher),
                self.taildrop_refused.contains(id.as_ref()),
            ),
        };
        let this = cx.weak_entity();
        let visibility_command = command.clone();
        let checkbox = form::checkbox(
            command.element("show-command"),
            format!("Show {title} in the launcher"),
            shown,
            move |shown, _, cx| {
                this.update(cx, |_, cx| {
                    cx.emit(match &visibility_command {
                        RowCommand::Clipboard(command) => Change::ShowInLauncher(*command, shown),
                        RowCommand::Taildrop(id) => Change::TaildropVisibility(id.clone(), shown),
                    });
                })
                .ok();
            },
        )
        .disabled(!on);
        let mut row = Row::new(title.to_owned()).label_opacity(if shown {
            1.0
        } else {
            metrics::DISABLED_OPACITY
        });
        if with_icon && let RowCommand::Clipboard(command) = &command {
            row = row.icon(self.images.row_tile(
                command.symbol(),
                IconTint::Indigo,
                metrics::LIST_ICON,
            ));
        }
        if refused {
            row = row.subtitle("macOS did not take this shortcut. Record another one.");
        }
        row.trailing(self.alias_field(command.clone(), title, cx))
            .trailing(self.recorder(command, cx))
            .trailing(checkbox)
            .build()
    }

    fn taildrop_switch(&self, cx: &mut Context<Self>) -> AnyElement {
        Row::new(taildrop::TITLE)
            .subtitle(taildrop::SUBTITLE)
            .trailing(form::switch(
                "taildrop-enabled",
                taildrop::TITLE,
                self.values.settings.taildrop.enabled,
                Self::emitting(cx, Change::TaildropEnabled),
            ))
            .build()
    }

    fn taildrop_rows(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        crate::taildrop::device_rows(
            self.values.settings.taildrop.enabled,
            &self.taildrop_devices,
        )
        .into_iter()
        .map(|(id, title)| self.command_row(RowCommand::Taildrop(id), &title, false, true, cx))
        .collect()
    }

    fn emitting<T: 'static>(
        cx: &mut Context<Self>,
        change: impl Fn(T) -> Change + 'static,
    ) -> impl Fn(T, &mut Window, &mut gpui_kit::App) + 'static {
        let this = cx.weak_entity();
        move |value, _, cx| {
            this.update(cx, |_, cx| cx.emit(change(value))).ok();
        }
    }

    fn clear_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.weak_entity();
        Button::new("clear-history")
            .label("Clear…")
            .small()
            .outline()
            .on_click(move |_, window, cx| {
                let this = this.clone();
                window.open_alert_dialog(cx, move |alert, _, _| {
                    let this = this.clone();
                    alert
                        .confirm()
                        .title("Clear clipboard history?")
                        .description("This can't be undone.")
                        .ok_text("Clear History")
                        .ok_variant(ButtonVariant::Danger)
                        .cancel_text("Cancel")
                        .on_ok(move |_, _, cx| {
                            this.update(cx, |_, cx| cx.emit(Change::Clear)).ok();
                            true
                        })
                });
            })
            .into_any_element()
    }

    fn excluded_rows(&mut self, on: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let apps = self.values.excluded.clone();
        let mut rows: Vec<AnyElement> = apps
            .into_iter()
            .map(|app| {
                let remove = self.images.symbol(
                    "xmark.circle.fill",
                    13.0,
                    Weight::Regular,
                    theme::text_tertiary(),
                    18.0,
                );
                let icon = match &app.path {
                    Some(path) => self.images.file_icon(path, metrics::LIST_ICON),
                    None => div()
                        .flex_none()
                        .size(px(metrics::LIST_ICON))
                        .into_any_element(),
                };
                let bundle_id = app.bundle_id.clone();
                Row::new(app.name.clone())
                    .icon(icon)
                    .height(metrics::TABLE_ROW_HEIGHT)
                    .trailing(
                        div()
                            .id(SharedString::from(format!("include-{}", app.bundle_id)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(Change::Include(bundle_id.clone()));
                            }))
                            .child(remove)
                            .test_support(),
                    )
                    .build()
            })
            .collect();
        rows.push(
            div()
                .flex()
                .items_center()
                .min_h(px(metrics::CARD_BUTTON_ROW_HEIGHT))
                .px(px(metrics::ROW_PADDING))
                .child(
                    Button::new("exclude-application")
                        .label("Add Application…")
                        .small()
                        .outline()
                        .disabled(!on)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Change::Exclude))),
                )
                .into_any_element(),
        );
        rows
    }

    fn history_sections(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let settings = self.values.settings.clone();
        let enable = Row::new("Enable Clipboard History")
            .subtitle("Keep copied items ready to reuse.")
            .feature()
            .icon(self.images.tile(
                "list.clipboard.fill",
                IconTint::Indigo,
                metrics::FEATURE_ICON,
            ))
            .trailing(form::switch(
                "enable-clipboard-history",
                "Enable Clipboard History",
                settings.history_enabled,
                Self::emitting(cx, Change::HistoryEnabled),
            ));
        let retention = Row::new("Keep history for").trailing(form::popup(
            &self.retention,
            "clipboard-retention",
            "Keep history for",
            metrics::FIELD_WIDTH,
            settings.history_enabled,
        ));
        let index_text = Row::new("Search text in images and PDFs")
            .subtitle("Recognized on this Mac while idle.")
            .gated_switch(
                settings.history_enabled,
                form::switch(
                    "clipboard-index-text",
                    "Search text in images and PDFs",
                    settings.index_text,
                    Self::emitting(cx, Change::IndexText),
                ),
            );
        let default_action = Row::new("Default action")
            .subtitle("↵ does this, and Paste takes its shortcut.")
            .trailing(form::popup(
                &self.default_action,
                "clipboard-default-action",
                "Default action",
                metrics::FIELD_WIDTH + 30.0,
                settings.history_enabled,
            ));
        let clear = Row::new("Clear history")
            .subtitle("Removes unpinned items from the history.")
            .trailing(self.clear_button(cx));
        let excluded = div()
            .flex()
            .flex_col()
            .gap(px(spacing::SM))
            .child(form::section(
                Some("Excluded Applications"),
                self.excluded_rows(settings.history_enabled, cx),
            ))
            .child(
                text(
                    "Copies from these apps aren't recorded.",
                    metrics::SUBTITLE_FONT,
                    theme::text_secondary(),
                )
                .pl(px(metrics::ROW_PADDING)),
            )
            .into_any_element();
        let commands = form::section(
            Some("Commands"),
            [Command::History, Command::PasteSequentially]
                .into_iter()
                .map(|command| {
                    self.command_row(
                        RowCommand::Clipboard(command),
                        command.name(),
                        true,
                        settings.history_enabled,
                        cx,
                    )
                })
                .collect(),
        );
        let history = form::section(
            Some("History"),
            vec![
                form::gated(settings.history_enabled, retention.build()),
                index_text.build(),
                form::gated(settings.history_enabled, default_action.build()),
            ],
        );
        let mut sections = Vec::new();
        let storage = match self.values.storage {
            Storage::Session => Some((
                "History is kept until you quit",
                "Islandcast couldn't open its saved history, so new copies aren't saved.",
            )),
            Storage::Unavailable => Some((
                "Clipboard History is off",
                "Islandcast couldn't read its saved settings, so it isn't recording copies.",
            )),
            Storage::Disabled | Storage::Persistent => None,
        };
        if let Some((title, subtitle)) = storage {
            let warning = Icon::new(IconName::TriangleAlert)
                .small()
                .text_color(cx.theme().warning);
            let notice = Row::new(title).subtitle(subtitle).icon(
                div()
                    .id("clipboard-storage-notice")
                    .child(warning)
                    .test_support()
                    .into_any_element(),
            );
            sections.push(form::section(None, vec![notice.build()]));
        }
        sections.push(form::section(None, vec![enable.build()]));
        sections.extend([
            form::gated(settings.history_enabled, commands),
            history,
            form::gated(settings.history_enabled, excluded),
        ]);
        sections.push(form::section(None, vec![clear.build()]));
        sections
    }

    fn rule_rows(&self, on: bool) -> Vec<AnyElement> {
        RULES
            .iter()
            .zip(&self.rules)
            .enumerate()
            .map(|(index, ((title, detail, _), rule))| {
                Row::new(*title)
                    .subtitle(*detail)
                    .trailing(
                        form::field_well(true)
                            .w(px(RULE_FIELD_WIDTH))
                            // The page takes a click outside a field as leaving it.
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                Input::new(rule)
                                    .id(("link-rule", index))
                                    .aria_label(*title)
                                    .appearance(false)
                                    .disabled(!on)
                                    .flex_1()
                                    .h(px(metrics::FIELD_HEIGHT - 2.0))
                                    .px(px(0.0))
                                    .text_size(px(font::KEY_CAP)),
                            ),
                    )
                    .build()
            })
            .collect()
    }

    /// A category's switches on one card, then a card for each switch that has options or a
    /// command, dimmed while its switch is off.
    fn switch_sections(
        &mut self,
        header: &'static str,
        switches: &[Switch],
        extra: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let on = self.values.settings.switches.clone();
        let mut rows = Vec::new();
        for (index, switch) in switches.iter().copied().enumerate() {
            rows.push(
                Row::new(switch.title())
                    .subtitle(switch.subtitle())
                    .trailing(form::switch(
                        (header, index),
                        switch.title(),
                        on.contains(&switch),
                        Self::emitting(cx, move |is_on| Change::Switch(switch, is_on)),
                    ))
                    .build(),
            );
        }
        rows.extend(extra);
        let mut sections = vec![form::section(Some(header), rows)];
        for switch in switches.iter().copied() {
            let on = on.contains(&switch);
            if switch == Switch::CleanCopiedLinks {
                sections.push(form::gated(
                    on,
                    form::section(Some(switch.settings_title()), self.rule_rows(on)),
                ));
            }
            if let Some(command) = switch.command() {
                let row = self.command_row(
                    RowCommand::Clipboard(command),
                    command.name(),
                    false,
                    on,
                    cx,
                );
                sections.push(form::gated(
                    on,
                    form::section(Some(switch.settings_title()), vec![row]),
                ));
            }
        }
        sections
    }
}

fn retention_index(values: &Values) -> usize {
    Retention::ALL
        .iter()
        .position(|retention| *retention == values.settings.retention)
        .unwrap_or_default()
}

fn action_index(values: &Values) -> usize {
    PasteAction::ALL
        .iter()
        .position(|action| *action == values.settings.default_action)
        .unwrap_or_default()
}

impl Render for Page {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, sections) = match self.kind {
            Kind::History => ("settings-clipboard", self.history_sections(cx)),
            Kind::Files => {
                let mut sections = Vec::new();
                let on = &self.values.settings.switches;
                let waits =
                    !self.values.is_trusted && on.iter().any(|switch| switch.needs_accessibility());
                if waits {
                    let page = cx.weak_entity();
                    sections.push(form::access_notice(
                        "grant-access",
                        move |_, cx| {
                            page.update(cx, |_, cx| cx.emit(Change::GrantAccess)).ok();
                        },
                        cx,
                    ));
                }
                sections.extend(self.switch_sections("Clipboard", &Switch::CLIPBOARD, None, cx));
                let taildrop = self.taildrop_switch(cx);
                sections.extend(self.switch_sections(
                    "Finder",
                    &Switch::FINDER,
                    Some(taildrop),
                    cx,
                ));
                let devices = self.taildrop_rows(cx);
                if !devices.is_empty() {
                    sections.push(form::section(Some(taildrop::TITLE), devices));
                }
                sections.extend(self.archives.clone().map(IntoElement::into_any_element));
                ("settings-clipboard-files", sections)
            }
        };
        div()
            .size_full()
            // A click anywhere else ends a recording and takes the keyboard out of a field,
            // which stores an alias.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| {
                    view.set_recording(None, cx);
                    window.blur(cx);
                }),
            )
            .child(form::page(id, &self.scroll, sections))
    }
}

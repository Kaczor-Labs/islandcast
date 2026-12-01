// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/Settings/ClipboardSettingsView.swift and
// Tinycast/Features/Launcher/Settings/DisabledApplicationsSection.swift.
// The Clipboard & Files page from Vorssaint Utils 89d2626 (GPL-3.0-or-later).
//
// Changed in the port: both pages are one gpui view built from the grouped form in `form`. The
// page holds no setting: the app pushes `Values` and carries out each `Change`.

//! The Clipboard page and the Clipboard & Files page.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariant};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{IndexPath, Sizable, WindowExt};
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, Image, ImageFormat, MouseButton, ScrollHandle,
    SharedString, Subscription, Window, div, img, prelude::*, px,
};
use islandcast_core::IconTint;
use islandcast_core::chord::{self, Capture, Chord, Modifiers};
use islandcast_core::clipboard::{
    Command, LinkRules, PasteAction, Retention, Settings, Shortcut, Switch,
};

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
    /// The application's icon as TIFF bytes.
    pub icon: Option<Vec<u8>>,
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

pub struct Page {
    kind: Kind,
    values: Values,
    retention: Choices,
    default_action: Choices,
    alias: Entity<InputState>,
    /// The command whose alias is being edited.
    editing: Option<Command>,
    /// The command whose recorder is listening.
    recording: Option<Command>,
    rules: [Entity<InputState>; 3],
    icons: HashMap<String, Arc<Image>>,
    scroll: ScrollHandle,
    images: Images,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Change> for Page {}

impl Page {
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
            kind,
            values: Values::default(),
            retention,
            default_action,
            alias,
            editing: None,
            recording: None,
            rules,
            icons: HashMap::new(),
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
        self.icons
            .retain(|id, _| values.excluded.iter().any(|app| app.bundle_id == *id));
        for app in &values.excluded {
            if let Some(icon) = &app.icon {
                self.icons.entry(app.bundle_id.clone()).or_insert_with(|| {
                    Arc::new(Image::from_bytes(ImageFormat::Tiff, icon.clone()))
                });
            }
        }
        self.values = values;
        cx.notify();
    }

    fn set_recording(&mut self, command: Option<Command>, cx: &mut Context<Self>) {
        if self.recording == command {
            return;
        }
        let was = self.recording.is_some();
        self.recording = command;
        if was != command.is_some() {
            cx.emit(Change::Recording(command.is_some()));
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
        let Some(command) = self.recording else {
            return false;
        };
        match chord::capture(chord) {
            Capture::Ignore => {}
            Capture::Cancel => self.set_recording(None, cx),
            Capture::Clear => {
                cx.emit(Change::Shortcut(command, None));
                self.set_recording(None, cx);
            }
            Capture::Bind(chord) => {
                cx.emit(Change::Shortcut(command, Some(shortcut_of(chord))));
                self.set_recording(None, cx);
            }
        }
        true
    }

    fn stored_alias(&self, command: Command) -> String {
        self.values
            .settings
            .commands
            .get(&command)
            .map(|command| command.alias.clone())
            .unwrap_or_default()
    }

    /// Stores the draft as the edited command's alias; a blank draft removes the alias.
    fn commit_alias(&mut self, cx: &mut Context<Self>) {
        let Some(command) = self.editing.take() else {
            return;
        };
        let draft = self.alias.read(cx).value().trim().to_owned();
        if draft != self.stored_alias(command) {
            cx.emit(Change::Alias(command, draft));
        }
        cx.notify();
    }

    fn edit_alias(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing == Some(command) {
            return;
        }
        self.commit_alias(cx);
        let alias = self.stored_alias(command);
        self.alias.update(cx, |input, cx| {
            input.set_value(alias, window, cx);
            input.focus(window, cx);
        });
        self.editing = Some(command);
        cx.notify();
    }

    fn alias_field(&mut self, command: Command, cx: &mut Context<Self>) -> AnyElement {
        let well = form::field_well(true).id(("alias", command as usize));
        if self.editing == Some(command) {
            return well
                // The page takes a click outside a field as leaving it; this one is inside.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    Input::new(&self.alias)
                        .id("alias-editor")
                        .aria_label(format!("Alias for {}", command.name()))
                        .appearance(false)
                        .flex_1()
                        .h(px(metrics::FIELD_HEIGHT - 2.0))
                        .px(px(0.0))
                        .text_size(px(font::KEY_CAP)),
                )
                .into_any_element();
        }
        let alias = self.stored_alias(command);
        let label = if alias.is_empty() {
            text("Add Alias", font::KEY_CAP, theme::text_secondary())
        } else {
            text(alias, font::KEY_CAP, theme::text_primary())
        };
        well.cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    view.edit_alias(command, window, cx);
                }),
            )
            .child(label.flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .into_any_element()
    }

    fn recorder(&mut self, command: Command, cx: &mut Context<Self>) -> AnyElement {
        let shortcut = self.values.settings.shortcut(command);
        let content: AnyElement = match shortcut {
            _ if self.recording == Some(command) => text(
                "Waiting for a shortcut…",
                font::KEY_CAP,
                theme::text_secondary(),
            )
            .into_any_element(),
            Some(shortcut) => {
                let caps = chord_of(shortcut)
                    .keycaps()
                    .into_iter()
                    .map(|cap| form::recorder_key_cap(&cap));
                let clear = self.images.symbol(
                    "xmark.circle.fill",
                    11.0,
                    Weight::Regular,
                    theme::text_tertiary(),
                    14.0,
                );
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(spacing::XS))
                    .children(caps)
                    .child(
                        div()
                            .id(("clear-shortcut", command as usize))
                            .absolute()
                            .right_0()
                            .invisible()
                            .group_hover("recorder", |style| style.visible())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.emit(Change::Shortcut(command, None));
                                }),
                            )
                            .child(clear),
                    )
                    .into_any_element()
            }
            None => {
                text("Record Hotkey", font::KEY_CAP, theme::text_secondary()).into_any_element()
            }
        };
        form::field_well(true)
            .id(("record-shortcut", command as usize))
            .group("recorder")
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, _, _, cx| {
                    // The page's own handler would read this click as one outside the field.
                    cx.stop_propagation();
                    let recording = (view.recording != Some(command)).then_some(command);
                    view.set_recording(recording, cx);
                }),
            )
            .child(content)
            .into_any_element()
    }

    /// A command's row: its name, alias, shortcut and whether the launcher lists it.
    fn command_row(
        &mut self,
        command: Command,
        with_icon: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shown = self
            .values
            .settings
            .commands
            .get(&command)
            .is_none_or(|command| command.show_in_launcher);
        let this = cx.weak_entity();
        let checkbox = form::checkbox(
            ("show-command", command as usize),
            format!("Show {} in the launcher", command.name()),
            shown,
            move |shown, _, cx| {
                this.update(cx, |_, cx| {
                    cx.emit(Change::ShowInLauncher(command, shown));
                })
                .ok();
            },
        );
        let mut row = Row::new(command.name()).label_opacity(if shown {
            1.0
        } else {
            metrics::DISABLED_OPACITY
        });
        if with_icon {
            row = row.icon(self.images.tile(
                command.symbol(),
                IconTint::Indigo,
                metrics::LIST_ICON,
            ));
        }
        if self.values.refused.contains(&command) {
            row = row.subtitle("macOS did not take this shortcut. Record another one.");
        }
        row.trailing(self.alias_field(command, cx))
            .trailing(self.recorder(command, cx))
            .trailing(checkbox)
            .build()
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

    fn excluded_rows(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
                let icon = div()
                    .flex_none()
                    .size(px(metrics::LIST_ICON))
                    .children(
                        self.icons
                            .get(&app.bundle_id)
                            .map(|icon| img(icon.clone()).size(px(metrics::LIST_ICON))),
                    )
                    .into_any_element();
                let bundle_id = app.bundle_id.clone();
                Row::new(app.name.clone())
                    .icon(icon)
                    .trailing(
                        div()
                            .id(SharedString::from(format!("include-{}", app.bundle_id)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(Change::Include(bundle_id.clone()));
                            }))
                            .child(remove),
                    )
                    .build()
            })
            .collect();
        rows.push(
            div()
                .flex()
                .items_center()
                .min_h(px(metrics::ROW_MIN_HEIGHT))
                .px(px(metrics::ROW_PADDING))
                .child(
                    Button::new("exclude-application")
                        .label("Add Application…")
                        .small()
                        .outline()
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
        let retention = Row::new("Keep history for").trailing(
            Select::new(&self.retention)
                .id("clipboard-retention")
                .accessibility_label("Keep history for")
                .small()
                .w(px(metrics::FIELD_WIDTH)),
        );
        let index_text = Row::new("Search text in images and PDFs")
            .subtitle("Recognized on this Mac while idle.")
            .trailing(form::switch(
                "clipboard-index-text",
                "Search text in images and PDFs",
                settings.index_text,
                Self::emitting(cx, Change::IndexText),
            ));
        let default_action = Row::new("Default action")
            .subtitle("↵ does this, and Paste takes its shortcut.")
            .trailing(
                Select::new(&self.default_action)
                    .id("clipboard-default-action")
                    .accessibility_label("Default action")
                    .small()
                    .w(px(metrics::FIELD_WIDTH + 30.0)),
            );
        let clear = Row::new("Clear history")
            .subtitle("Removes every item in the history.")
            .trailing(self.clear_button(cx));
        let excluded = div()
            .flex()
            .flex_col()
            .gap(px(spacing::SM))
            .child(form::section(
                Some("Disabled Applications"),
                self.excluded_rows(cx),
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
            vec![self.command_row(Command::History, true, cx)],
        );
        let history = form::section(
            Some("History"),
            vec![
                retention.build(),
                index_text.build(),
                default_action.build(),
            ],
        );
        let dependent =
            [commands, history, excluded].map(|section| enabled(section, settings.history_enabled));
        let mut sections = vec![form::section(None, vec![enable.build()])];
        sections.extend(dependent);
        sections.push(form::section(None, vec![clear.build()]));
        sections
    }

    fn rule_rows(&self) -> Vec<AnyElement> {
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

    /// A category's switches on one card, then a card for each switch that is on and has
    /// options or a command.
    fn switch_sections(
        &mut self,
        header: &'static str,
        switches: &[Switch],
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
            if on.contains(&switch) && switch.needs_accessibility() && !self.values.is_trusted {
                let warning = self.images.symbol(
                    "exclamationmark.triangle.fill",
                    13.0,
                    Weight::Regular,
                    gpui_kit::rgb(0x00FF_9F0A).into(),
                    metrics::ROW_ICON,
                );
                rows.push(
                    Row::new("Needs Accessibility access")
                        .icon(warning)
                        .trailing(
                            Button::new(("grant-access", index))
                                .label("Grant Access…")
                                .small()
                                .outline()
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(Change::GrantAccess))),
                        )
                        .build(),
                );
            }
        }
        let mut sections = vec![form::section(Some(header), rows)];
        for switch in switches
            .iter()
            .copied()
            .filter(|switch| on.contains(switch))
        {
            if switch == Switch::CleanCopiedLinks {
                sections.push(form::section(
                    Some(switch.settings_title()),
                    self.rule_rows(),
                ));
            }
            if let Some(command) = switch.command() {
                sections.push(form::section(
                    Some(switch.settings_title()),
                    vec![self.command_row(command, false, cx)],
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

/// Dims a section and keeps the pointer out of it while the feature it belongs to is off.
fn enabled(section: AnyElement, is_enabled: bool) -> AnyElement {
    if is_enabled {
        return section;
    }
    div()
        .relative()
        .opacity(metrics::DISABLED_OPACITY)
        .child(section)
        .child(div().absolute().inset_0().occlude())
        .into_any_element()
}

impl Render for Page {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, sections) = match self.kind {
            Kind::History => ("settings-clipboard", self.history_sections(cx)),
            Kind::Files => {
                let mut sections = self.switch_sections("Clipboard", &Switch::CLIPBOARD, cx);
                sections.extend(self.switch_sections("Finder", &Switch::FINDER, cx));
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

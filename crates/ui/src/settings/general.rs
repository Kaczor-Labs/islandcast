// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Settings/Panes/GeneralSettingsView.swift and
// Tinycast/Features/HotKeys/UI/ShortcutRecorder.swift, and at commit
// c2690533874e22df6bef89e8288b2e4e246bc258 (v0.17.0) the Window mode row of
// GeneralSettingsView.swift and Tinycast/Features/Settings/Panes/CompactShortcutsSection.swift.
// AGPL-3.0-or-later.
//
// Changed in the port: the grouped form uses the shared Islandcast controls. The recorder's
// highlighted field replaces the source's callout, and macOS registration errors appear inline.
// Window mode is a GPUI Kit button group, where the source shows two preview pictures, and the
// shortcut menus list names without glyphs.

//! The app-wide launcher preferences.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariant, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::select::{SelectEvent, SelectItem, SelectState};
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, IndexPath, Selectable, Sizable, WindowExt,
};
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, MouseButton, ScrollHandle, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use islandcast_core::chord::{self, Capture, Chord};

use super::hyper_key;
use islandcast_core::downloads_extras::inline::NumberFormat;
use islandcast_core::launcher::command::Command;
use islandcast_core::launcher::compact_bar::{CompactBar, Edit};
use islandcast_core::settings::anchor::Anchor;
use islandcast_core::settings::general::{
    CalcNumberStyle, EscapeKeyBehavior, PopToRootTimeout, Preferences,
};

use crate::form::{self, Row, metrics, text};
use crate::images::{Images, Weight};
use crate::theme::{self, font, spacing};

/// What the page shows. The app owns every value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Values {
    pub shortcut: Option<Chord>,
    /// Why the last recorded shortcut was not taken.
    pub shortcut_note: Option<SharedString>,
    /// The search sensitivities by title, and the one in force.
    pub sensitivities: Vec<SharedString>,
    pub sensitivity: usize,
    pub ranking_is_empty: bool,
    /// Whether the launcher lists the most-used items while nothing is typed.
    pub shows_suggestions: bool,
    /// Whether the launcher opens as the compact bar rather than the full list.
    pub compact_mode: bool,
    pub compact_bar: CompactBar,
    /// The shortcut options whose feature is off, so the launcher has no such command.
    pub off_commands: Vec<Command>,
    pub preferences: Preferences,
    pub launch_at_login: bool,
    pub login_note: Option<SharedString>,
    pub system_number_format: NumberFormat,
}

/// A change the user asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// A recorded shortcut, or `None` to remove the one there is.
    Shortcut(Option<Chord>),
    /// The recorder started or stopped listening for keys.
    Recording(bool),
    /// An index into `Values::sensitivities`.
    Sensitivity(usize),
    ResetRanking,
    ShowSuggestions(bool),
    CompactMode(bool),
    CompactShortcut(Edit),
    LaunchAtLogin(bool),
    PopToRoot(PopToRootTimeout),
    EscapeBehavior(EscapeKeyBehavior),
    ShowAnimations(bool),
    CalcNumberStyle(CalcNumberStyle),
    HyperKey(hyper_key::Change),
}

pub struct General {
    values: Values,
    recording: bool,
    hyper_key: hyper_key::Section,
    sensitivity: Entity<SelectState<Vec<SharedString>>>,
    pop_to_root: Picker<PopToRootTimeout>,
    escape_behavior: Picker<EscapeKeyBehavior>,
    number_style: Picker<CalcNumberStyle>,
    scroll: ScrollHandle,
    images: Images,
    _subscriptions: [Subscription; 2],
    /// Rows the calculator feature adds under the number format.
    calculator_rows: Option<gpui_kit::AnyView>,
}

impl EventEmitter<Change> for General {}

impl General {
    pub fn new(
        values: Values,
        images: Images,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sensitivity = cx.new(|cx| {
            SelectState::new(
                values.sensitivities.clone(),
                Some(IndexPath::new(values.sensitivity)),
                window,
                cx,
            )
        });
        let picked = cx.subscribe(
            &sensitivity,
            |view, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                let SelectEvent::Confirm(Some(title)) = event else {
                    return;
                };
                if let Some(index) = view.values.sensitivities.iter().position(|s| s == title) {
                    cx.emit(Change::Sensitivity(index));
                }
            },
        );
        // Keys stop arriving when the window is no longer the key one, so a recording ends.
        let resigned = cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.set_recording(false, cx);
            }
        });
        let pop_to_root = picker(
            PopToRootTimeout::ALL
                .map(|value| Choice::new(value, value.title()))
                .into(),
            &values.preferences.pop_to_root_timeout,
            Change::PopToRoot,
            window,
            cx,
        );
        let escape_behavior = picker(
            EscapeKeyBehavior::ALL
                .map(|value| Choice::new(value, value.title()))
                .into(),
            &values.preferences.escape_key_behavior,
            Change::EscapeBehavior,
            window,
            cx,
        );
        let number_style = picker(
            calculator_choices(values.system_number_format),
            &values.preferences.calc_number_style,
            Change::CalcNumberStyle,
            window,
            cx,
        );
        Self {
            values,
            recording: false,
            hyper_key: hyper_key::Section::new(window, cx),
            sensitivity,
            pop_to_root,
            escape_behavior,
            number_style,
            scroll: ScrollHandle::new(),
            images,
            _subscriptions: [picked, resigned],
            calculator_rows: None,
        }
    }

    /// Adds the calculator feature's own rows to the Calculator section.
    pub fn attach_calculator_rows(&mut self, rows: gpui_kit::AnyView) {
        self.calculator_rows = Some(rows);
    }

    pub fn values(&self) -> &Values {
        &self.values
    }

    pub fn is_recording(&self) -> bool {
        self.recording
    }

    /// Shows what the app now holds.
    pub fn set_values(&mut self, values: Values, window: &mut Window, cx: &mut Context<Self>) {
        if values.sensitivity != self.values.sensitivity {
            let index = IndexPath::new(values.sensitivity);
            self.sensitivity.update(cx, |select, cx| {
                select.set_selected_index(Some(index), window, cx);
            });
        }
        let previous = &self.values.preferences;
        let next = &values.preferences;
        if previous.pop_to_root_timeout != next.pop_to_root_timeout {
            self.pop_to_root.update(cx, |state, cx| {
                state.set_selected_value(&next.pop_to_root_timeout, window, cx);
            });
        }
        if previous.escape_key_behavior != next.escape_key_behavior {
            self.escape_behavior.update(cx, |state, cx| {
                state.set_selected_value(&next.escape_key_behavior, window, cx);
            });
        }
        if self.values.system_number_format != values.system_number_format
            || previous.calc_number_style != next.calc_number_style
        {
            self.number_style.update(cx, |state, cx| {
                state.set_items(calculator_choices(values.system_number_format), window, cx);
                state.set_selected_value(&next.calc_number_style, window, cx);
            });
        }
        self.values = values;
        cx.notify();
    }

    /// Updates the Hyper Key section with the app's settings and status.
    pub fn set_hyper_key(
        &mut self,
        snapshot: hyper_key::Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hyper_key.set_snapshot(snapshot, window, cx);
    }

    /// The General page's scroll, also used to frame offscreen Settings captures.
    pub fn scroll_handle(&self) -> &ScrollHandle {
        &self.scroll
    }

    fn set_recording(&mut self, recording: bool, cx: &mut Context<Self>) {
        if self.recording == recording {
            return;
        }
        self.recording = recording;
        cx.emit(Change::Recording(recording));
        cx.notify();
    }

    /// Stops a recording that is under way, as when the window is put away.
    pub fn stop_recording(&mut self, cx: &mut Context<Self>) {
        self.set_recording(false, cx);
    }

    /// A key was pressed in the window. Returns whether the recorder took it: while it records
    /// it takes every key, so nothing is typed elsewhere.
    pub fn key_pressed(&mut self, chord: Chord, cx: &mut Context<Self>) -> bool {
        if !self.recording {
            return false;
        }
        match chord::capture(chord) {
            Capture::Ignore => {}
            Capture::Cancel => self.set_recording(false, cx),
            Capture::Clear => {
                cx.emit(Change::Shortcut(None));
                self.set_recording(false, cx);
            }
            Capture::Bind(chord) => {
                cx.emit(Change::Shortcut(Some(chord)));
                self.set_recording(false, cx);
            }
        }
        true
    }

    fn recorder(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let content: AnyElement = match self.values.shortcut {
            Some(chord) => {
                let clear = self.images.symbol(
                    "xmark.circle.fill",
                    11.0,
                    Weight::Regular,
                    theme::text_tertiary(),
                    metrics::RECORDER_KEY_CAP,
                );
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(form::recorder_key_caps(
                        &self.hyper_key.snapshot.preferences.keycaps(chord),
                    ))
                    .child(
                        div()
                            .id("clear-show-launcher")
                            .absolute()
                            .right_0()
                            .rounded_full()
                            .bg(theme::menu_surface())
                            .invisible()
                            .group_hover("recorder", |style| style.visible())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.emit(Change::Shortcut(None));
                                }),
                            )
                            .child(clear)
                            .test_support(),
                    )
                    .into_any_element()
            }
            None => text(
                if self.recording {
                    "Waiting for a shortcut…"
                } else {
                    "Record Hotkey"
                },
                font::KEY_CAP,
                theme::text_secondary(),
            )
            .into_any_element(),
        };
        form::field_well(true)
            .id("record-show-launcher")
            .group("recorder")
            .cursor_pointer()
            // The source says it is waiting in a callout beside the field; here the field's
            // own edge does.
            .when(self.recording, |this| this.border_color(theme::white(0.45)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    // The page's own handler would read this click as one outside the field.
                    cx.stop_propagation();
                    let recording = !view.recording;
                    view.set_recording(recording, cx);
                }),
            )
            .child(content)
            .test_support()
            .into_any_element()
    }

    fn general_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut login = self.toggle(
            "launch-at-login",
            "Launch at login",
            self.values.launch_at_login,
            Change::LaunchAtLogin,
            cx,
        );
        if let Some(note) = &self.values.login_note {
            login = login.subtitle(note.clone());
        }
        let pop = Row::new("Pop to Root Search")
            .subtitle("After the launcher closes.")
            .trailing(form::popup(
                &self.pop_to_root,
                "pop-to-root",
                "Pop to Root Search",
                metrics::FIELD_WIDTH * 2.0,
            ));
        let escape = Row::new("Escape Key Behavior")
            .subtitle("When the search field is empty.")
            .trailing(form::popup(
                &self.escape_behavior,
                "escape-behavior",
                "Escape Key Behavior",
                metrics::FIELD_WIDTH * 2.0 + metrics::ROW_PADDING,
            ));
        form::section(
            Some("General"),
            vec![login.build(), pop.build(), escape.build()],
        )
    }

    fn toggle(
        &self,
        id: &'static str,
        label: &'static str,
        value: bool,
        change: fn(bool) -> Change,
        cx: &mut Context<Self>,
    ) -> Row {
        let this = cx.weak_entity();
        Row::new(label).trailing(form::switch(id, label, value, move |enabled, _, cx| {
            this.update(cx, |_, cx| cx.emit(change(enabled))).ok();
        }))
    }

    /// Compact or Expanded. While expanded, a search for the Compact Shortcuts section, which
    /// is not drawn then, lands here.
    fn window_mode(&self, cx: &mut Context<Self>) -> AnyElement {
        let compact = self.values.compact_mode;
        // Each option carries its own action, as in the source: GPUI Kit's group callback
        // misses a press of Return or Space.
        let mode = |id: &'static str, label: &'static str, choose: bool| {
            let this = cx.weak_entity();
            Button::new(id)
                .label(label)
                .selected(compact == choose)
                .on_click(move |_, _, cx| {
                    this.update(cx, |_, cx| cx.emit(Change::CompactMode(choose)))
                        .ok();
                })
        };
        let modes = ButtonGroup::new("window-mode")
            .outline()
            .small()
            .child(mode("window-mode-compact", "Compact", true))
            .child(mode("window-mode-expanded", "Expanded", false));
        Row::new("Window mode")
            .subtitle("Choose how the launcher opens.")
            .stands_for((!compact).then_some(Anchor::GENERAL_COMPACT_SHORTCUTS.title()))
            .trailing(modes)
            .build()
    }

    /// One row per shortcut, with a menu to swap it and buttons to move and remove it, then
    /// the menu that adds one.
    fn compact_shortcuts(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let bar = self.values.compact_bar.clone();
        let commands = bar.commands();
        let mut rows: Vec<AnyElement> = commands
            .iter()
            .map(|&command| {
                let edit = |id: &'static str, label: &'static str, icon, edit, disabled| {
                    let this = cx.weak_entity();
                    Button::new(format!("{id}:{}", command.id()))
                        .ghost()
                        .small()
                        .icon(icon)
                        .tooltip(label)
                        .accessibility_label(label)
                        .disabled(disabled)
                        .on_click(move |_, _, cx| {
                            this.update(cx, |_, cx| cx.emit(Change::CompactShortcut(edit)))
                                .ok();
                        })
                };
                let remove = edit(
                    "compact-shortcut-remove",
                    "Remove",
                    Icon::new(IconName::Minus).text_color(cx.theme().danger),
                    Edit::Remove(command),
                    false,
                );
                let up = edit(
                    "compact-shortcut-up",
                    "Move Up",
                    Icon::new(IconName::ChevronUp),
                    Edit::MoveUp(command),
                    commands.first() == Some(&command),
                );
                let down = edit(
                    "compact-shortcut-down",
                    "Move Down",
                    Icon::new(IconName::ChevronDown),
                    Edit::MoveDown(command),
                    commands.last() == Some(&command),
                );
                let label = self.command_label(command);
                let replace = self.options_menu(
                    Button::new(format!("compact-shortcut:{}", command.id()))
                        .ghost()
                        .small()
                        .child(label)
                        .child(Icon::new(IconName::ChevronDown).xsmall()),
                    bar.replacements(command),
                    move |replacement| Edit::Replace(command, replacement),
                    cx,
                );
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::LG))
                    .min_h(px(metrics::ROW_MIN_HEIGHT))
                    .px(px(metrics::ROW_PADDING))
                    .child(replace)
                    .when(self.values.off_commands.contains(&command), |row| {
                        row.child(text("Off", metrics::TITLE_FONT, theme::text_secondary()))
                    })
                    .child(div().flex_1())
                    .child(up)
                    .child(down)
                    .child(remove)
                    .into_any_element()
            })
            .collect();
        let add = self.options_menu(
            Button::new("compact-shortcut-add")
                .ghost()
                .small()
                .icon(IconName::Plus)
                .label("Add Shortcut")
                .disabled(bar.is_full()),
            bar.available(),
            Edit::Add,
            cx,
        );
        rows.push(
            div()
                .flex()
                .items_center()
                .min_h(px(metrics::ROW_MIN_HEIGHT))
                .px(px(metrics::ROW_PADDING))
                .child(add)
                .into_any_element(),
        );
        form::section(Some(Anchor::GENERAL_COMPACT_SHORTCUTS.title()), rows)
    }

    /// A command's glyph and name, as a shortcut row shows it.
    fn command_label(&mut self, command: Command) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(spacing::SM))
            .child(self.images.symbol(
                command.sf_symbol(),
                font::KEY_CAP,
                Weight::Regular,
                theme::text_secondary(),
                metrics::RECORDER_KEY_CAP,
            ))
            .child(text(
                command.name(),
                metrics::TITLE_FONT,
                theme::text_primary(),
            ))
            .into_any_element()
    }

    /// `trigger` opening a menu of `options`: the enabled ones, then the ones whose feature is
    /// off under "Off", which stay choosable so the slot is ready once the feature is on.
    fn options_menu(
        &self,
        trigger: Button,
        options: Vec<Command>,
        edit: impl Fn(Command) -> Edit + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let this = cx.weak_entity();
        let (off, on): (Vec<Command>, Vec<Command>) = options
            .into_iter()
            .partition(|command| self.values.off_commands.contains(command));
        let edit = std::rc::Rc::new(edit);
        trigger
            .dropdown_menu(move |menu, _, _| {
                let item = |menu: PopupMenu, command: Command| {
                    let (this, edit) = (this.clone(), edit.clone());
                    menu.item(
                        PopupMenuItem::new(command.name()).on_click(move |_, _, cx| {
                            let edit = edit(command);
                            this.update(cx, |_, cx| cx.emit(Change::CompactShortcut(edit)))
                                .ok();
                        }),
                    )
                };
                let menu = on.iter().fold(menu, |menu, &command| item(menu, command));
                if off.is_empty() {
                    return menu;
                }
                let menu = menu.separator().label("Off");
                off.iter().fold(menu, |menu, &command| item(menu, command))
            })
            .into_any_element()
    }

    fn reset_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.weak_entity();
        Button::new("reset-ranking")
            .label("Reset…")
            .small()
            .outline()
            .disabled(self.values.ranking_is_empty)
            .on_click(move |_, window, cx| {
                let this = this.clone();
                window.open_alert_dialog(cx, move |alert, _, _| {
                    let this = this.clone();
                    alert
                        .confirm()
                        .title("Reset learned launcher ranking?")
                        .description(
                            "Islandcast will relearn your preferred results as you use the launcher.",
                        )
                        .ok_text("Reset Ranking")
                        .ok_variant(ButtonVariant::Danger)
                        .cancel_text("Cancel")
                        .on_ok(move |_, _, cx| {
                            this.update(cx, |_, cx| cx.emit(Change::ResetRanking)).ok();
                            true
                        })
                });
            })
            .into_any_element()
    }
}

impl Render for General {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut show_launcher = Row::new("Show Launcher").trailing(self.recorder(cx));
        if let Some(note) = self.values.shortcut_note.clone() {
            show_launcher = show_launcher.subtitle(note);
        }
        let sensitivity = Row::new("Search sensitivity")
            .subtitle("A lower value allows less exact matches.")
            .trailing(form::popup(
                &self.sensitivity,
                "search-sensitivity",
                "Search sensitivity",
                metrics::FIELD_WIDTH,
            ));
        let suggestions = self
            .toggle(
                "show-suggestions",
                "Show suggestions",
                self.values.shows_suggestions,
                Change::ShowSuggestions,
                cx,
            )
            .subtitle("Shows your most-used items when the search field is empty.");
        let animations = self.toggle(
            "show-animations",
            "Show animations",
            self.values.preferences.animations_enabled,
            Change::ShowAnimations,
            cx,
        );
        let format = Row::new("Number format")
            .subtitle("With a decimal comma, use ; to separate arguments.")
            .trailing(form::popup(
                &self.number_style,
                "calculator-number-style",
                "Number format",
                metrics::FIELD_WIDTH * 2.0,
            ));
        let ranking = Row::new("Learned ranking")
            .subtitle("Learned privately from the results you pick.")
            .trailing(self.reset_button(cx));
        let window_mode = self.window_mode(cx);
        let compact_shortcuts = self.values.compact_mode.then(|| self.compact_shortcuts(cx));
        let mut calculator = vec![format.build()];
        calculator.extend(
            self.calculator_rows
                .clone()
                .map(IntoElement::into_any_element),
        );
        div()
            .size_full()
            // A click anywhere else ends a recording, then goes on to what it landed on.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| view.set_recording(false, cx)),
            )
            .child(form::page(
                "settings-general",
                &self.scroll,
                [
                    form::section(Some("Global Shortcuts"), vec![show_launcher.build()]),
                    self.general_section(cx),
                    form::section(
                        Some(Anchor::GENERAL_APPEARANCE.title()),
                        vec![animations.build(), window_mode],
                    ),
                ]
                .into_iter()
                .chain(compact_shortcuts)
                .chain(self.hyper_key.render(cx))
                .chain([
                    form::section(Some("Calculator"), calculator),
                    form::section(
                        Some("Search"),
                        vec![suggestions.build(), sensitivity.build(), ranking.build()],
                    ),
                ])
                .collect(),
            ))
    }
}

#[derive(Clone)]
struct Choice<T> {
    value: T,
    label: SharedString,
}

impl<T> Choice<T> {
    fn new(value: T, label: impl Into<SharedString>) -> Self {
        Self {
            value,
            label: label.into(),
        }
    }
}

impl<T: Clone + PartialEq> SelectItem for Choice<T> {
    type Value = T;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &T {
        &self.value
    }
}

type Picker<T> = Entity<SelectState<Vec<Choice<T>>>>;

fn picker<T: Clone + PartialEq + 'static>(
    items: Vec<Choice<T>>,
    selected: &T,
    change: fn(T) -> Change,
    window: &mut Window,
    cx: &mut Context<General>,
) -> Picker<T> {
    let index = items.iter().position(|item| item.value() == selected);
    let picker = cx.new(|cx| SelectState::new(items, index.map(IndexPath::new), window, cx));
    cx.subscribe(
        &picker,
        move |_, _, event: &SelectEvent<Vec<Choice<T>>>, cx| {
            if let SelectEvent::Confirm(Some(value)) = event {
                cx.emit(change(value.clone()));
            }
        },
    )
    .detach();
    picker
}

fn calculator_choices(system_format: NumberFormat) -> Vec<Choice<CalcNumberStyle>> {
    CalcNumberStyle::ALL
        .into_iter()
        .map(|style| {
            let format = match style {
                CalcNumberStyle::System => system_format,
                CalcNumberStyle::English => NumberFormat::ENGLISH,
            };
            Choice::new(
                style,
                format!("{} ({})", style.title(), format.localized("1,234,567.89")),
            )
        })
        .collect()
}

// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Settings/Panes/GeneralSettingsView.swift and
// Tinycast/Features/HotKeys/UI/ShortcutRecorder.swift. AGPL-3.0-or-later.
//
// Changed in the port: the grouped form uses the shared Islandcast controls. The recorder's
// highlighted field replaces the source's callout, and macOS registration errors appear inline.

//! The app-wide launcher preferences.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonVariant};
use gpui_kit::component::select::{Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::{Disableable, IndexPath, Sizable, WindowExt};
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, MouseButton, ScrollHandle, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use islandcast_core::chord::{self, Capture, Chord};

use islandcast_core::launcher::calc::number_format::NumberFormat;
use islandcast_core::settings::general::{
    CalcNumberStyle, EscapeKeyBehavior, PopToRootTimeout, Preferences,
};

use crate::form::{self, Row, metrics, text};
use crate::images::{Images, Weight};
use crate::theme::{self, font};

/// What the page shows. The app owns every value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Values {
    pub shortcut: Option<Chord>,
    /// Why the last recorded shortcut was not taken.
    pub shortcut_note: Option<SharedString>,
    pub shows_suggestions: bool,
    /// The search sensitivities by title, and the one in force.
    pub sensitivities: Vec<SharedString>,
    pub sensitivity: usize,
    pub ranking_is_empty: bool,
    pub preferences: Preferences,
    pub launch_at_login: bool,
    pub login_note: Option<SharedString>,
    pub system_number_format: NumberFormat,
    /// ID and title for each enabled keyboard input source.
    pub input_sources: Vec<(String, String)>,
}

/// A change the user asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// A recorded shortcut, or `None` to remove the one there is.
    Shortcut(Option<Chord>),
    /// The recorder started or stopped listening for keys.
    Recording(bool),
    ShowsSuggestions(bool),
    /// An index into `Values::sensitivities`.
    Sensitivity(usize),
    ResetRanking,
    LaunchAtLogin(bool),
    ShowInMenuBar(bool),
    PopToRoot(PopToRootTimeout),
    EscapeBehavior(EscapeKeyBehavior),
    InputSource(Option<String>),
    ShowAnimations(bool),
    CalcNumberStyle(CalcNumberStyle),
}

pub struct General {
    values: Values,
    recording: bool,
    sensitivity: Entity<SelectState<Vec<SharedString>>>,
    pop_to_root: Picker<PopToRootTimeout>,
    escape_behavior: Picker<EscapeKeyBehavior>,
    input_source: Picker<Option<String>>,
    number_style: Picker<CalcNumberStyle>,
    scroll: ScrollHandle,
    images: Images,
    _subscriptions: [Subscription; 2],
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
        let input_source = picker(
            input_choices(&values),
            &values.preferences.input_source,
            Change::InputSource,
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
            sensitivity,
            pop_to_root,
            escape_behavior,
            input_source,
            number_style,
            scroll: ScrollHandle::new(),
            images,
            _subscriptions: [picked, resigned],
        }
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
        if self.values.input_sources != values.input_sources
            || previous.input_source != next.input_source
        {
            self.input_source.update(cx, |state, cx| {
                state.set_items(input_choices(&values), window, cx);
                state.set_selected_value(&next.input_source, window, cx);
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
                    .child(form::recorder_key_caps(&chord.keycaps()))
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
        let menu = self
            .toggle(
                "show-in-menu-bar",
                "Show in menu bar",
                self.values.preferences.show_in_menu_bar,
                Change::ShowInMenuBar,
                cx,
            )
            .subtitle("Shortcuts still work when the menu bar icon is hidden.");
        let pop = Row::new("Pop to Root Search")
            .subtitle("After the launcher closes.")
            .trailing(
                Select::new(&self.pop_to_root)
                    .id("pop-to-root")
                    .accessibility_label("Pop to Root Search")
                    .small()
                    .w(px(150.0)),
            );
        let escape = Row::new("Escape Key Behavior")
            .subtitle("When the search field is empty.")
            .trailing(
                Select::new(&self.escape_behavior)
                    .id("escape-behavior")
                    .accessibility_label("Escape Key Behavior")
                    .small()
                    .w(px(220.0)),
            );
        let mut rows = vec![login.build(), menu.build(), pop.build(), escape.build()];
        if !self.values.input_sources.is_empty() || self.values.preferences.input_source.is_some() {
            rows.push(
                Row::new("Auto-switch input source")
                    .subtitle("While the launcher is open.")
                    .trailing(
                        Select::new(&self.input_source)
                            .id("auto-switch-input-source")
                            .accessibility_label("Auto-switch input source")
                            .small()
                            .w(px(220.0)),
                    )
                    .build(),
            );
        }
        form::section(Some("General"), rows)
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
        let this = cx.weak_entity();
        let mut show_launcher = Row::new("Show Launcher").trailing(self.recorder(cx));
        if let Some(note) = self.values.shortcut_note.clone() {
            show_launcher = show_launcher.subtitle(note);
        }
        let suggestions = Row::new("Show suggestions")
            .subtitle("Shows your most-used items when the search field is empty.")
            .trailing(form::switch(
                "show-suggestions",
                "Show suggestions",
                self.values.shows_suggestions,
                move |shown, _, cx| {
                    this.update(cx, |_, cx| cx.emit(Change::ShowsSuggestions(shown)))
                        .ok();
                },
            ));
        let sensitivity = Row::new("Search sensitivity")
            .subtitle("A lower value allows less exact matches.")
            .trailing(
                Select::new(&self.sensitivity)
                    .id("search-sensitivity")
                    .accessibility_label("Search sensitivity")
                    .small()
                    .w(px(metrics::FIELD_WIDTH)),
            );
        let animations = self.toggle(
            "show-animations",
            "Show animations",
            self.values.preferences.animations_enabled,
            Change::ShowAnimations,
            cx,
        );
        let format = Row::new("Number format")
            .subtitle("With a decimal comma, use ; to separate arguments.")
            .trailing(
                Select::new(&self.number_style)
                    .id("calculator-number-style")
                    .accessibility_label("Number format")
                    .small()
                    .w(px(190.0)),
            );
        let ranking = Row::new("Learned ranking")
            .subtitle("Learned privately from the results you pick.")
            .trailing(self.reset_button(cx));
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
                vec![
                    form::section(Some("Global Shortcuts"), vec![show_launcher.build()]),
                    self.general_section(cx),
                    form::section(Some("Appearance"), vec![animations.build()]),
                    // Hyper Key is inserted here, before Calculator.
                    form::section(Some("Calculator"), vec![format.build()]),
                    form::section(
                        Some("Search"),
                        vec![suggestions.build(), sensitivity.build(), ranking.build()],
                    ),
                ],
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

fn input_choices(values: &Values) -> Vec<Choice<Option<String>>> {
    let mut choices = vec![Choice::new(None, "None")];
    choices.extend(
        values
            .input_sources
            .iter()
            .map(|(id, title)| Choice::new(Some(id.clone()), title.clone())),
    );
    if let Some(id) = &values.preferences.input_source
        && !choices
            .iter()
            .any(|choice| choice.value.as_ref() == Some(id))
    {
        choices.push(Choice::new(Some(id.clone()), id.clone()));
    }
    choices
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

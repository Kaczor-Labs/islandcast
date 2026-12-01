// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Settings/Panes/GeneralSettingsView.swift and
// Tinycast/Features/HotKeys/UI/ShortcutRecorder.swift. AGPL-3.0-or-later.
//
// Changed in the port: only the rows Islandcast has a setting behind are kept: the launcher's
// shortcut and the Search section. The recorder has no callout, so the field's brighter edge
// says it is waiting, and a shortcut macOS refuses is explained under the row's title. The page holds no setting itself: it shows the values the app gives
// it and reports each change.

//! The General page: the launcher's shortcut and how the launcher searches.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonVariant};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{Disableable, IndexPath, Sizable, WindowExt};
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, MouseButton, ScrollHandle, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use islandcast_core::chord::{self, Capture, Chord};

use super::hyper_key;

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
}

/// A change the user asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// A recorded shortcut, or `None` to remove the one there is.
    Shortcut(Option<Chord>),
    /// The recorder started or stopped listening for keys.
    Recording(bool),
    ShowsSuggestions(bool),
    /// An index into `Values::sensitivities`.
    Sensitivity(usize),
    ResetRanking,
    HyperKey(hyper_key::Change),
}

pub struct General {
    values: Values,
    recording: bool,
    hyper_key: hyper_key::Section,
    sensitivity: Entity<SelectState<Vec<SharedString>>>,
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
        Self {
            values,
            recording: false,
            hyper_key: hyper_key::Section::new(window, cx),
            sensitivity,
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
                [form::section(
                    Some("Global Shortcuts"),
                    vec![show_launcher.build()],
                )]
                .into_iter()
                .chain(self.hyper_key.render(cx))
                .chain([form::section(
                    Some("Search"),
                    vec![suggestions.build(), sensitivity.build(), ranking.build()],
                )])
                .collect(),
            ))
    }
}

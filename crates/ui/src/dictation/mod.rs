// Behavior reference: Tinycast/Features/Dictation/Settings/DictationSettingsView.swift
// and Tinycast/Features/Notchcast/DictationIslandScenes.swift.
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable};
use gpui_kit::{
    App, Context, ElementId, EventEmitter, Render, ScrollHandle, Window, div, prelude::*, px,
};
use islandcast_core::chord::Chord;
use islandcast_core::dictation::{Destination, Mode, Phase, Preferences};
use islandcast_core::settings::anchor::Anchor;

use crate::form::{self, Choice, Picker, Row, metrics, picker};
use crate::theme;

#[derive(Clone, Copy, Debug)]
pub enum Change {
    Enabled(bool),
    Mode(Mode),
    Destination(Destination),
    Record,
    Clear,
    ManageModel,
    GrantAccessibility,
}

pub struct Settings {
    preferences: Preferences,
    listening: bool,
    note: Option<String>,
    mode: Picker<Mode>,
    destination: Picker<Destination>,
    scroll: ScrollHandle,
}

impl EventEmitter<Change> for Settings {}

impl Settings {
    pub fn new(preferences: Preferences, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mode = picker(
            vec![
                Choice::new(Mode::Toggle, "Toggle"),
                Choice::new(Mode::Hold, "Hold to Talk"),
            ],
            &preferences.mode,
            Change::Mode,
            window,
            cx,
        );
        let destination = picker(
            vec![
                Choice::new(Destination::Paste, "Paste"),
                Choice::new(Destination::Copy, "Copy"),
                Choice::new(Destination::PasteAndCopy, "Paste and Copy"),
            ],
            &preferences.destination,
            Change::Destination,
            window,
            cx,
        );
        Self {
            preferences,
            listening: false,
            note: None,
            mode,
            destination,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn set_state(
        &mut self,
        preferences: Preferences,
        listening: bool,
        note: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.preferences = preferences;
        self.listening = listening;
        self.note = note;
        cx.notify();
    }

    fn button(
        &self,
        id: &'static str,
        label: impl Into<gpui_kit::SharedString>,
        event: Change,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(id)
            .label(label)
            .small()
            .outline()
            .disabled(!self.preferences.enabled)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(event)))
    }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.preferences.enabled;
        let page = cx.weak_entity();
        let enable = Row::new("Enable Dictation")
            .feature()
            .subtitle("Record and transcribe speech on your Mac.")
            .trailing(form::switch(
                "enable-dictation",
                "Enable Dictation",
                on,
                move |enabled, _, cx| {
                    let _ = page.update(cx, |_, cx| cx.emit(Change::Enabled(enabled)));
                },
            ))
            .build();
        let shortcut_label = if self.listening {
            "Press a shortcut…".into()
        } else {
            self.preferences.shortcut.map_or_else(
                || "Record Shortcut".to_owned(),
                |chord: Chord| chord.keycaps().join(""),
            )
        };
        let shortcut = Row::new("Shortcut")
            .trailing(self.button("dictation-shortcut", shortcut_label, Change::Record, cx))
            .trailing(
                self.button("dictation-clear", "Clear", Change::Clear, cx)
                    .disabled(!on || self.preferences.shortcut.is_none()),
            )
            .build();
        let modes = Row::new("Shortcut behavior")
            .trailing(form::popup(
                &self.mode,
                "dictation-mode",
                "Shortcut behavior",
                metrics::FIELD_WIDTH,
                on,
            ))
            .build();
        let destination = Row::new("Destination")
            .trailing(form::popup(
                &self.destination,
                "dictation-destination",
                "Destination",
                metrics::FIELD_WIDTH * 1.5,
                on,
            ))
            .build();
        let model = Row::new("Transcription Model")
            .subtitle("Parakeet Ultra")
            .trailing(self.button("dictation-model", "Manage Model", Change::ManageModel, cx))
            .build();
        let access = Row::new("Permissions")
            .subtitle("Dictation uses your microphone. Pasting needs Accessibility access.")
            .trailing(self.button(
                "dictation-accessibility",
                "Grant Accessibility",
                Change::GrantAccessibility,
                cx,
            ))
            .build();
        let mut options = vec![shortcut, modes, destination, model, access];
        if let Some(note) = &self.note {
            options.push(Row::new(note.clone()).build());
        }
        form::page(
            ElementId::from("settings-dictation"),
            &self.scroll,
            vec![
                form::section(Some(Anchor::DICTATION.title()), vec![enable]),
                form::gated(
                    on,
                    form::section(Some(Anchor::DICTATION_OPTIONS.title()), options),
                ),
            ],
        )
    }
}

pub fn badge(phase: Phase, cx: &App) -> impl IntoElement {
    let (label, color) = match phase {
        Phase::Recording => ("Recording", cx.theme().danger),
        Phase::Transcribing => ("Transcribing", cx.theme().muted_foreground),
    };
    div()
        .flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap(px(theme::spacing::XS))
        .child(div().size(px(6.0)).rounded_full().bg(color))
        .child(form::text(
            label,
            metrics::TITLE_FONT,
            theme::text_primary(),
        ))
}

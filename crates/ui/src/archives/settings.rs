// Ported from Tinycast, Archives/UI/ArchivesSettingsView.swift and Archives/ArchivesAddon.swift,
// fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use gpui_kit::base::Disableable;
use gpui_kit::component::Sizable;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    AnyElement, Context, ElementId, Entity, EventEmitter, Global, Subscription, Window, div,
    prelude::*, px,
};
use islandcast_core::archives::{Command, Settings};

use crate::form::{self, Row, metrics};

#[derive(Clone, Debug)]
pub enum Change {
    Enabled(bool),
    DefaultApp(bool),
    InPlace(bool),
    Alias(Command, String),
    Visible(Command, bool),
    Record(Command),
    EndRecording,
    ClearHotkey(Command),
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub settings: Settings,
    pub recording: Option<Command>,
    pub error: Option<(Command, String)>,
}

impl Global for Snapshot {}

pub struct SettingsSection {
    alias: Option<(Command, Entity<InputState>, Subscription)>,
    _state: Subscription,
    _activation: Subscription,
}

impl EventEmitter<Change> for SettingsSection {}

impl SettingsSection {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            alias: None,
            _state: cx.observe_global::<Snapshot>(|_, cx| cx.notify()),
            _activation: cx.observe_window_activation(window, |_, window, cx| {
                if !window.is_window_active() {
                    cx.emit(Change::EndRecording);
                }
            }),
        }
    }

    fn setting(
        &self,
        title: &'static str,
        subtitle: &'static str,
        (checked, on): (bool, bool),
        change: fn(bool) -> Change,
        cx: &Context<Self>,
    ) -> AnyElement {
        let this = cx.weak_entity();
        Row::new(title)
            .subtitle(subtitle)
            .feature()
            .gated_switch(
                on,
                form::switch(title, title, checked, move |value, _, cx| {
                    let _ = this.update(cx, |_, cx| cx.emit(change(value)));
                }),
            )
            .build()
    }

    fn alias(&self, command: Command, current: String, on: bool, cx: &Context<Self>) -> AnyElement {
        if let Some((active, input, _)) = &self.alias
            && *active == command
        {
            return Input::new(input)
                .disabled(!on)
                .small()
                .w(px(metrics::FIELD_WIDTH))
                .into_any_element();
        }
        let label = if current.is_empty() {
            "Alias".to_owned()
        } else {
            current.clone()
        };
        Button::new((ElementId::from(command.id()), "alias"))
            .label(label)
            .small()
            .outline()
            .disabled(!on)
            .on_click(cx.listener(move |view, _, window, cx| {
                cx.emit(Change::EndRecording);
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("Alias"));
                input.update(cx, |input, cx| {
                    input.set_value(current.clone(), window, cx);
                    input.focus(window, cx);
                });
                let events =
                    cx.subscribe_in(&input, window, move |view, input, event, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur)
                            && view
                                .alias
                                .as_ref()
                                .is_some_and(|(_, active, _)| active == input)
                        {
                            let value = input.read(cx).value().to_string();
                            view.alias = None;
                            cx.emit(Change::Alias(command, value));
                            window.blur(cx);
                            cx.notify();
                        }
                    });
                view.alias = Some((command, input, events));
                cx.notify();
            }))
            .into_any_element()
    }

    fn command(&self, command: Command, state: &Snapshot, cx: &Context<Self>) -> AnyElement {
        let binding = state.settings.binding(command);
        let on = state.settings.enabled;
        let hotkey = if state.recording == Some(command) {
            "Waiting for a shortcut…".to_owned()
        } else {
            binding.hotkey.map_or_else(
                || "Record Hotkey".to_owned(),
                |chord| chord.keycaps().join(""),
            )
        };
        let this = cx.weak_entity();
        let mut row = Row::new(command.title())
            .trailing(self.alias(command, binding.alias, on, cx))
            .trailing(
                Button::new((ElementId::from(command.id()), "hotkey"))
                    .label(hotkey)
                    .outline()
                    .small()
                    .disabled(!on)
                    .on_click(cx.listener(move |_, _, window, cx| {
                        window.blur(cx);
                        cx.emit(Change::Record(command));
                    })),
            )
            .trailing(
                form::checkbox(
                    (ElementId::from(command.id()), "shown"),
                    "Show in Launcher",
                    binding.visible,
                    move |value, _, cx| {
                        let _ = this.update(cx, |_, cx| cx.emit(Change::Visible(command, value)));
                    },
                )
                .disabled(!on),
            );
        if let Some((_, error)) = state
            .error
            .as_ref()
            .filter(|(target, _)| *target == command)
        {
            row = row.subtitle(error.clone());
        }
        if binding.hotkey.is_some() {
            row = row.trailing(
                Button::new((ElementId::from(command.id()), "clear-hotkey"))
                    .label("Clear")
                    .outline()
                    .small()
                    .disabled(!on)
                    .on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(Change::ClearHotkey(command))),
                    ),
            );
        }
        row.build()
    }
}

impl Render for SettingsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = cx.try_global::<Snapshot>().cloned().unwrap_or_default();
        let settings = &state.settings;
        let mut rows = vec![self.setting(
            "Archives",
            "Extract archives with HatchZip and compress a Finder selection, next to the original.",
            (settings.enabled, true),
            Change::Enabled,
            cx,
        )];
        rows.extend([
            self.setting(
                "Make Islandcast the default app for archives",
                "Off gives the archive types back to Archive Utility.",
                (settings.default_app, settings.enabled),
                Change::DefaultApp,
                cx,
            ),
            self.setting(
                "Extract in place",
                "Remove the archive as its files come out, so it needs space for the files only.",
                (settings.in_place, settings.enabled),
                Change::InPlace,
                cx,
            ),
        ]);
        div()
            .flex()
            .flex_col()
            .gap(px(metrics::SECTION_SPACING))
            .child(form::section(Some("Archives"), rows))
            .child({
                let commands = Command::ALL
                    .into_iter()
                    .map(|command| self.command(command, &state, cx))
                    .collect();
                form::gated(
                    settings.enabled,
                    form::section(Some("Archive Commands"), commands),
                )
            })
            .on_key_down(
                cx.listener(|view, event: &gpui_kit::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" && view.alias.take().is_some() {
                        window.blur(cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
    }
}

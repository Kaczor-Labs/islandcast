// Ported from Tinycast, Tinycast/Features/Emoji/Settings/EmojiSettingsView.swift and Tinycast/Features/Launcher/Settings/FeatureCommandsSection.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.
//! Command bindings and picker appearance for Emoji & Symbols.

use gpui_kit::component::Selectable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    AnyElement, Bounds, Context, Entity, Focusable, FontWeight, KeystrokeEvent, MouseButton,
    ScrollHandle, Subscription, Window, canvas, div, fill, point, prelude::*, px, size,
};
use islandcast_core::chord::{self, Capture, Chord};
use islandcast_core::emoji::{Catalog, Columns, Preferences, Tone};
use islandcast_core::launcher::command::Command;
use islandcast_core::launcher::palette::Effect;

use crate::emoji::Request;
use crate::form::{self, Row, metrics, text};
use crate::images::{Images, Weight};
use crate::launcher::Launcher;
use crate::theme::{self, font, radius, spacing};

const COMMAND: Command = Command::SearchEmoji;
const PREVIEW_SIZE: f32 = 72.0;
const POINTS_PER_CELL: usize = 4;
const TONE_SAMPLE: &str = "👋";

/// The Settings page that owns controls for the picker command and appearance.
pub struct EmojiSettings {
    launcher: Entity<Launcher>,
    alias: Entity<InputState>,
    saved_alias: String,
    recording: bool,
    scroll: ScrollHandle,
    images: Images,
    _subscriptions: [Subscription; 4],
}

impl EmojiSettings {
    /// Connects the page to the same launcher settings and store used by the picker.
    pub fn new(
        launcher: Entity<Launcher>,
        images: Images,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let saved_alias = launcher
            .read(cx)
            .palette()
            .aliases
            .alias(COMMAND.id())
            .unwrap_or_default()
            .to_owned();
        let alias = cx.new(|cx| {
            let mut field = InputState::new(window, cx).placeholder("Add Alias");
            field.set_value(saved_alias.as_str(), window, cx);
            field
        });
        let aliased = cx.subscribe_in(&alias, window, |view, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                view.commit_alias(window, cx);
                window.blur(cx);
            }
            InputEvent::Blur => view.commit_alias(window, cx),
            _ => {}
        });
        let changed = cx.observe_in(&launcher, window, |view, launcher, window, cx| {
            let saved = launcher
                .read(cx)
                .palette()
                .aliases
                .alias(COMMAND.id())
                .unwrap_or_default();
            if saved != view.saved_alias {
                view.saved_alias = saved.to_owned();
                view.alias.update(cx, |alias, cx| {
                    alias.set_value(view.saved_alias.as_str(), window, cx)
                });
            }
            cx.notify();
        });
        let resigned = cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.stop_recording(cx);
            }
        });
        let page = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            page.update(cx, |page, cx| page.alias_key(event, window, cx))
                .ok();
        });
        Self {
            launcher,
            alias,
            saved_alias,
            recording: false,
            scroll: ScrollHandle::new(),
            images,
            _subscriptions: [aliased, changed, resigned, keys],
        }
    }

    fn send(&self, request: Request, cx: &mut Context<Self>) {
        self.launcher.update(cx, |_, cx| cx.emit(request));
    }

    fn alias_key(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        let chord = &event.keystroke;
        let modifiers = chord.modifiers;
        let alias = self.alias.read(cx);
        if !alias.focus_handle(cx).is_focused(window)
            || alias.is_composing()
            || modifiers.platform
            || modifiers.alt
            || modifiers.control
            || modifiers.shift
        {
            return;
        }
        match chord.key.as_str() {
            "escape" => {
                self.alias.update(cx, |alias, cx| {
                    alias.set_value(self.saved_alias.as_str(), window, cx)
                });
                window.blur(cx);
                cx.stop_propagation();
            }
            "tab" => self.commit_alias(window, cx),
            _ => {}
        }
    }

    fn commit_alias(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.alias.read(cx).value();
        if input == self.saved_alias.as_str() {
            return;
        }
        self.saved_alias = self.launcher.update(cx, |launcher, cx| {
            let aliases = &mut launcher.palette_mut().aliases;
            let before = aliases.revision();
            aliases.set_alias(&input, COMMAND.id());
            let saved = aliases.alias(COMMAND.id()).unwrap_or_default().to_owned();
            if aliases.revision() != before {
                cx.emit(Effect::Save);
                cx.notify();
            }
            saved
        });
        if input != self.saved_alias.as_str() {
            self.alias.update(cx, |alias, cx| {
                alias.set_value(self.saved_alias.as_str(), window, cx)
            });
        }
    }

    fn set_recording(&mut self, recording: bool, cx: &mut Context<Self>) {
        if self.recording != recording {
            self.recording = recording;
            self.send(Request::RecordShortcut(recording), cx);
            cx.notify();
        }
    }

    /// Whether this recorder expects the next native key.
    pub fn is_recording(&self) -> bool {
        self.recording
    }

    /// Ends capture when the page or its window loses focus.
    pub fn stop_recording(&mut self, cx: &mut Context<Self>) {
        self.set_recording(false, cx);
    }

    /// Applies native key capture with the same rules as the launcher recorder.
    pub fn key_pressed(&mut self, chord: Chord, cx: &mut Context<Self>) {
        if !self.recording {
            return;
        }
        match chord::capture(chord) {
            Capture::Ignore => return,
            Capture::Cancel => {}
            Capture::Clear => self.send(Request::Shortcut(None), cx),
            Capture::Bind(chord) => self.send(Request::Shortcut(Some(chord)), cx),
        }
        self.stop_recording(cx);
    }

    fn recorder(&mut self, chord: Option<Chord>, cx: &mut Context<Self>) -> AnyElement {
        let content = match chord {
            _ if self.recording => text(
                "Waiting for a shortcut…",
                font::KEY_CAP,
                theme::text_secondary(),
            )
            .into_any_element(),
            None => {
                text("Record Hotkey", font::KEY_CAP, theme::text_secondary()).into_any_element()
            }
            Some(chord) => div()
                .relative()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(spacing::XS))
                .child(form::recorder_key_caps(&chord.keycaps()))
                .child(
                    div()
                        .id("emoji-clear-shortcut")
                        .absolute()
                        .right_0()
                        .invisible()
                        .group_hover("emoji-recorder", |style| style.visible())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|view, _, _, cx| {
                                cx.stop_propagation();
                                view.send(Request::Shortcut(None), cx);
                            }),
                        )
                        .child(self.images.symbol(
                            "xmark.circle.fill",
                            11.0,
                            Weight::Regular,
                            theme::text_tertiary(),
                            14.0,
                        )),
                )
                .into_any_element(),
        };
        form::field_well(true)
            .id("emoji-record-shortcut")
            .group("emoji-recorder")
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    cx.stop_propagation();
                    view.set_recording(!view.recording, cx);
                }),
            )
            .on_mouse_down_out(cx.listener(|view, _, _, cx| view.stop_recording(cx)))
            .child(content)
            .into_any_element()
    }

    fn command_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let launcher = self.launcher.read(cx);
        let visible = launcher.palette().visibility.is_item_visible(COMMAND.id());
        let (chord, note) = launcher.emoji_shortcut();
        let note = note.cloned();
        let launcher = self.launcher.clone();
        let mut row = Row::new(COMMAND.name())
            .icon(
                self.images
                    .tile(COMMAND.sf_symbol(), COMMAND.tint(), metrics::LIST_ICON),
            )
            .label_opacity(if visible {
                1.0
            } else {
                metrics::DISABLED_OPACITY
            })
            .trailing(
                form::field_well(!self.saved_alias.is_empty())
                    .px(px(0.0))
                    .child(
                        Input::new(&self.alias)
                            .id("emoji-command-alias")
                            .aria_label("Alias")
                            .appearance(false)
                            .size_full()
                            .px(px(spacing::SM))
                            .text_size(px(font::KEY_CAP)),
                    ),
            )
            .trailing(self.recorder(chord, cx))
            .trailing(form::checkbox(
                "emoji-command-visible",
                "Show Search Emoji & Symbols in launcher",
                visible,
                move |visible, _, cx| {
                    launcher.update(cx, |launcher, cx| {
                        launcher
                            .palette_mut()
                            .visibility
                            .set_item_visible(visible, COMMAND.id());
                        cx.emit(Effect::Save);
                        cx.notify();
                    });
                },
            ));
        if let Some(note) = note {
            row = row.subtitle(note);
        }
        form::section(Some("Commands"), vec![row.build()])
    }

    fn appearance(&self, preferences: Preferences, cx: &mut Context<Self>) -> AnyElement {
        let columns = div()
            .flex()
            .flex_col()
            .gap(px(spacing::XL))
            .p(px(metrics::ROW_PADDING))
            .child(text(
                "Column Count",
                metrics::TITLE_FONT,
                theme::text_primary(),
            ))
            .child(
                div()
                    .flex()
                    .gap(px(spacing::XL))
                    .children(Columns::ALL.map(|columns| {
                        let selected = columns == preferences.columns;
                        Button::new(("emoji-columns", columns.count()))
                            .ghost()
                            .compact()
                            .selected(selected)
                            .flex_1()
                            .h(px(PREVIEW_SIZE + 22.0))
                            .accessibility_label(format!("{} columns", columns.count()))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(spacing::SM))
                                    .child(preview(columns, selected))
                                    .child(
                                        text(
                                            columns.count().to_string(),
                                            metrics::TITLE_FONT,
                                            if selected {
                                                theme::text_primary()
                                            } else {
                                                theme::text_secondary()
                                            },
                                        )
                                        .when(selected, |label| {
                                            label.font_weight(FontWeight::SEMIBOLD)
                                        }),
                                    ),
                            )
                            .on_click(cx.listener(move |view, _, _, cx| {
                                let current = view.launcher.read(cx).emoji_preferences();
                                view.send(
                                    Request::Preferences(Preferences { columns, ..current }),
                                    cx,
                                );
                            }))
                    })),
            );
        let sample = self
            .launcher
            .read(cx)
            .emoji_catalog()
            .and_then(|catalog: &Catalog| catalog.entry(TONE_SAMPLE));
        let tones = div()
            .flex()
            .items_center()
            .gap(px(spacing::XS))
            .children(Tone::ALL.map(|tone| {
                let glyph = sample.map_or_else(
                    || tone_sample(tone),
                    |entry| entry.display(tone).into_owned(),
                );
                Button::new(("emoji-tone", usize::from(tone as u8)))
                    .ghost()
                    .compact()
                    .selected(tone == preferences.tone)
                    .h(px(metrics::FIELD_HEIGHT))
                    .w(px(25.0))
                    .tooltip(tone.title())
                    .accessibility_label(tone.title())
                    .child(text(glyph, 13.0, theme::text_primary()))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let current = view.launcher.read(cx).emoji_preferences();
                        view.send(Request::Preferences(Preferences { tone, ..current }), cx);
                    }))
            }));
        form::section(
            Some("Appearance"),
            vec![
                columns.into_any_element(),
                Row::new("Emoji Skin Tone").trailing(tones).build(),
            ],
        )
    }
}

fn tone_sample(tone: Tone) -> String {
    [TONE_SAMPLE, "👋🏻", "👋🏼", "👋🏽", "👋🏾", "👋🏿"][usize::from(tone as u8)].into()
}

fn preview(columns: Columns, selected: bool) -> impl IntoElement {
    let color = if selected {
        theme::text_tertiary()
    } else {
        theme::border()
    };
    let subdivisions = columns.count() * POINTS_PER_CELL;
    div()
        .flex_none()
        .size(px(PREVIEW_SIZE))
        .rounded(px(radius::CARD))
        .border_1()
        .border_color(if selected {
            theme::border()
        } else {
            theme::separator()
        })
        .when(selected, |view| view.bg(theme::control_surface()))
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let step = bounds.size.width / subdivisions as f32;
                    let dot = px(1.0 / window.scale_factor());
                    for row in 0..=subdivisions {
                        for column in 0..=subdivisions {
                            let interior_grid_line = |index: usize| {
                                index > 0
                                    && index < subdivisions
                                    && index.is_multiple_of(POINTS_PER_CELL)
                            };
                            if interior_grid_line(column) || interior_grid_line(row) {
                                let origin = bounds.origin
                                    + point(
                                        step * column as f32 - dot / 2.0,
                                        step * row as f32 - dot / 2.0,
                                    );
                                window.paint_quad(fill(Bounds::new(origin, size(dot, dot)), color));
                            }
                        }
                    }
                },
            )
            .size_full(),
        )
}

impl Render for EmojiSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let preferences = self.launcher.read(cx).emoji_preferences();
        let sections = vec![self.command_section(cx), self.appearance(preferences, cx)];
        form::page("settings-emoji", &self.scroll, sections)
    }
}

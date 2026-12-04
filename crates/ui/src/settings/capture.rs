// Ported from the Swift capture reference, Screenshots/UI/ScreenshotsSettingsView.swift and
// ColorPicker/UI/ColorPickerSettingsView.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// AGPL-3.0-or-later.

use gpui_kit::base::Disableable;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::component::{IndexPath, Sizable};
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, MouseButton, ScrollHandle, SharedString,
    TestSupportExt, Window, div, prelude::*, px, rgb,
};
use islandcast_core::capture::{
    Codec, Color, ColorFormat, Command, CommandSettings, Container, Destination, Feature, Hotkey,
    Preferences,
};
use islandcast_core::chord::{self, Capture, Chord};

use crate::form::{self, Row, metrics};
use crate::images::{Images, Weight};
use crate::theme::{self, size};

const DESTINATIONS: [Destination; 3] =
    [Destination::Clipboard, Destination::File, Destination::Both];
const FORMATS: [ColorFormat; 4] = [
    ColorFormat::Hex,
    ColorFormat::Rgb,
    ColorFormat::Hsl,
    ColorFormat::SwiftUi,
];

#[derive(Clone, Debug)]
pub enum Change {
    Feature(Feature, bool),
    Sharing(bool),
    Destination(Destination),
    EditAfterCapture(bool),
    RecordingAudio(bool),
    RecordingMicrophone(bool),
    RecordingCodec(Codec),
    RecordingContainer(Container),
    RecordingFolder,
    Folder,
    Format(ColorFormat),
    Copy(Color),
    Alias(Command, String),
    Visibility(Command, bool),
    Record(bool),
    Shortcut(Command, Option<Hotkey>),
}

#[derive(Clone, Debug, Default)]
pub struct Values {
    pub preferences: Preferences,
    pub commands: Vec<(Command, CommandSettings)>,
    pub recent: Vec<Color>,
}

pub struct CapturePage {
    values: Values,
    images: Images,
    destination: Entity<SelectState<Vec<SharedString>>>,
    format: Entity<SelectState<Vec<SharedString>>>,
    codec: Entity<SelectState<Vec<SharedString>>>,
    container: Entity<SelectState<Vec<SharedString>>>,
    aliases: Vec<(Command, Entity<InputState>)>,
    scroll: ScrollHandle,
    recording: Option<Command>,
}

impl EventEmitter<Change> for CapturePage {}

impl CapturePage {
    pub fn new(
        values: Values,
        images: Images,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let destination = cx.new(|cx| {
            SelectState::new(
                vec![
                    "Clipboard".into(),
                    "File".into(),
                    "Clipboard and file".into(),
                ],
                destination_index(&values.preferences),
                window,
                cx,
            )
        });
        let format = cx.new(|cx| {
            SelectState::new(
                vec![
                    "#RRGGBB".into(),
                    "rgb()".into(),
                    "hsl()".into(),
                    "SwiftUI Color()".into(),
                ],
                format_index(&values.preferences),
                window,
                cx,
            )
        });
        let codec = cx.new(|cx| {
            SelectState::new(
                vec!["H.264".into(), "HEVC".into()],
                codec_index(&values.preferences),
                window,
                cx,
            )
        });
        let container = cx.new(|cx| {
            SelectState::new(
                vec!["MOV".into(), "MP4".into()],
                container_index(&values.preferences),
                window,
                cx,
            )
        });
        cx.subscribe(
            &codec,
            |_, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                if let SelectEvent::Confirm(Some(title)) = event {
                    cx.emit(Change::RecordingCodec(if title.as_str() == "HEVC" {
                        Codec::Hevc
                    } else {
                        Codec::H264
                    }));
                }
            },
        )
        .detach();
        cx.subscribe(
            &container,
            |_, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                if let SelectEvent::Confirm(Some(title)) = event {
                    cx.emit(Change::RecordingContainer(if title.as_str() == "MP4" {
                        Container::Mp4
                    } else {
                        Container::Mov
                    }));
                }
            },
        )
        .detach();
        cx.subscribe(
            &destination,
            |_, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                if let SelectEvent::Confirm(Some(title)) = event {
                    let value = match title.as_str() {
                        "File" => Destination::File,
                        "Clipboard and file" => Destination::Both,
                        _ => Destination::Clipboard,
                    };
                    cx.emit(Change::Destination(value));
                }
            },
        )
        .detach();
        cx.subscribe(
            &format,
            |_, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                if let SelectEvent::Confirm(Some(title)) = event {
                    let value = match title.as_str() {
                        "rgb()" => ColorFormat::Rgb,
                        "hsl()" => ColorFormat::Hsl,
                        "SwiftUI Color()" => ColorFormat::SwiftUi,
                        _ => ColorFormat::Hex,
                    };
                    cx.emit(Change::Format(value));
                }
            },
        )
        .detach();
        cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.set_recording(None, cx);
            }
        })
        .detach();
        let aliases = Command::ALL
            .into_iter()
            .map(|command| {
                let alias = values
                    .commands
                    .iter()
                    .find(|(key, _)| *key == command)
                    .and_then(|(_, settings)| settings.alias.clone())
                    .unwrap_or_default();
                let input = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("Add Alias")
                        .default_value(alias)
                });
                cx.subscribe(&input, move |_, input, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.emit(Change::Alias(command, input.read(cx).value().to_string()));
                    }
                })
                .detach();
                (command, input)
            })
            .collect();

        Self {
            values,
            images,
            destination,
            format,
            codec,
            container,
            aliases,
            scroll: ScrollHandle::new(),
            recording: None,
        }
    }

    pub fn set_values(&mut self, values: Values, window: &mut Window, cx: &mut Context<Self>) {
        self.destination.update(cx, |state, cx| {
            state.set_selected_index(destination_index(&values.preferences), window, cx);
        });
        self.format.update(cx, |state, cx| {
            state.set_selected_index(format_index(&values.preferences), window, cx);
        });
        self.codec.update(cx, |state, cx| {
            state.set_selected_index(codec_index(&values.preferences), window, cx);
        });
        self.container.update(cx, |state, cx| {
            state.set_selected_index(container_index(&values.preferences), window, cx);
        });
        for (command, input) in &self.aliases {
            let alias = values
                .commands
                .iter()
                .find(|(key, _)| key == command)
                .and_then(|(_, settings)| settings.alias.as_deref())
                .unwrap_or("");
            // Preserve a blank draft while the user is in the middle of typing an alias.
            if input.read(cx).value().trim() != alias.trim() {
                input.update(cx, |input, cx| {
                    input.set_value(alias.to_owned(), window, cx)
                });
            }
        }
        self.values = values;
        cx.notify();
    }

    pub fn key_pressed(&mut self, chord: Chord, cx: &mut Context<Self>) {
        let Some(command) = self.recording else {
            return;
        };
        match chord::capture(chord) {
            Capture::Ignore => return,
            Capture::Cancel => {}
            Capture::Clear => cx.emit(Change::Shortcut(command, None)),
            Capture::Bind(chord) => cx.emit(Change::Shortcut(
                command,
                Some(Hotkey {
                    key_code: Some(chord.key_code),
                    modifiers: chord.modifiers.carbon(),
                }),
            )),
        }
        self.set_recording(None, cx);
    }

    pub fn stop_recording(&mut self, cx: &mut Context<Self>) {
        self.set_recording(None, cx);
    }

    fn set_recording(&mut self, command: Option<Command>, cx: &mut Context<Self>) {
        if self.recording.is_some() != command.is_some() {
            cx.emit(Change::Record(command.is_some()));
        }
        self.recording = command;
        cx.notify();
    }

    fn switch(
        &self,
        id: &'static str,
        label: &'static str,
        checked: bool,
        change: impl Fn(bool) -> Change + 'static,
        cx: &mut Context<Self>,
    ) -> gpui_kit::component::switch::Switch {
        let view = cx.weak_entity();
        form::switch(id, label, checked, move |checked, _, cx| {
            view.update(cx, |_, cx| cx.emit(change(checked))).ok();
        })
    }

    fn screenshots(&self, cx: &mut Context<Self>) -> AnyElement {
        let preferences = &self.values.preferences;
        let on = preferences.screenshots;
        let mut rows = vec![
            Row::new("Edit after capture")
                .subtitle("Open each new screenshot in the editor before it is copied or saved.")
                .gated_switch(
                    on,
                    self.switch(
                        "edit-after-capture",
                        "Edit after capture",
                        preferences.edit_after_capture,
                        Change::EditAfterCapture,
                        cx,
                    ),
                )
                .build(),
            form::gated(
                on,
                Row::new("Screenshot destination")
                    .trailing(form::popup(
                        &self.destination,
                        "screenshot-destination",
                        "Screenshot destination",
                        metrics::FIELD_WIDTH + size::MENU_BUTTON,
                        on,
                    ))
                    .build(),
            ),
        ];
        if preferences.destination != Destination::Clipboard || preferences.edit_after_capture {
            let path = preferences
                .screenshot_folder
                .as_deref()
                .map_or_else(|| "Downloads".to_owned(), |path| path.display().to_string());
            rows.push(form::gated(
                on,
                Row::new("Screenshot folder")
                    .subtitle(path)
                    .trailing(
                        Button::new("screenshot-folder")
                            .label("Choose…")
                            .small()
                            .disabled(!on)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Change::Folder))),
                    )
                    .build(),
            ));
        }
        form::section(Some("Screenshots"), rows)
    }

    fn recording_options(&self, cx: &mut Context<Self>) -> AnyElement {
        let options = &self.values.preferences.recording;
        let on = options.enabled;
        let path = options
            .folder
            .as_deref()
            .map_or_else(|| "Desktop".to_owned(), |path| path.display().to_string());
        form::section(
            Some("Screen Recording"),
            vec![
                Row::new("Record system audio")
                    .subtitle("Sound from other apps.")
                    .gated_switch(
                        on,
                        self.switch(
                            "record-system-audio",
                            "Record system audio",
                            options.system_audio,
                            Change::RecordingAudio,
                            cx,
                        ),
                    )
                    .build(),
                Row::new("Record microphone")
                    .subtitle("Asks for Microphone access the first time.")
                    .gated_switch(
                        on,
                        self.switch(
                            "record-microphone",
                            "Record microphone",
                            options.microphone,
                            Change::RecordingMicrophone,
                            cx,
                        ),
                    )
                    .build(),
                form::gated(
                    on,
                    Row::new("Video codec")
                        .subtitle("HEVC files are smaller; H.264 plays everywhere.")
                        .trailing(form::popup(
                            &self.codec,
                            "recording-codec",
                            "Video codec",
                            metrics::FIELD_WIDTH,
                            on,
                        ))
                        .build(),
                ),
                form::gated(
                    on,
                    Row::new("File format")
                        .trailing(form::popup(
                            &self.container,
                            "recording-format",
                            "File format",
                            metrics::FIELD_WIDTH,
                            on,
                        ))
                        .build(),
                ),
                form::gated(
                    on,
                    Row::new("Recording folder")
                        .subtitle(path)
                        .trailing(
                            Button::new("recording-folder")
                                .label("Choose…")
                                .small()
                                .disabled(!on)
                                .on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(Change::RecordingFolder)),
                                ),
                        )
                        .build(),
                ),
            ],
        )
    }

    fn colors(&self, cx: &mut Context<Self>) -> AnyElement {
        let on = self.values.preferences.color_picker;
        let mut rows = vec![
            Row::new("Color format")
                .trailing(form::popup(
                    &self.format,
                    "color-format",
                    "Color format",
                    metrics::FIELD_WIDTH,
                    on,
                ))
                .build(),
        ];
        if !self.values.recent.is_empty() {
            rows.push(Row::new("Recent picks").build());
        }
        for (index, &color) in self.values.recent.iter().enumerate() {
            let [r, g, b] = color.rgb8();
            let value = color.format(self.values.preferences.color_format);
            rows.push(
                Row::new(value.clone())
                    .icon(
                        div()
                            .size(px(metrics::ROW_ICON))
                            .rounded_full()
                            .bg(rgb(u32::from_be_bytes([0, r, g, b])))
                            .into_any_element(),
                    )
                    .trailing(
                        Button::new(("copy-recent-color", index))
                            .label("Copy")
                            .small()
                            .accessibility_label(format!("Copy {value}"))
                            .disabled(!on)
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Change::Copy(color)))),
                    )
                    .build(),
            );
        }
        form::section(Some("Color Picker"), rows)
    }

    fn commands(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let rows = self
            .values
            .commands
            .iter()
            .map(|(command, settings)| {
                let command = *command;
                let (symbol, tint) = command.icon();
                let on = self.values.preferences.enabled(command.feature());
                let listening = self.recording == Some(command);
                let key = settings.hotkey.and_then(chord_from_hotkey);
                let caps = key.map(|key| key.keycaps());
                let content = form::recorder_label(caps.as_deref(), listening);
                let record = form::field_well(true)
                    .id(("record-capture", command as usize))
                    .group("capture-recorder")
                    .relative()
                    .justify_center()
                    .cursor_pointer()
                    .when(listening, |field| field.border_color(theme::white(0.45)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, _, _, cx| {
                            cx.stop_propagation();
                            view.set_recording((!listening).then_some(command), cx);
                        }),
                    )
                    .child(content)
                    .when(key.is_some() && !listening, |field| {
                        let glyph = self.images.symbol(
                            "xmark.circle.fill",
                            11.,
                            Weight::Regular,
                            theme::text_tertiary(),
                            metrics::RECORDER_KEY_CAP,
                        );
                        field.child(
                            div()
                                .id(("clear-capture", command as usize))
                                .absolute()
                                .right_0()
                                .invisible()
                                .rounded_full()
                                .bg(theme::menu_surface())
                                .group_hover("capture-recorder", |style| style.visible())
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |view, _, _, cx| {
                                        cx.stop_propagation();
                                        view.stop_recording(cx);
                                        cx.emit(Change::Shortcut(command, None));
                                    }),
                                )
                                .child(glyph),
                        )
                    });
                let mut row = Row::new(command.title())
                    .icon(self.images.row_tile(symbol, tint, metrics::LIST_ICON))
                    .height(metrics::TABLE_ROW_HEIGHT);
                if !settings.shown {
                    row = row.label_opacity(metrics::DISABLED_OPACITY);
                }
                if let Some((_, input)) = self.aliases.iter().find(|(key, _)| *key == command) {
                    row = row.trailing(
                        form::field_well(true).child(form::alias_editor(input).disabled(!on)),
                    );
                }
                let view = cx.weak_entity();
                let row = row
                    .trailing(record)
                    .trailing(
                        form::checkbox(
                            ("show-capture", command as usize),
                            "Show in launcher",
                            settings.shown,
                            move |shown, _, cx| {
                                view.update(cx, |_, cx| {
                                    cx.emit(Change::Visibility(command, shown))
                                })
                                .ok();
                            },
                        )
                        .label("Show in launcher")
                        .disabled(!on),
                    )
                    .build();
                form::gated(on, row)
            })
            .collect::<Vec<_>>();
        form::section(Some("Commands"), rows)
    }
}

impl Render for CapturePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let preferences = &self.values.preferences;
        let options = [
            (
                "screenshots-enabled",
                Feature::Screenshots,
                "Capture an area, window or display, or copy its text.",
            ),
            (
                "recording-enabled",
                Feature::Recording,
                "Record an area, window or screen, then trim it.",
            ),
            (
                "color-picker-enabled",
                Feature::ColorPicker,
                "Copy a color from anywhere on the screen.",
            ),
        ];
        let mut rows: Vec<_> = options
            .into_iter()
            .map(|(id, feature, subtitle)| {
                Row::new(feature.title())
                    .subtitle(subtitle)
                    .feature()
                    .trailing(self.switch(
                        id,
                        feature.title(),
                        preferences.enabled(feature),
                        move |on| Change::Feature(feature, on),
                        cx,
                    ))
                    .build()
            })
            .collect();
        rows.push(
            Row::new("Show in screenshots and videos")
                .trailing(self.switch(
                    "capture-sharing",
                    "Show in screenshots and videos",
                    preferences.show_own_windows,
                    Change::Sharing,
                    cx,
                ))
                .build(),
        );
        let mut sections = vec![form::section(None, rows)];
        sections.extend([
            self.screenshots(cx),
            self.recording_options(cx),
            form::gated(preferences.color_picker, self.colors(cx)),
        ]);
        if !self.values.commands.is_empty() {
            sections.push(self.commands(cx));
        }
        div()
            .id("capture-settings-body")
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| view.stop_recording(cx)),
            )
            .child(form::page("settings-capture", &self.scroll, sections))
            .test_support()
    }
}

pub fn chord_from_hotkey(hotkey: Hotkey) -> Option<Chord> {
    let mask = hotkey.modifiers;
    Some(Chord {
        key_code: hotkey.key_code?,
        modifiers: chord::Modifiers {
            command: mask & (1 << 8) != 0,
            shift: mask & (1 << 9) != 0,
            option: mask & (1 << 11) != 0,
            control: mask & (1 << 12) != 0,
            function: mask & (1 << 17) != 0,
        },
    })
}

fn destination_index(preferences: &Preferences) -> Option<IndexPath> {
    DESTINATIONS
        .iter()
        .position(|&value| value == preferences.destination)
        .map(IndexPath::new)
}

fn format_index(preferences: &Preferences) -> Option<IndexPath> {
    FORMATS
        .iter()
        .position(|&value| value == preferences.color_format)
        .map(IndexPath::new)
}

fn codec_index(prefs: &Preferences) -> Option<IndexPath> {
    Some(IndexPath::new(usize::from(
        prefs.recording.codec == Codec::Hevc,
    )))
}

fn container_index(prefs: &Preferences) -> Option<IndexPath> {
    Some(IndexPath::new(usize::from(
        prefs.recording.container == Container::Mp4,
    )))
}

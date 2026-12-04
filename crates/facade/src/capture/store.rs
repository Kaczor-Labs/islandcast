// Ported from the Swift capture reference, Screenshots/Service/ScreenshotsModule.swift and
// ColorPicker/Service/ColorPickerModule.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// AGPL-3.0-or-later. Via Islandcast's former crates/app/src/capture.rs.

use std::path::{Path, PathBuf};

use core_rules::Rect;
use core_rules::capture::{
    Cancellation, Capture, Codec, Color, ColorFormat, Command, CommandSettings, Container,
    Destination, Error, Feature, Frozen, Hotkey, Image, Notice, Observation, Output, Preferences,
    Start, Store, System, WindowSharing, order_text, preferred_languages,
};
use core_rules::chord::{Chord, Modifiers};
use core_rules::launcher::palette::Palette;
use core_rules::launcher::stored::{FILE_NAME, Stored};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{INTERNAL, INVALID_ARGUMENT, IcBuf, Status, boundary, frame, frame_with_limit};

/// One screen of dense text stays far below this.
const TEXT_LIMIT: u32 = 1024 * 1024;
const CARBON_MODIFIERS: u32 = (1 << 8) | (1 << 9) | (1 << 11) | (1 << 12) | (1 << 17);

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Read,
    #[serde(rename_all = "camelCase")]
    Preferences {
        screenshots: Option<bool>,
        color_picker: Option<bool>,
        recording_enabled: Option<bool>,
        system_audio: Option<bool>,
        microphone: Option<bool>,
        hevc: Option<bool>,
        container: Option<String>,
        destination: Option<String>,
        edit_after_capture: Option<bool>,
        screenshot_folder: Option<PathBuf>,
        recording_folder: Option<PathBuf>,
        color_format: Option<String>,
        capture_shares_host: Option<bool>,
    },
    Alias {
        id: String,
        alias: String,
    },
    Shown {
        id: String,
        shown: bool,
    },
    #[serde(rename_all = "camelCase")]
    Shortcut {
        id: String,
        key_code: Option<u16>,
        modifiers: u32,
    },
    Color {
        hex: Option<String>,
        rgb: Option<[f64; 3]>,
        #[serde(default)]
        record: bool,
    },
}

/// The host owns the pasteboard, so a copy here only lets the session rules run.
struct HostClipboard;

impl System for HostClipboard {
    fn request_screen_access(&self) -> bool {
        false
    }

    fn editor_seed(&self) -> Result<u64, Error> {
        Err(Error::Inactive)
    }

    fn screen(&self, _: WindowSharing, _: &Cancellation) -> Result<Image, Error> {
        Err(Error::Inactive)
    }

    fn freeze(&self, _: WindowSharing, _: &Cancellation) -> Result<Frozen, Error> {
        Err(Error::Inactive)
    }

    fn warm_recognizer(&self) {}

    fn recognize(&self, _: &Image, _: &Cancellation) -> Result<Vec<Observation>, Error> {
        Err(Error::Inactive)
    }

    fn copy_png(&self, _: &[u8]) -> Result<(), Error> {
        Err(Error::Inactive)
    }

    fn copy_text(&self, _: &str) -> Result<(), Error> {
        Ok(())
    }

    fn open_screen_privacy(&self) {}

    fn downloads(&self) -> Option<PathBuf> {
        None
    }

    fn screenshot_stem(&self) -> String {
        String::new()
    }
}

fn chord(hotkey: Hotkey) -> Option<Chord> {
    let mask = hotkey.modifiers;
    Some(Chord {
        key_code: hotkey.key_code?,
        modifiers: Modifiers {
            command: mask & (1 << 8) != 0,
            shift: mask & (1 << 9) != 0,
            option: mask & (1 << 11) != 0,
            control: mask & (1 << 12) != 0,
            function: mask & (1 << 17) != 0,
        },
    })
}

/// Put the enabled, shown capture commands in the launcher with their aliases and keycaps.
pub(crate) fn populate(store: &Store, palette: &mut Palette) {
    let Ok(preferences) = store.preferences() else {
        return;
    };
    let mut entries = Vec::new();
    let mut hotkeys = Vec::new();
    for command in Command::ALL {
        let Ok(settings) = store.command(command) else {
            continue;
        };
        if let Some(chord) = settings.hotkey.and_then(chord) {
            hotkeys.push((command.id().to_owned(), chord.keycaps()));
        }
        palette
            .aliases
            .set_alias(settings.alias.as_deref().unwrap_or(""), command.id());
        palette
            .visibility
            .set_item_visible(settings.shown, command.id());
        if preferences.enabled(command.feature()) && settings.shown {
            entries.push(command.entry());
        }
    }
    palette
        .index
        .replace_commands(|id| Command::from_id(id).is_some(), entries);
    palette.replace_hotkey_caps(|id| Command::from_id(id).is_some(), hotkeys);
}

/// Whether a capture command's shortcut already uses this chord. A folder that never held capture
/// settings owns none, and the check leaves it untouched.
pub(crate) fn owns_chord(data: &Path, proposed: Chord) -> bool {
    data.join("capture.sqlite3").is_file()
        && Store::open(data).is_ok_and(|store| {
            Command::ALL.into_iter().any(|command| {
                store
                    .command(command)
                    .ok()
                    .and_then(|settings| settings.hotkey)
                    .and_then(chord)
                    == Some(proposed)
            })
        })
}

pub(super) fn preferences_value(preferences: &Preferences, data: &Path) -> Value {
    let island_shares = std::fs::read_to_string(data.join(FILE_NAME))
        .ok()
        .is_none_or(|json| {
            Stored::from_json(&json)
                .preferences
                .island_shows_in_captures
        });
    json!({
        "screenshots": preferences.screenshots,
        "colorPicker": preferences.color_picker,
        "shareHost": preferences.show_own_windows && island_shares,
        "captureSharesHost": preferences.show_own_windows,
        "editAfterCapture": preferences.edit_after_capture,
        "screenshotFolder": preferences.screenshot_folder,
        "destination": match preferences.destination {
            Destination::Clipboard => "clipboard",
            Destination::File => "file",
            Destination::Both => "both",
        },
        "colorFormat": match preferences.color_format {
            ColorFormat::Hex => "hex",
            ColorFormat::Rgb => "rgb",
            ColorFormat::Hsl => "hsl",
            ColorFormat::SwiftUi => "swiftui",
        },
        "recordingEnabled": preferences.recording.enabled,
        "systemAudio": preferences.recording.system_audio,
        "microphone": preferences.recording.microphone,
        "hevc": preferences.recording.codec == Codec::Hevc,
        "container": preferences.recording.container.extension(),
        "recordingFolder": preferences.recording.folder,
    })
}

fn color_value(color: Color, format: ColorFormat) -> Value {
    json!({ "hex": color.format(ColorFormat::Hex), "text": color.format(format), "rgb": color.rgb8() })
}

fn folder(path: PathBuf) -> Result<PathBuf, Status> {
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(INVALID_ARGUMENT)
    }
}

fn edit(
    session: &Capture,
    id: &str,
    change: impl FnOnce(&mut CommandSettings),
) -> Result<(), Status> {
    let command = Command::from_id(id).ok_or(INVALID_ARGUMENT)?;
    let store = session.store();
    let mut settings = store.command(command).map_err(|_| INTERNAL)?;
    change(&mut settings);
    store.save_command(command, &settings).map_err(|_| INTERNAL)
}

fn apply(session: &mut Capture, request: Request) -> Result<Option<Color>, Status> {
    match request {
        Request::Read => {}
        Request::Preferences {
            screenshots,
            color_picker,
            recording_enabled,
            system_audio,
            microphone,
            hevc,
            container,
            destination,
            edit_after_capture,
            screenshot_folder,
            recording_folder,
            color_format,
            capture_shares_host,
        } => {
            let mut next = session.preferences().clone();
            let set = |slot: &mut bool, value: Option<bool>| {
                if let Some(value) = value {
                    *slot = value;
                }
            };
            set(&mut next.screenshots, screenshots);
            set(&mut next.color_picker, color_picker);
            set(&mut next.recording.enabled, recording_enabled);
            set(&mut next.recording.system_audio, system_audio);
            set(&mut next.recording.microphone, microphone);
            set(&mut next.edit_after_capture, edit_after_capture);
            set(&mut next.show_own_windows, capture_shares_host);
            if let Some(hevc) = hevc {
                next.recording.codec = if hevc { Codec::Hevc } else { Codec::H264 };
            }
            if let Some(container) = container {
                next.recording.container = match container.as_str() {
                    "mov" => Container::Mov,
                    "mp4" => Container::Mp4,
                    _ => return Err(INVALID_ARGUMENT),
                };
            }
            if let Some(destination) = destination {
                next.destination = match destination.as_str() {
                    "clipboard" => Destination::Clipboard,
                    "file" => Destination::File,
                    "both" => Destination::Both,
                    _ => return Err(INVALID_ARGUMENT),
                };
            }
            if let Some(format) = color_format {
                next.color_format = match format.as_str() {
                    "hex" => ColorFormat::Hex,
                    "rgb" => ColorFormat::Rgb,
                    "hsl" => ColorFormat::Hsl,
                    "swiftui" => ColorFormat::SwiftUi,
                    _ => return Err(INVALID_ARGUMENT),
                };
            }
            if let Some(path) = screenshot_folder {
                next.screenshot_folder = Some(folder(path)?);
            }
            if let Some(path) = recording_folder {
                next.recording.folder = Some(folder(path)?);
            }
            session.update_preferences(next).map_err(|_| INTERNAL)?;
        }
        Request::Alias { id, alias } => {
            edit(session, &id, |settings| settings.alias = Some(alias))?;
        }
        Request::Shown { id, shown } => edit(session, &id, |settings| settings.shown = shown)?,
        Request::Shortcut {
            id,
            key_code,
            modifiers,
        } => {
            let hotkey = key_code.map(|code| Hotkey {
                key_code: Some(code),
                modifiers,
            });
            if modifiers & !CARBON_MODIFIERS != 0
                || hotkey.is_some_and(|key| !chord(key).is_some_and(Chord::is_valid))
            {
                return Err(INVALID_ARGUMENT);
            }
            edit(session, &id, |settings| settings.hotkey = hotkey)?;
        }
        Request::Color { hex, rgb, record } => {
            let color = match (hex, rgb) {
                (Some(hex), None) => Color::from_hex(&hex),
                (None, Some(rgb)) => Color::from_srgb(rgb),
                _ => None,
            }
            .ok_or(INVALID_ARGUMENT)?;
            let result = if record {
                match session.run(Command::PickColor, &HostClipboard) {
                    Ok(Start::Sample(job)) => session
                        .finish_color(job, Ok(Some(color)), &HostClipboard)
                        .map(|output| matches!(output, Output::Notice(Notice::Color { .. }))),
                    Ok(_) => Ok(false),
                    Err(error) => Err(error),
                }
            } else {
                session.copy_recent(color, &HostClipboard).map(|_| true)
            };
            return match result {
                Ok(true) => Ok(Some(color)),
                Ok(false) | Err(Error::Off(_)) => Ok(None),
                Err(_) => Err(INTERNAL),
            };
        }
    }
    Ok(None)
}

/// # Safety
/// Nonempty inputs must be readable. The output must be writable and disjoint.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_capture_store(
    path: *const u8,
    path_len: u32,
    json: *const u8,
    len: u32,
    out: *mut IcBuf,
) -> Status {
    boundary(|| {
        // SAFETY: The caller lends a writable output disjoint from both inputs.
        let out = unsafe { out.as_mut() }.ok_or(INVALID_ARGUMENT)?;
        *out = IcBuf::default();
        // SAFETY: Nonempty inputs stay readable for this call.
        let path = crate::path_from_bytes(unsafe { frame(path, path_len) }?)?;
        // SAFETY: Nonempty inputs stay readable for this call.
        let request =
            serde_json::from_slice(unsafe { frame(json, len) }?).map_err(|_| INVALID_ARGUMENT)?;
        let mut session = Store::open(path)
            .map_err(Error::from)
            .and_then(Capture::new)
            .map_err(|_| INTERNAL)?;
        let color = apply(&mut session, request)?;
        let preferences = session.preferences();
        let store = session.store();
        let commands = Command::ALL
            .into_iter()
            .map(|command| {
                let settings = store.command(command).map_err(|_| INTERNAL)?;
                let key = settings.hotkey.and_then(chord);
                Ok(json!({
                    "id": command.id(), "title": command.title(), "symbol": command.icon().0,
                    "feature": match command.feature() {
                        Feature::Screenshots => "screenshots",
                        Feature::Recording => "recording",
                        Feature::ColorPicker => "colorPicker",
                    },
                    "enabled": preferences.enabled(command.feature()),
                    "alias": settings.alias, "shown": settings.shown,
                    "keyCode": key.map(|key| key.key_code),
                    "modifiers": key.and(settings.hotkey).map(|key| key.modifiers),
                    "keycaps": key.map(Chord::keycaps),
                }))
            })
            .collect::<Result<Vec<_>, Status>>()?;
        let recent: Vec<_> = store
            .recent_colors()
            .map_err(|_| INTERNAL)?
            .into_iter()
            .map(|color| color_value(color, preferences.color_format))
            .collect();
        let state = json!({
            "preferences": preferences_value(preferences, path),
            "commands": commands,
            "recent": recent,
            "color": color.map(|color| color_value(color, preferences.color_format)),
        });
        *out = IcBuf::from_bytes(serde_json::to_vec(&state).map_err(|_| INTERNAL)?)?;
        Ok(())
    })
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum TextRequest {
    Languages {
        preferred: Vec<String>,
        supported: Vec<String>,
    },
    Order {
        observations: Vec<Seen>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Seen {
    text: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// # Safety
/// A nonempty input must be readable. The output must be writable and disjoint.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_capture_text(
    json: *const u8,
    len: u32,
    out: *mut IcBuf,
) -> Status {
    boundary(|| {
        // SAFETY: The caller lends a writable output disjoint from the input.
        let out = unsafe { out.as_mut() }.ok_or(INVALID_ARGUMENT)?;
        *out = IcBuf::default();
        // SAFETY: A nonempty input stays readable for this call.
        let input = unsafe { frame_with_limit(json, len, TEXT_LIMIT) }?;
        let reply = match serde_json::from_slice(input).map_err(|_| INVALID_ARGUMENT)? {
            TextRequest::Languages {
                preferred,
                supported,
            } => json!(preferred_languages(&preferred, &supported)),
            TextRequest::Order { observations } => {
                let text = order_text(
                    observations
                        .into_iter()
                        .map(|seen| Observation {
                            text: seen.text,
                            bounds: Rect {
                                x: seen.x,
                                y: seen.y,
                                width: seen.width,
                                height: seen.height,
                            },
                        })
                        .collect(),
                );
                json!({ "first": text.lines().next(), "text": text })
            }
        };
        *out = IcBuf::from_bytes_bounded(
            serde_json::to_vec(&reply).map_err(|_| INTERNAL)?,
            TEXT_LIMIT as usize,
        )?;
        Ok(())
    })
}

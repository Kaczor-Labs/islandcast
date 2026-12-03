use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;
use std::time::Duration;

use core_rules::Rect;
use core_rules::capture::editor::{
    Blur, Editor, Key, KeyAction, KeyEvent, Modifiers, PaintColor, Stroke, Text, TextStyle, Tool,
};
use core_rules::capture::{Error, Image, Point, gesture_pixels};
use serde::{Deserialize, Serialize};

use crate::shell::IcRect;
use crate::worker::media::read_image;
use crate::{INTERNAL, INVALID_ARGUMENT, IcBuf, PANIC, Status, boundary, frame};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct IcCrop {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

/// # Safety
/// The output must be writable and disjoint. A tap returns zero dimensions.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_capture_crop(
    display: IcRect,
    width: u32,
    height: u32,
    start_x: f64,
    start_y: f64,
    end_x: f64,
    end_y: f64,
    out: *mut IcCrop,
) -> Status {
    boundary(|| {
        // SAFETY: The caller grants exclusive access to a writable output slot.
        let out = unsafe { out.as_mut() }.ok_or(INVALID_ARGUMENT)?;
        *out = IcCrop::default();
        let pixels = gesture_pixels(
            display.into(),
            (width, height),
            Point {
                x: start_x,
                y: start_y,
            },
            Point { x: end_x, y: end_y },
        )
        .map_err(|_| INVALID_ARGUMENT)?;
        if let Some(pixels) = pixels {
            *out = IcCrop {
                x: pixels.x,
                y: pixels.y,
                width: pixels.width,
                height: pixels.height,
            };
        }
        Ok(())
    })
}

type ImageVisit = extern "C" fn(*mut c_void, *const u8, u32, u32, f64);
type TextRaster =
    extern "C" fn(*const u8, u32, f64, f64, f64, f64, *mut u8, u32, u32, *mut f64, *mut f64) -> i32;

pub(super) struct IcCaptureEditor(Editor);

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Open {
        source: PathBuf,
        width: u32,
        height: u32,
        scale: f64,
        seed: u64,
    },
    Close,
    Tool {
        number: u32,
    },
    Style {
        color: usize,
        stroke: usize,
        blur: usize,
        text_size: u32,
    },
    Down {
        x: f64,
        y: f64,
    },
    Move {
        x: f64,
        y: f64,
    },
    Up {
        x: f64,
        y: f64,
        distance: f64,
    },
    Text {
        value: String,
    },
    Key {
        key: String,
        modifiers: u8,
        source: Option<i64>,
        pointer_ms: Option<u64>,
        #[serde(rename = "repeat")]
        repeated: bool,
    },
    CommitText,
    Delete,
    Deselect,
    ApplyCrop,
    Undo,
    Redo,
    Preview {
        width: u32,
        height: u32,
    },
    Render,
}

#[derive(Serialize)]
struct State<'a> {
    key_action: Option<&'static str>,
    width: u32,
    height: u32,
    scale: f64,
    undo: bool,
    redo: bool,
    dirty: bool,
    selected: bool,
    tool: usize,
    crop: Option<[f64; 4]>,
    text: Option<([f64; 4], &'a str)>,
}

struct Raster(Option<TextRaster>);

impl Text for Raster {
    fn measure(&self, text: &str, style: TextStyle) -> (f64, f64) {
        let (mut width, mut height) = (0.0, 0.0);
        let [red, green, blue] = style.rgb;
        if let Some(raster) = self.0 {
            let code = raster(
                text.as_ptr(),
                text.len() as u32,
                style.size,
                red,
                green,
                blue,
                ptr::null_mut(),
                0,
                0,
                &mut width,
                &mut height,
            );
            if code == 0 && width.is_finite() && height.is_finite() {
                return (width.max(0.0), height.max(0.0));
            }
        }
        (0.0, 0.0)
    }

    fn draw(&self, text: &str, style: TextStyle, limit: (u32, u32)) -> Result<Image, Error> {
        let raster = self.0.ok_or(Error::Capture)?;
        let (width, height) = self.measure(text, style);
        let width = ((width.ceil() as u32).saturating_add(4)).clamp(1, limit.0.max(1));
        let height = (height.ceil() as u32).clamp(1, limit.1.max(1));
        let len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(Error::Capture)?;
        let mut pixels = vec![0; len];
        let [red, green, blue] = style.rgb;
        let (mut measured_width, mut measured_height) = (0.0, 0.0);
        let code = raster(
            text.as_ptr(),
            text.len() as u32,
            style.size,
            red,
            green,
            blue,
            pixels.as_mut_ptr(),
            width,
            height,
            &mut measured_width,
            &mut measured_height,
        );
        if code != 0 {
            return Err(Error::Capture);
        }
        Image::new(width, height, 1.0, pixels)
    }
}

/// # Safety
/// Handle storage is writable, starts null and is used serially. All other pointers follow the
/// facade's buffer rules. The synchronous callbacks must not re-enter or retain borrowed buffers.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_capture_edit(
    handle: *mut *mut IcCaptureEditor,
    json: *const u8,
    len: u32,
    raster: Option<TextRaster>,
    visit: Option<ImageVisit>,
    context: *mut c_void,
    out: *mut IcBuf,
) -> Status {
    let status = boundary(|| {
        // SAFETY: Exclusive output and handle slots are part of the call contract.
        let out = unsafe { out.as_mut() }.ok_or(INVALID_ARGUMENT)?;
        *out = IcBuf::default();
        // SAFETY: The slots are disjoint and the input range stays live until return.
        let handle = unsafe { handle.as_mut() }.ok_or(INVALID_ARGUMENT)?;
        let input = unsafe { frame(json, len) }?;
        let request = serde_json::from_slice(input).map_err(|_| INVALID_ARGUMENT)?;
        match request {
            Request::Open {
                source,
                width,
                height,
                scale,
                seed,
            } if handle.is_null() => {
                let image =
                    read_image(&source, width, height, scale).map_err(|_| INVALID_ARGUMENT)?;
                let mut editor = Editor::new(image);
                editor.set_blur_seed(seed);
                *out = state(&editor, None)?;
                *handle = Box::into_raw(Box::new(IcCaptureEditor(editor)));
            }
            Request::Open { .. } => return Err(INVALID_ARGUMENT),
            Request::Close => close(handle),
            action => {
                // SAFETY: A non-null handle comes from Open and is exclusively borrowed.
                let editor = &mut unsafe { handle.as_mut() }.ok_or(INVALID_ARGUMENT)?.0;
                let key_action = if let Request::Key {
                    key,
                    modifiers,
                    source,
                    pointer_ms,
                    repeated,
                } = action
                {
                    Some(window_key(
                        editor, &key, modifiers, source, pointer_ms, repeated,
                    )?)
                } else {
                    edit(editor, action, &Raster(raster), visit, context)?;
                    None
                };
                *out = state(editor, key_action)?;
            }
        }
        Ok(())
    });
    if status == PANIC {
        // SAFETY: The caller still owns the slot. The discarded editor may be inconsistent.
        if let Some(handle) = unsafe { handle.as_mut() } {
            close(handle);
        }
    }
    status
}

fn close(handle: &mut *mut IcCaptureEditor) {
    let previous = std::mem::replace(handle, ptr::null_mut());
    if !previous.is_null() {
        // SAFETY: The slot held the sole owning pointer from Box::into_raw.
        drop(unsafe { Box::from_raw(previous) });
    }
}

fn edit(
    editor: &mut Editor,
    action: Request,
    text: &Raster,
    visit: Option<ImageVisit>,
    context: *mut c_void,
) -> Result<(), Status> {
    match action {
        Request::Tool { number } => {
            editor.pick_tool(Tool::numbered(number).ok_or(INVALID_ARGUMENT)?)
        }
        Request::Style {
            color,
            stroke,
            blur,
            text_size,
        } => {
            let colors = [
                PaintColor::Red,
                PaintColor::Orange,
                PaintColor::Yellow,
                PaintColor::Green,
                PaintColor::Blue,
                PaintColor::Purple,
                PaintColor::Black,
                PaintColor::White,
            ];
            let mut style = editor.style();
            style.color = *colors.get(color).ok_or(INVALID_ARGUMENT)?;
            style.stroke = *[Stroke::Thin, Stroke::Medium, Stroke::Thick]
                .get(stroke)
                .ok_or(INVALID_ARGUMENT)?;
            style.blur = *[Blur::Pixelate, Blur::Soft]
                .get(blur)
                .ok_or(INVALID_ARGUMENT)?;
            style.text_size = text_size;
            editor.set_style(style, text);
        }
        Request::Down { x, y } => editor.pointer_down(Point { x, y }),
        Request::Move { x, y } => editor.pointer_move(Point { x, y }),
        Request::Up { x, y, distance } => editor.pointer_up(Point { x, y }, distance, text),
        Request::Text { value } => editor.edit_text(value, text),
        Request::CommitText => editor.commit_text(),
        Request::Delete => editor.delete_selected(),
        Request::Deselect => editor.deselect(),
        Request::ApplyCrop => editor.apply_crop(),
        Request::Undo => editor.undo(),
        Request::Redo => editor.redo(),
        Request::Preview { width, height } => {
            let image = editor
                .fitted_preview((width.clamp(1, 4096), height.clamp(1, 4096)), text)
                .map_err(|_| INTERNAL)?;
            visit_image(&image, visit, context)?;
        }
        Request::Render => {
            let image = editor.render(text).map_err(|_| INTERNAL)?;
            visit_image(&image, visit, context)?;
        }
        Request::Open { .. } | Request::Close | Request::Key { .. } => {
            return Err(INVALID_ARGUMENT);
        }
    }
    Ok(())
}

fn window_key(
    editor: &mut Editor,
    key: &str,
    modifiers: u8,
    source: Option<i64>,
    pointer_ms: Option<u64>,
    repeated: bool,
) -> Result<&'static str, Status> {
    let key = match key {
        "escape" => Key::Escape,
        "delete" => Key::Delete,
        "enter" => Key::Enter,
        text => {
            let mut chars = text.chars();
            let letter = chars.next().ok_or(INVALID_ARGUMENT)?;
            if chars.next().is_some() {
                return Err(INVALID_ARGUMENT);
            }
            Key::Character(letter)
        }
    };
    if modifiers & !15 != 0 {
        return Err(INVALID_ARGUMENT);
    }
    let event = KeyEvent {
        key,
        modifiers: Modifiers {
            command: modifiers & 1 != 0,
            shift: modifiers & 2 != 0,
            option: modifiers & 4 != 0,
            control: modifiers & 8 != 0,
        },
        repeat: repeated,
        posted_copy: false,
    };
    Ok(
        match editor.window_key_action(event, source, pointer_ms.map(Duration::from_millis)) {
            None => "pass",
            Some(KeyAction::Copy) => "copy",
            Some(KeyAction::Save) => "save",
            Some(KeyAction::SaveAs) => "save_as",
            Some(KeyAction::Close) => "close",
            Some(KeyAction::Discard) => "discard",
            Some(action) => {
                editor.apply_key(action);
                "handled"
            }
        },
    )
}

fn visit_image(
    image: &Image,
    visit: Option<ImageVisit>,
    context: *mut c_void,
) -> Result<(), Status> {
    let (width, height) = image.size();
    visit.ok_or(INVALID_ARGUMENT)?(context, image.rgba().as_ptr(), width, height, image.scale());
    Ok(())
}

fn state(editor: &Editor, key_action: Option<&'static str>) -> Result<IcBuf, Status> {
    let (width, height) = editor.image_size();
    let value = State {
        key_action,
        width,
        height,
        scale: editor.image().scale(),
        undo: editor.can_undo(),
        redo: editor.can_redo(),
        dirty: editor.is_dirty(),
        selected: editor.selected().is_some(),
        tool: Tool::ALL
            .iter()
            .position(|tool| *tool == editor.tool())
            .ok_or(INTERNAL)?
            + 1,
        crop: editor.crop_draft().map(rect),
        text: editor
            .text_input()
            .map(|(bounds, value)| (rect(bounds), value)),
    };
    IcBuf::from_bytes(serde_json::to_vec(&value).map_err(|_| INTERNAL)?)
}

fn rect(rect: Rect) -> [f64; 4] {
    [rect.x, rect.y, rect.width, rect.height]
}

#[cfg(test)]
mod tests;

/// # Safety
/// Nonempty path bytes must be readable. The output must be writable and disjoint.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_capture_settings(
    path: *const u8,
    len: u32,
    recording: i8,
    out: *mut IcBuf,
) -> Status {
    use core_rules::capture::{Codec, Destination, Store};
    use core_rules::launcher::stored::{FILE_NAME, Stored};

    boundary(|| {
        // SAFETY: The caller lends a writable output and a readable, disjoint path.
        let out = unsafe { out.as_mut() }.ok_or(INVALID_ARGUMENT)?;
        *out = IcBuf::default();
        if !(-1..=1).contains(&recording) {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: Nonempty input is valid for this call and does not overlap the mutable output.
        let path = crate::path_from_bytes(unsafe { frame(path, len) }?)?;
        let store = Store::open(path).map_err(|_| INTERNAL)?;
        if recording >= 0 {
            store
                .set_recording_enabled(recording == 1)
                .map_err(|_| INTERNAL)?;
        }
        let prefs = store.preferences().map_err(|_| INTERNAL)?;
        let island_shares = std::fs::read_to_string(path.join(FILE_NAME))
            .ok()
            .is_none_or(|json| {
                Stored::from_json(&json)
                    .preferences
                    .island_shows_in_captures
            });
        let value = serde_json::json!({
            "screenshots": prefs.screenshots,
            "shareHost": prefs.show_own_windows && island_shares,
            "captureSharesHost": prefs.show_own_windows,
            "editAfterCapture": prefs.edit_after_capture,
            "screenshotFolder": prefs.screenshot_folder,
            "destination": match prefs.destination {
                Destination::Clipboard => "clipboard",
                Destination::File => "file",
                Destination::Both => "both",
            },
            "recordingEnabled": prefs.recording.enabled,
            "systemAudio": prefs.recording.system_audio,
            "microphone": prefs.recording.microphone,
            "hevc": prefs.recording.codec == Codec::Hevc,
            "container": prefs.recording.container.extension(),
            "recordingFolder": prefs.recording.folder,
        });
        *out = IcBuf::from_bytes(serde_json::to_vec(&value).map_err(|_| INTERNAL)?)?;
        Ok(())
    })
}

/// # Safety
/// The JSON input and output follow the facade's borrowed buffer rules.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_capture_recording_info(
    json: *const u8,
    len: u32,
    out: *mut IcBuf,
) -> Status {
    use core_rules::capture::recording_export_stem;

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Recording {
        source: PathBuf,
        fallback: String,
    }

    boundary(|| {
        // SAFETY: The caller provides a writable output and a readable, disjoint input.
        let out = unsafe { out.as_mut() }.ok_or(INVALID_ARGUMENT)?;
        *out = IcBuf::default();
        // SAFETY: The input remains readable for the call.
        let request: Recording =
            serde_json::from_slice(unsafe { frame(json, len) }?).map_err(|_| INVALID_ARGUMENT)?;
        if !request.source.is_absolute()
            || request.fallback.is_empty()
            || request.fallback.contains(['/', '\0'])
        {
            return Err(INVALID_ARGUMENT);
        }
        let orphan = crate::worker::media::orphaned_movie(&request.source);
        let stem = recording_export_stem(&request.source, || request.fallback);
        let value = serde_json::json!({"stem": stem, "orphan": orphan});
        *out = IcBuf::from_bytes(serde_json::to_vec(&value).map_err(|_| INTERNAL)?)?;
        Ok(())
    })
}

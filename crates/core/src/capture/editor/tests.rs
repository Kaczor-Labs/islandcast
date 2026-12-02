use super::*;

struct NoText;

impl Text for NoText {
    fn measure(&self, _: &str, _: TextStyle) -> (f64, f64) {
        unreachable!()
    }

    fn draw(&self, _: &str, _: TextStyle, _: (u32, u32)) -> Result<Image, Error> {
        unreachable!()
    }
}

fn editor() -> Editor {
    Editor::new(Image::new(240, 160, 2.0, vec![255; 240 * 160 * 4]).unwrap())
}

fn crop(editor: &mut Editor, x: f64, y: f64, width: f64, height: f64) {
    editor.pick_tool(Tool::Crop);
    editor.crop_draft = Some(Rect {
        x,
        y,
        width,
        height,
    });
    editor.apply_crop();
}

#[test]
fn selected_mark_keeps_its_style_controls_in_select_mode() {
    let mut editor = editor();
    let start = Point { x: 10.0, y: 20.0 };
    let end = Point { x: 120.0, y: 20.0 };
    editor.pointer_down(start);
    editor.pointer_move(end);
    editor.pointer_up(end, 110.0, &NoText);
    editor.pick_tool(Tool::Select);
    assert!(editor.selected().is_some());
    assert_eq!(editor.style_tool(), Tool::Arrow);
}

#[test]
fn preview_fits_canvas_and_export_retains_native_resolution() {
    let mut editor = editor();
    let start = Point { x: 20.0, y: 80.0 };
    let end = Point { x: 180.0, y: 80.0 };
    editor.pointer_down(start);
    editor.pointer_move(end);
    let preview = editor.fitted_preview((60, 60), &NoText).unwrap();
    assert_eq!(preview.size(), (60, 40));
    let offset = (20 * 60 + 20) * 4;
    assert_ne!(&preview.rgba()[offset..offset + 4], &[255; 4]);
    assert_eq!(editor.render(&NoText).unwrap().size(), (240, 160));
}

#[test]
fn crop_history_releases_pixels_and_restores_the_previous_crop() {
    let mut editor = editor();
    crop(&mut editor, 8.0, 8.0, 224.0, 144.0);
    let previous = editor.image().weak_pixels();
    crop(&mut editor, 16.0, 16.0, 192.0, 112.0);
    assert!(previous.upgrade().is_none());
    editor.undo();
    assert_eq!(editor.image().size(), (224, 144));
    editor.redo();
    assert_eq!(editor.render(&NoText).unwrap().size(), (192, 112));
}

#[test]
fn written_drag_keeps_the_file_without_retaining_editor_pixels() {
    let editor = editor();
    let pixels = editor.image().weak_pixels();
    let mut export = editor.begin_named_drag_export("Screenshot 2026-01-02 at 03.04.05");
    let directory = tempfile::tempdir().unwrap();
    let file = export.write(directory.path(), &NoText).unwrap();
    let export = export.into_file().unwrap();
    drop(editor);
    assert!(file.is_file());
    assert_eq!(
        file.file_name().unwrap(),
        "Screenshot 2026-01-02 at 03.04.05.png"
    );
    assert!(pixels.upgrade().is_none());
    drop(export);
    assert!(!file.exists());
}

#[test]
fn another_process_cannot_copy_during_a_drag_or_just_after_it() {
    use std::time::Duration;

    let mut editor = editor();
    let copy = KeyEvent {
        key: Key::Character('c'),
        modifiers: Modifiers {
            command: true,
            ..Modifiers::default()
        },
        repeat: false,
        posted_copy: false,
    };
    let own = i64::from(std::process::id());
    let source = Some(own + 1);
    let start = Point { x: 10.0, y: 20.0 };
    let end = Point { x: 120.0, y: 20.0 };
    editor.pointer_down(start);
    editor.pointer_move(end);
    assert_eq!(
        editor.window_key_action(copy, source, None),
        Some(KeyAction::Ignore)
    );
    assert_eq!(
        editor.window_key_action(copy, Some(own), None),
        Some(KeyAction::Copy)
    );
    editor.pointer_up(end, 110.0, &NoText);
    assert_eq!(
        editor.window_key_action(copy, source, Some(Duration::from_millis(100))),
        Some(KeyAction::Ignore)
    );
    assert_eq!(
        editor.window_key_action(copy, source, Some(Duration::from_millis(600))),
        Some(KeyAction::Copy)
    );
}

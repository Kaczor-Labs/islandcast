use std::time::Duration;

use islandcast_core::Rect;
use islandcast_core::capture::editor::{
    Blur, Editor, Key, KeyAction, KeyEvent, Modifiers, PaintColor, Shape, Stroke, Style, Text,
    TextStyle, Tool, is_posted_copy,
};
use islandcast_core::capture::{Error, Image, Point};

struct FakeText;

impl Text for FakeText {
    fn measure(&self, value: &str, style: TextStyle) -> (f64, f64) {
        (value.chars().count() as f64 * style.size / 2.0, style.size)
    }

    fn draw(&self, _: &str, style: TextStyle, (width, height): (u32, u32)) -> Result<Image, Error> {
        let [red, green, blue] = style.rgb.map(|channel| (channel * 255.0).round() as u8);
        Image::new(
            width,
            height,
            1.0,
            [red, green, blue, 255].repeat((width * height) as usize),
        )
    }
}

fn base(width: u32, height: u32, scale: f64) -> Image {
    Image::new(
        width,
        height,
        scale,
        vec![255; (width * height * 4) as usize],
    )
    .unwrap()
}

fn p(x: f64, y: f64) -> Point {
    Point { x, y }
}

fn drag(editor: &mut Editor, from: Point, to: Point) {
    editor.pointer_down(from);
    editor.pointer_move(to);
    editor.pointer_up(to, (from.x - to.x).hypot(from.y - to.y), &FakeText);
}

fn tap(editor: &mut Editor, point: Point) {
    drag(editor, point, point);
}

fn pixel(image: &Image, x: usize, y: usize) -> [u8; 4] {
    let i = (y * image.size().0 as usize + x) * 4;
    image.rgba()[i..i + 4].try_into().unwrap()
}

#[test]
fn every_edit_has_one_undo_step_and_draw_taps_keep_redo() {
    let mut editor = Editor::new(base(400, 300, 1.0));
    let state = |editor: &Editor| (editor.marks().to_vec(), editor.image().size());
    let mut states = vec![state(&editor)];
    assert_eq!(editor.style(), Style::default());
    assert_eq!(editor.tool(), Tool::Arrow);
    for (index, tool) in [
        Tool::Arrow,
        Tool::Rectangle,
        Tool::Ellipse,
        Tool::Highlighter,
        Tool::Blur,
    ]
    .into_iter()
    .enumerate()
    {
        let y = 10.0 + index as f64 * 40.0;
        editor.pick_tool(tool);
        drag(&mut editor, p(10.0, y), p(120.0, y + 20.0));
        states.push(state(&editor));
    }
    editor.pick_tool(Tool::Text);
    tap(&mut editor, p(200.0, 260.0));
    editor.edit_text("  Text  ".into(), &FakeText);
    editor.commit_text();
    assert!(
        matches!(editor.marks().last().unwrap().shape(), Shape::Text {value, ..} if value == "Text")
    );
    states.push(state(&editor));
    editor.pick_tool(Tool::Select);
    tap(&mut editor, p(65.0, 20.0));
    editor.set_style(
        Style {
            color: PaintColor::Blue,
            ..editor.style()
        },
        &FakeText,
    );
    states.push(state(&editor));
    editor.set_style(
        Style {
            stroke: Stroke::Thick,
            ..editor.style()
        },
        &FakeText,
    );
    states.push(state(&editor));
    tap(&mut editor, p(65.0, 180.0));
    editor.set_style(
        Style {
            blur: Blur::Soft,
            ..editor.style()
        },
        &FakeText,
    );
    states.push(state(&editor));
    editor.delete_selected();
    states.push(state(&editor));
    editor.pick_tool(Tool::Crop);
    drag(&mut editor, p(50.0, 5.0), p(350.0, 250.0));
    assert_eq!(editor.image().size(), (400, 300));
    editor.apply_crop();
    assert_eq!(editor.image().size(), (300, 245));
    assert_eq!(editor.tool(), Tool::Select);
    assert!(
        matches!(editor.marks()[0].shape(), Shape::Arrow([first, _]) if *first == p(-40.0, 5.0))
    );
    states.push(state(&editor));
    assert!(states.windows(2).all(|pair| pair[0] != pair[1]));

    for previous in states.iter().rev().skip(1) {
        editor.undo();
        assert_eq!(&state(&editor), previous);
    }
    assert!(!editor.can_undo());
    for next in states.iter().skip(1) {
        editor.redo();
        assert_eq!(&state(&editor), next);
    }
    editor.undo();
    editor.undo();
    editor.pick_tool(Tool::Rectangle);
    tap(&mut editor, p(390.0, 290.0));
    assert!(editor.can_redo());
    assert_eq!(state(&editor), states[9]);
    drag(&mut editor, p(150.0, 5.0), p(190.0, 30.0));
    assert!(!editor.can_redo());
}

#[test]
fn marks_move_and_resize_under_drawing_tools_and_hit_topmost_first() {
    let mut editor = Editor::new(base(400, 300, 1.0));
    editor.pick_tool(Tool::Rectangle);
    drag(&mut editor, p(20.0, 20.0), p(100.0, 100.0));
    drag(&mut editor, p(50.0, 60.0), p(80.0, 65.0));
    let id = editor.selected().unwrap().id();
    assert!(
        matches!(editor.selected().unwrap().shape(), Shape::Rectangle(area) if area.x == 50.0 && area.y == 25.0)
    );
    drag(&mut editor, p(50.0, 25.0), p(10.0, 5.0));
    assert_eq!(editor.selected().unwrap().id(), id);
    assert!(
        matches!(editor.selected().unwrap().shape(), Shape::Rectangle(area) if area.x == 10.0 && area.y == 5.0)
    );
    editor.pick_tool(Tool::Ellipse);
    drag(&mut editor, p(65.0, 45.0), p(180.0, 160.0));
    let topmost = editor.selected().unwrap().id();
    editor.pick_tool(Tool::Select);
    tap(&mut editor, p(80.0, 70.0));
    assert_eq!(editor.selected().unwrap().id(), topmost);
    editor.pick_tool(Tool::Arrow);
    tap(&mut editor, p(65.0, 110.0));
    assert_eq!(editor.tool(), Tool::Select);
}

#[test]
fn crop_edges_snap_move_without_shrinking_and_ignore_too_small_crops() {
    let mut editor = Editor::new(base(300, 240, 2.0));
    assert_eq!(
        editor.canvas_size(Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0
        }),
        (80.0, 64.0)
    );
    editor.pick_tool(Tool::Crop);
    editor.apply_crop();
    assert!(!editor.can_undo());
    editor.pick_tool(Tool::Crop);
    drag(&mut editor, p(30.2, 30.4), p(34.0, 35.0));
    editor.apply_crop();
    assert!(!editor.can_undo());
    editor.pick_tool(Tool::Crop);
    drag(&mut editor, p(38.1, 38.6), p(198.7, 159.3));
    let crop = editor.crop_draft().unwrap();
    assert_eq!(
        (crop.x, crop.y, crop.width, crop.height),
        (38.0, 39.0, 161.0, 120.0)
    );
    drag(&mut editor, p(106.0, 101.0), p(330.0, 295.0));
    let moved = editor.crop_draft().unwrap();
    assert_eq!(
        (moved.x, moved.y, moved.width, moved.height),
        (139.0, 120.0, 161.0, 120.0)
    );
    editor.apply_crop();
    assert_eq!(editor.image().size(), (161, 120));
    assert_eq!(editor.image().scale(), 2.0);
    editor.undo();
    assert_eq!(editor.image().size(), (300, 240));
}

#[test]
fn pending_text_and_keyboard_actions_preserve_editor_shortcuts() {
    let mut editor = Editor::new(base(200, 150, 1.0));
    let key = |key| KeyEvent {
        key,
        modifiers: Modifiers::default(),
        repeat: false,
        posted_copy: false,
    };
    let command = |letter| KeyEvent {
        modifiers: Modifiers {
            command: true,
            ..Modifiers::default()
        },
        ..key(Key::Character(letter))
    };
    assert_eq!(editor.key_action(key(Key::Escape)), Some(KeyAction::Close));
    assert_eq!(editor.key_action(key(Key::Enter)), Some(KeyAction::Copy));
    assert_eq!(
        editor.key_action(KeyEvent {
            repeat: true,
            ..key(Key::Enter)
        }),
        Some(KeyAction::Ignore)
    );
    assert_eq!(
        editor.key_action(KeyEvent {
            posted_copy: true,
            ..command('C')
        }),
        Some(KeyAction::Ignore)
    );
    assert!(is_posted_copy(7, 1, Duration::from_millis(599)));
    assert!(!is_posted_copy(7, 1, Duration::from_millis(600)));
    for (number, tool) in ('1'..='8').zip(Tool::ALL) {
        assert_eq!(
            editor.key_action(key(Key::Character(number))),
            Some(KeyAction::Tool(tool))
        );
    }
    editor.pick_tool(Tool::Crop);
    assert_eq!(
        editor.key_action(key(Key::Escape)),
        Some(KeyAction::LeaveCrop)
    );
    assert_eq!(
        editor.key_action(key(Key::Enter)),
        Some(KeyAction::ApplyCrop)
    );
    editor.pick_tool(Tool::Text);
    tap(&mut editor, p(20.0, 20.0));
    editor.edit_text("    ".into(), &FakeText);
    editor.commit_text();
    assert!(!editor.can_undo());
    assert!(!editor.is_dirty());
    tap(&mut editor, p(20.0, 20.0));
    editor.edit_text("  Kept  ".into(), &FakeText);
    assert_eq!(
        editor.key_action(key(Key::Escape)),
        Some(KeyAction::EndText)
    );
    assert_eq!(editor.key_action(key(Key::Enter)), None);
    assert_eq!(editor.key_action(command('z')), None);
    assert_eq!(editor.key_action(command('s')), Some(KeyAction::Save));
    assert_eq!(editor.key_action(command('w')), Some(KeyAction::Close));
    assert_ne!(
        editor.preview(&FakeText).unwrap(),
        editor.render(&FakeText).unwrap()
    );
    assert!(editor.is_dirty());
    editor.undo();
    assert!(editor.marks().is_empty());
    assert!(editor.can_redo());
}

#[test]
fn renderer_draws_ordered_layers_at_native_pixels_and_redacts_underlying_pixels() {
    let mut editor = Editor::new(base(200, 150, 1.0));
    drag(&mut editor, p(10.0, 20.0), p(150.0, 20.0));
    editor.pick_tool(Tool::Rectangle);
    drag(&mut editor, p(10.0, 40.0), p(60.0, 90.0));
    editor.pick_tool(Tool::Highlighter);
    drag(&mut editor, p(100.0, 100.0), p(150.0, 130.0));
    let image = editor.render(&FakeText).unwrap();
    assert_eq!(image.size(), (200, 150));
    assert!(pixel(&image, 80, 20)[1] < 100);
    assert_eq!(pixel(&image, 80, 30), [255; 4]);
    assert!(pixel(&image, 10, 65)[1] < 100);
    assert_eq!(pixel(&image, 35, 65), [255; 4]);
    assert!((140..200).contains(&pixel(&image, 120, 110)[1]));

    editor.pick_tool(Tool::Blur);
    drag(&mut editor, p(50.0, 10.0), p(100.0, 30.0));
    let mosaic = editor.render(&FakeText).unwrap();
    assert!(pixel(&mosaic, 80, 20)[1] > 240);
    assert_eq!(pixel(&mosaic, 45, 20), pixel(&image, 45, 20));
    editor.set_style(
        Style {
            blur: Blur::Soft,
            ..editor.style()
        },
        &FakeText,
    );
    let soft = editor.render(&FakeText).unwrap();
    assert!(pixel(&soft, 80, 20)[1] > 240);
    assert_ne!(soft, mosaic);
}

#[test]
fn history_is_bounded_and_only_successful_drag_handoffs_mark_clean() {
    let mut editor = Editor::new(base(200, 140, 1.0));
    for _ in 0..65 {
        editor.deselect();
        drag(&mut editor, p(10.0, 10.0), p(100.0, 50.0));
    }
    for _ in 0..60 {
        assert!(editor.can_undo());
        editor.undo();
    }
    assert!(!editor.can_undo());
    assert_eq!(editor.marks().len(), 5);
    assert!(editor.is_dirty());
    let mut export = editor.begin_drag_export();
    editor.mark_drag_exported(&export);
    assert!(editor.is_dirty());
    let directory = tempfile::tempdir().unwrap();
    assert!(
        export
            .write(&directory.path().join("missing"), &FakeText)
            .is_err()
    );
    editor.mark_drag_exported(&export);
    assert!(editor.is_dirty());
    let result = export.write(directory.path(), &FakeText).unwrap();
    assert!(result.is_file());
    assert_eq!(export.write(directory.path(), &FakeText).unwrap(), result);
    editor.mark_drag_exported(&export);
    assert!(!editor.is_dirty());
    editor.undo();
    drop(export);
    assert!(!result.exists());
}

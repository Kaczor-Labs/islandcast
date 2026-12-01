//! Sample capture surfaces for the offscreen shots example.

use super::{HeadlessAppContext, Path, Rc, capture, images, options, px};
use gpui_kit::{App, AppContext, ScrollDelta, Window, point, test::TestWindowExt};
use islandcast_core::launcher::palette::Palette;

use islandcast_core::Rect;
use islandcast_core::capture::editor::{Editor, Tool};
use islandcast_core::capture::{
    Color, Command as CaptureCommand, Destination, DisplayStill, Frozen, Image, Point, Preferences,
    RecordingSettings, RecordingTargets, Trim, Window as CaptureWindow, WindowStills,
};
use islandcast_mac::capture::SystemText;
use islandcast_ui::capture::{
    EditorView, Feedback, NoticeView, RecordingStatus, Selector, TRIMMER_HEIGHT, Trimmer,
    VIDEO_WIDTH,
};
use islandcast_ui::settings::capture::Values as CaptureValues;

pub(super) fn register(palette: &mut Palette) {
    palette.index.replace_commands(
        |id| CaptureCommand::from_id(id).is_some(),
        CaptureCommand::ALL.map(CaptureCommand::entry),
    );
}

pub(super) fn scroll_to_commands(window: &mut Window, cx: &mut App) {
    window.scroll(
        "capture-settings-body",
        ScrollDelta::Pixels(point(px(0.), px(-720.))),
        cx,
    );
}

pub(super) fn values() -> CaptureValues {
    CaptureValues {
        preferences: Preferences {
            color_picker: true,
            destination: Destination::Both,
            recording: RecordingSettings {
                enabled: true,
                ..RecordingSettings::default()
            },
            ..Preferences::default()
        },
        commands: CaptureCommand::ALL
            .into_iter()
            .map(|command| (command, Default::default()))
            .collect(),
        recent: ["#47C6A9", "#FBBB60"]
            .into_iter()
            .filter_map(Color::from_hex)
            .collect(),
    }
}

pub(super) fn surfaces(cx: &mut HeadlessAppContext, folder: &Path) {
    // Abstract shapes drawn from constants, with no pixels from a real screen.
    let (width, height) = (600, 360);
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let rgba = match (x, y) {
                (104..500, 60..88) => [93, 113, 141, 255],
                (104..500, 88..300) => [215, 225, 238, 255],
                _ => [37, 69, 107, 255],
            };
            pixels.extend(rgba);
        }
    }
    let image = Image::new(width, height, 1., pixels).expect("sample RGBA pixels");
    let frame = Rect {
        x: 0.,
        y: 0.,
        width: f64::from(width),
        height: f64::from(height),
    };
    let display = DisplayStill {
        id: 1,
        frame,
        image: image.clone(),
    };
    let sample = CaptureWindow {
        id: 1,
        frame: Rect {
            x: 104.,
            y: 60.,
            width: 396.,
            height: 240.,
        },
        layer: 0,
        alpha: 1.,
        visible: true,
    };
    let windows = vec![WindowStills {
        window: sample,
        before: None,
        after: None,
        composite: None,
        isolated: Some(
            Image::new(396, 240, 1., [215, 225, 238, 255].repeat(396 * 240)).expect("window RGBA"),
        ),
    }];
    let frozen = Rc::new(Frozen::new(vec![display.clone()], windows).expect("sample freeze"));
    let selector = cx
        .update(|cx| {
            cx.open_window(options((width as f32, height as f32)), |_, cx| {
                cx.new(|cx| Selector::new(frozen, &display, cx))
            })
        })
        .expect("selector opens offscreen");
    cx.update_window(selector.into(), |_, window, cx| {
        window.render_frame(cx);
        window.simulate_mouse_move(gpui_kit::point(px(300.), px(175.)), cx);
    })
    .expect("selector stays open offscreen");
    capture(cx, selector.into(), folder, "19-capture-selector.png");

    let mut editor = Editor::new(image.clone());
    let text = SystemText;
    editor.pick_tool(Tool::Arrow);
    editor.pointer_down(Point { x: 240., y: 214. });
    editor.pointer_up(Point { x: 362., y: 134. }, 140., &text);
    let visible = Rect {
        width: 1000.,
        height: 700.,
        ..frame
    };
    let (w, h) = EditorView::<SystemText>::window_size(&editor, visible);
    let (window, _) = cx
        .update(|cx| {
            gpui_kit::open_window(options((w as f32, h as f32)), cx, |window, cx| {
                cx.new(|cx| EditorView::new(Box::new(editor), text, visible, images(), window, cx))
            })
        })
        .expect("editor opens offscreen");
    capture(cx, window, folder, "20-capture-editor.png");

    let window = cx
        .update(|cx| {
            cx.open_window(options((300., 32.)), |_, cx| {
                let feedback = Feedback {
                    color: Color::from_hex("#47C6A9"),
                    ..Feedback::message("#47C6A9", "eyedropper")
                };
                cx.new(|_| NoticeView::new(feedback, images()))
            })
        })
        .expect("notice opens offscreen");
    capture(cx, window.into(), folder, "21-capture-notice.png");

    let recording = cx
        .update(|cx| {
            cx.open_window(options((112., 32.)), |_, cx| {
                let view = cx.new(|_| RecordingStatus::new(images()));
                view.update(cx, |view, cx| view.tick(37, cx));
                view
            })
        })
        .expect("recording indicator opens offscreen");
    capture(cx, recording.into(), folder, "23-recording-indicator.png");

    let mut trim = Trim::new(37.);
    trim.set_start(4.5);
    trim.set_end(30.);
    let frames = vec![image; 8];
    let trimmer = cx
        .update(|cx| {
            cx.open_window(
                options((VIDEO_WIDTH as f32, TRIMMER_HEIGHT as f32)),
                |_, cx| cx.new(|cx| Trimmer::new(trim, &frames, cx)),
            )
        })
        .expect("recording trimmer opens offscreen");
    capture(cx, trimmer.into(), folder, "24-recording-trimmer.png");

    let recording_selector = cx
        .update(|cx| {
            cx.open_window(options((width as f32, height as f32)), |_, cx| {
                let targets = Rc::new(RecordingTargets {
                    displays: vec![(1, frame)],
                    windows: vec![sample],
                });
                cx.new(|cx| {
                    Selector::recording(targets, CaptureCommand::RecordWindow, 1, frame, cx)
                })
            })
        })
        .expect("recording selector opens offscreen");
    cx.update_window(recording_selector.into(), |_, window, cx| {
        window.render_frame(cx);
        window.simulate_mouse_move(gpui_kit::point(px(300.), px(175.)), cx);
    })
    .expect("recording selector stays open offscreen");
    capture(
        cx,
        recording_selector.into(),
        folder,
        "25-recording-selector.png",
    );
}

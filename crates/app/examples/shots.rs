//! Renders the island, the launcher and Settings offscreen at two pixels per point, over a backdrop
//! that stands in for a wallpaper, and writes each state as a PNG. The system blur cannot be drawn
//! offscreen, so a flat tint stands in for it.
//!
//! `cargo run -p islandcast --example shots -- <folder>`

use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyView, AnyWindowHandle, App, AppContext, Bounds, Context, Entity, HeadlessAppContext, Window,
    WindowBounds, WindowOptions, assets::Assets, div, linear_color_stop, linear_gradient,
    prelude::*, px, rgb, rgba, size,
};
use islandcast::{images, now, scan};
use islandcast_core::island::{PILL_HEIGHT, PILL_WIDTH};
use islandcast_core::launcher::command;
use islandcast_core::launcher::index::{Index, Kind};
use islandcast_core::launcher::palette::Palette;
use islandcast_core::launcher::search_text::SearchSensitivity;
use islandcast_core::launcher::{DEFAULT_SHORTCUT, PANEL_HEIGHT, PANEL_WIDTH};
use islandcast_core::settings::tab::Tab;
use islandcast_ui::island::{Morph, Outline, Pill};
use islandcast_ui::launcher::Launcher;
use islandcast_ui::launcher::settings::Items;
use islandcast_ui::settings::about::About;
use islandcast_ui::settings::general::{General, Values};
use islandcast_ui::settings::{Settings, WINDOW};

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
use islandcast_ui::settings::capture::{CapturePage, Values as CaptureValues};

const STAGE: (f32, f32) = (1000.0, 640.0);
const SETTINGS_STAGE: (f32, f32) = (1100.0, 840.0);
const TOP: f32 = 70.0;
const PANEL: (f32, f32) = (PANEL_WIDTH as f32, PANEL_HEIGHT as f32);
const PILL: (f32, f32) = (PILL_WIDTH as f32, PILL_HEIGHT as f32);

/// The backdrop, the stand-in for the blur, and the surface under test.
struct Stage {
    size: (f32, f32),
    outline: Rc<Cell<Outline>>,
    surface: AnyView,
    surface_size: (f32, f32),
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let outline = self.outline.get();
        let left = (self.size.0 - self.surface_size.0) / 2.0;
        let bands = (0..5).map(|band| {
            let (from, to) = if band % 2 == 0 {
                (0x0005_0505, 0x00C8_C8C8)
            } else {
                (0x00C8_C8C8, 0x0005_0505)
            };
            div().flex_1().h_full().bg(linear_gradient(
                115.0,
                linear_color_stop(rgb(from), 0.0),
                linear_color_stop(rgb(to), 1.0),
            ))
        });
        div()
            .size_full()
            .relative()
            .child(div().absolute().inset_0().flex().children(bands))
            .child(
                div()
                    .absolute()
                    .left(px(left + outline.x))
                    .top(px(TOP + outline.y))
                    .w(px(outline.width))
                    .h(px(outline.height))
                    .rounded(px(outline.radius))
                    .bg(rgba(0x3636_38D9)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(TOP))
                    .w(px(self.surface_size.0))
                    .h(px(self.surface_size.1))
                    .child(self.surface.clone()),
            )
    }
}

fn context() -> HeadlessAppContext {
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(Assets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
    });
    cx
}

fn options(stage: (f32, f32)) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Default::default(),
            size: size(px(stage.0), px(stage.1)),
        })),
        focus: false,
        show: false,
        ..Default::default()
    }
}

fn capture(cx: &mut HeadlessAppContext, window: AnyWindowHandle, folder: &Path, name: &str) {
    // Twice: the stage learns the outline from the first pass.
    for _ in 0..2 {
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .expect("the window is open");
        cx.run_until_parked();
    }
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .expect("the window is open");
    let image = cx
        .capture_screenshot(window)
        .expect("offscreen rendering is available");
    image
        .save(folder.join(name))
        .expect("the folder is writable");
    println!("{name}");
}

/// A launcher over system applications only, with a few favorites and some history.
fn palette() -> (Palette, HashSet<String>) {
    let scanned = scan();
    let applications = scanned
        .entries()
        .iter()
        .filter(|entry| entry.id.starts_with("/System/") && entry.bundle_id.is_some())
        .cloned()
        .collect();
    let mut palette = Palette::new(Index::new(applications, command::entries()));
    palette.index.replace_commands(
        |id| CaptureCommand::from_id(id).is_some(),
        CaptureCommand::ALL.map(CaptureCommand::entry),
    );
    for key in [
        "com.apple.Safari",
        "com.apple.Notes",
        "com.apple.mail",
        "com.apple.iCal",
    ] {
        palette.favorites.toggle(key);
    }
    for (key, visits) in [
        ("com.apple.Maps", 4),
        ("com.apple.Music", 3),
        ("com.apple.Terminal", 2),
    ] {
        for _ in 0..visits {
            palette.ranking.visit(key, None, now());
        }
    }
    let running = palette
        .index
        .entries()
        .iter()
        .filter(|entry| matches!(entry.name.as_str(), "Safari" | "Mail" | "Finder"))
        .map(|entry| entry.id.clone())
        .collect();
    (palette, running)
}

fn pill(cx: &mut HeadlessAppContext, folder: &Path) {
    let outline = Outline {
        x: 0.0,
        y: 0.0,
        width: PILL.0,
        height: PILL.1,
        radius: PILL.1 / 2.0,
    };
    let (window, _) = cx
        .update(|cx| {
            gpui_kit::open_window(options(STAGE), cx, |_, cx| {
                let pill = cx.new(|_| Pill::new(|_| {}, |_| {}));
                cx.new(|_| Stage {
                    size: STAGE,
                    outline: Rc::new(Cell::new(outline)),
                    surface: pill.into(),
                    surface_size: PILL,
                })
            })
        })
        .expect("the stage opens");
    cx.simulate_window_scale_factor_change(window, 2.0);
    capture(cx, window, folder, "01-pill.png");
}

struct Scene {
    window: AnyWindowHandle,
    morph: Entity<Morph>,
    view: Entity<Launcher>,
}

fn launcher(cx: &mut HeadlessAppContext) -> Scene {
    let slot = Rc::new(Cell::new(None));
    let (palette, running) = palette();
    let (window, _) = cx
        .update(|cx| {
            let slot = slot.clone();
            gpui_kit::open_window(options(STAGE), cx, move |window, cx| {
                let outline = Rc::new(Cell::new(Outline {
                    x: (PANEL.0 - PILL.0) / 2.0,
                    y: 0.0,
                    width: PILL.0,
                    height: PILL.1,
                    radius: PILL.1 / 2.0,
                }));
                let view = cx.new(|cx| {
                    let mut view = Launcher::new(palette, images(), "0.1.0", now, window, cx);
                    view.set_running(running, cx);
                    view
                });
                let report = outline.clone();
                let morph = cx.new(|_| {
                    Morph::new(
                        view.clone().into(),
                        PILL,
                        PANEL,
                        move |outline, _: &mut App| report.set(outline),
                        |_| {},
                    )
                });
                slot.set(Some((morph.clone(), view)));
                cx.new(|_| Stage {
                    size: STAGE,
                    outline,
                    surface: morph.into(),
                    surface_size: PANEL,
                })
            })
        })
        .expect("the stage opens");
    cx.simulate_window_scale_factor_change(window, 2.0);
    let (morph, view) = slot.take().expect("the views were built");
    Scene {
        window,
        morph,
        view,
    }
}

/// Settings over the launcher's settings, every page in turn.
fn settings(cx: &mut HeadlessAppContext, folder: &Path, launcher: &Entity<Launcher>) {
    let slot = Rc::new(Cell::new(None));
    let (window, _) = cx
        .update(|cx| {
            let (slot, launcher) = (slot.clone(), launcher.clone());
            gpui_kit::open_window(options(SETTINGS_STAGE), cx, move |window, cx| {
                let outline = Rc::new(Cell::new(Outline {
                    x: (WINDOW.0 - PILL.0) / 2.0,
                    y: 0.0,
                    width: PILL.0,
                    height: PILL.1,
                    radius: PILL.1 / 2.0,
                }));
                let values = Values {
                    shortcut: Some(DEFAULT_SHORTCUT),
                    shortcut_note: None,
                    shows_suggestions: true,
                    sensitivities: SearchSensitivity::ALL
                        .iter()
                        .map(|sensitivity| sensitivity.title().into())
                        .collect(),
                    sensitivity: 1,
                    ranking_is_empty: false,
                };
                let general = cx.new(|cx| General::new(values, images(), window, cx));
                let about = cx.new(|_| About::new("0.1.0", images()));
                let applications = cx.new(|cx| {
                    Items::new(launcher.clone(), Kind::Application, images(), window, cx)
                });
                let system_actions = cx.new(|cx| {
                    Items::new(launcher.clone(), Kind::SystemAction, images(), window, cx)
                });
                let capture = cx.new(|cx| CapturePage::new(capture_values(), images(), window, cx));
                let panes = vec![
                    (Tab::General, general.into()),
                    (Tab::Applications, applications.into()),
                    (Tab::SystemActions, system_actions.into()),
                    (Tab::About, about.into()),
                    (Tab::Capture, capture.into()),
                ];
                let view = cx.new(|cx| Settings::new(panes, images(), window, cx));
                let report = outline.clone();
                let morph = cx.new(|_| {
                    Morph::new(
                        view.into(),
                        PILL,
                        WINDOW,
                        move |outline, _: &mut App| report.set(outline),
                        |_| {},
                    )
                });
                slot.set(Some(morph.clone()));
                cx.new(|_| Stage {
                    size: SETTINGS_STAGE,
                    outline,
                    surface: morph.into(),
                    surface_size: WINDOW,
                })
            })
        })
        .expect("the stage opens");
    cx.simulate_window_scale_factor_change(window, 2.0);
    let morph: Entity<Morph> = slot.take().expect("the views were built");
    cx.update_window(window, |_, _, cx| {
        morph.update(cx, |morph, cx| morph.open(cx))
    })
    .expect("the window is open");
    capture(cx, window, folder, "09-settings-pill.png");
    cx.advance_clock(Duration::from_millis(80));
    capture(cx, window, folder, "10-settings-growing.png");
    cx.advance_clock(Duration::from_millis(300));
    capture(cx, window, folder, "11-settings-general.png");
    let act = |cx: &mut HeadlessAppContext, name: &str, act: &dyn Fn(&mut Window, &mut App)| {
        cx.update_window(window, |_, window, cx| act(window, cx))
            .expect("the window is open");
        capture(cx, window, folder, name);
    };
    act(cx, "12-settings-recording.png", &|window, cx| {
        window.click("record-show-launcher", cx);
    });
    act(cx, "13-settings-applications.png", &|window, cx| {
        window.press("escape", cx);
        window.click("settings-tab-applications", cx);
    });
    act(
        cx,
        "14-settings-applications-filtered.png",
        &|window, cx| {
            window.click("items-filter", cx);
            window.input("ma", cx);
        },
    );
    act(cx, "15-settings-system-actions.png", &|window, cx| {
        window.click("settings-tab-system-actions", cx);
    });
    act(cx, "16-settings-about.png", &|window, cx| {
        window.click("settings-tab-about", cx);
    });
    act(cx, "17-settings-capture.png", &|window, cx| {
        window.click("settings-tab-capture", cx);
    });
}

fn main() {
    let folder = std::env::args()
        .nth(1)
        .map_or_else(|| PathBuf::from("target/shots"), PathBuf::from);
    std::fs::create_dir_all(folder.join("motion")).expect("the folder can be made");
    let mut cx = context();
    pill(&mut cx, &folder);

    let scene = launcher(&mut cx);
    let (window, morph, view) = (scene.window, scene.morph, scene.view);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.present(window, cx));
        morph.update(cx, |morph, cx| morph.open(cx));
    })
    .expect("the window is open");

    // The grow, one frame per sixtieth of a second, then the states at rest.
    let frame = Duration::from_micros(16_667);
    let mut motion = 0;
    let mut record = |cx: &mut HeadlessAppContext, frames: usize| {
        for _ in 0..frames {
            capture(
                cx,
                window,
                &folder.join("motion"),
                &format!("{motion:03}.png"),
            );
            motion += 1;
            cx.advance_clock(frame);
        }
    };
    record(&mut cx, 5);
    capture(&mut cx, window, &folder, "02-growing.png");
    record(&mut cx, 22);
    capture(&mut cx, window, &folder, "03-open.png");

    let type_query = |cx: &mut HeadlessAppContext, query: &str, name: &str| {
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| view.present(window, cx));
            window.render_frame(cx);
            window.input(query, cx);
        })
        .expect("the window is open");
        capture(cx, window, &folder, name);
    };
    type_query(&mut cx, "sa", "04-results.png");
    cx.update_window(window, |_, window, cx| window.press("cmd-k", cx))
        .expect("the window is open");
    capture(&mut cx, window, &folder, "05-actions.png");
    type_query(&mut cx, "128*4+16", "06-calculator.png");
    type_query(&mut cx, "zzqqx", "07-empty.png");
    type_query(&mut cx, "", "08-open-again.png");
    type_query(&mut cx, "capture", "18-capture-commands.png");
    type_query(&mut cx, "record", "22-recording-commands.png");

    // The shrink.
    cx.update_window(window, |_, _, cx| {
        morph.update(cx, |morph, cx| morph.close(cx))
    })
    .expect("the window is open");
    record(&mut cx, 12);

    settings(&mut cx, &folder, &view);
    capture_surfaces(&mut cx, &folder);
}

fn capture_values() -> CaptureValues {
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

fn capture_surfaces(cx: &mut HeadlessAppContext, folder: &Path) {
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

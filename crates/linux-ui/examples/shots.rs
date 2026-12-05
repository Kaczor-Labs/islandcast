//! Deterministic 2x PNG snapshot harness for Islandcast Linux GTK4 MVP surfaces.
//! Builds every scene from fixed in-memory fixtures (zero user data) and renders via
//! `gtk4::WidgetPaintable` -> `gtk4::Snapshot` -> `gsk::CairoRenderer::render_texture`.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Duration;

use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{graphene, gsk};
use islandcast_core::ipc::{Board, PushEvent, Tone};
use islandcast_core::island::Appearance;
use islandcast_linux::desktop::DesktopEntry;
use islandcast_linux_ui::island::morph::{Frame, IslandOutline};
use islandcast_linux_ui::island::region::{
    ENVELOPE_H, ENVELOPE_W, LayoutMode, PANEL_MAX_H, PANEL_MAX_W, centered_rect,
};
use islandcast_linux_ui::island::surface::SurfaceMode;
use islandcast_linux_ui::pages::launcher::{COMPACT_HEIGHT, LauncherOutcome, LauncherView};
use islandcast_linux_ui::pages::overview::build_overview_widget;
use islandcast_linux_ui::pages::pill::{build_pill_widget, pill_rect};
use islandcast_linux_ui::pages::waiting::{WaitingCallbacks, build_waiting_widget};
use islandcast_linux_ui::style::{Finish, install_styles};

const SCALE: f32 = 2.0;

#[derive(Clone, Copy)]
enum Scene {
    PillBare,
    PillActivePush,
    Overview2x2,
    LauncherEmpty,
    LauncherResults,
    Waiting,
}

impl Scene {
    const ALL: [Self; 6] = [
        Self::PillBare,
        Self::PillActivePush,
        Self::Overview2x2,
        Self::LauncherEmpty,
        Self::LauncherResults,
        Self::Waiting,
    ];

    fn slug(self) -> &'static str {
        match self {
            Self::PillBare => "pill-bare",
            Self::PillActivePush => "pill-active-push",
            Self::Overview2x2 => "overview-2x2",
            Self::LauncherEmpty => "launcher-empty",
            Self::LauncherResults => "launcher-results",
            Self::Waiting => "waiting",
        }
    }
}

fn fixture_board() -> Board {
    let mut board = Board::default();
    let now = Duration::from_secs(10);
    board.apply(
        PushEvent::Notice {
            id: "build".into(),
            title: "Release build green".into(),
            detail: Some("All 48 unit checks passed".into()),
            tone: Tone::Success,
            ttl_secs: None,
        },
        now,
    );
    board.apply(
        PushEvent::Progress {
            id: "sync".into(),
            title: "Uploading snapshot bundle".into(),
            fraction: 0.68,
            detail: Some("14.2 / 20.8 MB".into()),
        },
        now,
    );
    board.apply(
        PushEvent::Alert {
            id: "pr-295".into(),
            source: "ci".into(),
            title: "Review requested on Linux GTK4 MVP".into(),
            detail: Some("Cross-family QA ready for inspection".into()),
            target_url: Some("https://example.com/pull/295".into()),
            tone: Tone::Warning,
            ttl_secs: None,
        },
        now,
    );
    board
}

fn fixture_desktop_entries() -> Vec<DesktopEntry> {
    let make = |id: &str, name: &str, generic: &str, exec: &str| DesktopEntry {
        id: id.into(),
        file: PathBuf::from(format!("/usr/share/applications/{id}")),
        name: name.into(),
        generic_name: Some(generic.into()),
        comment: None,
        keywords: vec![generic.to_lowercase()],
        exec: exec.into(),
        icon: None,
        no_display: false,
        only_show_in: Vec::new(),
        not_show_in: Vec::new(),
        try_exec: None,
        terminal: false,
        path: None,
    };
    vec![
        make("alacritty.desktop", "Alacritty", "Terminal", "alacritty"),
        make("chromium.desktop", "Chromium", "Web Browser", "chromium"),
        make("firefox.desktop", "Firefox", "Web Browser", "firefox"),
        make("ghostty.desktop", "Ghostty", "Terminal", "ghostty"),
        make("neovim.desktop", "Neovim", "Text Editor", "nvim"),
    ]
}

fn build_scene_widget(
    scene: Scene,
    finish: Finish,
    surface: SurfaceMode,
) -> (gtk4::Overlay, PathBuf) {
    let overlay = gtk4::Overlay::new();
    overlay.set_size_request(ENVELOPE_W, ENVELOPE_H);

    let backdrop = gtk4::DrawingArea::new();
    backdrop.set_content_width(ENVELOPE_W);
    backdrop.set_content_height(ENVELOPE_H);
    let is_glass = surface == SurfaceMode::Glass;
    backdrop.set_draw_func(move |_, cr, w, h| {
        if is_glass {
            let pat = cairo::LinearGradient::new(0.0, 0.0, f64::from(w), f64::from(h));
            pat.add_color_stop_rgb(0.0, 0.14, 0.19, 0.28);
            pat.add_color_stop_rgb(0.5, 0.24, 0.28, 0.36);
            pat.add_color_stop_rgb(1.0, 0.10, 0.13, 0.18);
            let _ = cr.set_source(&pat);
        } else {
            cr.set_source_rgb(0.04, 0.045, 0.055);
        }
        let _ = cr.paint();
    });
    overlay.set_child(Some(&backdrop));

    let outline = IslandOutline::new();
    let mode = LayoutMode::Floating;
    let appearance = Appearance::linux_default();
    let board = fixture_board();
    let noop_tile: Rc<dyn Fn(u8)> = Rc::new(|_| {});
    let noop_outcome: Rc<dyn Fn(LauncherOutcome)> = Rc::new(|_| {});

    match scene {
        Scene::PillBare => {
            let rect = pill_rect(appearance, mode, None);
            let w = build_pill_widget(None, finish, surface, None);
            outline.set_child(Some(&w));
            outline.snap(Frame::pill(rect));
        }
        Scene::PillActivePush => {
            let badge = board.badge();
            let rect = pill_rect(appearance, mode, badge.as_ref());
            let w = build_pill_widget(badge.as_ref(), finish, surface, None);
            outline.set_child(Some(&w));
            outline.snap(Frame::pill(rect));
        }
        Scene::Overview2x2 => {
            let rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode);
            let w = build_overview_widget(&board, finish, surface, noop_tile);
            outline.set_child(Some(&w));
            outline.snap(Frame::panel(rect));
        }
        Scene::LauncherEmpty => {
            let rect = centered_rect(PANEL_MAX_W, COMPACT_HEIGHT, mode);
            let launcher =
                LauncherView::new(fixture_desktop_entries(), finish, surface, noop_outcome);
            outline.set_child(Some(&launcher.root));
            outline.snap(Frame::panel(rect));
        }
        Scene::LauncherResults => {
            let rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode);
            let launcher = LauncherView::new(
                fixture_desktop_entries(),
                finish,
                surface,
                noop_outcome.clone(),
            );
            launcher.set_query_text("o", &noop_outcome);
            outline.set_child(Some(&launcher.root));
            outline.snap(Frame::panel(rect));
        }
        Scene::Waiting => {
            let rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode);
            let w = build_waiting_widget(
                &board,
                finish,
                surface,
                WaitingCallbacks {
                    on_back: Rc::new(|| {}),
                    on_dismiss: Rc::new(|_| {}),
                    on_clear_all: Rc::new(|| {}),
                },
            );
            outline.set_child(Some(&w));
            outline.snap(Frame::panel(rect));
        }
    }

    overlay.add_overlay(&outline);
    let surface_slug = match surface {
        SurfaceMode::Glass => "tint",
        SurfaceMode::Solid => "solid",
    };
    let name = PathBuf::from(format!(
        "{}-{}-{}.png",
        scene.slug(),
        finish.slug(),
        surface_slug
    ));
    (overlay, name)
}

fn render_widget_2x(
    renderer: &gsk::CairoRenderer,
    widget: &impl IsA<gtk4::Widget>,
    dest: &PathBuf,
) -> Result<(), String> {
    let paintable = gtk4::WidgetPaintable::new(Some(widget));
    let snapshot = gtk4::Snapshot::new();
    snapshot.scale(SCALE, SCALE);
    paintable.snapshot(&snapshot, f64::from(ENVELOPE_W), f64::from(ENVELOPE_H));
    let node = snapshot
        .to_node()
        .ok_or_else(|| format!("empty render node for {}", dest.display()))?;
    let viewport = graphene::Rect::new(
        0.0,
        0.0,
        ENVELOPE_W as f32 * SCALE,
        ENVELOPE_H as f32 * SCALE,
    );
    let texture = renderer.render_texture(&node, Some(&viewport));
    texture
        .save_to_png(dest)
        .map_err(|err| format!("save_to_png({}): {err}", dest.display()))
}

fn main() -> ExitCode {
    let Some(out_arg) = std::env::args_os().nth(1) else {
        eprintln!("usage: shots <output-dir>");
        return ExitCode::from(2);
    };
    let out_dir = PathBuf::from(out_arg);
    if let Err(err) = fs::create_dir_all(&out_dir) {
        eprintln!("shots: cannot create {}: {err}", out_dir.display());
        return ExitCode::FAILURE;
    }

    // SAFETY: single-threaded, before GTK reads the environment.
    unsafe {
        std::env::set_var("GSK_RENDERER", "cairo");
        std::env::set_var("GTK_THEME", "Default:dark");
    }

    if let Err(err) = gtk4::init() {
        eprintln!("shots: gtk::init failed: {err}");
        return ExitCode::FAILURE;
    }
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_cursor_blink(false);
        settings.set_gtk_enable_animations(false);
    }
    let Some(display) = gdk::Display::default() else {
        eprintln!("shots: no GDK display");
        return ExitCode::FAILURE;
    };
    if let Err(errors) = install_styles(&display) {
        eprintln!("shots: CSS errors: {}", errors.join("; "));
        return ExitCode::FAILURE;
    }

    let renderer = gsk::CairoRenderer::new();
    if let Err(err) = renderer.realize(gdk::Surface::NONE) {
        eprintln!("shots: CairoRenderer::realize failed: {err}");
        return ExitCode::FAILURE;
    }

    let mut queue = Vec::new();
    for scene in Scene::ALL {
        for finish in Finish::ALL {
            for surface in [SurfaceMode::Glass, SurfaceMode::Solid] {
                queue.push((scene, finish, surface));
            }
        }
    }

    let window = gtk4::Window::builder()
        .decorated(false)
        .resizable(false)
        .default_width(ENVELOPE_W)
        .default_height(ENVELOPE_H)
        .build();
    window.add_css_class("ic-envelope");
    window.add_css_class("cairo-renderer");
    window.set_focusable(false);

    let main_loop = glib::MainLoop::new(None, false);
    queue.reverse();
    let queue_cell = Rc::new(RefCell::new(queue));
    let current_file: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));
    let error_cell: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let ready_to_capture = Rc::new(RefCell::new(false));

    let load_next = {
        let window = window.clone();
        let queue_cell = queue_cell.clone();
        let current_file = current_file.clone();
        let ready = ready_to_capture.clone();
        let out_dir = out_dir.clone();
        Rc::new(move || -> bool {
            let next = queue_cell.borrow_mut().pop();
            let Some((scene, finish, surface)) = next else {
                return false;
            };
            let (widget, filename) = build_scene_widget(scene, finish, surface);
            *current_file.borrow_mut() = Some(out_dir.join(filename));
            *ready.borrow_mut() = false;
            window.set_child(Some(&widget));
            window.queue_resize();
            window.queue_draw();
            true
        })
    };

    let _ = load_next();
    window.present();

    let renderer_rc = Rc::new(renderer);
    let attach_paint_handler = {
        let win_ref = window.clone();
        let loop_ref = main_loop.clone();
        let err_ref = error_cell.clone();
        let file_ref = current_file.clone();
        let ready_ref = ready_to_capture.clone();
        let load_ref = load_next.clone();
        let renderer_rc = renderer_rc.clone();
        move |clock: &gdk::FrameClock| {
            let win_ref = win_ref.clone();
            let loop_ref = loop_ref.clone();
            let err_ref = err_ref.clone();
            let file_ref = file_ref.clone();
            let ready_ref = ready_ref.clone();
            let load_ref = load_ref.clone();
            let renderer_cb = renderer_rc.clone();
            clock.connect_after_paint(move |_| {
                let Some(child) = win_ref.child() else {
                    return;
                };
                if child.width() <= 0 || child.height() <= 0 {
                    win_ref.queue_draw();
                    return;
                }
                if !*ready_ref.borrow() {
                    // Wait one painted frame after swapping scenes so every sub-widget allocates.
                    *ready_ref.borrow_mut() = true;
                    win_ref.queue_draw();
                    return;
                }
                let Some(dest) = file_ref.borrow_mut().take() else {
                    return;
                };
                if let Err(err) = render_widget_2x(&renderer_cb, &child, &dest) {
                    *err_ref.borrow_mut() = Some(err);
                    win_ref.close();
                    loop_ref.quit();
                    return;
                }
                let load_idle = load_ref.clone();
                let win_idle = win_ref.clone();
                let loop_idle = loop_ref.clone();
                glib::idle_add_local_once(move || {
                    if !load_idle() {
                        win_idle.close();
                        loop_idle.quit();
                    }
                });
            });
        }
    };

    if let Some(clock) = window.frame_clock() {
        attach_paint_handler(&clock);
    } else {
        window.connect_map(move |w| {
            if let Some(clock) = w.frame_clock() {
                attach_paint_handler(&clock);
            }
        });
    }

    main_loop.run();
    renderer_rc.unrealize();

    if let Some(err) = error_cell.borrow().as_ref() {
        eprintln!("shots: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

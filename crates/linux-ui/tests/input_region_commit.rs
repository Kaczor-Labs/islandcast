#![cfg(all(target_os = "linux", feature = "gtk"))]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Write;
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use gtk4::gdk;
use gtk4::prelude::*;
use islandcast_core::island::Appearance;
use islandcast_linux_ui::island::morph::{Frame, IslandOutline};
use islandcast_linux_ui::island::region::{
    ENVELOPE_H, ENVELOPE_W, LayoutMode, PANEL_MAX_H, PANEL_MAX_W, RectInt, apply_input_region,
    centered_rect, set_surface_input_region,
};
use islandcast_linux_ui::island::surface::SurfaceMode;
use islandcast_linux_ui::pages::pill::{build_pill_for_activity, pill_rect_for_activity};
use islandcast_linux_ui::style::{Finish, install_styles};

const WORKER_ENV: &str = "IC_INPUT_REGION_WORKER";

fn pump_until(done: impl Fn() -> bool) -> bool {
    // Hard cap keeps Wayland test waits bounded if no frame is rendered.
    let timed_out = Rc::new(Cell::new(false));
    let flag = timed_out.clone();
    let guard = glib::timeout_add_local_once(Duration::from_secs(2), move || flag.set(true));
    let ctx = glib::MainContext::default();
    while !done() && !timed_out.get() {
        ctx.iteration(true);
    }
    if !timed_out.get() {
        guard.remove();
    }
    done()
}

fn drain_events_and_flush(display: &gdk::Display, phase: &str) {
    let ctx = glib::MainContext::default();
    while ctx.iteration(false) {}
    display.flush();
    let _ = std::io::stderr().flush();
    eprintln!("IC_PHASE:{phase}");
}

#[test]
fn wayland_input_region_worker() {
    if std::env::var_os(WORKER_ENV).is_none() {
        return;
    }

    gtk4::init().expect("gtk4::init");
    let display = gdk::Display::default().expect("wayland display");
    install_styles(&display).expect("install styles");

    let mode = LayoutMode::TopNotch { notch_width: 180 };
    let win = gtk4::Window::builder()
        .decorated(false)
        .resizable(false)
        .default_width(ENVELOPE_W)
        .default_height(ENVELOPE_H)
        .build();
    win.add_css_class("ic-envelope");

    let outline = IslandOutline::new();
    outline.set_flat_top(true);
    win.set_child(Some(&outline));

    let region_state: Rc<RefCell<Vec<RectInt>>> = Rc::new(RefCell::new(Vec::new()));
    let region_for_realize = region_state.clone();
    win.connect_realize(move |w| {
        let Some(surface) = w.surface() else {
            return;
        };
        let reg = region_for_realize.clone();
        surface.connect_layout(move |surf, _w, _h| {
            set_surface_input_region(surf, &reg.borrow());
        });
    });

    let pill = build_pill_for_activity(
        None,
        Finish::Graphite,
        SurfaceMode::Solid,
        false,
        Some(180),
        None,
    );
    assert!(!pill.is_visible());
    let pill_rect = pill_rect_for_activity(Appearance::linux_default(), mode, None);
    outline.set_child(Some(&pill));
    outline.snap(Frame::pill(pill_rect));

    let paint_count = Rc::new(Cell::new(0_usize));
    let pc_for_realize = paint_count.clone();
    win.connect_realize(move |w| {
        if let Some(surface) = w.surface() {
            let pc = pc_for_realize.clone();
            surface
                .frame_clock()
                .connect_after_paint(move |_| pc.set(pc.get() + 1));
        }
    });

    win.present();
    let _ = pump_until(|| paint_count.get() >= 1);
    drain_events_and_flush(&display, "STARTUP");

    let before_open = paint_count.get();
    let panel_rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode);
    let panel = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    panel.add_css_class("obsidian-graphite");
    panel.add_css_class("pane-solid");
    panel.set_size_request(panel_rect.width, panel_rect.height);
    outline.set_child(Some(&panel));
    outline.snap(Frame::panel(panel_rect));
    *region_state.borrow_mut() = vec![panel_rect];
    apply_input_region(&win, &[panel_rect]);
    assert!(
        pump_until(|| paint_count.get() > before_open),
        "open phase did not paint"
    );
    drain_events_and_flush(&display, "OPEN");

    let before_close = paint_count.get();
    let hidden_pill = build_pill_for_activity(
        None,
        Finish::Graphite,
        SurfaceMode::Solid,
        false,
        Some(180),
        None,
    );
    assert!(!hidden_pill.is_visible());
    outline.set_child(Some(&hidden_pill));
    outline.snap(Frame::pill(pill_rect));
    region_state.borrow_mut().clear();
    apply_input_region(&win, &[]);
    let _ = pump_until(|| paint_count.get() > before_close);
    drain_events_and_flush(&display, "CLOSE");

    win.destroy();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Phase {
    Startup,
    Open,
    Close,
}

fn normalize_wl_id(token: &str) -> String {
    token.trim().replace('#', "@")
}

fn parse_method_args(line: &str, method: &str) -> Option<(String, String)> {
    let arrow = line.find(" -> ")?;
    let call = line[arrow + 4..].trim();
    let dot_method = format!(".{method}(");
    let idx = call.find(&dot_method)?;
    let receiver = normalize_wl_id(&call[..idx]);
    let rest = &call[idx + dot_method.len()..];
    let args = rest.strip_suffix(')')?;
    Some((receiver, args.to_owned()))
}

#[test]
fn top_notch_hidden_pill_commits_empty_wayland_input_region() {
    let exe = std::env::current_exe().expect("current_exe");
    let out = Command::new(exe)
        .args(["--exact", "wayland_input_region_worker", "--nocapture"])
        .env(WORKER_ENV, "1")
        .env("WAYLAND_DEBUG", "client")
        .output()
        .expect("spawn wayland worker");

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "worker failed ({:?}):\nstderr:\n{stderr}",
        out.status.code()
    );

    type RegionRects = Vec<(i32, i32, i32, i32)>;
    type StagedRegion = Option<RegionRects>;
    type CommittedRegion = (String, StagedRegion);

    let mut phase = Phase::Startup;
    let mut main_surface: Option<String> = None;
    let mut regions: HashMap<String, RegionRects> = HashMap::new();
    let mut pending_input: HashMap<String, StagedRegion> = HashMap::new();
    let mut commits: HashMap<Phase, Vec<CommittedRegion>> = HashMap::new();

    for line in stderr.lines() {
        match line.trim() {
            "IC_PHASE:STARTUP" => {
                phase = Phase::Open;
                continue;
            }
            "IC_PHASE:OPEN" => {
                phase = Phase::Close;
                continue;
            }
            "IC_PHASE:CLOSE" => {
                break;
            }
            _ => {}
        }

        if let Some((_, args)) = parse_method_args(line, "get_xdg_surface")
            && let Some(surf) = args.split(',').nth(1)
        {
            main_surface = Some(normalize_wl_id(surf));
        } else if let Some((_, args)) = parse_method_args(line, "get_layer_surface")
            && let Some(surf) = args.split(',').nth(1)
        {
            main_surface = Some(normalize_wl_id(surf));
        } else if let Some((_, args)) = parse_method_args(line, "create_region") {
            let rid = normalize_wl_id(args.trim_start_matches("new id "));
            regions.insert(rid, Vec::new());
        } else if let Some((rid, args)) = parse_method_args(line, "add")
            && rid.starts_with("wl_region@")
        {
            let nums: Vec<i32> = args
                .split(',')
                .filter_map(|p| p.trim().parse::<i32>().ok())
                .collect();
            if nums.len() == 4 {
                regions
                    .entry(rid)
                    .or_default()
                    .push((nums[0], nums[1], nums[2], nums[3]));
            }
        } else if let Some((rid, _)) = parse_method_args(line, "destroy")
            && rid.starts_with("wl_region@")
        {
            regions.remove(&rid);
        } else if let Some((sid, arg)) = parse_method_args(line, "set_input_region") {
            let staged = if arg.trim() == "nil" {
                None
            } else {
                let rid = normalize_wl_id(&arg);
                Some(regions.get(&rid).cloned().unwrap_or_default())
            };
            pending_input.insert(sid, staged);
        } else if let Some((sid, _)) = parse_method_args(line, "commit")
            && let Some(staged) = pending_input.remove(&sid)
        {
            commits.entry(phase).or_default().push((sid, staged));
        }
    }

    let target_surface = main_surface.expect("main wl_surface not seen in WAYLAND_DEBUG trace");
    let commits_for = |p: Phase| -> Vec<StagedRegion> {
        commits
            .get(&p)
            .into_iter()
            .flatten()
            .filter(|(sid, _)| sid == &target_surface)
            .map(|(_, reg)| reg.clone())
            .collect()
    };

    let startup = commits_for(Phase::Startup);
    assert_eq!(
        startup.last(),
        Some(&Some(Vec::new())),
        "startup did not commit an empty wl_surface.set_input_region on {target_surface}: {startup:?}"
    );

    let open = commits_for(Phase::Open);
    assert_eq!(
        open.last(),
        Some(&Some(vec![(24, 0, PANEL_MAX_W, PANEL_MAX_H)])),
        "open did not commit panel wl_surface.set_input_region on {target_surface}: {open:?}"
    );

    let close = commits_for(Phase::Close);
    assert_eq!(
        close.last(),
        Some(&Some(Vec::new())),
        "close did not commit an empty wl_surface.set_input_region on {target_surface}: {close:?}"
    );
}

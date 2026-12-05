use std::path::Path;
use std::rc::Rc;
use std::time::Instant;

use gtk4::prelude::*;
use gtk4::{Align, Orientation, PolicyType};
use islandcast_core::system_monitor::{Monitor, Sample, Snapshot, disk_size, memory_size, percent};
use islandcast_linux::dbus_model::{BatteryState, UdisksMount};
use islandcast_linux::system_monitor::{Proc, disk};
use islandcast_linux::wayland_tools::Step;

use crate::dbus::HardwareSnapshot;
use crate::island::surface::SurfaceMode;
use crate::pages::{apply_surface_classes, make_badge, make_status_dot};
use crate::style::Finish;
use crate::style_tokens;

pub struct SystemView {
    pub root: gtk4::Box,
    cpu_val: gtk4::Label,
    cpu_bar: gtk4::ProgressBar,
    mem_val: gtk4::Label,
    mem_bar: gtk4::ProgressBar,
    disk_val: gtk4::Label,
    disk_bar: gtk4::ProgressBar,
    net_val: gtk4::Label,
    proc_card: gtk4::Box,
    proc_list: gtk4::Box,
}

impl SystemView {
    pub fn update_snapshot(&self, snapshot: &Snapshot) {
        let (cpu_text, cpu_frac) = snapshot
            .cpu
            .map_or(("—".to_owned(), 0.0), |c| (percent(c), c.clamp(0.0, 1.0)));
        let (mem_text, mem_frac) = {
            let frac = if snapshot.memory.total > 0 {
                (snapshot.memory.used as f64 / snapshot.memory.total as f64).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (
                format!(
                    "{} / {}",
                    memory_size(snapshot.memory.used),
                    memory_size(snapshot.memory.total)
                ),
                frac,
            )
        };
        let (disk_text, disk_frac) = snapshot.disk.map_or(("—".to_owned(), 0.0), |d| {
            let used = d.total.saturating_sub(d.free);
            let frac = if d.total > 0 {
                (used as f64 / d.total as f64).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (format!("{} free", disk_size(d.free)), frac)
        });
        let net_text = snapshot.network.map_or_else(
            || "Measuring…".to_owned(),
            |n| format!("↓ {}/s · ↑ {}/s", format_rate(n.down), format_rate(n.up)),
        );

        self.cpu_val.set_text(&cpu_text);
        set_usage_bar(&self.cpu_bar, cpu_frac);
        self.mem_val.set_text(&mem_text);
        set_usage_bar(&self.mem_bar, mem_frac);
        self.disk_val.set_text(&disk_text);
        set_usage_bar(&self.disk_bar, disk_frac);
        self.net_val.set_text(&net_text);
        populate_process_rows(&self.proc_card, &self.proc_list, Some(snapshot));
    }
}

pub struct SystemCallbacks {
    pub on_back: Rc<dyn Fn()>,
    pub on_volume: Rc<dyn Fn(Step)>,
    pub on_brightness: Rc<dyn Fn(Step)>,
    pub on_power_profile: Rc<dyn Fn(String)>,
    pub on_bluetooth_toggle: Rc<dyn Fn(String, bool)>,
    pub on_eject: Rc<dyn Fn(UdisksMount)>,
}

/// Takes one `/proc` + `statvfs` sample and feeds it into `monitor`. Called ONLY while System page
/// is visible (0 wakes at rest!).
pub fn sample_system_monitor(monitor: &mut Monitor) -> Option<Snapshot> {
    let proc = Proc::system();
    let memory = proc.memory().ok()?;
    let sample = Sample {
        at: Instant::now(),
        cpu: proc.cpu().ok(),
        memory,
        disk: disk(Path::new("/")).ok(),
        network: proc.network().ok(),
        processes: proc.processes().unwrap_or_default(),
        volumes: Vec::new(),
    };
    Some(monitor.record(sample))
}

pub fn build_system_widget(
    snapshot: Option<&Snapshot>,
    hardware: &HardwareSnapshot,
    finish: Finish,
    surface: SurfaceMode,
    callbacks: SystemCallbacks,
) -> gtk4::Box {
    build_system_view(snapshot, hardware, finish, surface, callbacks).root
}

pub fn build_system_view(
    snapshot: Option<&Snapshot>,
    hardware: &HardwareSnapshot,
    finish: Finish,
    surface: SurfaceMode,
    callbacks: SystemCallbacks,
) -> SystemView {
    let root = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
    root.add_css_class("island");
    root.set_hexpand(true);
    root.set_vexpand(true);
    apply_surface_classes(&root, finish, surface, false);

    // Header
    let header = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    header.set_margin_top(style_tokens::SPACE_2);
    header.set_margin_start(style_tokens::SPACE_3);
    header.set_margin_end(style_tokens::SPACE_3);
    header.set_valign(Align::Center);

    let back = gtk4::Button::from_icon_name("go-previous-symbolic");
    back.add_css_class("ic-ghost");
    back.add_css_class("icon-size-lg");
    back.set_tooltip_text(Some("Back"));
    let on_back = callbacks.on_back.clone();
    back.connect_clicked(move |_| on_back());
    header.append(&back);

    let title = gtk4::Label::new(Some("System & Hardware"));
    title.set_hexpand(true);
    title.set_halign(Align::Start);
    title.add_css_class("text-lg");
    title.add_css_class("fw-semibold");
    title.add_css_class("text-strong");
    header.append(&title);

    if let Some(bat) = hardware
        .battery
        .as_ref()
        .filter(|b| b.is_battery() && b.present)
    {
        let state_str = match bat.state {
            BatteryState::Charging => "CHG",
            BatteryState::FullyCharged => "FULL",
            BatteryState::Discharging => "BAT",
            _ => "PWR",
        };
        let tone = if bat.percentage <= 15.0 {
            "critical"
        } else if bat.percentage <= 30.0 {
            "warning"
        } else {
            "ok"
        };
        let bat_badge = make_badge(&format!("{state_str} {:.0}%", bat.percentage), Some(tone));
        header.append(&bat_badge);
    }
    root.append(&header);

    let content = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
    content.set_margin_start(style_tokens::SPACE_3);
    content.set_margin_end(style_tokens::SPACE_3);
    content.set_margin_bottom(style_tokens::SPACE_2);

    // 1. Live CPU / RAM / Disk / Net grid
    let metrics_grid = gtk4::Grid::new();
    metrics_grid.set_column_homogeneous(true);
    metrics_grid.set_column_spacing(style_tokens::SPACE_2 as u32);
    metrics_grid.set_row_spacing(style_tokens::SPACE_1 as u32);

    let (cpu_text, cpu_frac) = snapshot
        .and_then(|s| s.cpu)
        .map_or(("—".to_owned(), 0.0), |c| (percent(c), c.clamp(0.0, 1.0)));
    let (mem_text, mem_frac) = snapshot.map_or(("—".to_owned(), 0.0), |s| {
        let frac = if s.memory.total > 0 {
            (s.memory.used as f64 / s.memory.total as f64).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (
            format!(
                "{} / {}",
                memory_size(s.memory.used),
                memory_size(s.memory.total)
            ),
            frac,
        )
    });
    let (disk_text, disk_frac) =
        snapshot
            .and_then(|s| s.disk)
            .map_or(("—".to_owned(), 0.0), |d| {
                let used = d.total.saturating_sub(d.free);
                let frac = if d.total > 0 {
                    (used as f64 / d.total as f64).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (format!("{} free", disk_size(d.free)), frac)
            });
    let net_text = snapshot.and_then(|s| s.network).map_or_else(
        || "Measuring…".to_owned(),
        |n| format!("↓ {}/s · ↑ {}/s", format_rate(n.down), format_rate(n.up)),
    );

    let (cpu_card, cpu_val, cpu_bar) = metric_card_with_bar("CPU", &cpu_text, cpu_frac);
    let (mem_card, mem_val, mem_bar) = metric_card_with_bar("Memory", &mem_text, mem_frac);
    let (disk_card, disk_val, disk_bar) = metric_card_with_bar("Disk /", &disk_text, disk_frac);
    let (net_card, net_val) = metric_card_value_only("Network", &net_text);

    metrics_grid.attach(&cpu_card, 0, 0, 1, 1);
    metrics_grid.attach(&mem_card, 1, 0, 1, 1);
    metrics_grid.attach(&disk_card, 0, 1, 1, 1);
    metrics_grid.attach(&net_card, 1, 1, 1, 1);
    content.append(&metrics_grid);

    // 2. Volume, Brightness & Power Profile controls
    let hw_card = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
    hw_card.add_css_class("bento-tile");

    let av_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    let vol_lbl = gtk4::Label::new(Some("Volume"));
    vol_lbl.add_css_class("text-xs");
    vol_lbl.add_css_class("fw-semibold");
    vol_lbl.add_css_class("text-secondary");
    av_row.append(&vol_lbl);

    for (label, step) in [
        ("−", Step::Lower),
        ("Mute", Step::MuteToggle),
        ("+", Step::Raise),
    ] {
        let btn = gtk4::Button::with_label(label);
        btn.add_css_class("ic-chip");
        btn.add_css_class("text-xs");
        let on_vol = callbacks.on_volume.clone();
        btn.connect_clicked(move |_| on_vol(step));
        av_row.append(&btn);
    }

    let sp = gtk4::Box::new(Orientation::Horizontal, 0);
    sp.set_hexpand(true);
    av_row.append(&sp);

    let br_lbl = gtk4::Label::new(Some("Brightness"));
    br_lbl.add_css_class("text-xs");
    br_lbl.add_css_class("fw-semibold");
    br_lbl.add_css_class("text-secondary");
    av_row.append(&br_lbl);

    for (label, step) in [("−", Step::Lower), ("+", Step::Raise)] {
        let btn = gtk4::Button::with_label(label);
        btn.add_css_class("ic-chip");
        btn.add_css_class("text-xs");
        let on_br = callbacks.on_brightness.clone();
        btn.connect_clicked(move |_| on_br(step));
        av_row.append(&btn);
    }
    hw_card.append(&av_row);

    // Power profiles row
    let pp_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    let pp_lbl = gtk4::Label::new(Some("Power Profile"));
    pp_lbl.set_hexpand(true);
    pp_lbl.set_halign(Align::Start);
    pp_lbl.add_css_class("text-xs");
    pp_lbl.add_css_class("fw-semibold");
    pp_lbl.add_css_class("text-secondary");
    pp_row.append(&pp_lbl);

    let profiles = if hardware.power_profiles.is_empty() {
        vec![
            "power-saver".to_owned(),
            "balanced".to_owned(),
            "performance".to_owned(),
        ]
    } else {
        hardware.power_profiles.clone()
    };
    for prof in profiles {
        let pretty = match prof.as_str() {
            "power-saver" => "Saver",
            "balanced" => "Balanced",
            "performance" => "Performance",
            other => other,
        };
        let btn = gtk4::Button::with_label(pretty);
        btn.add_css_class("ic-chip");
        btn.add_css_class("text-xs");
        if hardware.active_power_profile.as_deref() == Some(prof.as_str()) {
            btn.add_css_class("active");
        }
        let on_pp = callbacks.on_power_profile.clone();
        let prof_owned = prof.clone();
        btn.connect_clicked(move |_| on_pp(prof_owned.clone()));
        pp_row.append(&btn);
    }
    hw_card.append(&pp_row);
    content.append(&hw_card);

    // 3. Top processes (updated in place on 1 Hz ticks)
    let proc_card = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
    proc_card.add_css_class("bento-tile");
    let proc_heading = gtk4::Label::new(Some("Top Processes"));
    proc_heading.set_halign(Align::Start);
    proc_heading.add_css_class("text-xs");
    proc_heading.add_css_class("fw-semibold");
    proc_heading.add_css_class("text-secondary");
    proc_card.append(&proc_heading);
    let proc_list = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_HALF);
    proc_card.append(&proc_list);
    populate_process_rows(&proc_card, &proc_list, snapshot);
    content.append(&proc_card);

    // 4. Bluetooth devices (BlueZ)
    if !hardware.bluetooth_devices.is_empty() {
        let bt_card = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_HALF);
        bt_card.add_css_class("bento-tile");
        let h = gtk4::Label::new(Some("Bluetooth"));
        h.set_halign(Align::Start);
        h.add_css_class("text-xs");
        h.add_css_class("fw-semibold");
        h.add_css_class("text-secondary");
        bt_card.append(&h);

        for dev in &hardware.bluetooth_devices {
            let row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            row.set_valign(Align::Center);
            row.append(&make_status_dot(dev.connected.then_some("ok")));

            let name = gtk4::Label::new(Some(&dev.name));
            name.set_hexpand(true);
            name.set_halign(Align::Start);
            name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            name.add_css_class("text-sm");
            name.add_css_class("text-strong");
            row.append(&name);

            if let Some(pct) = dev.battery {
                let bat = gtk4::Label::new(Some(&format!("{pct}%")));
                bat.add_css_class("text-xs");
                bat.add_css_class("numeric");
                bat.add_css_class("text-secondary");
                row.append(&bat);
            }

            let btn = gtk4::Button::with_label(if dev.connected {
                "Disconnect"
            } else {
                "Connect"
            });
            btn.add_css_class("ic-chip");
            btn.add_css_class("text-xs");
            let path = dev.path.clone();
            let want_connect = !dev.connected;
            let on_bt = callbacks.on_bluetooth_toggle.clone();
            btn.connect_clicked(move |_| on_bt(path.clone(), want_connect));
            row.append(&btn);
            bt_card.append(&row);
        }
        content.append(&bt_card);
    }

    // 5. Removable Drives (UDisks2)
    if !hardware.removable_mounts.is_empty() {
        let ud_card = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
        ud_card.add_css_class("bento-tile");
        let h = gtk4::Label::new(Some("Removable Drives"));
        h.set_halign(Align::Start);
        h.add_css_class("text-xs");
        h.add_css_class("fw-semibold");
        h.add_css_class("text-secondary");
        ud_card.append(&h);

        for mount in &hardware.removable_mounts {
            let row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            row.set_valign(Align::Center);
            let name = gtk4::Label::new(Some(&mount.volume.name));
            name.add_css_class("text-sm");
            name.add_css_class("fw-medium");
            name.add_css_class("text-strong");
            let path = gtk4::Label::new(Some(&mount.volume.path));
            path.set_hexpand(true);
            path.set_halign(Align::Start);
            path.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            path.add_css_class("text-xs");
            path.add_css_class("mono");
            path.add_css_class("text-secondary");
            let eject = gtk4::Button::with_label("Eject");
            eject.add_css_class("ic-chip");
            eject.add_css_class("text-xs");
            let m_owned = mount.clone();
            let on_eject = callbacks.on_eject.clone();
            eject.connect_clicked(move |_| on_eject(m_owned.clone()));
            row.append(&name);
            row.append(&path);
            row.append(&eject);
            ud_card.append(&row);
        }
        content.append(&ud_card);
    }

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .vexpand(true)
        .hexpand(true)
        .child(&content)
        .build();
    scroll.set_margin_bottom(style_tokens::SPACE_3);
    root.append(&scroll);
    SystemView {
        root,
        cpu_val,
        cpu_bar,
        mem_val,
        mem_bar,
        disk_val,
        disk_bar,
        net_val,
        proc_card,
        proc_list,
    }
}

fn populate_process_rows(
    proc_card: &gtk4::Box,
    proc_list: &gtk4::Box,
    snapshot: Option<&Snapshot>,
) {
    while let Some(c) = proc_list.first_child() {
        proc_list.remove(&c);
    }
    let Some(snap) = snapshot.filter(|s| !s.top.is_empty()) else {
        proc_card.set_visible(false);
        return;
    };
    proc_card.set_visible(true);
    for p in snap.top.iter().take(5) {
        let row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
        let name = gtk4::Label::new(Some(&p.name));
        name.set_hexpand(true);
        name.set_halign(Align::Start);
        name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        name.add_css_class("text-sm");
        name.add_css_class("text-strong");
        let cpu = gtk4::Label::new(Some(&format!("{:.1}%", p.cpu * 100.0)));
        cpu.set_width_chars(6);
        cpu.set_xalign(1.0);
        cpu.add_css_class("text-xs");
        cpu.add_css_class("numeric");
        cpu.add_css_class("text-secondary");
        let rss = gtk4::Label::new(Some(&memory_size(p.footprint)));
        rss.set_width_chars(8);
        rss.set_xalign(1.0);
        rss.add_css_class("text-xs");
        rss.add_css_class("numeric");
        rss.add_css_class("text-secondary");
        row.append(&name);
        row.append(&cpu);
        row.append(&rss);
        proc_list.append(&row);
    }
}

fn set_usage_bar(bar: &gtk4::ProgressBar, fraction: f64) {
    for cls in ["ok", "warning", "critical"] {
        bar.remove_css_class(cls);
    }
    bar.add_css_class(if fraction >= 0.90 {
        "critical"
    } else if fraction >= 0.75 {
        "warning"
    } else {
        "ok"
    });
    bar.set_fraction(fraction.clamp(0.0, 1.0));
}

fn metric_card_with_bar(
    title: &str,
    value: &str,
    fraction: f64,
) -> (gtk4::Box, gtk4::Label, gtk4::ProgressBar) {
    let (card, v) = metric_card_value_only(title, value);
    let bar = gtk4::ProgressBar::new();
    bar.add_css_class("usage-bar");
    set_usage_bar(&bar, fraction);
    bar.set_show_text(false);
    card.append(&bar);
    (card, v, bar)
}

fn metric_card_value_only(title: &str, value: &str) -> (gtk4::Box, gtk4::Label) {
    let card = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
    card.add_css_class("bento-tile");
    let top = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    let t = gtk4::Label::new(Some(title));
    t.set_hexpand(true);
    t.set_halign(Align::Start);
    t.add_css_class("text-xs");
    t.add_css_class("fw-semibold");
    t.add_css_class("text-secondary");
    let v = gtk4::Label::new(Some(value));
    v.add_css_class("text-sm");
    v.add_css_class("numeric");
    v.add_css_class("fw-semibold");
    v.add_css_class("text-strong");
    top.append(&t);
    top.append(&v);
    card.append(&top);
    (card, v)
}

fn format_rate(bps: u64) -> String {
    if bps >= 1024 * 1024 {
        format!("{:.1} MB", bps as f64 / (1024.0 * 1024.0))
    } else if bps >= 1024 {
        format!("{:.0} KB", bps as f64 / 1024.0)
    } else {
        format!("{bps} B")
    }
}

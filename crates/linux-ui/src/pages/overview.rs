use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Align, Orientation};
use islandcast_core::ipc::{Board, Item, Tone};
use islandcast_linux::dbus_model::PlaybackStatus;
use islandcast_linux::ipc::View as IpcView;

use crate::ai_usage_model::ProviderUsage;
use crate::dbus::MprisState;
use crate::island::surface::SurfaceMode;
use crate::pages::apply_surface_classes;
use crate::style::Finish;
use crate::style_tokens;

pub struct OverviewData<'a> {
    pub board: &'a Board,
    pub ai_usage: &'a [ProviderUsage],
    pub mpris: Option<&'a MprisState>,
    pub timer_summary: Option<String>,
    pub alarm_count: usize,
    pub clipboard_count: usize,
}

pub fn build_overview_widget(
    board: &Board,
    finish: Finish,
    surface: SurfaceMode,
    on_open_tile: Rc<dyn Fn(u8)>,
) -> gtk4::Box {
    let data = OverviewData {
        board,
        ai_usage: &[],
        mpris: None,
        timer_summary: None,
        alarm_count: 0,
        clipboard_count: 0,
    };
    build_overview_with_data(&data, finish, surface, on_open_tile, Rc::new(|_| {}))
}

pub fn build_overview_with_data(
    data: &OverviewData<'_>,
    finish: Finish,
    surface: SurfaceMode,
    on_open_tile: Rc<dyn Fn(u8)>,
    on_open_view: Rc<dyn Fn(IpcView)>,
) -> gtk4::Box {
    let root = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
    root.add_css_class("island");
    root.set_hexpand(true);
    root.set_vexpand(true);
    apply_surface_classes(&root, finish, surface, false);

    let grid = gtk4::Grid::new();
    grid.add_css_class("bento");
    grid.set_row_homogeneous(true);
    grid.set_column_homogeneous(true);
    grid.set_row_spacing(style_tokens::SPACE_3 as u32);
    grid.set_column_spacing(style_tokens::SPACE_3 as u32);
    grid.set_hexpand(true);
    grid.set_vexpand(true);
    let concentric_inset = style_tokens::RADIUS_ISLAND - style_tokens::RADIUS_LG;
    grid.set_margin_top(concentric_inset);
    grid.set_margin_start(concentric_inset);
    grid.set_margin_end(concentric_inset);

    let waiting_tile = build_waiting_tile(data.board, on_open_tile.clone());
    let ai_tile = build_ai_tile(data.ai_usage, on_open_tile.clone());
    let media_tile = build_media_tile(data.mpris, on_open_tile.clone());
    let timer_tile = build_timer_tile(
        data.timer_summary.as_deref(),
        data.alarm_count,
        on_open_tile,
    );

    grid.attach(&waiting_tile, 0, 0, 1, 1);
    grid.attach(&ai_tile, 1, 0, 1, 1);
    grid.attach(&media_tile, 0, 1, 1, 1);
    grid.attach(&timer_tile, 1, 1, 1, 1);
    root.append(&grid);

    // Quick-access bar + keyboard hints
    let footer = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_1);
    footer.set_margin_start(concentric_inset);
    footer.set_margin_end(concentric_inset);
    footer.set_margin_bottom(style_tokens::SPACE_3);
    footer.set_valign(Align::Center);

    let clip_label = if data.clipboard_count > 0 {
        format!("Clipboard ({})", data.clipboard_count)
    } else {
        "Clipboard".to_owned()
    };
    let shortcuts = [
        (IpcView::Clipboard, clip_label),
        (IpcView::Emoji, "Emoji".to_owned()),
        (IpcView::Day, "Day".to_owned()),
        (IpcView::System, "System".to_owned()),
        (IpcView::Settings, "Settings".to_owned()),
    ];
    for (view, lbl) in shortcuts {
        let btn = gtk4::Button::with_label(&lbl);
        btn.add_css_class("ic-chip");
        btn.add_css_class("text-xs");
        let cb = on_open_view.clone();
        btn.connect_clicked(move |_| cb(view));
        footer.append(&btn);
    }

    let spacer = gtk4::Box::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    footer.append(&spacer);

    for (cap, desc) in [("1–4", "Tile"), ("A–Z", "Search"), ("Esc", "Close")] {
        let key = gtk4::Label::new(Some(cap));
        key.add_css_class("keycap");
        key.add_css_class("mono");
        key.add_css_class("text-xs");
        key.add_css_class("text-strong");
        let hint = gtk4::Label::new(Some(desc));
        hint.add_css_class("text-xs");
        hint.add_css_class("text-secondary");
        hint.set_margin_end(style_tokens::SPACE_2);
        footer.append(&key);
        footer.append(&hint);
    }
    root.append(&footer);
    root
}

fn tile_shell(
    title: &str,
    badge: Option<(&str, &str)>,
    shortcut: &str,
    tile_idx: u8,
    on_open_tile: Rc<dyn Fn(u8)>,
) -> gtk4::Box {
    let tile = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
    tile.add_css_class("bento-tile");
    tile.set_hexpand(true);
    tile.set_vexpand(true);

    let header = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    header.set_valign(Align::Center);

    let title_lbl = gtk4::Label::new(Some(title));
    title_lbl.set_halign(Align::Start);
    title_lbl.add_css_class("text-md");
    title_lbl.add_css_class("fw-semibold");
    title_lbl.add_css_class("text-strong");
    header.append(&title_lbl);

    if let Some((txt, cls)) = badge {
        let b = gtk4::Label::new(Some(txt));
        b.add_css_class("badge");
        b.add_css_class(cls);
        b.add_css_class("text-xs");
        b.add_css_class("fw-semibold");
        b.add_css_class("tracking-wide");
        b.add_css_class("numeric");
        header.append(&b);
    }

    let spacer = gtk4::Box::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    header.append(&spacer);

    let cap = gtk4::Label::new(Some(shortcut));
    cap.add_css_class("keycap");
    cap.add_css_class("mono");
    cap.add_css_class("text-xs");
    cap.add_css_class("text-secondary");
    header.append(&cap);
    tile.append(&header);

    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.connect_released(move |_, _, _, _| on_open_tile(tile_idx));
    tile.add_controller(click);
    tile
}

fn build_waiting_tile(board: &Board, on_open_tile: Rc<dyn Fn(u8)>) -> gtk4::Box {
    let count = board.len();
    let count_str = if count == 0 {
        "CLEAR".to_owned()
    } else {
        count.to_string()
    };
    let cls = if board.alert_count() > 0 {
        "warning"
    } else {
        "ok"
    };
    let tile = tile_shell("Waiting", Some((&count_str, cls)), "1", 1, on_open_tile);

    if board.is_empty() {
        let empty = gtk4::Label::new(Some("Nothing waiting"));
        empty.set_halign(Align::Start);
        empty.add_css_class("text-sm");
        empty.add_css_class("text-secondary");
        tile.append(&empty);
    } else {
        for entry in board.entries().take(3) {
            let (line, dot_class) = match &entry.item {
                Item::Alert {
                    source,
                    title,
                    tone,
                    ..
                } => (
                    format!("{}: {title}", source.to_ascii_uppercase()),
                    tone_dot_class(*tone),
                ),
                Item::Progress {
                    title, fraction, ..
                } => (format!("{title} · {:.0}%", fraction * 100.0), Some("ok")),
                Item::Notice { title, tone, .. } => (title.clone(), tone_dot_class(*tone)),
            };
            let row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            row.set_valign(Align::Center);
            let dot = gtk4::Box::new(Orientation::Horizontal, 0);
            dot.add_css_class("status-dot");
            if let Some(c) = dot_class {
                dot.add_css_class(c);
            }
            row.append(&dot);
            let label = gtk4::Label::new(Some(&line));
            label.set_halign(Align::Start);
            label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            label.add_css_class("text-sm");
            label.add_css_class("text-strong");
            label.add_css_class("numeric");
            row.append(&label);
            tile.append(&row);
        }
    }
    tile
}

fn build_ai_tile(ai_usage: &[ProviderUsage], on_open_tile: Rc<dyn Fn(u8)>) -> gtk4::Box {
    let badge_text = if ai_usage.is_empty() {
        "IDLE".to_owned()
    } else {
        format!("{} LIVE", ai_usage.len())
    };
    let tile = tile_shell(
        "AI Usage",
        Some((
            &badge_text,
            if ai_usage.is_empty() {
                "text-muted"
            } else {
                "ok"
            },
        )),
        "2",
        2,
        on_open_tile,
    );

    if ai_usage.is_empty() {
        let empty = gtk4::Label::new(Some("Open to check Claude, Gemini & Codex quotas"));
        empty.set_halign(Align::Start);
        empty.set_wrap(true);
        empty.add_css_class("text-sm");
        empty.add_css_class("text-secondary");
        tile.append(&empty);
    } else {
        for p in ai_usage.iter().take(2) {
            let row = gtk4::Box::new(Orientation::Vertical, 3);
            let line = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            let name = gtk4::Label::new(Some(&p.label));
            name.set_hexpand(true);
            name.set_halign(Align::Start);
            name.add_css_class("text-sm");
            name.add_css_class("fw-medium");
            name.add_css_class("text-strong");
            line.append(&name);

            if let Some(win) = p.primary_window() {
                let pct = gtk4::Label::new(Some(&format!("{:.0}%", win.used_percent)));
                pct.add_css_class("text-xs");
                pct.add_css_class("numeric");
                pct.add_css_class("text-secondary");
                line.append(&pct);
                row.append(&line);

                let bar = gtk4::ProgressBar::new();
                bar.add_css_class("usage-bar");
                bar.add_css_class(if win.used_percent >= 90.0 {
                    "critical"
                } else if win.used_percent >= 75.0 {
                    "warning"
                } else {
                    "ok"
                });
                bar.set_fraction((win.used_percent / 100.0).clamp(0.0, 1.0));
                bar.set_show_text(false);
                row.append(&bar);
            } else {
                let st = gtk4::Label::new(Some(p.status_text.as_deref().unwrap_or("Ready")));
                st.add_css_class("text-xs");
                st.add_css_class("text-muted");
                line.append(&st);
                row.append(&line);
            }
            tile.append(&row);
        }
    }
    tile
}

fn build_media_tile(mpris: Option<&MprisState>, on_open_tile: Rc<dyn Fn(u8)>) -> gtk4::Box {
    let badge = mpris.map(|m| match m.player.status {
        PlaybackStatus::Playing => ("PLAYING", "ok"),
        PlaybackStatus::Paused => ("PAUSED", "warning"),
        PlaybackStatus::Stopped => ("STOPPED", "text-muted"),
    });
    let tile = tile_shell("Now Playing", badge, "3", 3, on_open_tile);

    match mpris {
        Some(m) if !m.player.track.title.is_empty() => {
            let t = gtk4::Label::new(Some(&m.player.track.title));
            t.set_halign(Align::Start);
            t.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            t.add_css_class("text-md");
            t.add_css_class("fw-semibold");
            t.add_css_class("text-strong");
            tile.append(&t);

            let artists = m.player.track.artists.join(", ");
            if !artists.is_empty() {
                let a = gtk4::Label::new(Some(&artists));
                a.set_halign(Align::Start);
                a.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                a.add_css_class("text-sm");
                a.add_css_class("text-secondary");
                tile.append(&a);
            }
        }
        _ => {
            let empty = gtk4::Label::new(Some("No active media player"));
            empty.set_halign(Align::Start);
            empty.add_css_class("text-sm");
            empty.add_css_class("text-secondary");
            tile.append(&empty);
        }
    }
    tile
}

fn build_timer_tile(
    timer_summary: Option<&str>,
    alarm_count: usize,
    on_open_tile: Rc<dyn Fn(u8)>,
) -> gtk4::Box {
    let badge_text = if timer_summary.is_some() {
        "ACTIVE".to_owned()
    } else if alarm_count > 0 {
        format!("{alarm_count} ALARMS")
    } else {
        "READY".to_owned()
    };
    let cls = if timer_summary.is_some() {
        "warning"
    } else {
        "ok"
    };
    let tile = tile_shell(
        "Timer & Alarm",
        Some((&badge_text, cls)),
        "4",
        4,
        on_open_tile,
    );

    if let Some(summary) = timer_summary {
        let big = gtk4::Label::new(Some(summary));
        big.set_halign(Align::Start);
        big.add_css_class("text-2xl");
        big.add_css_class("fw-bold");
        big.add_css_class("numeric");
        big.add_css_class("text-strong");
        tile.append(&big);
    } else {
        let hint = gtk4::Label::new(Some("5m · 15m · 25m presets or custom alarms"));
        hint.set_halign(Align::Start);
        hint.set_wrap(true);
        hint.add_css_class("text-sm");
        hint.add_css_class("text-secondary");
        tile.append(&hint);
    }
    tile
}

fn tone_dot_class(tone: Tone) -> Option<&'static str> {
    match tone {
        Tone::Success => Some("ok"),
        Tone::Warning => Some("warning"),
        Tone::Danger => Some("critical"),
        Tone::Neutral => None,
    }
}

use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Align, Orientation};
use islandcast_core::ipc::{Board, Item, Tone};

use crate::island::surface::SurfaceMode;
use crate::pages::apply_surface_classes;
use crate::style::Finish;
use crate::style_tokens;

pub fn build_overview_widget(
    board: &Board,
    finish: Finish,
    surface: SurfaceMode,
    on_open_tile: Rc<dyn Fn(u8)>,
) -> gtk4::Box {
    let root = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_3);
    root.add_css_class("island");
    root.set_hexpand(true);
    root.set_vexpand(true);
    root.set_margin_top(0);
    root.set_margin_bottom(0);
    apply_surface_classes(&root, finish, surface, false);

    let grid = gtk4::Grid::new();
    grid.add_css_class("bento");
    grid.set_row_homogeneous(true);
    grid.set_column_homogeneous(true);
    grid.set_row_spacing(style_tokens::SPACE_3 as u32);
    grid.set_column_spacing(style_tokens::SPACE_3 as u32);
    grid.set_hexpand(true);
    grid.set_vexpand(true);
    // Concentric outer inset: 26px island radius - 14px inset = 12px tile radius.
    let concentric_inset = style_tokens::RADIUS_ISLAND - style_tokens::RADIUS_LG;
    grid.set_margin_top(concentric_inset);
    grid.set_margin_start(concentric_inset);
    grid.set_margin_end(concentric_inset);

    let waiting_tile = build_waiting_tile(board, on_open_tile.clone());
    let ai_tile = build_placeholder_tile(
        "2",
        "AI Usage",
        "Agent quotas",
        "No quota data yet",
        on_open_tile.clone(),
        2,
    );
    let day_tile = build_placeholder_tile(
        "3",
        "Day",
        "Agenda & weather",
        "No events today",
        on_open_tile.clone(),
        3,
    );
    let system_tile = build_placeholder_tile(
        "4",
        "System",
        "Machine health",
        "Telemetry offline",
        on_open_tile,
        4,
    );

    grid.attach(&waiting_tile, 0, 0, 1, 1);
    grid.attach(&ai_tile, 1, 0, 1, 1);
    grid.attach(&day_tile, 0, 1, 1, 1);
    grid.attach(&system_tile, 1, 1, 1, 1);

    root.append(&grid);

    let footer = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    footer.set_margin_start(style_tokens::SPACE_4);
    footer.set_margin_end(style_tokens::SPACE_4);
    footer.set_margin_bottom(style_tokens::SPACE_3);
    footer.set_halign(Align::Center);
    footer.set_valign(Align::Center);

    let hints = [
        ("1–4", "Open tile"),
        ("A–Z", "Search launcher"),
        ("Esc", "Close"),
    ];
    for (idx, (cap, desc)) in hints.iter().enumerate() {
        let key = gtk4::Label::new(Some(cap));
        key.add_css_class("keycap");
        key.add_css_class("mono");
        key.add_css_class("text-xs");
        key.add_css_class("text-strong");
        key.set_valign(Align::Center);
        let hint = gtk4::Label::new(Some(desc));
        hint.add_css_class("text-xs");
        hint.add_css_class("text-secondary");
        hint.set_valign(Align::Center);
        if idx + 1 < hints.len() {
            hint.set_margin_end(style_tokens::SPACE_3);
        }
        footer.append(&key);
        footer.append(&hint);
    }

    root.append(&footer);
    root
}

fn build_waiting_tile(board: &Board, on_open_tile: Rc<dyn Fn(u8)>) -> gtk4::Box {
    let tile = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
    tile.add_css_class("bento-tile");
    tile.set_hexpand(true);
    tile.set_vexpand(true);

    let header = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    header.set_valign(Align::Center);

    let title_lbl = gtk4::Label::new(Some("Waiting"));
    title_lbl.set_halign(Align::Start);
    title_lbl.set_valign(Align::Center);
    title_lbl.add_css_class("text-md");
    title_lbl.add_css_class("fw-semibold");
    title_lbl.add_css_class("text-strong");
    header.append(&title_lbl);

    let count = board.len();
    let count_badge = gtk4::Label::new(Some(&if count == 0 {
        "CLEAR".to_owned()
    } else {
        format!("{count}")
    }));
    count_badge.add_css_class("badge");
    count_badge.add_css_class("text-xs");
    count_badge.add_css_class("fw-semibold");
    count_badge.add_css_class("tracking-wide");
    count_badge.add_css_class("numeric");
    count_badge.set_valign(Align::Center);
    count_badge.add_css_class(if board.alert_count() > 0 {
        "warning"
    } else {
        "ok"
    });
    header.append(&count_badge);

    let spacer = gtk4::Box::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    header.append(&spacer);

    let cap = gtk4::Label::new(Some("1"));
    cap.add_css_class("keycap");
    cap.add_css_class("mono");
    cap.add_css_class("text-xs");
    cap.add_css_class("text-secondary");
    cap.set_valign(Align::Center);
    header.append(&cap);
    tile.append(&header);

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
            if let Some(cls) = dot_class {
                dot.add_css_class(cls);
            }
            dot.set_valign(Align::Center);
            row.append(&dot);

            let label = gtk4::Label::new(Some(&line));
            label.set_halign(Align::Start);
            label.set_valign(Align::Center);
            label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            label.add_css_class("text-sm");
            label.add_css_class("text-strong");
            label.add_css_class("numeric");
            row.append(&label);
            tile.append(&row);
        }
    }

    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.connect_released(move |_, _, _, _| on_open_tile(1));
    tile.add_controller(click);
    tile
}

fn build_placeholder_tile(
    shortcut: &str,
    title: &str,
    subtitle: &str,
    note: &str,
    on_open_tile: Rc<dyn Fn(u8)>,
    tile_index: u8,
) -> gtk4::Box {
    let tile = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
    tile.add_css_class("bento-tile");
    tile.set_hexpand(true);
    tile.set_vexpand(true);

    tile.append(&tile_header(title, shortcut));

    let sub = gtk4::Label::new(Some(subtitle));
    sub.set_halign(Align::Start);
    sub.add_css_class("text-sm");
    sub.add_css_class("fw-medium");
    sub.add_css_class("text-strong");
    tile.append(&sub);

    let desc = gtk4::Label::new(Some(note));
    desc.set_halign(Align::Start);
    desc.set_wrap(true);
    desc.add_css_class("text-xs");
    desc.add_css_class("text-secondary");
    tile.append(&desc);

    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.connect_released(move |_, _, _, _| on_open_tile(tile_index));
    tile.add_controller(click);
    tile
}

fn tile_header(title: &str, shortcut: &str) -> gtk4::Box {
    let header = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    header.set_valign(Align::Center);
    let label = gtk4::Label::new(Some(title));
    label.set_hexpand(true);
    label.set_halign(Align::Start);
    label.set_valign(Align::Center);
    label.add_css_class("text-md");
    label.add_css_class("fw-semibold");
    label.add_css_class("text-strong");

    let cap = gtk4::Label::new(Some(shortcut));
    cap.add_css_class("keycap");
    cap.add_css_class("mono");
    cap.add_css_class("text-xs");
    cap.add_css_class("text-secondary");
    cap.set_valign(Align::Center);

    header.append(&label);
    header.append(&cap);
    header
}

fn tone_dot_class(tone: Tone) -> Option<&'static str> {
    match tone {
        Tone::Success => Some("ok"),
        Tone::Warning => Some("warning"),
        Tone::Danger => Some("critical"),
        Tone::Neutral => None,
    }
}

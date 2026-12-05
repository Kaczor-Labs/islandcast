use std::ffi::OsString;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Align, Orientation, PolicyType};
use islandcast_core::day::LocalClock;
use islandcast_core::day::agenda::{countdown, today_events};

use crate::ics::{CalendarEntry, is_safe_http_url};
use crate::island::surface::SurfaceMode;
use crate::launcher_model::{LaunchSpec, spawn_detached};
use crate::pages::apply_surface_classes;
use crate::style::Finish;
use crate::style_tokens;

pub struct DayCallbacks {
    pub on_back: Rc<dyn Fn()>,
    pub on_open_settings: Rc<dyn Fn()>,
}

pub fn build_day_widget(
    entries: &[CalendarEntry],
    now_unix: i64,
    clock: &LocalClock,
    finish: Finish,
    surface: SurfaceMode,
    callbacks: DayCallbacks,
) -> gtk4::Box {
    let root = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
    root.add_css_class("island");
    root.set_hexpand(true);
    root.set_vexpand(true);
    apply_surface_classes(&root, finish, surface, false);

    let (day_start, day_end) = clock.day_bounds(now_unix);
    let raw_events = entries.iter().map(|e| e.event.clone()).collect();
    let today = today_events(raw_events, now_unix, day_start, day_end);

    // Header
    let header = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    header.set_margin_top(style_tokens::SPACE_3);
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

    let title = gtk4::Label::new(Some("Day"));
    title.set_halign(Align::Start);
    title.add_css_class("text-lg");
    title.add_css_class("fw-semibold");
    title.add_css_class("text-strong");
    header.append(&title);

    if let Some(next_ev) = today
        .iter()
        .find(|e| !e.is_all_day)
        .or_else(|| today.first())
    {
        let next_txt = format!("NEXT · {}", countdown(next_ev, now_unix, clock));
        let badge = gtk4::Label::new(Some(&next_txt));
        badge.add_css_class("badge");
        badge.add_css_class("ok");
        badge.add_css_class("text-xs");
        badge.add_css_class("tracking-wide");
        badge.add_css_class("numeric");
        header.append(&badge);
    }

    let spacer = gtk4::Box::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    header.append(&spacer);

    let cfg_btn = gtk4::Button::with_label("Calendars…");
    cfg_btn.add_css_class("ic-ghost");
    cfg_btn.add_css_class("text-xs");
    let on_settings = callbacks.on_open_settings.clone();
    cfg_btn.connect_clicked(move |_| on_settings());
    header.append(&cfg_btn);
    root.append(&header);

    let list = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
    list.set_margin_start(style_tokens::SPACE_3);
    list.set_margin_end(style_tokens::SPACE_3);
    list.set_margin_bottom(style_tokens::SPACE_3);

    if today.is_empty() {
        let empty = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
        empty.set_vexpand(true);
        empty.set_valign(Align::Center);
        empty.set_halign(Align::Center);

        let h = gtk4::Label::new(Some("No events left today"));
        h.add_css_class("text-md");
        h.add_css_class("fw-medium");
        h.add_css_class("text-strong");
        let sub = gtk4::Label::new(Some(
            "Add .ics files or folders in Settings → Day to show your schedule.",
        ));
        sub.add_css_class("text-sm");
        sub.add_css_class("text-secondary");
        empty.append(&h);
        empty.append(&sub);
        list.append(&empty);
    } else {
        for ev in &today {
            let meta_entry = entries.iter().find(|e| e.event.id == ev.id);
            let card = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_3);
            card.add_css_class("bento-tile");
            card.set_valign(Align::Center);

            let time_col = gtk4::Box::new(Orientation::Vertical, 2);
            time_col.set_size_request(92, -1);
            let time_txt = if ev.is_all_day {
                "All day".to_owned()
            } else {
                format!(
                    "{} – {}",
                    clock.time(ev.start_unix),
                    clock.time(ev.end_unix)
                )
            };
            let t_lbl = gtk4::Label::new(Some(&time_txt));
            t_lbl.set_halign(Align::Start);
            t_lbl.add_css_class("text-xs");
            t_lbl.add_css_class("numeric");
            t_lbl.add_css_class("text-strong");
            time_col.append(&t_lbl);

            let cd = gtk4::Label::new(Some(&countdown(ev, now_unix, clock)));
            cd.set_halign(Align::Start);
            cd.add_css_class("text-xs");
            cd.add_css_class("numeric");
            cd.add_css_class("text-muted");
            time_col.append(&cd);
            card.append(&time_col);

            let detail_col = gtk4::Box::new(Orientation::Vertical, 2);
            detail_col.set_hexpand(true);
            let ev_title = gtk4::Label::new(Some(&ev.title));
            ev_title.set_halign(Align::Start);
            ev_title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            ev_title.add_css_class("text-base");
            ev_title.add_css_class("fw-semibold");
            ev_title.add_css_class("text-strong");
            detail_col.append(&ev_title);

            if let Some(loc) = meta_entry.and_then(|m| m.location.as_deref()) {
                let loc_lbl = gtk4::Label::new(Some(loc));
                loc_lbl.set_halign(Align::Start);
                loc_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                loc_lbl.add_css_class("text-xs");
                loc_lbl.add_css_class("text-secondary");
                detail_col.append(&loc_lbl);
            }
            card.append(&detail_col);

            if let Some(url) = meta_entry
                .and_then(|m| m.join_url.as_deref())
                .filter(|u| is_safe_http_url(u))
            {
                let join = gtk4::Button::with_label("Join");
                join.add_css_class("primary");
                join.add_css_class("text-xs");
                let url_owned = url.to_owned();
                join.connect_clicked(move |_| {
                    let _ = spawn_detached(&LaunchSpec {
                        argv: vec![OsString::from("xdg-open"), OsString::from(&url_owned)],
                        working_dir: None,
                    });
                });
                card.append(&join);
            }

            list.append(&card);
        }
    }

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .vexpand(true)
        .hexpand(true)
        .child(&list)
        .build();
    root.append(&scroll);
    root
}

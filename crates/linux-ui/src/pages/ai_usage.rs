use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Align, Orientation, PolicyType};
use islandcast_core::ai_usage::{Pace, countdown, pace};

use crate::ai_usage_model::ProviderUsage;
use crate::island::surface::SurfaceMode;
use crate::pages::apply_surface_classes;
use crate::style::Finish;
use crate::style_tokens;

pub struct AiUsageCallbacks {
    pub on_back: Rc<dyn Fn()>,
    pub on_refresh: Rc<dyn Fn()>,
}

pub fn build_ai_usage_widget(
    providers: &[ProviderUsage],
    refreshing: bool,
    now_unix: i64,
    finish: Finish,
    surface: SurfaceMode,
    callbacks: AiUsageCallbacks,
) -> gtk4::Box {
    let root = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
    root.add_css_class("island");
    root.set_hexpand(true);
    root.set_vexpand(true);
    apply_surface_classes(&root, finish, surface, false);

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

    let title = gtk4::Label::new(Some("AI Usage"));
    title.set_hexpand(true);
    title.set_halign(Align::Start);
    title.add_css_class("text-lg");
    title.add_css_class("fw-semibold");
    title.add_css_class("text-strong");
    header.append(&title);

    let refresh_btn = gtk4::Button::with_label(if refreshing {
        "Refreshing…"
    } else {
        "Refresh"
    });
    refresh_btn.add_css_class("ic-ghost");
    refresh_btn.add_css_class("text-xs");
    refresh_btn.set_sensitive(!refreshing);
    let on_refresh = callbacks.on_refresh.clone();
    refresh_btn.connect_clicked(move |_| on_refresh());
    header.append(&refresh_btn);

    let cap = gtk4::Label::new(Some("Ctrl+R"));
    cap.add_css_class("keycap");
    cap.add_css_class("mono");
    cap.add_css_class("text-xs");
    header.append(&cap);
    root.append(&header);

    let list = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
    list.set_margin_start(style_tokens::SPACE_3);
    list.set_margin_end(style_tokens::SPACE_3);
    list.set_margin_bottom(style_tokens::SPACE_3);

    if providers.is_empty() {
        let empty = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
        empty.set_vexpand(true);
        empty.set_valign(Align::Center);
        empty.set_halign(Align::Center);

        let h = gtk4::Label::new(Some("No AI usage data yet"));
        h.add_css_class("text-md");
        h.add_css_class("fw-medium");
        h.add_css_class("text-strong");
        let sub = gtk4::Label::new(Some(
            "Press Ctrl+R or Refresh to query installed Claude, Gemini, Codex or Grok collectors.",
        ));
        sub.add_css_class("text-sm");
        sub.add_css_class("text-secondary");
        empty.append(&h);
        empty.append(&sub);
        list.append(&empty);
    } else {
        for item in providers {
            let card = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
            card.add_css_class("bento-tile");

            let top = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            top.set_valign(Align::Center);

            let dot = gtk4::Box::new(Orientation::Horizontal, 0);
            dot.add_css_class("status-dot");
            let dot_cls = match item.primary_window() {
                Some(w) if w.remaining_percent <= 10.0 => "critical",
                Some(w) if w.remaining_percent <= 25.0 => "warning",
                Some(_) if !item.stale => "ok",
                _ => "warning",
            };
            dot.add_css_class(dot_cls);
            dot.set_valign(Align::Center);
            top.append(&dot);

            let name = gtk4::Label::new(Some(&item.label));
            name.set_halign(Align::Start);
            name.add_css_class("text-md");
            name.add_css_class("fw-semibold");
            name.add_css_class("text-strong");
            top.append(&name);

            if let Some(plan) = &item.plan {
                let badge = gtk4::Label::new(Some(&plan.to_ascii_uppercase()));
                badge.add_css_class("badge");
                badge.add_css_class("text-xs");
                badge.add_css_class("tracking-wide");
                badge.add_css_class("text-secondary");
                top.append(&badge);
            }

            let spacer = gtk4::Box::new(Orientation::Horizontal, 0);
            spacer.set_hexpand(true);
            top.append(&spacer);

            if item.stale {
                let stale = gtk4::Label::new(Some("CACHED"));
                stale.add_css_class("badge");
                stale.add_css_class("warning");
                stale.add_css_class("text-xs");
                stale.add_css_class("tracking-wide");
                top.append(&stale);
            } else if let Some(st) = &item.status_text {
                let st_lbl = gtk4::Label::new(Some(st));
                st_lbl.add_css_class("text-xs");
                st_lbl.add_css_class("text-secondary");
                top.append(&st_lbl);
            }
            card.append(&top);

            if let Some(report) = &item.report {
                for win in &report.windows {
                    let row = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
                    let meta = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);

                    let wlbl = gtk4::Label::new(Some(&win.label));
                    wlbl.set_hexpand(true);
                    wlbl.set_halign(Align::Start);
                    wlbl.add_css_class("text-sm");
                    wlbl.add_css_class("text-strong");
                    meta.append(&wlbl);

                    let pace_tag = match pace(win, now_unix) {
                        Pace::Ahead { .. } => Some(("FAST", "warning")),
                        Pace::Exhausted => Some(("LIMIT", "critical")),
                        Pace::Steady => Some(("STEADY", "ok")),
                        Pace::Unknown => None,
                    };
                    if let Some((ptxt, pcls)) = pace_tag {
                        let pb = gtk4::Label::new(Some(ptxt));
                        pb.add_css_class("badge");
                        pb.add_css_class(pcls);
                        pb.add_css_class("text-xs");
                        pb.add_css_class("tracking-wide");
                        meta.append(&pb);
                    }

                    if let Some(resets) = win.resets_at {
                        let span = countdown(resets.saturating_sub(now_unix));
                        let r_lbl = gtk4::Label::new(Some(&format!("resets {span}")));
                        r_lbl.add_css_class("text-xs");
                        r_lbl.add_css_class("numeric");
                        r_lbl.add_css_class("text-muted");
                        meta.append(&r_lbl);
                    }

                    let pct = gtk4::Label::new(Some(&format!("{:.0}% used", win.used_percent)));
                    pct.add_css_class("text-sm");
                    pct.add_css_class("numeric");
                    pct.add_css_class("fw-medium");
                    pct.add_css_class("text-strong");
                    meta.append(&pct);
                    row.append(&meta);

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
                    card.append(&row);
                }
            } else if let Some(help) = &item.auth_help {
                let h = gtk4::Label::new(Some(help));
                h.set_halign(Align::Start);
                h.set_wrap(true);
                h.add_css_class("text-xs");
                h.add_css_class("text-secondary");
                card.append(&h);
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

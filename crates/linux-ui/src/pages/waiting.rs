use std::ffi::OsString;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Align, Orientation, PolicyType};
use islandcast_core::ipc::{Board, Item, Tone};

use crate::island::surface::SurfaceMode;
use crate::launcher_model::{LaunchSpec, spawn_detached};
use crate::pages::apply_surface_classes;
use crate::style::Finish;
use crate::style_tokens;

pub fn is_safe_http_url(url: &str) -> bool {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    let Some(rest) = rest else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && !host.chars().any(char::is_whitespace)
}

pub struct WaitingCallbacks {
    pub on_back: Rc<dyn Fn()>,
    pub on_dismiss: Rc<dyn Fn(String)>,
    pub on_clear_all: Rc<dyn Fn()>,
}

pub fn build_waiting_widget(
    board: &Board,
    finish: Finish,
    surface: SurfaceMode,
    callbacks: WaitingCallbacks,
) -> gtk4::Box {
    let root = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
    root.add_css_class("island");
    root.set_hexpand(true);
    root.set_vexpand(true);
    apply_surface_classes(&root, finish, surface, false);

    // Shared Island header: Back arrow with tooltip, no divider.
    let header = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    header.set_margin_top(style_tokens::SPACE_3);
    header.set_margin_start(style_tokens::SPACE_3);
    header.set_margin_end(style_tokens::SPACE_3);
    header.set_valign(Align::Center);

    let back = gtk4::Button::from_icon_name("go-previous-symbolic");
    back.add_css_class("ic-ghost");
    back.add_css_class("icon-size-lg");
    back.set_valign(Align::Center);
    back.set_tooltip_text(Some("Back"));
    let on_back = callbacks.on_back.clone();
    back.connect_clicked(move |_| on_back());
    header.append(&back);

    let title = gtk4::Label::new(Some("Waiting"));
    title.set_hexpand(true);
    title.set_halign(Align::Start);
    title.set_valign(Align::Center);
    title.add_css_class("text-lg");
    title.add_css_class("fw-semibold");
    title.add_css_class("text-strong");
    header.append(&title);

    if !board.is_empty() {
        let clear = gtk4::Button::with_label("Clear All");
        clear.add_css_class("ic-ghost");
        clear.add_css_class("text-sm");
        clear.set_valign(Align::Center);
        let on_clear = callbacks.on_clear_all.clone();
        clear.connect_clicked(move |_| on_clear());
        header.append(&clear);
    }
    root.append(&header);

    let list = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
    list.set_margin_start(style_tokens::SPACE_3);
    list.set_margin_end(style_tokens::SPACE_3);
    list.set_margin_bottom(style_tokens::SPACE_3);

    if board.is_empty() {
        let empty_box = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
        empty_box.set_vexpand(true);
        empty_box.set_valign(Align::Center);
        empty_box.set_halign(Align::Center);

        let heading = gtk4::Label::new(Some("Nothing waiting"));
        heading.add_css_class("text-md");
        heading.add_css_class("fw-medium");
        heading.add_css_class("text-strong");
        let sub = gtk4::Label::new(Some(
            "Send a notice, progress bar, or alert with islandcast push.",
        ));
        sub.add_css_class("text-sm");
        sub.add_css_class("text-secondary");
        empty_box.append(&heading);
        empty_box.append(&sub);
        list.append(&empty_box);
    } else {
        for entry in board.entries() {
            let card = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
            card.add_css_class("bento-tile");

            let top = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            top.set_valign(Align::Center);
            let id_for_dismiss = entry.id.clone();

            match &entry.item {
                Item::Alert {
                    source,
                    title,
                    detail,
                    target_url,
                    tone,
                } => {
                    let badge = make_tone_badge(source, *tone);
                    top.append(&badge);

                    let title_lbl = gtk4::Label::new(Some(title));
                    title_lbl.set_hexpand(true);
                    title_lbl.set_halign(Align::Start);
                    title_lbl.set_valign(Align::Center);
                    title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    title_lbl.add_css_class("text-base");
                    title_lbl.add_css_class("fw-semibold");
                    title_lbl.add_css_class("text-strong");
                    top.append(&title_lbl);

                    if let Some(url) = target_url.as_deref().filter(|u| is_safe_http_url(u)) {
                        let open = gtk4::Button::with_label("Open");
                        open.add_css_class("primary");
                        open.add_css_class("text-xs");
                        open.set_valign(Align::Center);
                        let url_owned = url.to_owned();
                        open.connect_clicked(move |_| {
                            if let Err(err) = spawn_detached(&LaunchSpec {
                                argv: vec![OsString::from("xdg-open"), OsString::from(&url_owned)],
                                working_dir: None,
                            }) {
                                eprintln!("islandcast-ui: failed to spawn xdg-open: {err}");
                            }
                        });
                        top.append(&open);
                    }

                    top.append(&make_dismiss_button(
                        id_for_dismiss,
                        callbacks.on_dismiss.clone(),
                    ));
                    card.append(&top);

                    if let Some(detail) = detail {
                        let d = gtk4::Label::new(Some(detail));
                        d.set_halign(Align::Start);
                        d.set_wrap(true);
                        d.add_css_class("text-sm");
                        d.add_css_class("text-secondary");
                        card.append(&d);
                    }
                }
                Item::Progress {
                    title,
                    fraction,
                    detail,
                } => {
                    let title_lbl = gtk4::Label::new(Some(title));
                    title_lbl.set_hexpand(true);
                    title_lbl.set_halign(Align::Start);
                    title_lbl.set_valign(Align::Center);
                    title_lbl.add_css_class("text-base");
                    title_lbl.add_css_class("fw-semibold");
                    title_lbl.add_css_class("text-strong");
                    top.append(&title_lbl);

                    let pct = gtk4::Label::new(Some(&format!("{:.0}%", fraction * 100.0)));
                    pct.add_css_class("text-sm");
                    pct.add_css_class("numeric");
                    pct.add_css_class("text-strong");
                    pct.set_valign(Align::Center);
                    pct.set_margin_end(style_tokens::SPACE_1);
                    top.append(&pct);

                    top.append(&make_dismiss_button(
                        id_for_dismiss,
                        callbacks.on_dismiss.clone(),
                    ));
                    card.append(&top);

                    let bar = gtk4::ProgressBar::new();
                    bar.add_css_class("usage-bar");
                    bar.add_css_class("ok");
                    bar.set_margin_top(style_tokens::SPACE_1);
                    bar.set_margin_bottom(style_tokens::SPACE_1);
                    bar.set_fraction(fraction.clamp(0.0, 1.0));
                    bar.set_show_text(false);
                    card.append(&bar);

                    if let Some(detail) = detail {
                        let d = gtk4::Label::new(Some(detail));
                        d.set_halign(Align::Start);
                        d.set_wrap(true);
                        d.add_css_class("text-sm");
                        d.add_css_class("text-secondary");
                        d.add_css_class("numeric");
                        card.append(&d);
                    }
                }
                Item::Notice {
                    title,
                    detail,
                    tone,
                } => {
                    let badge = make_tone_badge("Notice", *tone);
                    top.append(&badge);

                    let title_lbl = gtk4::Label::new(Some(title));
                    title_lbl.set_hexpand(true);
                    title_lbl.set_halign(Align::Start);
                    title_lbl.set_valign(Align::Center);
                    title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    title_lbl.add_css_class("text-base");
                    title_lbl.add_css_class("fw-semibold");
                    title_lbl.add_css_class("text-strong");
                    top.append(&title_lbl);

                    top.append(&make_dismiss_button(
                        id_for_dismiss,
                        callbacks.on_dismiss.clone(),
                    ));
                    card.append(&top);

                    if let Some(detail) = detail {
                        let d = gtk4::Label::new(Some(detail));
                        d.set_halign(Align::Start);
                        d.set_wrap(true);
                        d.add_css_class("text-sm");
                        d.add_css_class("text-secondary");
                        card.append(&d);
                    }
                }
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

fn make_tone_badge(label: &str, tone: Tone) -> gtk4::Label {
    let badge = gtk4::Label::new(Some(&label.to_ascii_uppercase()));
    badge.add_css_class("badge");
    badge.add_css_class("text-xs");
    badge.add_css_class("fw-semibold");
    badge.add_css_class("tracking-wide");
    badge.set_valign(Align::Center);
    match tone {
        Tone::Success => badge.add_css_class("ok"),
        Tone::Warning => badge.add_css_class("warning"),
        Tone::Danger => badge.add_css_class("critical"),
        Tone::Neutral => {}
    }
    badge
}

fn make_dismiss_button(id: String, on_dismiss: Rc<dyn Fn(String)>) -> gtk4::Button {
    let btn = gtk4::Button::with_label("Dismiss");
    btn.add_css_class("ic-ghost");
    btn.add_css_class("text-xs");
    btn.set_valign(Align::Center);
    btn.connect_clicked(move |_| on_dismiss(id.clone()));
    btn
}

#[cfg(test)]
mod tests {
    use super::is_safe_http_url;

    #[test]
    fn only_http_and_https_with_host_are_allowed() {
        assert!(is_safe_http_url("https://example.com/pr/7"));
        assert!(is_safe_http_url("http://localhost:8080/status"));
        assert!(!is_safe_http_url("https://"));
        assert!(!is_safe_http_url("javascript:alert(1)"));
        assert!(!is_safe_http_url("file:///etc/passwd"));
        assert!(!is_safe_http_url("https://bad host/path"));
    }
}

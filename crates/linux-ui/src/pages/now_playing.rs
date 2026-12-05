use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{Align, Orientation};
use islandcast_core::music::clock_text;
use islandcast_linux::dbus_model::PlaybackStatus;

use crate::dbus::MprisState;
use crate::island::surface::SurfaceMode;
use crate::pages::apply_surface_classes;
use crate::style::Finish;
use crate::style_tokens;

pub struct NowPlayingCallbacks {
    pub on_back: Rc<dyn Fn()>,
    pub on_prev: Rc<dyn Fn()>,
    pub on_play_pause: Rc<dyn Fn()>,
    pub on_next: Rc<dyn Fn()>,
}

pub fn build_now_playing_widget(
    mpris: Option<&MprisState>,
    finish: Finish,
    surface: SurfaceMode,
    callbacks: NowPlayingCallbacks,
) -> gtk4::Box {
    let root = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_3);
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

    let title = gtk4::Label::new(Some("Now Playing"));
    title.set_hexpand(true);
    title.set_halign(Align::Start);
    title.add_css_class("text-lg");
    title.add_css_class("fw-semibold");
    title.add_css_class("text-strong");
    header.append(&title);

    if let Some(m) = mpris {
        let player_name = m
            .bus_name
            .strip_prefix("org.mpris.MediaPlayer2.")
            .unwrap_or(&m.bus_name)
            .split('.')
            .next()
            .unwrap_or("Player")
            .to_ascii_uppercase();
        let badge = gtk4::Label::new(Some(&player_name));
        badge.add_css_class("badge");
        badge.add_css_class(if m.player.status == PlaybackStatus::Playing {
            "ok"
        } else {
            "warning"
        });
        badge.add_css_class("text-xs");
        badge.add_css_class("tracking-wide");
        header.append(&badge);
    }
    root.append(&header);

    let body = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_4);
    body.set_margin_start(style_tokens::SPACE_5);
    body.set_margin_end(style_tokens::SPACE_5);
    body.set_margin_bottom(style_tokens::SPACE_4);
    body.set_vexpand(true);
    body.set_valign(Align::Center);

    let Some(m) = mpris else {
        let icon = gtk4::Image::from_icon_name("audio-x-generic-symbolic");
        icon.add_css_class("icon-size-xl");
        icon.add_css_class("text-muted");
        body.append(&icon);

        let h = gtk4::Label::new(Some("Nothing playing"));
        h.add_css_class("text-lg");
        h.add_css_class("fw-semibold");
        h.add_css_class("text-strong");
        let sub = gtk4::Label::new(Some(
            "Start playback in any MPRIS2 player (Spotify, Firefox, mpv, Chromium).",
        ));
        sub.add_css_class("text-sm");
        sub.add_css_class("text-secondary");
        body.append(&h);
        body.append(&sub);
        root.append(&body);
        return root;
    };

    let card = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_4);
    card.add_css_class("bento-tile");

    let top = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_4);
    top.set_valign(Align::Center);

    // Album art (file:// only, safe local texture load)
    let art_box = gtk4::Box::new(Orientation::Vertical, 0);
    art_box.set_size_request(112, 112);
    art_box.set_valign(Align::Center);
    art_box.set_halign(Align::Center);
    art_box.add_css_class("bento-tile");
    if let Some(tex) = load_local_art(&m.player.track.art_url) {
        let pic = gtk4::Picture::for_paintable(&tex);
        pic.set_size_request(100, 100);
        pic.set_can_shrink(true);
        art_box.append(&pic);
    } else {
        let icon = gtk4::Image::from_icon_name("folder-music-symbolic");
        icon.add_css_class("icon-size-xl");
        icon.add_css_class("text-secondary");
        icon.set_vexpand(true);
        icon.set_valign(Align::Center);
        art_box.append(&icon);
    }
    top.append(&art_box);

    let info = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
    info.set_hexpand(true);
    info.set_valign(Align::Center);

    let track_title = if m.player.track.title.is_empty() {
        "Unknown Track"
    } else {
        &m.player.track.title
    };
    let t_lbl = gtk4::Label::new(Some(track_title));
    t_lbl.set_halign(Align::Start);
    t_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    t_lbl.add_css_class("text-xl");
    t_lbl.add_css_class("fw-semibold");
    t_lbl.add_css_class("text-strong");
    info.append(&t_lbl);

    let artists = m.player.track.artists.join(", ");
    if !artists.is_empty() {
        let a_lbl = gtk4::Label::new(Some(&artists));
        a_lbl.set_halign(Align::Start);
        a_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        a_lbl.add_css_class("text-md");
        a_lbl.add_css_class("text");
        info.append(&a_lbl);
    }
    if !m.player.track.album.is_empty() {
        let al_lbl = gtk4::Label::new(Some(&m.player.track.album));
        al_lbl.set_halign(Align::Start);
        al_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        al_lbl.add_css_class("text-sm");
        al_lbl.add_css_class("text-muted");
        info.append(&al_lbl);
    }
    top.append(&info);
    card.append(&top);

    // Progress bar + numeric timestamps
    let elapsed = m
        .player
        .position_after(Instant::now().saturating_duration_since(m.updated_at))
        .unwrap_or(Duration::ZERO);
    let total = m.player.track.length;
    let frac = total
        .filter(|d| !d.is_zero())
        .map(|d| (elapsed.as_secs_f64() / d.as_secs_f64()).clamp(0.0, 1.0))
        .unwrap_or(0.0);

    let bar = gtk4::ProgressBar::new();
    bar.add_css_class("usage-bar");
    bar.add_css_class("ok");
    bar.set_fraction(frac);
    bar.set_show_text(false);
    card.append(&bar);

    let time_row = gtk4::Box::new(Orientation::Horizontal, 0);
    let left_t = gtk4::Label::new(Some(&clock_text(elapsed)));
    left_t.add_css_class("text-xs");
    left_t.add_css_class("numeric");
    left_t.add_css_class("text-secondary");
    left_t.set_hexpand(true);
    left_t.set_halign(Align::Start);
    time_row.append(&left_t);

    let right_text = total.map_or_else(|| "--:--".to_owned(), clock_text);
    let right_t = gtk4::Label::new(Some(&right_text));
    right_t.add_css_class("text-xs");
    right_t.add_css_class("numeric");
    right_t.add_css_class("text-secondary");
    time_row.append(&right_t);
    card.append(&time_row);

    // Transport controls
    let controls = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_3);
    controls.set_halign(Align::Center);

    let prev = gtk4::Button::from_icon_name("media-skip-backward-symbolic");
    prev.add_css_class("ic-ghost");
    prev.add_css_class("icon-size-lg");
    prev.set_sensitive(m.player.can_go_previous);
    prev.set_tooltip_text(Some("Previous"));
    let on_prev = callbacks.on_prev.clone();
    prev.connect_clicked(move |_| on_prev());

    let is_playing = m.player.status == PlaybackStatus::Playing;
    let play_pause = gtk4::Button::with_label(if is_playing { "Pause" } else { "Play" });
    play_pause.add_css_class("primary");
    play_pause.set_sensitive(m.player.can_play || m.player.can_pause || m.player.can_control);
    let on_pp = callbacks.on_play_pause.clone();
    play_pause.connect_clicked(move |_| on_pp());

    let next = gtk4::Button::from_icon_name("media-skip-forward-symbolic");
    next.add_css_class("ic-ghost");
    next.add_css_class("icon-size-lg");
    next.set_sensitive(m.player.can_go_next);
    next.set_tooltip_text(Some("Next"));
    let on_next = callbacks.on_next.clone();
    next.connect_clicked(move |_| on_next());

    controls.append(&prev);
    controls.append(&play_pause);
    controls.append(&next);
    card.append(&controls);

    body.append(&card);
    root.append(&body);
    root
}

fn load_local_art(url: &str) -> Option<gdk::Texture> {
    let raw_path = url.strip_prefix("file://")?;
    let decoded = percent_decode_path(raw_path);
    let path = Path::new(&decoded);
    if !path.is_absolute() || !path.is_file() {
        return None;
    }
    gdk::Texture::from_filename(path).ok()
}

fn percent_decode_path(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(s) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(b) = u8::from_str_radix(s, 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub mod ai_usage;
pub mod clipboard;
pub mod day;
pub mod emoji;
pub mod launcher;
pub mod now_playing;
pub mod overview;
pub mod pill;
pub mod settings;
pub mod system;
pub mod timer_alarm;
pub mod waiting;

use gtk4::prelude::*;
use gtk4::{Align, Orientation};

use crate::island::surface::SurfaceMode;
use crate::style::{Finish, apply_finish_class};
use crate::style_tokens;

pub fn apply_surface_classes(
    widget: &impl IsA<gtk4::Widget>,
    finish: Finish,
    surface: SurfaceMode,
    is_bar: bool,
) {
    apply_finish_class(widget, finish);
    for cls in ["bar-tint", "bar-solid", "pane-tint", "pane-solid"] {
        widget.remove_css_class(cls);
    }
    let class = match (is_bar, surface) {
        (true, SurfaceMode::Glass) => "bar-tint",
        (true, SurfaceMode::Solid) => "bar-solid",
        (false, SurfaceMode::Glass) => "pane-tint",
        (false, SurfaceMode::Solid) => "pane-solid",
    };
    widget.add_css_class(class);
}

pub fn make_status_dot(tone_cls: Option<&str>) -> gtk4::Box {
    let dot = gtk4::Box::new(Orientation::Horizontal, 0);
    dot.set_halign(Align::Center);
    dot.set_valign(Align::Center);
    dot.add_css_class("status-dot");
    if let Some(c) = tone_cls {
        dot.add_css_class(c);
    }
    dot
}

pub fn make_badge(text: &str, tone_cls: Option<&str>) -> gtk4::Label {
    let badge = gtk4::Label::new(Some(text));
    badge.set_halign(Align::Center);
    badge.set_valign(Align::Center);
    badge.add_css_class("badge");
    if let Some(c) = tone_cls {
        badge.add_css_class(c);
    }
    badge.add_css_class("text-xs");
    badge.add_css_class("fw-semibold");
    badge.add_css_class("tracking-wide");
    badge.add_css_class("numeric");
    badge
}

pub fn make_keycap(text: &str) -> gtk4::Label {
    let cap = gtk4::Label::new(Some(text));
    cap.set_halign(Align::Center);
    cap.set_valign(Align::Center);
    cap.add_css_class("keycap");
    cap.add_css_class("mono");
    cap.add_css_class("text-xs");
    cap.add_css_class("text-strong");
    cap
}

pub fn format_return_keycap() -> &'static str {
    "↵"
}

pub fn shortcut_modifier(use_mac: bool) -> &'static str {
    if use_mac { "⌘" } else { "Ctrl" }
}

/// A modifier keycap and a key keycap side by side, as macOS draws `⌘` `K`.
pub fn make_keycap_chord(modifier: Option<&str>, key: &str) -> gtk4::Widget {
    let chord = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_HALF);
    chord.set_halign(Align::Center);
    chord.set_valign(Align::Center);
    if let Some(m) = modifier {
        chord.append(&make_keycap(m));
    }
    chord.append(&make_keycap(key));
    chord.upcast()
}

const SCROLL_PADDING: f64 = 4.0;

fn try_scroll_into_view(
    scroll: &gtk4::ScrolledWindow,
    container: &gtk4::Widget,
    target: &gtk4::Widget,
) -> bool {
    let adj = scroll.vadjustment();
    let page = adj.page_size();
    let Some(bounds) = target.compute_bounds(container) else {
        return false;
    };
    if bounds.height() <= 0.0 || page <= 0.0 {
        return false;
    }
    let top = f64::from(bounds.y());
    let bottom = top + f64::from(bounds.height());
    let value = adj.value();
    let next = if top - SCROLL_PADDING < value {
        top - SCROLL_PADDING
    } else if bottom + SCROLL_PADDING > value + page {
        bottom + SCROLL_PADDING - page
    } else {
        return true;
    };
    adj.set_value(next.clamp(adj.lower(), (adj.upper() - page).max(adj.lower())));
    true
}

/// Scrolls `scroll` so `target`, a descendant of `container`, sits inside the viewport. Retries
/// once on idle when the target has no allocation yet.
pub fn scroll_widget_into_view(
    scroll: &gtk4::ScrolledWindow,
    container: &impl IsA<gtk4::Widget>,
    target: &impl IsA<gtk4::Widget>,
) {
    let container = container.upcast_ref::<gtk4::Widget>();
    let target = target.upcast_ref::<gtk4::Widget>();
    if try_scroll_into_view(scroll, container, target) {
        return;
    }
    let (scroll, container, target) = (
        scroll.downgrade(),
        container.downgrade(),
        target.downgrade(),
    );
    glib::idle_add_local_once(move || {
        if let (Some(s), Some(c), Some(t)) =
            (scroll.upgrade(), container.upgrade(), target.upgrade())
        {
            try_scroll_into_view(&s, &c, &t);
        }
    });
}

pub fn make_color_swatch(rgba: [f32; 4], size: i32, circular: bool) -> gtk4::DrawingArea {
    let area = gtk4::DrawingArea::new();
    area.set_content_width(size);
    area.set_content_height(size);
    area.set_halign(Align::Center);
    area.set_valign(Align::Center);
    if !circular {
        area.add_css_class("ic-swatch");
    }
    area.set_draw_func(move |_, cr, w, h| {
        let wf = f64::from(w);
        let hf = f64::from(h);
        cr.set_source_rgba(
            f64::from(rgba[0]),
            f64::from(rgba[1]),
            f64::from(rgba[2]),
            f64::from(rgba[3]),
        );
        if circular {
            let r = wf.min(hf) * 0.5;
            cr.arc(wf * 0.5, hf * 0.5, r, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
        } else {
            cr.rectangle(0.0, 0.0, wf, hf);
            let _ = cr.fill();
        }
    });
    area
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    use gtk4::prelude::*;

    pub fn host(child: &impl IsA<gtk4::Widget>, width: i32, height: i32) -> gtk4::Window {
        let win = gtk4::Window::builder()
            .default_width(width)
            .default_height(height)
            .resizable(false)
            .build();
        win.set_child(Some(child));
        win.present();
        let child = child.as_ref().clone();
        pump_until(move || child.height() > 0);
        win
    }

    /// Runs the default main context until `done` holds or two seconds pass.
    pub fn pump_until(done: impl Fn() -> bool) -> bool {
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
}

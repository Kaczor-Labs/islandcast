use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Align, Orientation};
use islandcast_core::ipc::{Badge, Tone};
use islandcast_core::island::Appearance;

use crate::island::focus::attach_popover_to_grab;
use crate::island::focus_grab::FocusGrab;
use crate::island::region::{LayoutMode, RectInt, centered_rect, even_ceil};
use crate::island::surface::SurfaceMode;
use crate::pages::apply_surface_classes;
use crate::style::Finish;
use crate::style_tokens;

const ACTIVE_PILL_HEIGHT: i32 = style_tokens::CONTROL_H;
const ACTIVE_PILL_MAX_W: i32 = 340;

pub fn pill_rect(appearance: Appearance, mode: LayoutMode, badge: Option<&Badge>) -> RectInt {
    let base_w = even_ceil(appearance.size.width());
    let base_h = appearance.size.height().round() as i32;
    let Some(badge) = badge else {
        return centered_rect(base_w, base_h, mode);
    };
    let label = badge.label();
    let approx_w = 84 + (label.chars().count() as i32) * 8;
    let width = even_ceil(f64::from(
        approx_w.clamp(base_w.max(132), ACTIVE_PILL_MAX_W),
    ));
    centered_rect(width, ACTIVE_PILL_HEIGHT.max(base_h), mode)
}

pub struct PillCallbacks {
    pub on_open_waiting: Rc<dyn Fn()>,
    pub on_quit: Rc<dyn Fn()>,
    pub grab: Rc<RefCell<Option<FocusGrab>>>,
}

pub fn build_pill_widget(
    badge: Option<&Badge>,
    finish: Finish,
    surface: SurfaceMode,
    callbacks: Option<PillCallbacks>,
) -> gtk4::Box {
    let root = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    root.set_halign(Align::Fill);
    root.set_valign(Align::Fill);
    root.add_css_class("pill");
    apply_surface_classes(&root, finish, surface, true);

    if let Some(badge) = badge {
        root.add_css_class("active");
        let row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
        row.set_hexpand(true);
        row.set_halign(Align::Center);
        row.set_valign(Align::Center);

        let tag_label = gtk4::Label::new(Some(match badge {
            Badge::Alerts(_) => "ALERT",
            Badge::Progress { .. } => "WORK",
            Badge::Notice { .. } => "INFO",
        }));
        tag_label.add_css_class("badge");
        tag_label.add_css_class("text-xs");
        tag_label.add_css_class("fw-semibold");
        tag_label.add_css_class("tracking-wide");
        tag_label.set_valign(Align::Center);
        match badge {
            Badge::Alerts(_) => tag_label.add_css_class("warning"),
            Badge::Progress { .. } => tag_label.add_css_class("ok"),
            Badge::Notice { tone, .. } => match tone {
                Tone::Success => tag_label.add_css_class("ok"),
                Tone::Warning => tag_label.add_css_class("warning"),
                Tone::Danger => tag_label.add_css_class("critical"),
                Tone::Neutral => {}
            },
        }

        let text = gtk4::Label::new(Some(&badge.label()));
        text.add_css_class("text-sm");
        text.add_css_class("fw-medium");
        text.add_css_class("text-strong");
        text.add_css_class("numeric");
        text.set_valign(Align::Center);
        text.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        row.append(&tag_label);
        row.append(&text);
        root.append(&row);

        if let Some(cb) = callbacks {
            let left = gtk4::GestureClick::new();
            left.set_button(1);
            let on_open = cb.on_open_waiting.clone();
            left.connect_released(move |_, _, _, _| on_open());
            root.add_controller(left);

            let menu_model = gio::Menu::new();
            menu_model.append(Some("Quit Islandcast"), Some("pill.quit"));
            let popover = gtk4::PopoverMenu::from_model(Some(&menu_model));
            popover.set_parent(&root);
            let grab_for_click = cb.grab.clone();
            attach_popover_to_grab(&popover, cb.grab);

            let actions = gio::SimpleActionGroup::new();
            let quit_action = gio::SimpleAction::new("quit", None);
            let on_quit = cb.on_quit;
            quit_action.connect_activate(move |_, _| on_quit());
            actions.add_action(&quit_action);
            root.insert_action_group("pill", Some(&actions));

            let right = gtk4::GestureClick::new();
            right.set_button(3);
            let pop_ref = popover.clone();
            right.connect_released(move |_, _, x, y| {
                pop_ref.set_autohide(grab_for_click.borrow().is_none());
                pop_ref.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                pop_ref.popup();
            });
            root.add_controller(right);
        }
    }

    root
}

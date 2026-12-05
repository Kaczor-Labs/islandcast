use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Align, Orientation};
use islandcast_core::ipc::{Badge, Tone};
use islandcast_core::island::Appearance;

use crate::island::focus::attach_popover_to_grab;
use crate::island::focus_grab::FocusGrab;
use crate::island::region::{
    ENVELOPE_W, LayoutMode, NOTCH_CLEARANCE, PANEL_MAX_W, RectInt, centered_rect, even_ceil,
};
use crate::island::surface::SurfaceMode;
use crate::pages::apply_surface_classes;
use crate::style::Finish;
use crate::style_tokens;

const ACTIVE_PILL_HEIGHT: i32 = style_tokens::CONTROL_H;
const ACTIVE_PILL_MAX_W: i32 = 340;
const NOTCH_WING_MIN: i32 = 64;
const NOTCH_WING_MAX: i32 = 180;
/// Room kept on each side of the camera cutout before a wing starts.
const NOTCH_SPACER_PAD: i32 = 16;

fn notch_wing_width(label: &str) -> i32 {
    (24 + label.chars().count().min(64) as i32 * 8).clamp(NOTCH_WING_MIN, NOTCH_WING_MAX)
}

fn notch_spacer_width(notch_width: i32) -> i32 {
    even_ceil(f64::from(notch_width.max(0))) + NOTCH_SPACER_PAD
}

#[derive(Clone, Debug, PartialEq)]
pub enum PillActivity {
    Push(Badge),
    Timer(String),
    Media(String),
}

impl PillActivity {
    pub fn label(&self) -> String {
        match self {
            Self::Push(b) => b.label(),
            Self::Timer(s) | Self::Media(s) => s.clone(),
        }
    }

    pub fn tag(&self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Push(Badge::Alerts(_)) => ("ALERT", Some("warning")),
            Self::Push(Badge::Progress { .. }) => ("WORK", Some("ok")),
            Self::Push(Badge::Notice { tone, .. }) => (
                "INFO",
                match tone {
                    Tone::Success => Some("ok"),
                    Tone::Warning => Some("warning"),
                    Tone::Danger => Some("critical"),
                    Tone::Neutral => None,
                },
            ),
            Self::Timer(_) => ("TIMER", Some("warning")),
            Self::Media(_) => ("PLAY", Some("ok")),
        }
    }
}

pub fn pill_rect(appearance: Appearance, mode: LayoutMode, badge: Option<&Badge>) -> RectInt {
    let activity = badge.cloned().map(PillActivity::Push);
    pill_rect_for_activity(appearance, mode, activity.as_ref())
}

pub fn pill_rect_for_activity(
    appearance: Appearance,
    mode: LayoutMode,
    activity: Option<&PillActivity>,
) -> RectInt {
    if let LayoutMode::TopNotch { notch_width } = mode {
        let nw = even_ceil(f64::from(notch_width.max(0)));
        let width = match activity {
            None => nw,
            Some(act) => (notch_spacer_width(notch_width) + 2 * notch_wing_width(&act.label()))
                .min(PANEL_MAX_W),
        };
        let width = even_ceil(f64::from(width));
        return RectInt {
            x: (ENVELOPE_W - width) / 2,
            y: 0,
            width,
            height: NOTCH_CLEARANCE,
        };
    }
    let base_w = even_ceil(appearance.size.width());
    let base_h = appearance.size.height().round() as i32;
    let Some(activity) = activity else {
        return centered_rect(base_w, base_h, mode);
    };
    let label = activity.label();
    let approx_w = 88 + (label.chars().count() as i32) * 8;
    let width = even_ceil(f64::from(
        approx_w.clamp(base_w.max(136), ACTIVE_PILL_MAX_W),
    ));
    centered_rect(width, ACTIVE_PILL_HEIGHT.max(base_h), mode)
}

pub struct PillCallbacks {
    pub on_click: Rc<dyn Fn()>,
    pub on_settings: Rc<dyn Fn()>,
    pub on_quit: Rc<dyn Fn()>,
    pub grab: Rc<RefCell<Option<FocusGrab>>>,
}

pub fn build_pill_widget(
    badge: Option<&Badge>,
    finish: Finish,
    surface: SurfaceMode,
    callbacks: Option<PillCallbacks>,
) -> gtk4::Box {
    let activity = badge.cloned().map(PillActivity::Push);
    build_pill_for_activity(activity.as_ref(), finish, surface, false, None, callbacks)
}

pub fn build_pill_for_activity(
    activity: Option<&PillActivity>,
    finish: Finish,
    surface: SurfaceMode,
    dim_resting: bool,
    notch_width: Option<i32>,
    callbacks: Option<PillCallbacks>,
) -> gtk4::Box {
    let root = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    root.set_halign(Align::Fill);
    root.set_valign(Align::Fill);
    root.add_css_class("pill");
    apply_surface_classes(&root, finish, surface, true);

    let Some(activity) = activity else {
        if dim_resting {
            root.add_css_class("pill-dim");
        }
        // Docked and idle: the hardware notch is the island, so nothing hangs below it.
        root.set_visible(notch_width.is_none());
        return root;
    };

    root.add_css_class("active");

    let (tag, tag_cls) = activity.tag();
    let tag_label = gtk4::Label::new(Some(tag));
    tag_label.add_css_class("badge");
    tag_label.add_css_class("text-xs");
    tag_label.add_css_class("fw-semibold");
    tag_label.add_css_class("tracking-wide");
    tag_label.set_valign(Align::Center);
    if let Some(cls) = tag_cls {
        tag_label.add_css_class(cls);
    }

    let text = gtk4::Label::new(Some(&activity.label()));
    text.add_css_class("text-sm");
    text.add_css_class("fw-medium");
    text.add_css_class("text-strong");
    text.add_css_class("numeric");
    text.set_valign(Align::Center);
    text.set_ellipsize(gtk4::pango::EllipsizeMode::End);

    if let Some(nw) = notch_width {
        // Two wings flank the camera cutout: tag on the left, live text on the right.
        let wing = notch_wing_width(&activity.label());
        let spacer = gtk4::Box::new(Orientation::Horizontal, 0);
        spacer.set_size_request(notch_spacer_width(nw), -1);
        tag_label.set_hexpand(true);
        tag_label.set_halign(Align::Center);
        text.set_hexpand(true);
        text.set_halign(Align::Center);
        text.set_max_width_chars(((wing - 24) / 8).max(4));
        let wings = gtk4::CenterBox::new();
        wings.set_hexpand(true);
        wings.set_valign(Align::Center);
        wings.set_start_widget(Some(&tag_label));
        wings.set_center_widget(Some(&spacer));
        wings.set_end_widget(Some(&text));
        root.append(&wings);
    } else {
        let row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
        row.set_hexpand(true);
        row.set_halign(Align::Center);
        row.set_valign(Align::Center);
        row.append(&tag_label);
        row.append(&text);
        root.append(&row);
    }

    if let Some(cb) = callbacks {
        let left = gtk4::GestureClick::new();
        left.set_button(1);
        let on_click = cb.on_click.clone();
        left.connect_released(move |_, _, _, _| on_click());
        root.add_controller(left);

        let menu_model = gio::Menu::new();
        menu_model.append(Some("Settings…"), Some("pill.settings"));
        menu_model.append(Some("Quit Islandcast"), Some("pill.quit"));
        let popover = gtk4::PopoverMenu::from_model(Some(&menu_model));
        popover.set_parent(&root);
        let grab_for_click = cb.grab.clone();
        attach_popover_to_grab(&popover, cb.grab);

        let actions = gio::SimpleActionGroup::new();
        let settings_action = gio::SimpleAction::new("settings", None);
        let on_settings = cb.on_settings;
        settings_action.connect_activate(move |_, _| on_settings());
        actions.add_action(&settings_action);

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

    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::island::region::{ENVELOPE_W, NOTCH_CLEARANCE};

    #[test]
    fn top_notch_pill_hugs_the_hardware_notch() {
        let appearance = Appearance::linux_default();
        let mode = LayoutMode::TopNotch { notch_width: 180 };
        assert_eq!(
            pill_rect_for_activity(appearance, mode, None),
            RectInt {
                x: (ENVELOPE_W - 180) / 2,
                y: 0,
                width: 180,
                height: NOTCH_CLEARANCE,
            }
        );
        let timer = PillActivity::Timer("04:59".into());
        let active = pill_rect_for_activity(appearance, mode, Some(&timer));
        assert_eq!((active.y, active.height), (0, NOTCH_CLEARANCE));
        assert!(active.width >= 180 + 16 + 2 * 64, "{active:?}");
        assert_eq!(active.x, (ENVELOPE_W - active.width) / 2);
        let floating = pill_rect_for_activity(appearance, LayoutMode::Floating, Some(&timer));
        assert_eq!(floating.height, ACTIVE_PILL_HEIGHT);
    }
}

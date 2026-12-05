use std::path::Path;

use islandcast_core::island::{Esc, Nav, View};
use islandcast_linux::hyprland::{self, Hyprland};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelKey {
    Escape,
    Char(char),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyModifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub super_key: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelAction {
    Ignored,
    Esc(Esc),
    ClosePanel,
    OpenTile(u8),
    OpenLauncherWithChar(Option<char>),
    ToggleLauncherActions,
    LauncherFavorite(char),
    MoveDown,
    MoveUp,
    MoveRight,
    MoveLeft,
}

pub fn route_key(nav: &mut Nav, key: PanelKey, mods: KeyModifiers) -> PanelAction {
    if mods.super_key || nav.view() == View::Closed {
        return PanelAction::Ignored;
    }
    if key == PanelKey::Escape && !mods.ctrl && !mods.alt {
        return PanelAction::Esc(nav.esc());
    }
    if mods.ctrl && !mods.alt {
        return match key {
            PanelKey::Char('w' | 'W') => PanelAction::ClosePanel,
            PanelKey::Char('k' | 'K') => match nav.view() {
                View::Launcher => PanelAction::ToggleLauncherActions,
                View::Overview | View::Page { .. } => PanelAction::OpenLauncherWithChar(None),
                View::Closed => PanelAction::Ignored,
            },
            PanelKey::Char(d @ '1'..='4') => match nav.view() {
                View::Launcher => PanelAction::LauncherFavorite(d),
                View::Overview | View::Page { .. } => PanelAction::OpenTile((d as u8) - b'0'),
                View::Closed => PanelAction::Ignored,
            },
            PanelKey::Char(d @ ('0' | '5'..='9')) if nav.view() == View::Launcher => {
                PanelAction::LauncherFavorite(d)
            }
            PanelKey::Char('n' | 'N') => PanelAction::MoveDown,
            PanelKey::Char('p' | 'P') => PanelAction::MoveUp,
            PanelKey::Char('f' | 'F') => PanelAction::MoveRight,
            PanelKey::Char('b' | 'B') => PanelAction::MoveLeft,
            _ => PanelAction::Ignored,
        };
    }
    if !mods.ctrl && !mods.alt && nav.view() == View::Overview {
        return match key {
            PanelKey::Char(d @ '1'..='4') => PanelAction::OpenTile((d as u8) - b'0'),
            PanelKey::Char(c) if c.is_alphabetic() => PanelAction::OpenLauncherWithChar(Some(c)),
            _ => PanelAction::Ignored,
        };
    }
    PanelAction::Ignored
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseReason {
    User,
    OutsideClick,
}

pub fn should_restore_focus(reason: CloseReason) -> bool {
    matches!(reason, CloseReason::User)
}

pub fn hyprland_client() -> Option<Hyprland> {
    let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    let dir = hyprland::instance_dir(Path::new(&runtime), &sig)?;
    Some(Hyprland::new(&dir))
}

pub fn capture_active_window() -> Option<String> {
    hyprland_client()?
        .active_window()
        .ok()
        .flatten()
        .map(|client| client.address)
}

pub fn restore_active_window(captured: &str) {
    let Some(hypr) = hyprland_client() else {
        return;
    };
    let current = hypr.active_window().ok().flatten().map(|c| c.address);
    if current.as_deref() == Some(captured) {
        return;
    }
    let still_exists = hypr
        .clients()
        .ok()
        .is_some_and(|clients| clients.iter().any(|c| c.address == captured));
    if still_exists {
        let _ = hypr.dispatch("focuswindow", &format!("address:{captured}"));
    }
}

/// Configures `popover` to coexist with `hyprland-focus-grab-v1`: enables `autohide` when no
/// focus grab is active, and disables competing `xdg_popup` seat grabs while whitelisting the
/// popup `wl_surface` on map/unmap whenever a grab is active.
#[cfg(all(target_os = "linux", feature = "gtk"))]
pub fn attach_popover_to_grab(
    popover: &gtk4::PopoverMenu,
    grab: std::rc::Rc<std::cell::RefCell<Option<crate::island::focus_grab::FocusGrab>>>,
) {
    use gtk4::prelude::{NativeExt, PopoverExt, WidgetExt};

    popover.set_autohide(grab.borrow().is_none());
    let grab_map = grab.clone();
    popover.connect_map(move |pop| {
        if let Some(surface) = pop.surface()
            && let Some(active) = grab_map.borrow().as_ref()
        {
            let _ = active.add_surface_from_gdk(&surface);
            let _ = active.commit();
        }
    });
    popover.connect_unmap(move |pop| {
        if let Some(surface) = pop.surface()
            && let Some(active) = grab.borrow().as_ref()
        {
            let _ = active.remove_surface_from_gdk(&surface);
            let _ = active.commit();
        }
    });
}

#[cfg(all(target_os = "linux", feature = "gtk"))]
pub fn gdk_to_panel_key(
    keyval: gtk4::gdk::Key,
    state: gtk4::gdk::ModifierType,
) -> Option<(PanelKey, KeyModifiers)> {
    let mods = KeyModifiers {
        ctrl: state.contains(gtk4::gdk::ModifierType::CONTROL_MASK),
        alt: state.contains(gtk4::gdk::ModifierType::ALT_MASK),
        super_key: state.contains(gtk4::gdk::ModifierType::SUPER_MASK),
    };
    if keyval == gtk4::gdk::Key::Escape {
        return Some((PanelKey::Escape, mods));
    }
    keyval.to_unicode().map(|ch| (PanelKey::Char(ch), mods))
}

#[cfg(test)]
mod tests {
    use super::*;
    use islandcast_core::island::Root;

    #[test]
    fn overview_keys_and_chords() {
        let mut nav = Nav::default();
        nav.open_overview();
        assert_eq!(
            route_key(&mut nav, PanelKey::Char('1'), KeyModifiers::default()),
            PanelAction::OpenTile(1)
        );
        assert_eq!(
            route_key(&mut nav, PanelKey::Char('4'), KeyModifiers::default()),
            PanelAction::OpenTile(4)
        );
        assert_eq!(
            route_key(&mut nav, PanelKey::Char('f'), KeyModifiers::default()),
            PanelAction::OpenLauncherWithChar(Some('f'))
        );
        assert_eq!(
            route_key(
                &mut nav,
                PanelKey::Char('2'),
                KeyModifiers {
                    super_key: true,
                    ..Default::default()
                }
            ),
            PanelAction::Ignored
        );
    }

    #[test]
    fn page_and_launcher_chords_and_esc_stack() {
        let ctrl = KeyModifiers {
            ctrl: true,
            ..Default::default()
        };
        let mut nav = Nav::default();
        nav.open_overview();
        nav.open_page();
        assert_eq!(
            route_key(&mut nav, PanelKey::Char('k'), ctrl),
            PanelAction::OpenLauncherWithChar(None)
        );
        assert_eq!(
            route_key(&mut nav, PanelKey::Char('2'), ctrl),
            PanelAction::OpenTile(2)
        );
        assert_eq!(
            route_key(&mut nav, PanelKey::Escape, KeyModifiers::default()),
            PanelAction::Esc(Esc::Back(Root::Overview))
        );
        assert_eq!(nav.view(), View::Overview);

        nav.open_launcher();
        nav.set_query(true);
        assert_eq!(
            route_key(&mut nav, PanelKey::Char('k'), ctrl),
            PanelAction::ToggleLauncherActions
        );
        assert_eq!(
            route_key(&mut nav, PanelKey::Char('1'), ctrl),
            PanelAction::LauncherFavorite('1')
        );
        assert_eq!(
            route_key(&mut nav, PanelKey::Char('n'), ctrl),
            PanelAction::MoveDown
        );
        assert_eq!(
            route_key(&mut nav, PanelKey::Char('p'), ctrl),
            PanelAction::MoveUp
        );
        assert_eq!(
            route_key(&mut nav, PanelKey::Char('f'), ctrl),
            PanelAction::MoveRight
        );
        assert_eq!(
            route_key(&mut nav, PanelKey::Char('b'), ctrl),
            PanelAction::MoveLeft
        );
        assert_eq!(
            route_key(&mut nav, PanelKey::Char('w'), ctrl),
            PanelAction::ClosePanel
        );
    }

    #[test]
    fn outside_click_skips_focus_restore() {
        assert!(should_restore_focus(CloseReason::User));
        assert!(!should_restore_focus(CloseReason::OutsideClick));
    }
}

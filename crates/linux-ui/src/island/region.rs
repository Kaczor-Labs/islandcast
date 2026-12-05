use islandcast_core::island::activity::Role;

use crate::style_tokens;

pub const PANEL_MAX_W: i32 = 750;
pub const PANEL_MAX_H: i32 = 475;
pub const BLEED: i32 = 24;
pub const NOTCH_CLEARANCE: i32 = 32;
pub const GAP_FLOATING: i32 = style_tokens::SPACE_2;
pub const ENVELOPE_W: i32 = PANEL_MAX_W + 2 * BLEED;
pub const ENVELOPE_H: i32 = GAP_FLOATING + PANEL_MAX_H + BLEED;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RectInt {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutMode {
    Floating,
    TopNotch { notch_width: i32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandState {
    Hidden,
    Bare,
    Active(Role),
    Growing,
    Open,
    Resizing,
    Shrinking,
}

pub fn even_ceil(value: f64) -> i32 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let n = value.ceil() as i32;
    if n % 2 == 0 { n } else { n + 1 }
}

pub fn centered_rect(width: i32, height: i32, mode: LayoutMode) -> RectInt {
    let w = even_ceil(f64::from(width.clamp(0, PANEL_MAX_W)));
    let h = height.clamp(0, PANEL_MAX_H);
    let x = (ENVELOPE_W - w) / 2;
    let y = match mode {
        LayoutMode::Floating => GAP_FLOATING,
        LayoutMode::TopNotch { .. } => 0,
    };
    RectInt {
        x,
        y,
        width: w,
        height: h,
    }
}

pub fn union_rect(a: RectInt, b: RectInt) -> RectInt {
    let x1 = a.x.min(b.x);
    let y1 = a.y.min(b.y);
    let x2 = (a.x + a.width).max(b.x + b.width);
    let y2 = (a.y + a.height).max(b.y + b.height);
    RectInt {
        x: x1,
        y: y1,
        width: (x2 - x1).max(0),
        height: (y2 - y1).max(0),
    }
}

pub fn input_region(
    state: IslandState,
    mode: LayoutMode,
    pill: RectInt,
    panel: RectInt,
    from_panel: Option<RectInt>,
) -> Vec<RectInt> {
    match state {
        IslandState::Hidden | IslandState::Bare => Vec::new(),
        IslandState::Active(_) => match mode {
            LayoutMode::Floating => vec![pill],
            LayoutMode::TopNotch { notch_width } => {
                let nw = even_ceil(f64::from(notch_width.max(0)));
                let notch_left = (ENVELOPE_W - nw) / 2;
                let notch_right = notch_left + nw;
                let pill_right = pill.x + pill.width;
                let mut rects = Vec::with_capacity(2);
                if pill.x < notch_left {
                    let w = (notch_left - pill.x).min(pill.width);
                    if w > 0 {
                        rects.push(RectInt {
                            x: pill.x,
                            y: pill.y,
                            width: w,
                            height: pill.height,
                        });
                    }
                }
                if pill_right > notch_right {
                    let x = pill.x.max(notch_right);
                    let w = pill_right - x;
                    if w > 0 {
                        rects.push(RectInt {
                            x,
                            y: pill.y,
                            width: w,
                            height: pill.height,
                        });
                    }
                }
                rects
            }
        },
        IslandState::Growing | IslandState::Open => vec![panel],
        IslandState::Resizing => vec![union_rect(from_panel.unwrap_or(panel), panel)],
        IslandState::Shrinking => vec![from_panel.unwrap_or(panel)],
    }
}

pub fn keyboard_exclusive(state: IslandState) -> bool {
    matches!(
        state,
        IslandState::Growing | IslandState::Open | IslandState::Resizing
    )
}

pub fn is_built_in_connector(connector: Option<&str>) -> bool {
    connector.is_some_and(|name| {
        name.starts_with("eDP") || name.starts_with("LVDS") || name.starts_with("DSI")
    })
}

#[cfg(all(target_os = "linux", feature = "gtk"))]
pub fn to_cairo_region(rects: &[RectInt]) -> cairo::Region {
    let region = cairo::Region::create();
    for rect in rects {
        if rect.width > 0 && rect.height > 0 {
            let _ = region.union_rectangle(&cairo::RectangleInt::new(
                rect.x,
                rect.y,
                rect.width,
                rect.height,
            ));
        }
    }
    region
}

#[cfg(all(target_os = "linux", feature = "gtk"))]
pub fn set_surface_input_region(surface: &gtk4::gdk::Surface, rects: &[RectInt]) {
    use gtk4::gdk::prelude::SurfaceExt;
    surface.set_input_region(Some(&to_cairo_region(rects)));
}

/// Applies `rects` to `window`'s Wayland surface and schedules a redraw so GDK commits
/// `wl_surface.set_input_region` on both `cairo` and `ngl` renderers.
#[cfg(all(target_os = "linux", feature = "gtk"))]
pub fn apply_input_region(window: &gtk4::Window, rects: &[RectInt]) {
    use gtk4::prelude::{NativeExt, WidgetExt};
    if let Some(surface) = window.surface() {
        set_surface_input_region(&surface, rects);
        window.queue_draw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_geometry_matches_spec() {
        assert_eq!(ENVELOPE_W, 798);
        assert_eq!(ENVELOPE_H, 507);
        assert_eq!(even_ceil(96.0), 96);
        assert_eq!(even_ceil(96.1), 98);
        assert_eq!(even_ceil(97.0), 98);
        assert_eq!(
            centered_rect(96, 24, LayoutMode::Floating),
            RectInt {
                x: 351,
                y: 8,
                width: 96,
                height: 24,
            }
        );
        assert_eq!(
            centered_rect(750, 475, LayoutMode::TopNotch { notch_width: 180 }),
            RectInt {
                x: 24,
                y: 0,
                width: 750,
                height: 475,
            }
        );
    }

    #[test]
    fn all_seven_states_in_floating_mode() {
        let mode = LayoutMode::Floating;
        let pill = centered_rect(180, 32, mode);
        let small = centered_rect(750, 56, mode);
        let full = centered_rect(750, 475, mode);

        assert_eq!(
            input_region(IslandState::Hidden, mode, pill, full, None),
            vec![]
        );
        assert_eq!(
            input_region(IslandState::Bare, mode, pill, full, None),
            vec![]
        );
        assert_eq!(
            input_region(IslandState::Active(Role::Push), mode, pill, full, None),
            vec![pill]
        );
        assert_eq!(
            input_region(IslandState::Growing, mode, pill, full, None),
            vec![full]
        );
        assert_eq!(
            input_region(IslandState::Open, mode, pill, full, None),
            vec![full]
        );
        assert_eq!(
            input_region(IslandState::Resizing, mode, pill, full, Some(small)),
            vec![union_rect(small, full)]
        );
        assert_eq!(
            input_region(IslandState::Shrinking, mode, pill, small, Some(full)),
            vec![full]
        );
    }

    #[test]
    fn all_seven_states_in_top_notch_mode() {
        let mode = LayoutMode::TopNotch { notch_width: 180 };
        let pill = centered_rect(340, 32, mode);
        let small = centered_rect(750, 56, mode);
        let full = centered_rect(750, 475, mode);

        assert_eq!(
            input_region(IslandState::Hidden, mode, pill, full, None),
            vec![]
        );
        assert_eq!(
            input_region(IslandState::Bare, mode, pill, full, None),
            vec![]
        );
        let active = input_region(IslandState::Active(Role::Push), mode, pill, full, None);
        assert_eq!(active.len(), 2, "TopNotch active splits around the notch");
        assert_eq!(
            active[0],
            RectInt {
                x: 229,
                y: 0,
                width: 80,
                height: 32
            }
        );
        assert_eq!(
            active[1],
            RectInt {
                x: 489,
                y: 0,
                width: 80,
                height: 32
            }
        );
        assert_eq!(
            input_region(IslandState::Growing, mode, pill, full, None),
            vec![full]
        );
        assert_eq!(
            input_region(IslandState::Open, mode, pill, full, None),
            vec![full]
        );
        assert_eq!(
            input_region(IslandState::Resizing, mode, pill, full, Some(small)),
            vec![union_rect(small, full)]
        );
        assert_eq!(
            input_region(IslandState::Shrinking, mode, pill, small, Some(full)),
            vec![full]
        );
    }

    #[test]
    fn keyboard_mode_and_built_in_connectors() {
        assert!(!keyboard_exclusive(IslandState::Hidden));
        assert!(!keyboard_exclusive(IslandState::Bare));
        assert!(!keyboard_exclusive(IslandState::Active(Role::Push)));
        assert!(keyboard_exclusive(IslandState::Growing));
        assert!(keyboard_exclusive(IslandState::Open));
        assert!(keyboard_exclusive(IslandState::Resizing));
        assert!(!keyboard_exclusive(IslandState::Shrinking));

        assert!(is_built_in_connector(Some("eDP-1")));
        assert!(is_built_in_connector(Some("LVDS-1")));
        assert!(is_built_in_connector(Some("DSI-1")));
        assert!(!is_built_in_connector(Some("DP-1")));
        assert!(!is_built_in_connector(Some("HDMI-A-1")));
        assert!(!is_built_in_connector(None));
    }
}

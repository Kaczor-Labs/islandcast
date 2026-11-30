// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/Model/WindowPlacementEngine.swift @ 9d19a6e507efb49ab1796a47711ecf0f8acae6dc
// Tinycast/Features/WindowManagement/Service/AXScreens.swift @ 247092d7a44cec4ea52eb8e320b9cc183116409a
// Tests/WindowCommandTests.swift @ 9d19a6e507efb49ab1796a47711ecf0f8acae6dc

use crate::Rect;

use super::{Anchor, BuiltIn, SizeSpec};

/// A display's full bounds and usable work area in global points, with Y down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub frame: Rect,
    pub visible: Rect,
}

/// Returns the flip height shared by all displays in an AppKit screen snapshot.
pub fn display_top(frames: impl IntoIterator<Item = Rect>) -> f64 {
    let mut frames = frames.into_iter();
    let Some(first) = frames.next() else {
        return 0.0;
    };
    std::iter::once(first)
        .chain(frames)
        .find(|frame| frame.x == 0.0 && frame.y == 0.0)
        .map_or(first.height, |frame| frame.height)
}

/// Flips an AppKit rectangle to global Y-down points, or back using the same display height.
pub fn appkit_to_global(rect: Rect, display_top: f64) -> Rect {
    Rect {
        y: display_top - (rect.y + rect.height),
        ..rect
    }
}

/// Finds the window's host using full display frames and breaking ties in screen order.
pub fn host_screen(frame: Rect, screens: &[Screen]) -> Option<&Screen> {
    let mut best = None;
    let mut largest_overlap = 0.0;
    for screen in screens {
        let bounds = screen.frame;
        let width =
            ((frame.x + frame.width).min(bounds.x + bounds.width) - frame.x.max(bounds.x)).max(0.0);
        let height = ((frame.y + frame.height).min(bounds.y + bounds.height)
            - frame.y.max(bounds.y))
        .max(0.0);
        let area = width * height;
        if area > largest_overlap {
            best = Some(screen);
            largest_overlap = area;
        }
    }

    best.or_else(|| {
        let x = frame.x + frame.width / 2.0;
        let y = frame.y + frame.height / 2.0;
        screens.iter().find(|screen| {
            let frame = screen.frame;
            (frame.x..frame.x + frame.width).contains(&x)
                && (frame.y..frame.y + frame.height).contains(&y)
        })
    })
    .or_else(|| screens.first())
}

#[derive(Clone, Copy, Debug)]
pub(super) enum PlacementKind {
    BuiltIn(BuiltIn),
    Custom(SizeSpec),
}

pub(super) struct Placement {
    pub frame: Rect,
    canvas: Rect,
    anchor: Anchor,
}

impl Placement {
    pub(super) fn constrained(&self, width: f64, height: f64) -> Rect {
        let rect = anchored(self.frame, width, height, self.anchor);
        clamped(rect, self.canvas)
    }
}

pub(super) fn place(
    action: PlacementKind,
    current: Rect,
    screens: &[Screen],
    gap: f64,
) -> Option<Placement> {
    let host = host_screen(current, screens)?;
    let visible = host.visible;
    if !has_area(visible) {
        return None;
    }

    let gap = if gap.is_finite() { gap.max(0.0) } else { 0.0 };
    let gap = gap.min(visible.width.min(visible.height) * 0.1);
    let canvas = Rect {
        x: visible.x + gap,
        y: visible.y + gap,
        width: visible.width - 2.0 * gap,
        height: visible.height - 2.0 * gap,
    };

    let (frame, anchor) = match action {
        PlacementKind::Custom(spec) => {
            let mut frame = anchored(
                canvas,
                spec.width.length(canvas.width),
                spec.height.length(canvas.height),
                spec.anchor,
            );
            frame.x += f64::from(spec.offset.x);
            frame.y += f64::from(spec.offset.y);
            (clamped(frame, canvas), spec.anchor)
        }
        PlacementKind::BuiltIn(BuiltIn::Maximize) => (canvas, Anchor::TopLeft),
        PlacementKind::BuiltIn(BuiltIn::Center) => (
            anchored(
                canvas,
                current.width.min(canvas.width),
                current.height.min(canvas.height),
                Anchor::Center,
            ),
            Anchor::Center,
        ),
        PlacementKind::BuiltIn(command) => {
            let portrait = host.frame.height > host.frame.width;
            tile(command, visible, gap, portrait)?
        }
    };

    let frame = rounded(frame);
    has_area(frame).then_some(Placement {
        frame,
        canvas,
        anchor,
    })
}

fn has_area(rect: Rect) -> bool {
    rect.x.is_finite()
        && rect.y.is_finite()
        && rect.width.is_finite()
        && rect.height.is_finite()
        && rect.width > 0.0
        && rect.height > 0.0
}

fn tile(command: BuiltIn, visible: Rect, gap: f64, portrait: bool) -> Option<(Rect, Anchor)> {
    use BuiltIn::*;

    const THIRD: f64 = 1.0 / 3.0;
    let (start, end, anchor) = match command {
        LeftHalf => (0.0, 0.5, Anchor::TopLeft),
        RightHalf => (0.5, 1.0, Anchor::TopRight),
        FirstThird => (0.0, THIRD, Anchor::TopLeft),
        CenterThird => (THIRD, 2.0 * THIRD, Anchor::Top),
        LastThird => (2.0 * THIRD, 1.0, Anchor::TopRight),
        FirstTwoThirds => (0.0, 2.0 * THIRD, Anchor::TopLeft),
        LastTwoThirds => (THIRD, 1.0, Anchor::TopRight),
        CenterHalf => (0.25, 0.75, Anchor::Top),
        CenterTwoThirds => (THIRD / 2.0, 1.0 - THIRD / 2.0, Anchor::Top),
        Maximize | Center => return None,
    };
    let (x, y, anchor) = if portrait && !matches!(command, LeftHalf | RightHalf) {
        let anchor = match anchor {
            Anchor::Top => Anchor::Left,
            Anchor::TopRight => Anchor::BottomLeft,
            other => other,
        };
        ((0.0, 1.0), (start, end), anchor)
    } else {
        ((start, end), (0.0, 1.0), anchor)
    };

    let (x, width) = tile_axis(x, visible.x, visible.width, gap);
    let (y, height) = tile_axis(y, visible.y, visible.height, gap);
    Some((
        Rect {
            x,
            y,
            width,
            height,
        },
        anchor,
    ))
}

fn tile_axis((start, end): (f64, f64), origin: f64, length: f64, gap: f64) -> (f64, f64) {
    let first = origin + start * length + if start == 0.0 { gap } else { gap / 2.0 };
    let last = origin + end * length - if end == 1.0 { gap } else { gap / 2.0 };
    (first, (last - first).max(1.0))
}

fn anchored(bounds: Rect, width: f64, height: f64, anchor: Anchor) -> Rect {
    let (x, y) = anchor.fractions();
    Rect {
        x: bounds.x + (bounds.width - width) * x,
        y: bounds.y + (bounds.height - height) * y,
        width,
        height,
    }
}

fn clamped(rect: Rect, canvas: Rect) -> Rect {
    let x = rect
        .x
        .clamp(canvas.x, canvas.x + (canvas.width - rect.width).max(0.0));
    let y = rect
        .y
        .clamp(canvas.y, canvas.y + (canvas.height - rect.height).max(0.0));
    Rect { x, y, ..rect }
}

fn rounded(rect: Rect) -> Rect {
    let x = rect.x.round();
    let y = rect.y.round();
    Rect {
        x,
        y,
        width: (rect.x + rect.width).round() - x,
        height: (rect.y + rect.height).round() - y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn screen_flip_uses_the_origin_display_for_every_screen() {
        let primary = rect(0.0, 0.0, 1400.0, 900.0);
        let side = rect(-550.0, -300.0, 550.0, 1200.0);
        let above = rect(60.0, 900.0, 1000.0, 700.0);
        let top = display_top([side, above, primary]);
        assert_eq!(
            appkit_to_global(above, top),
            rect(60.0, -700.0, 1000.0, 700.0)
        );
        assert_eq!(appkit_to_global(appkit_to_global(side, top), top), side);
        assert_eq!(display_top([side, above]), 1200.0);
    }

    #[test]
    fn host_uses_overlap_before_center_and_preserves_input_order_at_a_tie() {
        let left = Screen {
            frame: rect(-100.0, 0.0, 100.0, 100.0),
            visible: rect(-100.0, 10.0, 100.0, 90.0),
        };
        let right = Screen {
            frame: rect(0.0, 0.0, 100.0, 100.0),
            visible: rect(0.0, 0.0, 100.0, 100.0),
        };
        let screens = [left, right];
        assert_eq!(
            host_screen(rect(-30.0, 0.0, 60.0, 30.0), &screens),
            Some(&left)
        );
        assert_eq!(
            host_screen(rect(-30.0, 0.0, 80.0, 30.0), &screens),
            Some(&right)
        );
        assert_eq!(
            host_screen(rect(10.0, 1.0, 0.0, 0.0), &screens),
            Some(&right)
        );
        assert_eq!(
            host_screen(rect(500.0, 500.0, 30.0, 50.0), &screens),
            Some(&left)
        );
    }

    #[test]
    fn tiles_share_one_gap_and_transpose_only_relative_directions() {
        let visible = rect(-900.0, 20.0, 900.0, 580.0);
        let current = rect(-500.0, 50.0, 400.0, 300.0);
        let landscape = [Screen {
            frame: rect(-900.0, 0.0, 900.0, 600.0),
            visible,
        }];
        let on_landscape = |command| {
            place(PlacementKind::BuiltIn(command), current, &landscape, 8.0)
                .unwrap()
                .frame
        };
        assert_eq!(
            on_landscape(BuiltIn::FirstThird),
            rect(-892.0, 28.0, 288.0, 564.0)
        );
        assert_eq!(
            on_landscape(BuiltIn::CenterThird),
            rect(-596.0, 28.0, 292.0, 564.0)
        );
        assert_eq!(
            on_landscape(BuiltIn::LastThird),
            rect(-296.0, 28.0, 288.0, 564.0)
        );
        let portrait = [Screen {
            frame: rect(0.0, 0.0, 600.0, 900.0),
            visible: rect(0.0, 20.0, 600.0, 870.0),
        }];
        let on_portrait = |command| {
            place(PlacementKind::BuiltIn(command), current, &portrait, 8.0)
                .unwrap()
                .frame
        };
        assert_eq!(
            on_portrait(BuiltIn::LastTwoThirds),
            rect(8.0, 314.0, 584.0, 568.0)
        );
        assert_eq!(
            on_portrait(BuiltIn::LeftHalf),
            rect(8.0, 28.0, 288.0, 854.0)
        );
        assert_eq!(
            on_portrait(BuiltIn::CenterHalf),
            rect(8.0, 242.0, 584.0, 427.0)
        );
    }

    #[test]
    fn gap_caps_and_edges_round_independently_on_negative_origins() {
        let area = rect(-100.5, -50.5, 40.0, 20.0);
        let screens = [Screen {
            frame: area,
            visible: area,
        }];
        let maximize = |gap| {
            place(
                PlacementKind::BuiltIn(BuiltIn::Maximize),
                area,
                &screens,
                gap,
            )
            .unwrap()
            .frame
        };
        assert_eq!(maximize(64.0), rect(-99.0, -49.0, 36.0, 16.0));
        assert_eq!(maximize(f64::INFINITY), rect(-101.0, -51.0, 40.0, 20.0));
        assert_eq!(maximize(-1.0), maximize(0.0));

        let invalid = [Screen {
            frame: area,
            visible: rect(0.0, 0.0, 10.0, 0.0),
        }];
        assert!(
            place(
                PlacementKind::BuiltIn(BuiltIn::Maximize),
                area,
                &invalid,
                0.0
            )
            .is_none()
        );
    }
}

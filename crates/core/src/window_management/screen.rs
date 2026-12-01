// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/Model/WindowPlacementEngine.swift @ 9d19a6e507efb49ab1796a47711ecf0f8acae6dc
// Tinycast/Features/WindowManagement/Service/AXScreens.swift @ 247092d7a44cec4ea52eb8e320b9cc183116409a
// Tests/WindowCommandTests.swift @ 9d19a6e507efb49ab1796a47711ecf0f8acae6dc

use crate::Rect;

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
}

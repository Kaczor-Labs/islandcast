//! Pure island logic: no OS calls, so it builds and is tested on Linux.
//!
//! Geometry is in AppKit's global coordinates: points, with y growing upward.

/// The resting pill's size, measured from the reference island.
pub const PILL_WIDTH: f64 = 96.0;
pub const PILL_HEIGHT: f64 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Display {
    pub frame: Rect,
    /// How far the menu bar reaches down from the top of the display; 0 while it is hidden.
    pub menu_bar_height: f64,
    pub built_in: bool,
}

/// Where the pill goes: centred on the first external display, in the order the system lists
/// them (the primary display first), with its bottom edge on the menu bar's bottom edge. Where
/// the bar is no taller than the pill, the pill starts at the top of the display. `None` when
/// only built-in displays are connected.
pub fn pill_frame(displays: &[Display]) -> Option<Rect> {
    let display = displays.iter().find(|display| !display.built_in)?;
    let screen = display.frame;
    // Whole points, so the pill stays sharp at 1x.
    let top_gap = (display.menu_bar_height - PILL_HEIGHT).max(0.0).floor();
    Some(Rect {
        x: (screen.x + (screen.width - PILL_WIDTH) / 2.0).floor(),
        y: screen.y + screen.height - top_gap - PILL_HEIGHT,
        width: PILL_WIDTH,
        height: PILL_HEIGHT,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(x: f64, y: f64, width: f64, height: f64, menu_bar_height: f64) -> Display {
        Display {
            frame: Rect {
                x,
                y,
                width,
                height,
            },
            menu_bar_height,
            built_in: false,
        }
    }

    fn built_in(display: Display) -> Display {
        Display {
            built_in: true,
            ..display
        }
    }

    #[test]
    fn pill_is_centred_with_its_bottom_edge_on_the_menu_bars() {
        let frame = pill_frame(&[display(0.0, 0.0, 2580.0, 1080.0, 30.0)]).unwrap();
        assert_eq!(
            frame,
            Rect {
                x: 1242.0,
                y: 1050.0,
                width: 96.0,
                height: 24.0
            }
        );
    }

    #[test]
    fn a_taller_menu_bar_moves_the_pill_down_with_it() {
        let frame = pill_frame(&[display(0.0, 0.0, 1920.0, 1080.0, 37.0)]).unwrap();
        // The pill's bottom edge is the bar's: 1080 - 37.
        assert_eq!(frame.y, 1043.0);
    }

    #[test]
    fn a_menu_bar_no_taller_than_the_pill_leaves_it_at_the_top_edge() {
        for menu_bar_height in [24.0, 22.0, 0.0] {
            let frame = pill_frame(&[display(0.0, 0.0, 1920.0, 1080.0, menu_bar_height)]).unwrap();
            assert_eq!(frame.y, 1056.0);
        }
    }

    #[test]
    fn built_in_displays_get_no_pill() {
        assert_eq!(pill_frame(&[]), None);
        let notebook = built_in(display(0.0, 0.0, 1512.0, 982.0, 32.0));
        assert_eq!(pill_frame(&[notebook]), None);
    }

    #[test]
    fn pill_follows_the_external_display_wherever_it_is_arranged() {
        // An external display to the left of and above the built-in primary one.
        let displays = [
            built_in(display(0.0, 0.0, 1512.0, 982.0, 32.0)),
            display(-1920.0, 200.0, 1920.0, 1080.0, 30.0),
        ];
        let frame = pill_frame(&displays).unwrap();
        assert_eq!((frame.x, frame.y), (-1008.0, 1250.0));
    }

    #[test]
    fn the_first_external_display_wins() {
        let displays = [
            display(0.0, 0.0, 1920.0, 1080.0, 30.0),
            display(1920.0, 0.0, 2560.0, 1440.0, 30.0),
        ];
        assert_eq!(pill_frame(&displays).unwrap().x, 912.0);
    }

    #[test]
    fn odd_sizes_land_on_whole_points() {
        let frame = pill_frame(&[display(0.0, 0.0, 1367.0, 768.0, 30.5)]).unwrap();
        assert_eq!((frame.x, frame.y), (635.0, 738.0));
    }
}

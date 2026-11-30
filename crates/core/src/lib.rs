//! Pure island logic: no OS calls, so it builds and is tested on Linux.
//!
//! Geometry is in AppKit's global coordinates: points, with y growing upward.

/// The resting pill's size, about a MacBook notch wide.
pub const PILL_WIDTH: f64 = 184.0;
pub const PILL_HEIGHT: f64 = 24.0;
/// Gap between the top of the display and the pill.
pub const PILL_TOP_GAP: f64 = 3.0;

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
    pub built_in: bool,
}

/// Where the pill goes: the top centre of the first external display, in the order the
/// system lists them (the primary display first). `None` when only built-in displays are
/// connected.
pub fn pill_frame(displays: &[Display]) -> Option<Rect> {
    let screen = displays.iter().find(|display| !display.built_in)?.frame;
    Some(Rect {
        x: (screen.x + (screen.width - PILL_WIDTH) / 2.0).round(),
        y: screen.y + screen.height - PILL_TOP_GAP - PILL_HEIGHT,
        width: PILL_WIDTH,
        height: PILL_HEIGHT,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(x: f64, y: f64, width: f64, height: f64, built_in: bool) -> Display {
        Display {
            frame: Rect {
                x,
                y,
                width,
                height,
            },
            built_in,
        }
    }

    #[test]
    fn pill_sits_at_the_top_centre_of_an_external_display() {
        let frame = pill_frame(&[display(0.0, 0.0, 2580.0, 1080.0, false)]).unwrap();
        assert_eq!(
            frame,
            Rect {
                x: 1198.0,
                y: 1053.0,
                width: 184.0,
                height: 24.0
            }
        );
    }

    #[test]
    fn built_in_displays_get_no_pill() {
        assert_eq!(pill_frame(&[]), None);
        assert_eq!(pill_frame(&[display(0.0, 0.0, 1512.0, 982.0, true)]), None);
    }

    #[test]
    fn pill_follows_the_external_display_wherever_it_is_arranged() {
        // An external display to the left of and above the built-in primary one.
        let displays = [
            display(0.0, 0.0, 1512.0, 982.0, true),
            display(-1920.0, 200.0, 1920.0, 1080.0, false),
        ];
        let frame = pill_frame(&displays).unwrap();
        assert_eq!((frame.x, frame.y), (-1052.0, 1253.0));
    }

    #[test]
    fn the_first_external_display_wins() {
        let displays = [
            display(0.0, 0.0, 1920.0, 1080.0, false),
            display(1920.0, 0.0, 2560.0, 1440.0, false),
        ];
        assert_eq!(pill_frame(&displays).unwrap().x, 868.0);
    }

    #[test]
    fn odd_widths_land_on_a_whole_point() {
        let frame = pill_frame(&[display(0.0, 0.0, 1367.0, 768.0, false)]).unwrap();
        assert_eq!(frame.x, 592.0);
    }
}

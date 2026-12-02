//! The island's rules: where the resting pill goes.

pub mod appearance;
pub mod notice;

pub use appearance::{Appearance, DisplayPolicy, PillOpacity, PillSize};

use crate::{Display, Rect};

/// The resting pill's size, measured from the reference island.
pub const PILL_WIDTH: f64 = 96.0;
pub const PILL_HEIGHT: f64 = 24.0;

/// Where the default pill goes: centred on the first external display, in the order the system
/// lists them (the primary display first), with its bottom edge on the menu bar's bottom edge.
/// Where the bar is no taller than the pill, the pill starts at the top of the display. `None`
/// when only built-in displays are connected.
pub fn pill_frame(displays: &[Display]) -> Option<Rect> {
    pill_frame_with(displays, Appearance::default())
}

/// Where a pill of `appearance` goes. The display comes from `appearance.displays`. On an
/// external display the pill sits as in [`pill_frame`]; on a built-in one it hangs just below the
/// menu bar, which holds the camera housing.
pub fn pill_frame_with(displays: &[Display], appearance: Appearance) -> Option<Rect> {
    let external = displays.iter().find(|display| !display.built_in);
    let display = match appearance.displays {
        DisplayPolicy::ExternalOnly => external,
        DisplayPolicy::ExternalElseBuiltIn => external.or(displays.first()),
        DisplayPolicy::PrimaryDisplay => displays.first(),
    }?;
    let (width, height) = (appearance.size.width(), appearance.size.height());
    let screen = display.frame;
    // Whole points, so the pill stays sharp at 1x.
    let top_gap = if display.built_in {
        display.menu_bar_height.max(0.0).ceil()
    } else {
        (display.menu_bar_height - height).max(0.0).floor()
    };
    Some(Rect {
        x: (screen.x + (screen.width - width) / 2.0).floor(),
        y: screen.y + screen.height - top_gap - height,
        width,
        height,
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

    fn appearance(displays: DisplayPolicy, size: PillSize) -> Appearance {
        Appearance {
            displays,
            size,
            ..Appearance::default()
        }
    }

    #[test]
    fn the_default_appearance_is_the_original_placement() {
        let notebook = built_in(display(0.0, 0.0, 1512.0, 982.0, 32.0));
        let layouts = [
            vec![],
            vec![notebook],
            vec![notebook, display(-1920.0, 200.0, 1920.0, 1080.0, 30.0)],
            vec![display(0.0, 0.0, 1367.0, 768.0, 30.5), notebook],
        ];
        for displays in layouts {
            assert_eq!(
                pill_frame_with(&displays, Appearance::default()),
                pill_frame(&displays)
            );
        }
    }

    #[test]
    fn each_policy_picks_its_display_in_every_layout() {
        let notebook = built_in(display(0.0, 0.0, 1512.0, 982.0, 32.0));
        let left = display(-1920.0, 200.0, 1920.0, 1080.0, 30.0);
        let right = display(1512.0, 0.0, 2560.0, 1440.0, 30.0);
        // The x a compact pill gets on each display.
        let (on_notebook, on_left, on_right) = (708.0, -1008.0, 2744.0);
        let x = |policy, displays: &[Display]| {
            pill_frame_with(displays, appearance(policy, PillSize::Compact)).map(|frame| frame.x)
        };
        use DisplayPolicy::*;
        for policy in DisplayPolicy::ALL {
            assert_eq!(x(policy, &[]), None);
        }
        assert_eq!(x(ExternalOnly, &[notebook]), None);
        assert_eq!(x(ExternalElseBuiltIn, &[notebook]), Some(on_notebook));
        assert_eq!(x(PrimaryDisplay, &[notebook]), Some(on_notebook));

        let primary_notebook = [notebook, left, right];
        assert_eq!(x(ExternalOnly, &primary_notebook), Some(on_left));
        assert_eq!(x(ExternalElseBuiltIn, &primary_notebook), Some(on_left));
        assert_eq!(x(PrimaryDisplay, &primary_notebook), Some(on_notebook));

        let primary_external = [right, notebook];
        assert_eq!(x(ExternalOnly, &primary_external), Some(on_right));
        assert_eq!(x(ExternalElseBuiltIn, &primary_external), Some(on_right));
        assert_eq!(x(PrimaryDisplay, &primary_external), Some(on_right));

        let externals = [left, right];
        for policy in DisplayPolicy::ALL {
            assert_eq!(x(policy, &externals), Some(on_left));
        }
    }

    #[test]
    fn on_a_built_in_display_the_pill_hangs_below_the_menu_bar() {
        // A built-in display's menu bar holds the camera housing, which would cover the pill.
        let notebook = built_in(display(0.0, 0.0, 1512.0, 982.0, 37.0));
        let frame = pill_frame_with(
            &[notebook],
            appearance(DisplayPolicy::ExternalElseBuiltIn, PillSize::Compact),
        )
        .unwrap();
        assert_eq!(frame.y, 982.0 - 37.0 - 24.0);

        let hidden = built_in(display(0.0, 0.0, 1512.0, 982.0, -5.0));
        let frame = pill_frame_with(
            &[hidden],
            appearance(DisplayPolicy::ExternalElseBuiltIn, PillSize::Compact),
        )
        .unwrap();
        assert_eq!(
            frame.y,
            982.0 - 24.0,
            "a negative menu bar height counts as none"
        );
    }

    #[test]
    fn every_size_is_centred_on_whole_points_with_its_bottom_on_the_menu_bars() {
        let screen = [display(0.0, 0.0, 1367.0, 768.0, 30.5)];
        // The gap above the pill is floored to whole points: 6.5, 4.5 and 2.5 become 6, 4 and 2.
        for (size, bottom) in PillSize::ALL.into_iter().zip([762.0, 764.0, 766.0]) {
            let frame =
                pill_frame_with(&screen, appearance(DisplayPolicy::ExternalOnly, size)).unwrap();
            assert_eq!((frame.width, frame.height), (size.width(), size.height()));
            assert_eq!(frame.x, ((1367.0 - size.width()) / 2.0_f64).floor());
            assert_eq!(frame.x.fract(), 0.0);
            assert_eq!(frame.y + frame.height, bottom);
        }
        // A bar no taller than the pill leaves it at the top edge.
        let short = [display(0.0, 0.0, 1920.0, 1080.0, 24.0)];
        let wide = pill_frame_with(
            &short,
            appearance(DisplayPolicy::ExternalOnly, PillSize::Wide),
        )
        .unwrap();
        assert_eq!(wide.y + wide.height, 1080.0);
    }

    #[test]
    fn odd_sizes_land_on_whole_points() {
        let frame = pill_frame(&[display(0.0, 0.0, 1367.0, 768.0, 30.5)]).unwrap();
        assert_eq!((frame.x, frame.y), (635.0, 738.0));
    }
}

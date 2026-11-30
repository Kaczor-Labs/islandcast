// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/DesignSystem/Scrolling/EdgeDissolve.swift. AGPL-3.0-or-later.
//
// Changed in the port: the source masks the list with a gradient. GPUI has no alpha mask, so
// `opacity` gives that gradient's value at one height and the view fades each row by it.

//! Scroll-driven fade for a list underlapping the launcher's floating bars.

/// The mask over a list that scrolls under both bars.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeDissolve {
    /// The scroll view's full height.
    pub height: f64,
    /// Band lengths: the bar's height plus its overshoot into the list.
    pub top_fade: f64,
    pub bottom_fade: f64,
    /// How much content is hidden beyond each edge, 0 when the list rests against it.
    pub top_distance: f64,
    pub bottom_distance: f64,
    pub can_scroll: bool,
}

const TOP_MIN_ALPHA: f64 = 0.15;
const BOTTOM_MIN_ALPHA: f64 = 0.25;

impl EdgeDissolve {
    /// The mask's alpha `y` points below the scroll view's top edge.
    pub fn opacity(&self, y: f64) -> f64 {
        if !self.can_scroll || self.height <= 0.0 {
            return 1.0;
        }
        // Midpoint alpha eases from 1 toward the floor as a full band of content scrolls past.
        let top_alpha =
            1.0 - (1.0 - TOP_MIN_ALPHA) * (self.top_distance.max(0.0) / self.top_fade).min(1.0);
        let bottom_alpha = 1.0
            - (1.0 - BOTTOM_MIN_ALPHA)
                * (self.bottom_distance.max(0.0) / self.bottom_fade).min(1.0);
        let stops = [
            (0.0, 0.0),
            (self.top_fade / 2.0, top_alpha),
            (self.top_fade, 1.0),
            (self.height - self.bottom_fade, 1.0),
            (self.height - self.bottom_fade / 2.0, bottom_alpha),
            (self.height, 0.0),
        ];
        let y = y.clamp(0.0, self.height);
        for pair in stops.windows(2) {
            let ((from, a), (to, b)) = (pair[0], pair[1]);
            if y <= to {
                return if to > from {
                    a + (b - a) * (y - from) / (to - from)
                } else {
                    b
                };
            }
        }
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_that_fits_is_never_masked() {
        let mask = EdgeDissolve {
            height: 475.0,
            top_fade: 78.0,
            bottom_fade: 80.0,
            top_distance: 0.0,
            bottom_distance: 0.0,
            can_scroll: false,
        };
        assert_eq!(mask.opacity(0.0), 1.0);
    }

    #[test]
    fn the_bands_fade_towards_their_floors() {
        let mut mask = EdgeDissolve {
            height: 475.0,
            top_fade: 78.0,
            bottom_fade: 80.0,
            top_distance: 0.0,
            bottom_distance: 200.0,
            can_scroll: true,
        };
        assert_eq!(mask.opacity(0.0), 0.0);
        assert_eq!(mask.opacity(39.0), 1.0);
        assert_eq!(mask.opacity(200.0), 1.0);
        assert!((mask.opacity(435.0) - 0.25).abs() < 1e-9);
        assert_eq!(mask.opacity(475.0), 0.0);
        mask.top_distance = 39.0;
        assert!((mask.opacity(39.0) - 0.575).abs() < 1e-9);
        mask.top_distance = 500.0;
        assert!((mask.opacity(39.0) - 0.15).abs() < 1e-9);
    }
}

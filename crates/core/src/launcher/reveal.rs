// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/DesignSystem/Scrolling/SelectionReveal.swift, with the tests from
// Tests/ScrollRevealTests.swift. AGPL-3.0-or-later.

//! Whether the selected row still needs moving, and to which edge; both arrive measured.

/// The edge of the band a row is aligned to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
}

/// Rounding alone must not provoke a scroll, so a row flush with an edge counts as inside.
const TOLERANCE: f64 = 0.5;

/// The edge to align the row to, or `None` once it sits inside the band and nothing need move.
pub fn edge(row_top: f64, row_bottom: f64, band: f64) -> Option<Edge> {
    // A row taller than the band can only ever show its start, so its top is as good as inside.
    if row_bottom - row_top >= band {
        return (!(-TOLERANCE..=TOLERANCE).contains(&row_top)).then_some(Edge::Top);
    }
    if row_top < -TOLERANCE {
        Some(Edge::Top)
    } else if row_bottom > band + TOLERANCE {
        Some(Edge::Bottom)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The palette's real proportions: a 369pt band between the bars, 36pt rows.
    const BAND: f64 = 369.0;
    const ROW_HEIGHT: f64 = 36.0;

    fn at(top: f64) -> Option<Edge> {
        tall(top, ROW_HEIGHT)
    }

    fn tall(top: f64, height: f64) -> Option<Edge> {
        edge(top, top + height, BAND)
    }

    #[test]
    fn rows_inside_the_band_stay_put() {
        assert_eq!(at(0.0), None);
        assert_eq!(at(180.0), None);
        assert_eq!(at(BAND - ROW_HEIGHT), None);
        // Rounding must not churn: geometry arrives in fractional points.
        assert_eq!(at(-0.3), None);
        assert_eq!(at(BAND - ROW_HEIGHT + 0.3), None);
    }

    #[test]
    fn rows_past_an_edge_align_to_it() {
        assert_eq!(at(-1.0), Some(Edge::Top));
        assert_eq!(at(-ROW_HEIGHT), Some(Edge::Top));
        assert_eq!(at(-4000.0), Some(Edge::Top));
        assert_eq!(at(BAND - ROW_HEIGHT + 1.0), Some(Edge::Bottom));
        assert_eq!(at(BAND + 4000.0), Some(Edge::Bottom));
    }

    #[test]
    fn the_strip_behind_the_bottom_bar() {
        // The band ends at 369, and 369…405 is visible but hidden.
        assert_eq!(at(369.0), Some(Edge::Bottom));
        assert_eq!(at(333.0), None);
    }

    #[test]
    fn a_row_taller_than_the_band() {
        // Only its start can show, so aligning the top is the end state, not the start of a loop.
        assert_eq!(tall(0.0, BAND + 100.0), None);
        assert_eq!(tall(-50.0, BAND + 100.0), Some(Edge::Top));
        assert_eq!(tall(20.0, BAND + 100.0), Some(Edge::Top));
    }
}

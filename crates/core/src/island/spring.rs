//! The island's morph curve: OBSIDIAN's shared spring, shaped to settle without overshoot.

/// OBSIDIAN `spring-response`, in seconds.
pub const RESPONSE: f64 = 0.44;
/// OBSIDIAN `spring-damping-fraction`.
pub const DAMPING_FRACTION: f64 = 0.86;
/// The grow out of the pill: 0.18 s (`docs/features/island.md`).
pub const GROW_US: i64 = 180_000;
/// The shrink back into it: 0.12 s.
pub const SHRINK_US: i64 = 120_000;

/// Which way the outline moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Morph {
    Grow,
    Shrink,
}

impl Morph {
    pub fn duration_us(self) -> i64 {
        match self {
            Self::Grow => GROW_US,
            Self::Shrink => SHRINK_US,
        }
    }

    /// The curve's value `elapsed_us` after the morph started: 0 at the start, 1 from its duration on.
    pub fn progress(self, elapsed_us: i64) -> f64 {
        progress(elapsed_us as f64 / self.duration_us() as f64)
    }
}

/// The spring's step response at `t` of the morph's duration, from 0 at `t <= 0` to 1 at `t >= 1`.
///
/// The underdamped response runs up to its first peak, at `π/ω_d` (0.431 s), and is divided by
/// that peak, so it lands on exactly 1. Its slope is proportional to `e^(-ζωτ)·sin(ω_d·τ)`, which is
/// never negative before the peak: the curve never overshoots or turns back.
pub fn progress(t: f64) -> f64 {
    if t.is_nan() || t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let omega = std::f64::consts::TAU / RESPONSE;
    let root = (1.0 - DAMPING_FRACTION * DAMPING_FRACTION).sqrt();
    let damped = omega * root;
    let tau = t * std::f64::consts::PI / damped;
    let decay = (-DAMPING_FRACTION * omega * tau).exp();
    let step =
        1.0 - decay * ((damped * tau).cos() + DAMPING_FRACTION / root * (damped * tau).sin());
    let peak = 1.0 + (-std::f64::consts::PI * DAMPING_FRACTION / root).exp();
    (step / peak).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_at_zero_and_ends_at_exactly_one() {
        for (t, value) in [
            (0.0, 0.0),
            (-0.5, 0.0),
            (f64::NEG_INFINITY, 0.0),
            (f64::NAN, 0.0),
            (1.0, 1.0),
            (1.5, 1.0),
            (f64::INFINITY, 1.0),
        ] {
            assert_eq!(progress(t), value, "t = {t}");
        }
    }

    #[test]
    fn rises_without_overshoot_or_nan() {
        let mut previous = 0.0;
        for step in 0..=10_000 {
            let value = progress(f64::from(step) / 10_000.0);
            assert!(
                value.is_finite() && (0.0..=1.0).contains(&value),
                "step {step}: {value}"
            );
            assert!(value >= previous, "step {step}: {value} < {previous}");
            previous = value;
        }
        assert!(progress(0.5) > 0.5, "a spring leaves fast and lands slow");
    }

    #[test]
    fn the_curve_is_the_obsidian_spring_to_its_first_peak() {
        // 1 - e^(-ζωτ)(cos ω_d τ + ζ/√(1-ζ²) sin ω_d τ) over τ = t·π/ω_d, divided by its peak
        // 1 + e^(-πζ/√(1-ζ²)), with ω = 2π/0.44 and ζ = 0.86, computed outside this crate.
        for (t, expected) in [
            (0.1, 0.132_526_742_227_850),
            (0.25, 0.492_134_432_797_170),
            (0.5, 0.876_207_874_161_239),
            (0.75, 0.985_914_256_529_780),
            (0.9, 0.998_654_643_043_103),
        ] {
            let value = progress(t);
            assert!(
                (value - expected).abs() < 1e-9,
                "t = {t}: {value} vs {expected}"
            );
        }
    }

    #[test]
    fn grow_and_shrink_settle_inside_their_durations() {
        assert_eq!(
            (Morph::Grow.duration_us(), Morph::Shrink.duration_us()),
            (180_000, 120_000)
        );
        for morph in [Morph::Grow, Morph::Shrink] {
            let duration = morph.duration_us();
            assert_eq!(morph.progress(0), 0.0);
            assert_eq!(morph.progress(-16_667), 0.0);
            assert_eq!(morph.progress(duration), 1.0);
            assert_eq!(morph.progress(duration + 1), 1.0);
            assert!(morph.progress(duration - 1) < 1.0);
            assert_eq!(morph.progress(duration / 2), progress(0.5));
        }
        assert_eq!(Morph::Grow.progress(90_000), Morph::Shrink.progress(60_000));
        assert!(
            Morph::Grow.progress(120_000) < 1.0,
            "the grow is the slower one"
        );
    }
}

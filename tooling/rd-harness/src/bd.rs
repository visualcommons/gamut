//! The one Bjøntegaard-delta rate definition.

use crate::RdCurve;

/// The number of evenly spaced scores [`bd_rate`] samples the overlap at.
const SAMPLES: u32 = 200;

/// A BD-rate and the score interval it was averaged over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BdRate {
    /// The rate difference of the test curve against the anchor, in percent. Negative means the
    /// test curve needs less rate at equal score.
    pub percent: f64,
    /// The lower end of the overlapping score interval.
    pub overlap_lo: f64,
    /// The upper end of the overlapping score interval.
    pub overlap_hi: f64,
}

/// Why two curves have no BD-rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotComparable {
    /// A curve has fewer than two points, so it has no segment to interpolate along.
    TooFewPoints,
    /// The curves' score ranges share no interval of positive width: any number would be
    /// extrapolation.
    NoOverlap,
}

impl std::fmt::Display for NotComparable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::TooFewPoints => "not comparable: a curve has fewer than two points",
            Self::NoOverlap => "not comparable: the curves share no score range",
        })
    }
}

impl std::error::Error for NotComparable {}

/// The Bjøntegaard-delta rate of `test` against `anchor`: the mean difference in `ln(rate)` at
/// equal score over the score interval both curves cover, reported as `exp(mean) - 1` in percent.
///
/// Definition, exactly:
///
/// - The interval is `[lo, hi]` with `lo` the larger of the two curves' lowest scores and `hi` the
///   smaller of their highest. Where `hi <= lo` the curves are [`NotComparable::NoOverlap`].
/// - Each curve is interpolated **piecewise-linearly in `ln(rate)`** between its points, sorted by
///   score (no cubic fit, unlike VCEG-M33's original polynomial; a piecewise-linear interpolant
///   never overshoots between sparse points). A zero-width segment answers with its lower
///   point's `ln(rate)`.
/// - The mean is taken at the 200 midpoints `lo + (hi - lo)(i + 1/2)/200`, `i = 0..200` (the
///   midpoint rule for the integral of the difference divided by `hi - lo`).
///
/// This is the definition `crates/gamut-jpeg/examples/experiment_29.rs` measured experiments #29,
/// #30 and #974 with, so their recorded tables are what this function computes. The
/// `crates/gamut-av1/tests/preset_rd.rs` harness used the same interpolant and interval but
/// averaged 257 evenly spaced samples including both ends, which weighs the ends of the overlap
/// double. Over #29's recorded PSNR curve pairs against Annex K the two differ by up to 0.62
/// percentage points (on a +127% BD-rate), and by up to 0.16 where the BD-rate is within ±2%;
/// that harness now reports this definition.
///
/// # Errors
///
/// [`NotComparable::TooFewPoints`] where either curve has fewer than two points, and
/// [`NotComparable::NoOverlap`] where their score ranges do not overlap.
pub fn bd_rate(anchor: &RdCurve, test: &RdCurve) -> Result<BdRate, NotComparable> {
    let (a, b) = (anchor.log_points(), test.log_points());
    if a.len() < 2 || b.len() < 2 {
        return Err(NotComparable::TooFewPoints);
    }
    let lo = a[0].0.max(b[0].0);
    let hi = a[a.len() - 1].0.min(b[b.len() - 1].0);
    if hi <= lo {
        return Err(NotComparable::NoOverlap);
    }
    let n = f64::from(SAMPLES);
    let mean = (0..SAMPLES)
        .map(|i| {
            let m = lo + (hi - lo) * (f64::from(i) + 0.5) / n;
            test.log_rate_at(m) - anchor.log_rate_at(m)
        })
        .sum::<f64>()
        / n;
    Ok(BdRate {
        percent: (mean.exp() - 1.0) * 100.0,
        overlap_lo: lo,
        overlap_hi: hi,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RdPoint;

    fn curve(points: &[(f64, f64)]) -> RdCurve {
        RdCurve::new(
            points
                .iter()
                .map(|&(rate, score)| RdPoint::new(rate, score)),
        )
    }

    #[test]
    fn a_curve_needing_half_the_rate_everywhere_is_minus_fifty_percent() {
        let anchor = curve(&[(100.0, 30.0), (200.0, 35.0), (400.0, 40.0)]);
        let test = curve(&[(50.0, 30.0), (100.0, 35.0), (200.0, 40.0)]);
        let bd = bd_rate(&anchor, &test).unwrap();
        assert!((bd.percent + 50.0).abs() < 1e-9, "{bd:?}");
        assert_eq!((bd.overlap_lo, bd.overlap_hi), (30.0, 40.0));
        let back = bd_rate(&test, &anchor).unwrap();
        assert!((back.percent - 100.0).abs() < 1e-9, "{back:?}");
    }

    #[test]
    fn the_overlap_is_the_intersection_of_the_score_ranges() {
        let anchor = curve(&[(100.0, 28.0), (400.0, 40.0)]);
        let test = curve(&[(100.0, 30.0), (400.0, 44.0)]);
        let bd = bd_rate(&anchor, &test).unwrap();
        assert_eq!((bd.overlap_lo, bd.overlap_hi), (30.0, 40.0));
    }

    #[test]
    fn the_mean_is_the_midpoint_rule_over_two_hundred_samples() {
        // The difference is `ln 2 * (s - 30) / 10` on [30, 40], whose midpoint rule is exact:
        // a mean of `ln 2 / 2`, so `sqrt 2 - 1`. A rule that sampled the ends, or another count,
        // gives the same number here; the kinked case below does not.
        let anchor = curve(&[(100.0, 30.0), (100.0, 40.0)]);
        let test = curve(&[(100.0, 30.0), (200.0, 40.0)]);
        let bd = bd_rate(&anchor, &test).unwrap();
        assert!(
            (bd.percent - (2f64.sqrt() - 1.0) * 100.0).abs() < 1e-9,
            "{bd:?}"
        );
        // A kink at 30.025, the first of the 200 midpoints of [30, 40]: the difference climbs from
        // 0 to 1 before it and stays at 1 after, so only a rule that samples below 30.025 (the
        // end at 30, or a coarser grid) sees the climb.
        let e = 1f64.exp();
        let test = curve(&[(100.0, 30.0), (100.0 * e, 30.025), (100.0 * e, 40.0)]);
        let bd = bd_rate(&anchor, &test).unwrap();
        // Every midpoint lies at or beyond the kink, so the mean is exactly 1 and the result e - 1.
        assert!(
            (bd.percent - (1f64.exp() - 1.0) * 100.0).abs() < 1e-9,
            "{bd:?}"
        );
    }

    #[test]
    fn curves_that_only_touch_are_not_comparable() {
        let anchor = curve(&[(100.0, 30.0), (200.0, 35.0)]);
        let test = curve(&[(100.0, 35.0), (200.0, 40.0)]);
        assert_eq!(bd_rate(&anchor, &test), Err(NotComparable::NoOverlap));
        let test = curve(&[(100.0, 36.0), (200.0, 40.0)]);
        assert_eq!(bd_rate(&anchor, &test), Err(NotComparable::NoOverlap));
    }

    #[test]
    fn a_curve_of_one_point_is_not_comparable() {
        let two = curve(&[(100.0, 30.0), (200.0, 35.0)]);
        let one = curve(&[(150.0, 32.0)]);
        assert_eq!(bd_rate(&two, &one), Err(NotComparable::TooFewPoints));
        assert_eq!(bd_rate(&one, &two), Err(NotComparable::TooFewPoints));
        assert_eq!(
            bd_rate(&RdCurve::default(), &two),
            Err(NotComparable::TooFewPoints)
        );
    }
}

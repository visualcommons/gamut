//! The RD point and the score-sorted curve [`crate::bd_rate`] interpolates.

/// One rate–distortion point: what an encode cost and what it scored.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RdPoint {
    /// The encode's rate, in any positive unit (bytes, bits per pixel, ...). The curves a
    /// comparison is made between must use the same unit.
    pub rate: f64,
    /// The quality score, higher is better (PSNR in dB, SSIMULACRA 2, ...).
    pub score: f64,
}

impl RdPoint {
    /// A point at `rate` scoring `score`.
    #[must_use]
    pub const fn new(rate: f64, score: f64) -> Self {
        Self { rate, score }
    }
}

/// A rate–distortion curve: points sorted by score, each carrying `ln(rate)`, the quantity a
/// BD-rate averages.
///
/// Built by [`RdCurve::new`], which drops every point whose score is not finite (a lossless
/// encode's PSNR is `+inf`, and no interpolation runs through it) and every point whose rate is
/// not finite and positive (it has no logarithm). Points with equal scores keep their input order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RdCurve {
    /// `(score, ln rate)`, sorted by score.
    points: Vec<(f64, f64)>,
}

impl RdCurve {
    /// The curve through `points`, in any order.
    #[must_use]
    pub fn new(points: impl IntoIterator<Item = RdPoint>) -> Self {
        let mut points: Vec<(f64, f64)> = points
            .into_iter()
            .filter(|p| p.score.is_finite() && p.rate.is_finite() && p.rate > 0.0)
            .map(|p| (p.score, p.rate.ln()))
            .collect();
        // Stable, so equal scores keep their input order.
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        Self { points }
    }

    /// The `(score, ln rate)` pairs, sorted by score.
    #[must_use]
    pub fn log_points(&self) -> &[(f64, f64)] {
        &self.points
    }

    /// `ln(rate)` at `score` on the piecewise-linear curve through the points (at least two), the
    /// outermost segment extended past either end. Where the bracketing segment has zero width
    /// (two points share a score), its lower point's `ln(rate)`.
    pub(crate) fn log_rate_at(&self, score: f64) -> f64 {
        let c = &self.points;
        let i = c.partition_point(|p| p.0 < score).clamp(1, c.len() - 1);
        let ((m0, r0), (m1, r1)) = (c[i - 1], c[i]);
        if m1 == m0 {
            r0
        } else {
            r0 + (r1 - r0) * (score - m0) / (m1 - m0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_sorts_by_score_and_drops_points_without_a_logarithm_or_a_finite_score() {
        let c = RdCurve::new([
            RdPoint::new(4.0, 30.0),
            RdPoint::new(2.0, 20.0),
            RdPoint::new(8.0, f64::INFINITY),
            RdPoint::new(0.0, 25.0),
            RdPoint::new(-1.0, 26.0),
            RdPoint::new(f64::INFINITY, 27.0),
            RdPoint::new(3.0, f64::NAN),
        ]);
        assert_eq!(
            c.log_points(),
            &[(20.0, 2f64.ln()), (30.0, 4f64.ln())],
            "only the two valid points survive, in score order"
        );
    }

    #[test]
    fn log_rate_at_interpolates_inside_and_extends_the_outer_segments() {
        let c = RdCurve::new([
            RdPoint::new(1f64.exp(), 10.0),
            RdPoint::new(3f64.exp(), 20.0),
            RdPoint::new(4f64.exp(), 40.0),
        ]);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
        assert!(close(c.log_rate_at(15.0), 2.0), "inside the first segment");
        assert!(close(c.log_rate_at(30.0), 3.5), "inside the second segment");
        assert!(close(c.log_rate_at(20.0), 3.0), "on a breakpoint");
        assert!(close(c.log_rate_at(0.0), -1.0), "below the curve");
        assert!(close(c.log_rate_at(60.0), 5.0), "above the curve");
    }

    #[test]
    fn log_rate_at_takes_the_lower_point_on_a_zero_width_segment() {
        let c = RdCurve::new([
            RdPoint::new(1f64.exp(), 10.0),
            RdPoint::new(2f64.exp(), 20.0),
            RdPoint::new(5f64.exp(), 20.0),
        ]);
        // 20 is bracketed by the segment that ends at the first point scoring 20.
        assert_eq!(c.log_rate_at(20.0), 2.0);
        // A curve that is only the zero-width pair answers with its lower point everywhere.
        let c = RdCurve::new([
            RdPoint::new(2f64.exp(), 20.0),
            RdPoint::new(5f64.exp(), 20.0),
        ]);
        assert_eq!(c.log_rate_at(20.0), 2.0);
        assert_eq!(c.log_rate_at(25.0), 2.0);
    }
}

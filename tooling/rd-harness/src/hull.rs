//! The efficient convex hull over (rate, score).

use crate::RdPoint;

/// The efficient upper convex hull of `points` over (rate, score), sorted by increasing rate.
///
/// A point survives when no other point, and no straight-line mix of two others, reaches at least
/// its score for at most its rate: the frontier an encoder choosing between the configurations
/// that produced `points` (and time-sharing between two of them) can operate on. So the result
/// is strictly increasing in both rate and score, and its slopes `Δscore / Δrate` strictly
/// decrease. Rate is taken linearly, as given (bits per pixel or bytes). Points whose rate or score
/// is not finite are dropped; of points with equal rate only the best score can survive.
#[must_use]
pub fn convex_hull(points: &[RdPoint]) -> Vec<RdPoint> {
    let mut sorted: Vec<RdPoint> = points
        .iter()
        .copied()
        .filter(|p| p.rate.is_finite() && p.score.is_finite())
        .collect();
    // By rate, and at equal rate the best score first, so the dominance pass keeps it.
    sorted.sort_by(|a, b| a.rate.total_cmp(&b.rate).then(b.score.total_cmp(&a.score)));
    let mut hull: Vec<RdPoint> = Vec::with_capacity(sorted.len());
    for p in sorted {
        // A point no better than the frontier so far is dominated by its last point.
        if hull.last().is_some_and(|last| p.score <= last.score) {
            continue;
        }
        // Pop while the last point lies on or under the chord from the one before it to `p`.
        while let [.., o, a] = hull[..] {
            let cross =
                (a.rate - o.rate) * (p.score - o.score) - (a.score - o.score) * (p.rate - o.rate);
            if cross < 0.0 {
                break;
            }
            hull.pop();
        }
        hull.push(p);
    }
    hull
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pts(v: &[(f64, f64)]) -> Vec<RdPoint> {
        v.iter().map(|&(r, s)| RdPoint::new(r, s)).collect()
    }

    #[test]
    fn a_concave_curve_is_its_own_hull_in_rate_order() {
        let p = pts(&[(4.0, 40.0), (1.0, 30.0), (2.0, 36.0)]);
        assert_eq!(
            convex_hull(&p),
            pts(&[(1.0, 30.0), (2.0, 36.0), (4.0, 40.0)])
        );
    }

    #[test]
    fn a_point_under_the_chord_of_its_neighbours_is_dropped() {
        // (2, 33) lies under the chord from (1, 30) to (3, 40), which reaches 35 at rate 2.
        let p = pts(&[(1.0, 30.0), (2.0, 33.0), (3.0, 40.0)]);
        assert_eq!(convex_hull(&p), pts(&[(1.0, 30.0), (3.0, 40.0)]));
    }

    #[test]
    fn a_point_on_the_chord_is_dropped() {
        let p = pts(&[(1.0, 30.0), (2.0, 35.0), (3.0, 40.0)]);
        assert_eq!(convex_hull(&p), pts(&[(1.0, 30.0), (3.0, 40.0)]));
    }

    #[test]
    fn a_dominated_point_is_dropped() {
        // (3, 29) costs more than (1, 30) and scores less.
        let p = pts(&[(1.0, 30.0), (3.0, 29.0), (4.0, 40.0)]);
        assert_eq!(convex_hull(&p), pts(&[(1.0, 30.0), (4.0, 40.0)]));
        // At equal score, the costlier point is dominated.
        let p = pts(&[(1.0, 30.0), (2.0, 30.0)]);
        assert_eq!(convex_hull(&p), pts(&[(1.0, 30.0)]));
    }

    #[test]
    fn of_points_at_equal_rate_only_the_best_survives() {
        let p = pts(&[(1.0, 28.0), (1.0, 30.0), (2.0, 35.0)]);
        assert_eq!(convex_hull(&p), pts(&[(1.0, 30.0), (2.0, 35.0)]));
    }

    #[test]
    fn several_points_under_a_late_chord_are_all_popped() {
        let p = pts(&[(1.0, 10.0), (2.0, 11.0), (3.0, 12.0), (4.0, 40.0)]);
        assert_eq!(convex_hull(&p), pts(&[(1.0, 10.0), (4.0, 40.0)]));
    }

    #[test]
    fn non_finite_points_are_dropped() {
        let p = pts(&[
            (1.0, 30.0),
            (2.0, f64::INFINITY),
            (f64::NAN, 50.0),
            (3.0, 35.0),
        ]);
        assert_eq!(convex_hull(&p), pts(&[(1.0, 30.0), (3.0, 35.0)]));
        assert!(convex_hull(&[]).is_empty());
    }
}

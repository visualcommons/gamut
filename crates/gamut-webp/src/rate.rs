//! Lossy rate control: the bounded multi-pass quality search behind
//! [`WebpConfig::target_size`](crate::WebpConfig::target_size) and
//! [`WebpConfig::target_psnr`](crate::WebpConfig::target_psnr) — libwebp's `target_size` /
//! `target_PSNR` with its `pass` count, searched over gamut's own `0..=100` quality rather than
//! libwebp's internal quantizer statistics.
//!
//! The search is generic over the encode it drives, so it is tested here against synthetic
//! quality→value curves, and the encoder hands it a closure that encodes, wraps and measures one
//! quality.

use gamut_core::Result;

/// What a search aims at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Goal {
    /// The largest file no bigger than this many bytes.
    Size(u32),
    /// The smallest file whose PSNR, in dB, reaches this.
    Psnr(f64),
}

impl Goal {
    /// The target as the value an encode is measured in.
    fn target(self) -> f64 {
        match self {
            Self::Size(bytes) => f64::from(bytes),
            Self::Psnr(db) => db,
        }
    }

    /// Whether a measured `value` falls on the low side of the target: a file that fits the size
    /// budget, or one that falls short of the PSNR target. Both values grow with quality, so a
    /// low-side quality is below every high-side one on a monotone curve.
    fn is_low(self, value: f64) -> bool {
        match self {
            Self::Size(bytes) => value <= f64::from(bytes),
            Self::Psnr(db) => value < db,
        }
    }

    /// Whether the side a search keeps is the low one — a size budget's — rather than the high
    /// one, a PSNR target's.
    fn keeps_low(self) -> bool {
        matches!(self, Self::Size(_))
    }
}

/// One end of the search bracket: a quality and, once encoded, its measured value. The two ends
/// start one step outside `0..=100`, unmeasured, so every quality is strictly inside the bracket.
#[derive(Debug, Clone, Copy)]
struct Edge {
    quality: i16,
    value: Option<f64>,
}

/// The next quality strictly inside the bracket `lo..hi`, or `None` once the two ends are adjacent
/// and no quality is left between them.
///
/// With both ends measured the target is interpolated linearly between their values; with one end
/// still a virtual one outside `0..=100`, the bracket is halved. Either way the result is clamped
/// strictly inside, so every pass shrinks the bracket.
fn next_quality(goal: Goal, lo: Edge, hi: Edge) -> Option<u8> {
    let span = hi.quality - lo.quality;
    if span < 2 {
        return None;
    }
    let fraction = match (lo.value, hi.value) {
        // `hi` is on the high side and `lo` on the low one, so `b > a` and the target lies in
        // `a..=b`: the fraction is in `0.0..=1.0`.
        (Some(a), Some(b)) => (goal.target() - a) / (b - a),
        _ => 0.5,
    };
    let guess = (f64::from(lo.quality) + fraction * f64::from(span)).round();
    // `guess` lies in `lo.quality..=hi.quality`, inside `-1..=101`, so the cast is exact.
    let quality = (guess as i16).clamp(lo.quality + 1, hi.quality - 1);
    // Strictly inside `-1..=101`, so in `0..=100`.
    u8::try_from(quality).ok()
}

/// Runs the search: at most `max(passes, 1)` calls of `encode`, the first at `start` (clamped to
/// `100`), and returns the file the goal keeps.
///
/// `encode` codes one quality and returns the finished file with its measured value — its length
/// for [`Goal::Size`], its PSNR for [`Goal::Psnr`]. Each result lands on one side of the target and
/// becomes that side's bracket end. The file kept is the latest on the goal's side (the largest
/// that fits a budget, the smallest that reaches a PSNR), or, while no pass has landed there, the
/// latest on the other side — the closest the search reached.
///
/// # Errors
///
/// Propagates the first error `encode` returns.
pub(crate) fn search(
    goal: Goal,
    start: u8,
    passes: u8,
    mut encode: impl FnMut(u8) -> Result<(Vec<u8>, f64)>,
) -> Result<Vec<u8>> {
    let mut lo = Edge {
        quality: -1,
        value: None,
    };
    let mut hi = Edge {
        quality: 101,
        value: None,
    };
    let mut quality = start.min(100);
    let mut kept = Vec::new();
    let mut kept_on_goal_side = false;
    for _ in 0..passes.max(1) {
        let (file, value) = encode(quality)?;
        let low = goal.is_low(value);
        let edge = Edge {
            quality: i16::from(quality),
            value: Some(value),
        };
        if low {
            lo = edge;
        } else {
            hi = edge;
        }
        let on_goal_side = low == goal.keeps_low();
        if on_goal_side || !kept_on_goal_side {
            kept = file;
            kept_on_goal_side = on_goal_side;
        }
        match next_quality(goal, lo, hi) {
            Some(next) => quality = next,
            None => break,
        }
    }
    Ok(kept)
}

/// The PSNR of `decoded` against `source`, in dB, over every sample of the three planes together —
/// libwebp's `GetPSNR` over its Y′CbCr distortion, including its `99` dB for an exact match.
///
/// The planes are paired in order and each pair compared sample by sample, so both sides must
/// share one geometry.
pub(crate) fn psnr(source: [&[u8]; 3], decoded: [&[u8]; 3]) -> f64 {
    let mut sse = 0u64;
    let mut samples = 0u64;
    for (a, b) in source.into_iter().zip(decoded) {
        for (&x, &y) in a.iter().zip(b) {
            let d = u64::from(x.abs_diff(y));
            sse += d * d;
        }
        samples += a.len() as u64;
    }
    if sse == 0 {
        return 99.0;
    }
    // Precision loss above 2^53 samples or squared error is far beyond any WebP canvas.
    10.0 * (255.0 * 255.0 * samples as f64 / sse as f64).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs a search over a synthetic quality→value curve, returning the qualities it encoded in
    /// order and the quality whose "file" it kept (each file is its quality's one byte).
    fn run(goal: Goal, start: u8, passes: u8, curve: impl Fn(u8) -> f64) -> (Vec<u8>, u8) {
        let mut tried = Vec::new();
        let kept = search(goal, start, passes, |q| {
            tried.push(q);
            Ok((vec![q], curve(q)))
        })
        .expect("the synthetic encode never fails");
        (tried, kept[0])
    }

    /// A strictly increasing size curve, `1000 + 10·q` bytes.
    fn size(q: u8) -> f64 {
        1000.0 + 10.0 * f64::from(q)
    }

    #[test]
    fn one_pass_encodes_once_at_the_start_quality() {
        assert_eq!(run(Goal::Size(1), 40, 1, size), (vec![40], 40));
        assert_eq!(
            run(Goal::Size(1), 200, 1, size),
            (vec![100], 100),
            "start clamps to 100"
        );
    }

    #[test]
    fn zero_passes_behave_as_one() {
        assert_eq!(run(Goal::Size(1), 40, 0, size), (vec![40], 40));
    }

    #[test]
    fn the_pass_count_bounds_the_encodes() {
        // A curve no target meets exactly keeps the bracket open for as long as there are passes.
        for passes in 1..=6 {
            let (tried, _) = run(Goal::Size(1), 75, passes, |q| 1000.0 + f64::from(q).powi(3));
            assert_eq!(tried.len(), usize::from(passes), "{passes} passes");
        }
    }

    #[test]
    fn halves_toward_an_unmeasured_end_then_interpolates() {
        // 75 is too big; the bracket's low end is still the virtual -1, so the next pass halves
        // `-1..75` to 37, which fits; then `37..75` is interpolated: 1000 + 10q = 1500 at q = 50.
        let (tried, kept) = run(Goal::Size(1500), 75, 3, size);
        assert_eq!(tried, [75, 37, 50]);
        assert_eq!(kept, 50);
        // From the other side: 20 fits, `20..101` halves to 61 (60.5 rounded away from zero), too
        // big; `20..61` interpolates to 50.
        assert_eq!(run(Goal::Size(1500), 20, 3, size).0, [20, 61, 50]);
    }

    #[test]
    fn a_size_search_keeps_the_largest_file_that_fits() {
        // 51 (1510 bytes) is tried and misses; 50 (1500) fits, closing the bracket at 50..51.
        let (tried, kept) = run(Goal::Size(1505), 75, 10, size);
        assert_eq!(tried, [75, 37, 51, 50]);
        assert_eq!(kept, 50);
        // A budget met exactly fits (`<=`).
        assert_eq!(run(Goal::Size(1500), 75, 10, size).1, 50);
    }

    #[test]
    fn a_size_search_that_never_fits_keeps_the_smallest_file() {
        // Halving `-1..18` gives 8.5, rounded away from zero to 9.
        let (tried, kept) = run(Goal::Size(10), 75, 4, size);
        assert_eq!(tried, [75, 37, 18, 9]);
        assert_eq!(kept, 9);
        // Run to completion it reaches quality 0 and stops, the bracket closed at `-1..0`.
        assert_eq!(
            run(Goal::Size(10), 75, 20, size),
            (vec![75, 37, 18, 9, 4, 2, 1, 0], 0)
        );
    }

    #[test]
    fn a_size_search_that_always_fits_keeps_the_largest_file() {
        let (tried, kept) = run(Goal::Size(u32::MAX), 75, 20, size);
        assert_eq!(tried, [75, 88, 95, 98, 100]);
        assert_eq!(kept, 100);
    }

    #[test]
    fn a_psnr_search_keeps_the_smallest_file_that_reaches_the_target() {
        // PSNR 20 + q/5: 40 dB at q = 100, 35 dB at q = 75. A 30 dB target is reached from q = 50.
        let psnr = |q: u8| 20.0 + f64::from(q) / 5.0;
        let (tried, kept) = run(Goal::Psnr(30.0), 75, 10, psnr);
        assert_eq!(kept, 50, "tried {tried:?}");
        assert_eq!(
            tried.last(),
            Some(&49),
            "49 falls short, closing the bracket at 49..50"
        );
        // Never reached: the highest PSNR the search saw.
        assert_eq!(run(Goal::Psnr(50.0), 75, 20, psnr).1, 100);
        // Always exceeded: the lowest quality, the smallest file.
        assert_eq!(run(Goal::Psnr(10.0), 75, 20, psnr).1, 0);
    }

    #[test]
    fn only_a_landing_on_the_kept_side_displaces_one_there() {
        // A convex curve, 1000 + q² bytes, against 2100: 75 and 37 miss (the later, smaller miss
        // displacing the earlier while nothing fits), 18, 32 and 33 fit (each displacing the last),
        // and 34 (2156 bytes) misses again — which must not displace 33 (2089).
        let convex = |q: u8| 1000.0 + f64::from(q).powi(2);
        let (tried, kept) = run(Goal::Size(2100), 75, 6, convex);
        assert_eq!(tried, [75, 37, 18, 32, 33, 34]);
        assert_eq!(kept, 33);
        assert_eq!(run(Goal::Size(2100), 75, 2, convex).1, 37);
    }

    #[test]
    fn errors_propagate_from_the_first_failing_encode() {
        let mut calls = 0;
        let got = search(Goal::Size(1), 50, 3, |_| {
            calls += 1;
            Err(gamut_core::Error::invalid_input("test", "boom"))
        });
        assert!(got.is_err());
        assert_eq!(calls, 1);
    }

    #[test]
    fn psnr_is_libwebps_over_all_three_planes() {
        let a = [&[10u8, 20, 30, 40][..], &[100][..], &[200][..]];
        assert_eq!(psnr(a, a), 99.0, "an exact match is libwebp's 99 dB");
        // One sample off by 6 over six samples: MSE 6, PSNR 10·log10(65025 / 6).
        let b = [&[10u8, 20, 30, 40][..], &[100][..], &[194][..]];
        let expected = 10.0 * (65025.0f64 / 6.0).log10();
        assert!((psnr(a, b) - expected).abs() < 1e-12);
        assert_eq!(psnr(a, b), psnr(b, a), "the error is symmetric");
    }
}

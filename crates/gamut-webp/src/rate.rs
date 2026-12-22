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

    /// How strongly the search prefers a pass among those on the same side of the target, higher
    /// first: on the goal's side the largest file that fits a budget or the smallest file (by
    /// `len`) that reaches a PSNR; on the other side the smallest file over the budget or the
    /// highest PSNR short of the target. A size goal's measured `value` is the file's length.
    fn preference(self, on_goal_side: bool, value: f64, len: usize) -> f64 {
        match self {
            Self::Size(_) => {
                if on_goal_side {
                    value
                } else {
                    -value
                }
            }
            // A file length is far below 2^53, so the conversion is exact.
            Self::Psnr(_) => {
                if on_goal_side {
                    -(len as f64)
                } else {
                    value
                }
            }
        }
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
/// The guess is the secant through two measurements: the bracket's ends once both are measured
/// (interpolating), or, while one end is still a virtual one outside `0..=100`, the measured end
/// and `previous`, the measurement before it on the same side (extrapolating). With only one
/// measurement, or two of equal value, the bracket is halved. Either way the result is clamped
/// strictly inside, so every pass shrinks the bracket.
fn next_quality(goal: Goal, lo: Edge, hi: Edge, previous: Option<Edge>) -> Option<u8> {
    let span = hi.quality - lo.quality;
    if span < 2 {
        return None;
    }
    let pair = match (lo.value, hi.value) {
        (Some(_), Some(_)) => Some((lo, hi)),
        (Some(_), None) => previous.map(|p| (p, lo)),
        _ => previous.map(|p| (p, hi)),
    };
    let guess = pair
        .and_then(|(a, b)| secant(goal.target(), a, b))
        .unwrap_or(f64::from(lo.quality) + f64::from(span) / 2.0);
    // `as` saturates a guess far outside the bracket, which the clamp then pulls inside it.
    let quality = (guess.round() as i16).clamp(lo.quality + 1, hi.quality - 1);
    // Strictly inside `-1..=101`, so in `0..=100`.
    u8::try_from(quality).ok()
}

/// The quality at which the line through measurements `a` and `b` reaches `target`, or `None`
/// when the line is flat (or either is unmeasured) and so reaches it nowhere or everywhere.
fn secant(target: f64, a: Edge, b: Edge) -> Option<f64> {
    let (va, vb) = (a.value?, b.value?);
    let guess = f64::from(a.quality) + (target - va) * f64::from(b.quality - a.quality) / (vb - va);
    guess.is_finite().then_some(guess)
}

/// Runs the search: at most `max(passes, 1)` calls of `encode`, the first at `start` (clamped to
/// `100`), and returns the file the goal keeps.
///
/// `encode` codes one quality and returns the finished file with its measured value — its length
/// for [`Goal::Size`], its PSNR for [`Goal::Psnr`]. Each result lands on one side of the target and
/// becomes that side's bracket end. The file kept is chosen by measurement, not by order: of the
/// passes on the goal's side, the largest file that fits a budget or the smallest that reaches a
/// PSNR; while no pass has landed there, the closest the search reached — the smallest file over
/// the budget, or the highest PSNR short of the target. Ties keep the earlier pass. On a monotone
/// curve that is the bracket's end on that side; on a non-monotone one an earlier pass can beat it.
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
    // The kept pass's side and preference, compared side first: any pass on the goal's side beats
    // every pass off it.
    let mut best: Option<(bool, f64)> = None;
    let mut previous = None;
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
        let score = (
            on_goal_side,
            goal.preference(on_goal_side, value, file.len()),
        );
        if best.is_none_or(|best| score > best) {
            kept = file;
            best = Some(score);
        }
        match next_quality(goal, lo, hi, previous) {
            Some(next) => quality = next,
            None => break,
        }
        previous = Some(edge);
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
    /// order and the quality whose "file" it kept (each file is its quality repeated `q + 1` times,
    /// so a higher quality is a longer file).
    fn run(goal: Goal, start: u8, passes: u8, curve: impl Fn(u8) -> f64) -> (Vec<u8>, u8) {
        let mut tried = Vec::new();
        let kept = search(goal, start, passes, |q| {
            tried.push(q);
            Ok((vec![q; usize::from(q) + 1], curve(q)))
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

    /// A flat curve, every quality 5000 bytes: no secant through two of its points reaches a
    /// target, so the search halves its bracket each pass.
    fn flat(_: u8) -> f64 {
        5000.0
    }

    #[test]
    fn a_flat_curve_halves_the_bracket_and_the_pass_count_bounds_the_walk() {
        // Halving `-1..18` gives 8.5, rounded away from zero to 9; the walk ends when the bracket
        // closes at `-1..0`. Every miss measures the same, so the tie keeps the first, 75.
        const WALK: [u8; 8] = [75, 37, 18, 9, 4, 2, 1, 0];
        assert_eq!(run(Goal::Size(10), 75, 20, flat), (WALK.to_vec(), 75));
        for passes in 1..=8 {
            let (tried, kept) = run(Goal::Size(10), 75, passes, flat);
            let n = usize::from(passes);
            assert_eq!((tried, kept), (WALK[..n].to_vec(), 75));
        }
    }

    #[test]
    fn extrapolates_from_two_measurements_on_one_side() {
        // 75 and 37 both miss 1100; the line through them reaches it at 10, which fits exactly;
        // `10..37` then interpolates to 10 again, clamped inside to 11, which misses.
        assert_eq!(
            run(Goal::Size(1100), 75, 10, size),
            (vec![75, 37, 10, 11], 10)
        );
        // From below: 20 and 61 both fit 1900; the line through them reaches it at 90.
        assert_eq!(
            run(Goal::Size(1900), 20, 10, size),
            (vec![20, 61, 90, 91], 90)
        );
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
        // The line through 75 and 37 reaches 10 bytes far below quality 0, clamped to 0; the
        // bracket then closes at `-1..0`.
        assert_eq!(run(Goal::Size(10), 75, 20, size), (vec![75, 37, 0], 0));
    }

    #[test]
    fn a_size_search_that_always_fits_keeps_the_largest_file() {
        assert_eq!(
            run(Goal::Size(u32::MAX), 75, 20, size),
            (vec![75, 88, 100], 100)
        );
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
        // A convex curve, 1000 + q² bytes, against 2100: 75, 37 and 35 miss (each later, smaller
        // miss displacing the earlier while nothing fits), 33 (2089 bytes) fits, and 34 (2156)
        // misses again — which must not displace 33.
        let convex = |q: u8| 1000.0 + f64::from(q).powi(2);
        let (tried, kept) = run(Goal::Size(2100), 75, 6, convex);
        assert_eq!(tried, [75, 37, 35, 33, 34]);
        assert_eq!(kept, 33);
        assert_eq!(run(Goal::Size(2100), 75, 2, convex).1, 37);
    }

    #[test]
    fn a_size_search_keeps_the_largest_fit_even_when_an_earlier_pass_found_it() {
        // The linear curve with a dip at 50 (1100 bytes): 75 misses 1500, 37 (1370) fits, and the
        // secant through them lands on 50, which fits too but smaller — the latest fit, not the
        // largest, so 37 stays kept.
        let dipped = |q: u8| if q == 50 { 1100.0 } else { size(q) };
        let (tried, kept) = run(Goal::Size(1500), 75, 3, dipped);
        assert_eq!(tried, [75, 37, 50]);
        assert_eq!(kept, 37);
    }

    #[test]
    fn a_psnr_search_keeps_the_smallest_reaching_file_even_when_an_earlier_pass_found_it() {
        // PSNR 20 + q/5 against 30 dB: 75 reaches it, 37 falls short, and 50 reaches it again —
        // but codes a 200-byte file, larger than 75's 76 bytes, so 75's stays kept.
        let mut tried = Vec::new();
        let kept = search(Goal::Psnr(30.0), 75, 3, |q| {
            tried.push(q);
            let len = if q == 50 { 200 } else { usize::from(q) + 1 };
            Ok((vec![q; len], 20.0 + f64::from(q) / 5.0))
        })
        .expect("the synthetic encode never fails");
        assert_eq!(tried, [75, 37, 50]);
        assert_eq!(kept, vec![75; 76]);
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

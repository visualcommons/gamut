//! `ALPH` level reduction (RFC 9649 §2.7.1, pre-processing `P = 1`): libwebp's alpha-quality
//! level mapping and its `QuantizeLevels` k-means, ported so a plane quantizes to the bytes it does
//! in libwebp. [`write_alph`](super::write_alph) runs it before filtering below alpha quality
//! `100`.

/// The number of alpha levels libwebp keeps at `quality` (`alpha_enc.c`, `EncodeAlphaInternal`), or
/// `None` at `100` and above, where the plane is not quantized at all.
///
/// libwebp spreads `0..=70` over `2..=16` levels (`2 + quality / 5`) — 16 levels already give a low
/// error, so it calls that "moderate" — and `71..=99` over `24..=248` (`16 + (quality − 70) · 8`).
/// The two pieces meet at `70`, where both give 16, so the split is written as a sum over
/// `min`/`saturating_sub` rather than as a comparison whose `<=`/`<` twins would be equivalent.
pub(super) fn alpha_levels(quality: u8) -> Option<usize> {
    (quality < 100)
        .then(|| 2 + usize::from(quality.min(70)) / 5 + usize::from(quality.saturating_sub(70)) * 8)
}

/// Reduces `plane` to at most `num_levels` distinct values (`2..=256`), keeping its minimum and
/// maximum: a port of libwebp's `QuantizeLevels` (`src/utils/quant_levels_utils.c`), so the same
/// plane at the same level count quantizes to the same bytes it does in libwebp.
///
/// It is a one-dimensional k-means over the value histogram: centroids start evenly spread between
/// the minimum and maximum, each value joins the nearest, the inner centroids move to their
/// members' mean, and this repeats up to six times or until the squared error stops improving by
/// more than `1e-4` per pixel. The two outer centroids stay pinned at the extremes, so a fully
/// transparent or fully opaque pixel keeps its value. A plane that already has no more than
/// `num_levels` values is left untouched.
///
/// Two guards of the C original are dropped because they cannot change the result: the per-value
/// `freq[s] > 0` test before accumulating (adding a zero count and a zero sum is exact), and the
/// `num_levels > 2` test before moving the inner centroids (the inner range is then empty).
pub(crate) fn quantize_levels(plane: &mut [u8], num_levels: usize) {
    /// libwebp's `MAX_ITER`.
    const MAX_ITER: usize = 6;

    let mut freq = [0u32; 256];
    for &v in plane.iter() {
        freq[usize::from(v)] += 1;
    }
    let present: Vec<usize> = (0..256).filter(|&s| freq[s] > 0).collect();
    let (Some(&min_s), Some(&max_s)) = (present.first(), present.last()) else {
        return;
    };
    if present.len() <= num_levels {
        return;
    }

    let mut inv_q_level = [0f64; 256];
    for (i, centroid) in inv_q_level.iter_mut().enumerate().take(num_levels) {
        *centroid = min_s as f64 + (max_s - min_s) as f64 * i as f64 / (num_levels - 1) as f64;
    }
    let mut q_level = [0usize; 256];
    let mut last_err = 1e38;
    for _ in 0..MAX_ITER {
        let mut q_sum = [0f64; 256];
        let mut q_count = [0f64; 256];
        // Twice the midpoint between each pair of neighbouring centroids, summed exactly as the C
        // original sums them inside its scan.
        let bounds: Vec<f64> = inv_q_level[..num_levels]
            .windows(2)
            .map(|pair| pair[0] + pair[1])
            .collect();
        let mut slot = 0;
        for s in min_s..=max_s {
            // Move up past every boundary `s` lies above. The C original's `while (…) ++slot;`
            // becomes a count over the remaining boundaries, so the scan is bounded by the slice
            // it walks: a mutated step cannot spin it forever.
            slot += bounds[slot..]
                .iter()
                .take_while(|&&bound| (2 * s) as f64 > bound)
                .count();
            q_sum[slot] += (s * freq[s] as usize) as f64;
            q_count[slot] += f64::from(freq[s]);
            q_level[s] = slot;
        }
        for slot in 1..num_levels - 1 {
            if q_count[slot] > 0.0 {
                inv_q_level[slot] = q_sum[slot] / q_count[slot];
            }
        }
        let err = squared_error(&freq, &inv_q_level, &q_level, min_s, max_s);
        if converged(last_err, err, plane.len()) {
            break;
        }
        last_err = err;
    }

    let mut map = [0u8; 256];
    for s in min_s..=max_s {
        // `inv_q_level` stays within `min_s..=max_s`, so `+ 0.5` then truncation is C's rounding.
        map[s] = (inv_q_level[q_level[s]] + 0.5) as u8;
    }
    for v in plane.iter_mut() {
        *v = map[usize::from(*v)];
    }
}

/// The squared error of one `quantize_levels` pass, summed as libwebp's `QuantizeLevels` sums it:
/// `Σ freq[s] · (s − centroids[q_level[s]])²` over the values `min_s..=max_s`.
fn squared_error(
    freq: &[u32; 256],
    centroids: &[f64; 256],
    q_level: &[usize; 256],
    min_s: usize,
    max_s: usize,
) -> f64 {
    let mut err = 0.0;
    for s in min_s..=max_s {
        let error = s as f64 - centroids[q_level[s]];
        err += f64::from(freq[s]) * error * error;
    }
    err
}

/// libwebp's `QuantizeLevels` stopping rule, `if (last_err - err < ERROR_THRESHOLD * N) break;`:
/// the k-means stops once a pass improves the squared error over `pixels` values by less than
/// `1e-4` per pixel.
fn converged(last_err: f64, err: f64, pixels: usize) -> bool {
    /// libwebp's `ERROR_THRESHOLD`, per pixel.
    const ERROR_THRESHOLD: f64 = 1e-4;
    last_err - err < ERROR_THRESHOLD * pixels as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alpha::tests::{grainy_alpha, pseudo_random_bytes, soft_alpha};

    /// libwebp's level count at each boundary of its two-piece mapping (`alpha_enc.c`), and none at
    /// or above `100`.
    #[test]
    fn alpha_levels_follow_libwebps_mapping() {
        for (quality, levels) in [
            (0u8, Some(2usize)),
            (4, Some(2)),
            (5, Some(3)),
            (69, Some(15)),
            (70, Some(16)),
            (71, Some(24)),
            (99, Some(248)),
            (100, None),
            (u8::MAX, None),
        ] {
            assert_eq!(alpha_levels(quality), levels, "quality {quality}");
        }
    }

    /// A plane with no more values than the level budget is returned as is, whatever its values —
    /// including at exactly the budget, where running the k-means anyway would fold `1` into the
    /// `0` centroid (the evenly spread starting centroids are `0`, `127.5` and `255`).
    #[test]
    fn quantize_levels_leaves_a_plane_within_budget_untouched() {
        let mut plane = vec![0u8, 1, 255, 1, 0];
        quantize_levels(&mut plane, 3);
        assert_eq!(plane, [0, 1, 255, 1, 0]);
        let mut empty: Vec<u8> = Vec::new();
        quantize_levels(&mut empty, 2);
        assert!(empty.is_empty());
    }

    /// A value exactly on the boundary between two centroids stays with the lower one, as the C
    /// original's strict `2 * s > c[k] + c[k + 1]` decides: over `0..=4` at three levels the
    /// starting centroids `0`, `2`, `4` put `1` and `3` on boundaries, so they join `0` and `2`
    /// and the middle centroid settles at `2.5`, which rounds to `3`.
    #[test]
    fn quantize_levels_keeps_a_tie_with_the_lower_centroid() {
        let mut plane = vec![0u8, 1, 2, 3, 4];
        quantize_levels(&mut plane, 3);
        assert_eq!(plane, [0, 0, 3, 3, 4]);
    }

    /// An inner centroid no value is nearest to keeps its position rather than becoming `0 / 0`:
    /// with three levels over `{0, 1, 2, 255}` the middle one (127.5) attracts nothing, and a NaN
    /// there would stop every value from reaching the top centroid.
    #[test]
    fn quantize_levels_keeps_an_empty_centroid() {
        let mut plane = vec![0u8, 1, 2, 255];
        quantize_levels(&mut plane, 3);
        assert_eq!(plane, [0, 0, 0, 255]);
    }

    /// The pass error weights each value's squared distance from its centroid by its count:
    /// `3 · (1 − 0)² + 1 · (4 − 2)² = 7`. The `4` term has a distance other than `1`, so it tells
    /// `freq · e · e` from `freq / e · e` and `freq · e / e`; the absent `2` and `3` add nothing.
    #[test]
    fn squared_error_weights_each_value_by_its_count() {
        let mut freq = [0u32; 256];
        freq[1] = 3;
        freq[4] = 1;
        let mut centroids = [0f64; 256];
        centroids[1] = 2.0;
        let mut q_level = [0usize; 256];
        q_level[4] = 1;
        assert_eq!(squared_error(&freq, &centroids, &q_level, 1, 4), 7.0);
    }

    /// The k-means stops on an improvement strictly below `1e-4` per pixel: no improvement and
    /// half the threshold stop it, an improvement of exactly the threshold does not.
    #[test]
    fn converged_stops_strictly_below_the_per_pixel_threshold() {
        let pixels = 10_000;
        let threshold = 1e-4 * pixels as f64;
        assert!(converged(5.0, 5.0, pixels), "no improvement");
        assert!(
            converged(threshold, threshold / 2.0, pixels),
            "half the threshold"
        );
        assert!(!converged(threshold, 0.0, pixels), "exactly the threshold");
    }

    /// Differential against libwebp's `QuantizeLevels`: libwebp level-reduces the alpha plane at
    /// `alpha_quality < 100` and then codes it losslessly, so the alpha it decodes from its own
    /// file is its quantized plane, which [`quantize_levels`] must reproduce byte for byte. The
    /// qualities straddle both pieces of the level mapping and the fixtures both a smooth ramp and
    /// noise, which keeps the k-means iterating for its full budget.
    #[test]
    fn quantize_levels_matches_libwebp() {
        use libwebp_oracle::{libwebp_decode_rgba, libwebp_encode_lossy_rgba_alpha_quality};
        let (w, h) = (40usize, 32usize);
        for (label, w, h, plane) in [
            ("soft", w, h, soft_alpha(w, h)),
            ("noise", w, h, pseudo_random_bytes(0x1206, w * h)),
            ("grainy", 160, 120, grainy_alpha(160, 120)),
        ] {
            let rgba: Vec<u8> = plane.iter().flat_map(|&a| [90, 140, 200, a]).collect();
            for quality in [0u8, 3, 22, 37, 69, 70, 71, 85, 99] {
                let webp = libwebp_encode_lossy_rgba_alpha_quality(
                    &rgba,
                    w as u32,
                    h as u32,
                    75.0,
                    i32::from(quality),
                );
                let libwebp: Vec<u8> = libwebp_decode_rgba(&webp)
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| p[3])
                    .collect();
                let mut ours = plane.clone();
                quantize_levels(&mut ours, alpha_levels(quality).unwrap());
                assert_eq!(ours, libwebp, "{label} at alpha quality {quality}");
            }
        }
    }
}

//! Macroblock analysis and spatial noise shaping (SNS): libwebp 1.5.0's segment assignment
//! (`src/enc/analysis_enc.c`) and per-segment quantizers (`VP8SetSegmentParams`,
//! `src/enc/quant_enc.c`), ported so the same planes and quality land on the same quantizer per
//! macroblock.
//!
//! Each macroblock gets a *susceptibility* `alpha`: how far the DCT spectrum of its best
//! source-predicted residual reaches, relative to its peak. A flat block's energy sits in the
//! lowest bins (low alpha, "easy"); a textured one spreads it (high alpha). A six-round k-means
//! over the frame's alpha histogram clusters the macroblocks into four segments, and SNS then
//! moves each segment's quantizer away from the quality's base along `c^(1 − amp·alpha)`:
//! textured segments, where quantization noise is masked, are quantized harder, flat ones
//! more gently. The chroma AC and DC quantizers shift by frame-wide deltas derived the same way.
//!
//! The analysis predicts from the **source** (libwebp's "pretend we have perfect lossless
//! reconstruction"), so it depends on nothing the encoder decides later, and it reads the
//! edge-replicated padded planes, which equal libwebp's per-macroblock import.

use super::quant;
use super::transform::fdct4x4;

/// The largest susceptibility (`MAX_ALPHA` in `analysis_enc.c`).
const MAX_ALPHA: i32 = 255;
/// Histogram bins a coefficient magnitude is clipped into (`MAX_COEFF_THRESH`).
const MAX_COEFF_THRESH: usize = 31;
/// k-means rounds (`MAX_ITERS_K_MEANS`).
const MAX_ITERS_K_MEANS: usize = 6;
/// Segments the bitstream can carry (`NUM_MB_SEGMENTS`), and the most a plan uses.
const NUM_SEGMENTS: usize = 4;

/// Scales SNS strength into a quantizer exponent (`SNS_TO_DQ`).
const SNS_TO_DQ: f64 = 0.9;
/// Neutral chroma susceptibility (`MID_ALPHA` in `quant_enc.c`).
const MID_UV_ALPHA: i32 = 64;
/// Lowest useful chroma susceptibility (`MIN_ALPHA`).
const MIN_UV_ALPHA: i32 = 30;
/// Highest useful chroma susceptibility (`MAX_ALPHA` in `quant_enc.c`).
const MAX_UV_ALPHA: i32 = 100;
/// Largest chroma AC quantizer delta SNS applies (`MAX_DQ_UV`).
const MAX_DQ_UV: i32 = 6;
/// Smallest chroma AC quantizer delta SNS applies (`MIN_DQ_UV`).
const MIN_DQ_UV: i32 = -4;

/// The quantizer plan SNS settles on: which segment each macroblock is in, each segment's base
/// quantizer index and loop-filter level, and the frame's chroma deltas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SegmentPlan {
    /// The segment of each macroblock, in raster order.
    pub map: Vec<usize>,
    /// Each segment's quantizer index; entries past `count` repeat a used one (the segment header
    /// codes all four).
    pub quant: [u8; NUM_SEGMENTS],
    /// Each segment's loop-filter level ([`quant::filter_level`]); entries past `count` repeat a
    /// used one.
    pub filter: [u8; NUM_SEGMENTS],
    /// Distinct segments after segments equal in both quantizer and filter level are merged; `1`
    /// means segmentation is off.
    pub count: usize,
    /// Chroma DC quantizer delta (`dq_uv_dc`).
    pub uv_dc_delta: i8,
    /// Chroma AC quantizer delta (`dq_uv_ac`).
    pub uv_ac_delta: i8,
}

/// libwebp's `QualityToCompression` (`src/enc/quant_enc.c`): the compressibility `c_base` a
/// `0..=100` quality (saturating) asks for. With `c = quality / 100`, the piecewise-linear
/// `linear_c = c < 0.75 ? c·2/3 : 2c − 1` is raised to `1/3` (file size scales roughly as the cube
/// of the quantizer).
///
/// The two lines meet at `c = 0.75` (both `0.5`), and below it `c·2/3` is the larger of the two, so
/// `linear_c` is written as their `max` rather than as libwebp's branch: the branch's `<` and `<=`
/// are indistinguishable on every input, and `max` leaves no such twin.
fn quality_to_compression(quality: u8) -> f64 {
    let c = f64::from(quality.min(100)) / 100.0;
    let linear_c = (c * (2.0 / 3.0)).max(2.0 * c - 1.0);
    linear_c.powf(1.0 / 3.0)
}

/// The quantizer index (`0..=127`) SNS gives a segment of susceptibility `alpha` at compressibility
/// `c_base` and modulation `amp`: `⌊127·(1 − c_base^(1 − amp·alpha))⌋`. At `amp = 0` it is the
/// quality's unmodulated base quantizer — libwebp's at `sns_strength = 0`, which the encoder's
/// oracle test checks at every quality. Over `0..=100` that floor's fractional distance from an
/// integer is at least `0.0119`, so a last-ulp difference in a platform's `powf` cannot move it.
fn segment_quant(c_base: f64, amp: f64, alpha: i32) -> u8 {
    let c = c_base.powf(1.0 - amp * f64::from(alpha));
    // `c` lies in `0.0..=1.0` (a base in that range to a positive power), so the product is in
    // `0.0..=127.0` and the truncating cast is libwebp's `(int)` floor and its clip both.
    (127.0 * (1.0 - c)) as u8
}

/// The padded source planes the analysis reads, with their strides, and the macroblock grid.
pub(super) struct Source<'a> {
    /// The luma plane, padded to whole macroblocks.
    pub y: &'a [u8],
    /// The Cb plane, padded to whole macroblocks.
    pub u: &'a [u8],
    /// The Cr plane, padded to whole macroblocks.
    pub v: &'a [u8],
    /// Samples per luma row.
    pub y_stride: usize,
    /// Samples per chroma row.
    pub c_stride: usize,
    /// Macroblock columns.
    pub mb_cols: usize,
    /// Macroblock rows.
    pub mb_rows: usize,
}

/// The two predictors the analysis tries, in libwebp's order (`VP8I16ModeOffsets[0..2]`).
#[derive(Clone, Copy)]
enum Mode {
    Dc,
    TrueMotion,
}

/// One `size`-square source-edge prediction (`DCMode` / `TrueMotion` in `src/dsp/enc.c`, with
/// libwebp's encoder-side fallbacks for a missing edge rather than the decoder's 127/129 borders).
fn predict(
    mode: Mode,
    left: Option<&[u8]>,
    top: Option<&[u8]>,
    corner: u8,
    size: usize,
) -> Vec<u8> {
    let fill = |v: u8| vec![v; size * size];
    match mode {
        Mode::Dc => {
            let sum = |edge: &[u8]| edge.iter().map(|&p| u32::from(p)).sum::<u32>();
            let shift = size.trailing_zeros() + 1;
            let dc = match (top, left) {
                (Some(t), Some(l)) => (sum(t) + sum(l) + size as u32) >> shift,
                (Some(e), None) | (None, Some(e)) => (2 * sum(e) + size as u32) >> shift,
                (None, None) => 0x80,
            };
            fill(dc as u8)
        }
        Mode::TrueMotion => match (left, top) {
            (Some(l), Some(t)) => (0..size * size)
                .map(|i| {
                    let v = i32::from(t[i % size]) + i32::from(l[i / size]) - i32::from(corner);
                    v.clamp(0, 255) as u8
                })
                .collect(),
            (Some(l), None) => (0..size * size).map(|i| l[i / size]).collect(),
            (None, Some(t)) => (0..size * size).map(|i| t[i % size]).collect(),
            (None, None) => fill(129),
        },
    }
}

/// Adds the coefficient-magnitude bins of every 4×4 block of the `size`-square block at `(x, y)`
/// of `plane` against `pred` into `bins` (`CollectHistogram`).
fn collect(
    bins: &mut [u32; MAX_COEFF_THRESH + 1],
    plane: &[u8],
    stride: usize,
    x: usize,
    y: usize,
    pred: &[u8],
    size: usize,
) {
    for by in (0..size).step_by(4) {
        for bx in (0..size).step_by(4) {
            let residue: [i16; 16] = core::array::from_fn(|k| {
                let (r, c) = (by + k / 4, bx + k % 4);
                i16::from(plane[(y + r) * stride + x + c]) - i16::from(pred[r * size + c])
            });
            for coeff in fdct4x4(&residue) {
                let bin = usize::from(coeff.unsigned_abs() >> 3).min(MAX_COEFF_THRESH);
                bins[bin] += 1;
            }
        }
    }
}

/// `GetAlpha` over the histogram `VP8SetHistogramData` reduces `bins` to: the last occupied bin
/// scaled by the tallest one.
///
/// libwebp returns `0` unless the tallest bin holds more than one coefficient. That guard is
/// omitted because no histogram here can trip it: the fewest coefficients one holds is chroma's
/// 128 (eight 4×4 blocks), and 128 values in 32 bins put at least 4 in one.
fn alpha(bins: &[u32; MAX_COEFF_THRESH + 1]) -> i32 {
    let max_value = bins.iter().copied().max().unwrap_or(1) as i32;
    let last_non_zero = bins.iter().rposition(|&n| n > 0).unwrap_or(1) as i32;
    2 * MAX_ALPHA * last_non_zero / max_value
}

/// The top, left and corner source edges of the `size`-square block at `(x, y)`, or `None` on the
/// frame's top row / left column.
fn edges(
    plane: &[u8],
    stride: usize,
    x: usize,
    y: usize,
    size: usize,
) -> (Option<Vec<u8>>, Option<Vec<u8>>, u8) {
    let top = (y > 0).then(|| plane[(y - 1) * stride + x..(y - 1) * stride + x + size].to_vec());
    let left = (x > 0).then(|| (0..size).map(|r| plane[(y + r) * stride + x - 1]).collect());
    let corner = if x > 0 && y > 0 {
        plane[(y - 1) * stride + x - 1]
    } else {
        0
    };
    (top, left, corner)
}

/// The best (highest) alpha of the two predictors over the `size`-square blocks at `(x, y)` of
/// each plane in `planes` (one plane for luma, U and V together for chroma).
fn best_alpha(planes: &[&[u8]], stride: usize, x: usize, y: usize, size: usize) -> i32 {
    let edges: Vec<_> = planes
        .iter()
        .map(|p| edges(p, stride, x, y, size))
        .collect();
    let mut best = -1;
    for mode in [Mode::Dc, Mode::TrueMotion] {
        let mut bins = [0u32; MAX_COEFF_THRESH + 1];
        for (plane, (top, left, corner)) in planes.iter().zip(&edges) {
            let pred = predict(mode, left.as_deref(), top.as_deref(), *corner, size);
            collect(&mut bins, plane, stride, x, y, &pred, size);
        }
        best = best.max(alpha(&bins));
    }
    best
}

/// `AssignSegments`: clusters the alpha histogram into `segments` (`1..=`[`NUM_SEGMENTS`]) by
/// k-means, returning each alpha's cluster, the cluster centres (only the first `segments` mean
/// anything), and their weighted mean.
fn k_means(
    histogram: &[u32; MAX_ALPHA as usize + 1],
    segments: usize,
) -> ([usize; MAX_ALPHA as usize + 1], [i32; NUM_SEGMENTS], i32) {
    let nb = segments as i32;
    // A frame has at least one macroblock, so some bin is occupied and the default is never used.
    let min_a = histogram.iter().position(|&n| n > 0).unwrap_or(0) as i32;
    let max_a = (min_a..=MAX_ALPHA)
        .rev()
        .find(|&a| histogram[a as usize] > 0)
        .unwrap_or(min_a);
    let range_a = max_a - min_a;
    let mut centers: [i32; NUM_SEGMENTS] =
        core::array::from_fn(|k| min_a + (2 * k as i32 + 1) * range_a / (2 * nb));
    let mut map = [0usize; MAX_ALPHA as usize + 1];
    let mut weighted_average = 0;
    for _ in 0..MAX_ITERS_K_MEANS {
        let mut accum = [0i64; NUM_SEGMENTS];
        let mut dist_accum = [0i64; NUM_SEGMENTS];
        let mut n = 0;
        for a in min_a..=max_a {
            // libwebp skips an alpha no macroblock has. Visiting it changes nothing: it weighs 0,
            // its map entry is never read, and the centres ascend, so any step it takes the next
            // occupied alpha would take too.
            let count = i64::from(histogram[a as usize]);
            for next in n + 1..segments {
                if (a - centers[next]).abs() >= (a - centers[n]).abs() {
                    break;
                }
                n = next;
            }
            map[a as usize] = n;
            dist_accum[n] += i64::from(a) * count;
            accum[n] += count;
        }
        let mut displaced = 0;
        let (mut weighted, mut total_weight) = (0i64, 0i64);
        for n in 0..NUM_SEGMENTS {
            if accum[n] > 0 {
                let new_center = ((dist_accum[n] + accum[n] / 2) / accum[n]) as i32;
                displaced += (centers[n] - new_center).abs();
                centers[n] = new_center;
                weighted += i64::from(new_center) * accum[n];
                total_weight += accum[n];
            }
        }
        weighted_average = ((weighted + total_weight / 2) / total_weight) as i32;
        if displaced < 5 {
            break;
        }
    }
    (map, centers, weighted_average)
}

/// `SetSegmentAlphas`: each centre's susceptibility `alpha`, its distance from `mid` scaled to the
/// centres' spread and clipped to `-127..=127`, and its complexity `beta`, its distance from the
/// lowest centre on the same scale (`0..=255`), which [`quant::filter_level`] divides by. Slots
/// past the centres given hold `0`, as libwebp's cleared `dqm_` does.
fn segment_alphas(centers: &[i32], mid: i32) -> ([i32; NUM_SEGMENTS], [u8; NUM_SEGMENTS]) {
    let min = centers.iter().copied().min().unwrap_or(0);
    let mut max = centers.iter().copied().max().unwrap_or(0);
    if max == min {
        max = min + 1;
    }
    let mut alphas = [0; NUM_SEGMENTS];
    let mut betas = [0; NUM_SEGMENTS];
    for ((&c, alpha), beta) in centers.iter().zip(&mut alphas).zip(&mut betas) {
        *alpha = (255 * (c - mid) / (max - min)).clamp(-127, 127);
        // `c ≥ min` and `c − min ≤ max − min`, so this lies in `0..=255` without libwebp's clip.
        *beta = (255 * (c - min) / (max - min)) as u8;
    }
    (alphas, betas)
}

/// libwebp's `SimplifySegments` over the first `segments` slots: segments equal in both quantizer
/// and filter level merge into the first of them, the survivors move to the front in order, and
/// the slots they vacate repeat the last survivor, since the segment header codes all four
/// whatever the count. Slots past `segments` are left as given. Returns the
/// compacted `(quantizer, filter level)` pairs, each original segment's new index, and the count.
fn simplify_segments(
    mut params: [(u8, u8); NUM_SEGMENTS],
    segments: usize,
) -> ([(u8, u8); NUM_SEGMENTS], [usize; NUM_SEGMENTS], usize) {
    let mut remap = [0usize; NUM_SEGMENTS];
    let mut count = 1;
    for s in 1..segments {
        match (0..count).find(|&t| params[t] == params[s]) {
            Some(t) => remap[s] = t,
            None => {
                params[count] = params[s];
                remap[s] = count;
                count += 1;
            }
        }
    }
    for s in count..segments {
        params[s] = params[count - 1];
    }
    (params, remap, count)
}

/// Runs the analysis and SNS over `src` for a frame coded at `quality` with SNS `strength`
/// (`0..=100`; `0` leaves every segment at the base quantizer) and loop-filter
/// `filter_strength` (`0..=100`, [`quant::filter_level`]). Segments merge where both their
/// quantizer and their filter level agree, so at SNS `0` they still differ by filter level unless
/// `filter_strength` is `0` too, as in libwebp. `segments` (`1..=4`, saturating) is the most
/// segments the macroblocks are clustered into (libwebp's `WebPConfig::segments`). `fast` is
/// libwebp's `method <= 1` path, which skips the luma predictors and scores luma as perfectly
/// predictable.
pub(super) fn plan_segments(
    src: &Source<'_>,
    quality: u8,
    strength: u8,
    filter_strength: u8,
    segments: u8,
    fast: bool,
) -> SegmentPlan {
    // libwebp's `WebPValidateConfig` refuses a strength above 100; gamut saturates instead, as
    // it does `quality`.
    let strength = strength.min(100);
    let segments = usize::from(segments).clamp(1, NUM_SEGMENTS);
    let total = src.mb_cols * src.mb_rows;
    let mut histogram = [0u32; MAX_ALPHA as usize + 1];
    let mut mb_alpha = Vec::with_capacity(total);
    let mut uv_alpha_sum = 0i64;
    for mb_y in 0..src.mb_rows {
        for mb_x in 0..src.mb_cols {
            let luma = if fast {
                0
            } else {
                best_alpha(&[src.y], src.y_stride, mb_x * 16, mb_y * 16, 16)
            };
            let uv = best_alpha(&[src.u, src.v], src.c_stride, mb_x * 8, mb_y * 8, 8);
            let mixed = (3 * luma + uv + 2) >> 2;
            let a = (MAX_ALPHA - mixed).clamp(0, MAX_ALPHA) as usize;
            histogram[a] += 1;
            mb_alpha.push(a);
            uv_alpha_sum += i64::from(uv);
        }
    }
    let (alpha_map, centers, mid) = k_means(&histogram, segments);
    let (alphas, betas) = segment_alphas(&centers[..segments], mid);

    let amp = SNS_TO_DQ * f64::from(strength) / 100.0 / 128.0;
    let c_base = quality_to_compression(quality);
    // Each segment's (quantizer, loop-filter level): `VP8SetSegmentParams`, then
    // `SetupFilterStrength`. A slot past `segments` takes segment 0's quantizer.
    let params: [(u8, u8); NUM_SEGMENTS] = core::array::from_fn(|s| {
        let q = segment_quant(c_base, amp, alphas[if s < segments { s } else { 0 }]);
        (q, quant::filter_level(q, betas[s], filter_strength))
    });
    let (params, remap, count) = simplify_segments(params, segments);

    // libwebp skips the analysis for one segment above method 1 (`ResetAllMBInfo`), which leaves
    // the chroma susceptibility at 0 rather than measured. One cluster is every macroblock at
    // `alpha = beta = 0` whatever the analysis found, so only this value shows the difference.
    let uv_alpha = if segments == 1 && !fast {
        0
    } else {
        (uv_alpha_sum / total as i64) as i32
    };
    let dq_uv_ac =
        (uv_alpha - MID_UV_ALPHA) * (MAX_DQ_UV - MIN_DQ_UV) / (MAX_UV_ALPHA - MIN_UV_ALPHA);
    let dq_uv_ac = (dq_uv_ac * i32::from(strength) / 100).clamp(MIN_DQ_UV, MAX_DQ_UV);
    let dq_uv_dc = (-4 * i32::from(strength) / 100).clamp(-15, 15);

    SegmentPlan {
        map: mb_alpha.iter().map(|&a| remap[alpha_map[a]]).collect(),
        quant: params.map(|(q, _)| q),
        filter: params.map(|(_, f)| f),
        count,
        uv_dc_delta: dq_uv_dc as i8,
        uv_ac_delta: dq_uv_ac as i8,
    }
}

#[cfg(test)]
mod tests {
    use gamut_color::{ChromaDownsampling, ColorRange, Planar8};
    use gamut_core::{Dimensions, ImageRef, Rgb8};
    use libwebp_oracle::fixtures::{pattern_rgba, photo_like_rgba};
    use libwebp_oracle::{LibwebpLossyConfig, libwebp_encode_yuv_mb_quants};

    use super::*;
    use crate::backend::Vp8Planes;
    use crate::vp8::bool_coder::BoolDecoder;
    use crate::vp8::encoder::pad_plane;
    use crate::vp8::header::{self, UNCOMPRESSED_CHUNK_LEN};

    /// `SimplifySegments` replicates the last survivor over the trailing slots, which the header
    /// codes; the slot after the survivors held a merged duplicate of segment 0, not of the last
    /// survivor, so a copy of the wrong slot shows.
    #[test]
    fn simplify_segments_merges_equal_pairs_and_repeats_the_last_survivor() {
        let (a, b) = ((30, 12), (44, 20));
        assert_eq!(
            simplify_segments([a, b, a, a], 4),
            ([a, b, b, b], [0, 1, 0, 0], 2)
        );
        let c = (50, 25);
        assert_eq!(
            simplify_segments([a, b, b, c], 4),
            ([a, b, c, c], [0, 1, 1, 2], 3)
        );
        assert_eq!(simplify_segments([a; 4], 4), ([a; 4], [0; 4], 1));
    }

    /// BT.601 limited-range planes of an RGBA fixture, as the lossy encoder converts them.
    fn planes(rgba: &[u8], w: u32, h: u32) -> Vp8Planes {
        let rgb: Vec<u8> = rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        let img = ImageRef::<Rgb8>::new(&rgb, Dimensions::new(w, h).unwrap()).unwrap();
        Vp8Planes::try_from(Planar8::from_rgb8_bt601(
            img,
            ColorRange::Limited,
            ChromaDownsampling::Box,
        ))
        .unwrap()
    }

    /// [`plan_segments_of`] at libwebp's default of four segments.
    fn plan(yuv: &Vp8Planes, quality: u8, strength: u8, filter: u8, fast: bool) -> SegmentPlan {
        plan_segments_of(yuv, quality, strength, filter, 4, fast)
    }

    /// Runs [`plan_segments`] over `yuv` padded the way the frame coder pads it.
    fn plan_segments_of(
        yuv: &Vp8Planes,
        quality: u8,
        strength: u8,
        filter: u8,
        segments: u8,
        fast: bool,
    ) -> SegmentPlan {
        let (w, h) = (
            yuv.dimensions().width() as usize,
            yuv.dimensions().height() as usize,
        );
        let (mb_cols, mb_rows) = (w.div_ceil(16), h.div_ceil(16));
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let [y, u, v] = yuv.planes();
        let y = pad_plane(y, w, h, mb_cols * 16, mb_rows * 16);
        let u = pad_plane(u, cw, ch, mb_cols * 8, mb_rows * 8);
        let v = pad_plane(v, cw, ch, mb_cols * 8, mb_rows * 8);
        let source = Source {
            y: &y,
            u: &u,
            v: &v,
            y_stride: mb_cols * 16,
            c_stride: mb_cols * 8,
            mb_cols,
            mb_rows,
        };
        plan_segments(&source, quality, strength, filter, segments, fast)
    }

    /// Differential against libwebp: fed the same planes, libwebp codes every macroblock at the
    /// quantizer gamut's analysis and SNS give it, and its frame header carries the same chroma
    /// deltas. Sizes include partial macroblocks (the padded import) and single-row/-column grids
    /// (the missing-edge predictors); efforts 0-1 take the fast analysis; strengths 0, 50 and 100
    /// span off, default and full modulation.
    #[test]
    fn segment_quantizers_match_libwebp_per_macroblock() {
        for (w, h, rgba) in [
            (96u32, 80u32, photo_like_rgba(96, 80, 0x5e9)),
            (73, 41, photo_like_rgba(73, 41, 0x77)),
            (64, 48, pattern_rgba(64, 48)),
            (16, 120, photo_like_rgba(16, 120, 3)),
            (130, 16, photo_like_rgba(130, 16, 4)),
        ] {
            let yuv = planes(&rgba, w, h);
            for method in [0u8, 1, 2, 4, 6] {
                for (quality, strength) in [(75u8, 50u8), (20, 100), (90, 0), (50, 50)] {
                    let label = format!("{w}x{h} method {method} q{quality} sns {strength}");
                    let cfg = LibwebpLossyConfig {
                        quality: f32::from(quality),
                        filter_type: 1,
                        segments: 4,
                        method: i32::from(method),
                        filter_strength: 60,
                        filter_sharpness: 0,
                        sns_strength: i32::from(strength),
                    };
                    let (webp, lib_quant) = libwebp_encode_yuv_mb_quants(yuv.planes(), w, h, &cfg);
                    let plan = plan(&yuv, quality, strength, 60, method <= 1);
                    let ours: Vec<u8> = plan.map.iter().map(|&s| plan.quant[s]).collect();
                    assert_eq!(ours, lib_quant, "per-macroblock quantizers, {label}");

                    let vp8 = &webp[20..];
                    let chunk = header::read_uncompressed_chunk(vp8).unwrap();
                    let end = UNCOMPRESSED_CHUNK_LEN + chunk.first_partition_size as usize;
                    let mut modes = BoolDecoder::new(&vp8[UNCOMPRESSED_CHUNK_LEN..end]);
                    let (head, _) = header::read_frame_header(&chunk, &mut modes);
                    assert_eq!(
                        (head.quant.uv_dc_delta, head.quant.uv_ac_delta),
                        (plan.uv_dc_delta, plan.uv_ac_delta),
                        "chroma deltas, {label}"
                    );
                }
            }
        }
    }

    /// Differential against libwebp's segment header: fed the same planes, libwebp codes the same
    /// segments — merged where quantizer *and* filter level agree — at the same absolute
    /// quantizers and loop-filter levels (`SetupFilterStrength` over each segment's `beta`), and
    /// its frame level is their maximum. Methods 0-2 only: from method 3 libwebp's
    /// `VP8AdjustFilterStrength` can raise a level by an edge statistic its RD mode search gathers,
    /// which gamut's encoder has no equivalent of. Filter strengths span off, low, libwebp's
    /// default and full; sharpness never moves the level (see [`quant::filter_level`]).
    #[test]
    fn segment_filter_levels_match_libwebp() {
        for (w, h, rgba) in [
            (96u32, 80u32, photo_like_rgba(96, 80, 0x5e9)),
            (73, 41, photo_like_rgba(73, 41, 0x77)),
            (64, 48, pattern_rgba(64, 48)),
        ] {
            let yuv = planes(&rgba, w, h);
            for method in [0u8, 1, 2] {
                for (quality, sns) in [(75u8, 50u8), (20, 100), (90, 0), (40, 0)] {
                    for (filter, sharpness) in [(60u8, 0u8), (0, 0), (25, 3), (100, 7)] {
                        let label = format!(
                            "{w}x{h} method {method} q{quality} sns {sns} f{filter} s{sharpness}"
                        );
                        let cfg = LibwebpLossyConfig {
                            quality: f32::from(quality),
                            filter_type: 1,
                            segments: 4,
                            method: i32::from(method),
                            filter_strength: i32::from(filter),
                            filter_sharpness: i32::from(sharpness),
                            sns_strength: i32::from(sns),
                        };
                        let (webp, _) = libwebp_encode_yuv_mb_quants(yuv.planes(), w, h, &cfg);
                        let plan = plan(&yuv, quality, sns, filter, method <= 1);

                        let vp8 = &webp[20..];
                        let chunk = header::read_uncompressed_chunk(vp8).unwrap();
                        let end = UNCOMPRESSED_CHUNK_LEN + chunk.first_partition_size as usize;
                        let mut modes = BoolDecoder::new(&vp8[UNCOMPRESSED_CHUNK_LEN..end]);
                        let (head, _) = header::read_frame_header(&chunk, &mut modes);
                        let seg = head.segmentation;
                        assert_eq!(seg.enabled, plan.count > 1, "segmented, {label}");
                        if seg.enabled {
                            assert!(seg.abs_delta, "libwebp writes absolute values");
                            assert_eq!(seg.quantizer, plan.quant.map(|q| q as i8), "{label}");
                            assert_eq!(
                                seg.filter_strength,
                                plan.filter.map(|f| f as i8),
                                "{label}"
                            );
                        }
                        let max = plan.filter.iter().copied().max().unwrap_or(0);
                        assert_eq!(head.loop_filter.level, max, "frame level, {label}");
                    }
                }
            }
        }
    }

    /// Differential against libwebp's `segments` knob: asked for one to three segments, libwebp
    /// codes every macroblock at gamut's quantizer and its header carries gamut's segment slots
    /// (the unused ones too), frame level and chroma deltas. One segment is where they could part:
    /// above method 1 libwebp skips the analysis, chroma susceptibility included. Filter levels
    /// are compared at methods 0-2 only, for the reason `segment_filter_levels_match_libwebp`
    /// gives.
    #[test]
    fn fewer_segments_match_libwebp() {
        for (w, h, rgba) in [
            (96u32, 80u32, photo_like_rgba(96, 80, 0x5e9)),
            (73, 41, photo_like_rgba(73, 41, 0x77)),
            (64, 48, pattern_rgba(64, 48)),
        ] {
            let yuv = planes(&rgba, w, h);
            let mut most = [0usize; 4];
            for segments in 1u8..=3 {
                for method in [0u8, 1, 2, 4] {
                    for (quality, sns, filter) in [(75u8, 50u8, 60u8), (20, 100, 100), (50, 0, 0)] {
                        let label = format!(
                            "{w}x{h} segments {segments} method {method} q{quality} sns {sns} \
                             f{filter}"
                        );
                        let cfg = LibwebpLossyConfig {
                            quality: f32::from(quality),
                            filter_type: 1,
                            segments: i32::from(segments),
                            method: i32::from(method),
                            filter_strength: i32::from(filter),
                            filter_sharpness: 0,
                            sns_strength: i32::from(sns),
                        };
                        let (webp, lib_quant) =
                            libwebp_encode_yuv_mb_quants(yuv.planes(), w, h, &cfg);
                        let plan =
                            plan_segments_of(&yuv, quality, sns, filter, segments, method <= 1);
                        most[usize::from(segments)] = most[usize::from(segments)].max(plan.count);
                        let ours: Vec<u8> = plan.map.iter().map(|&s| plan.quant[s]).collect();
                        assert_eq!(ours, lib_quant, "per-macroblock quantizers, {label}");

                        let vp8 = &webp[20..];
                        let chunk = header::read_uncompressed_chunk(vp8).unwrap();
                        let end = UNCOMPRESSED_CHUNK_LEN + chunk.first_partition_size as usize;
                        let mut modes = BoolDecoder::new(&vp8[UNCOMPRESSED_CHUNK_LEN..end]);
                        let (head, _) = header::read_frame_header(&chunk, &mut modes);
                        assert_eq!(
                            (head.quant.uv_dc_delta, head.quant.uv_ac_delta),
                            (plan.uv_dc_delta, plan.uv_ac_delta),
                            "chroma deltas, {label}"
                        );
                        let seg = head.segmentation;
                        assert_eq!(seg.enabled, plan.count > 1, "segmented, {label}");
                        if seg.enabled {
                            assert_eq!(seg.quantizer, plan.quant.map(|q| q as i8), "{label}");
                        }
                        if method <= 2 {
                            if seg.enabled {
                                let levels = plan.filter.map(|f| f as i8);
                                assert_eq!(seg.filter_strength, levels, "{label}");
                            }
                            let max = plan.filter.iter().copied().max().unwrap_or(0);
                            assert_eq!(head.loop_filter.level, max, "frame level, {label}");
                        }
                    }
                }
            }
            assert_eq!(most, [0, 1, 2, 3], "each count is reached at {w}x{h}");
        }
    }

    /// Counts outside `1..=4` behave as the nearest end.
    #[test]
    fn segment_count_saturates() {
        let yuv = planes(&photo_like_rgba(96, 80, 0x5e9), 96, 80);
        let at = |segments| plan_segments_of(&yuv, 75, 50, 60, segments, false);
        assert_eq!(at(0), at(1));
        assert_eq!(at(u8::MAX), at(4));
        assert_eq!((at(1).count, at(4).count), (1, 4));
    }

    /// `beta` is each centre's distance from the lowest on the `0..=255` scale `alpha` uses, and a
    /// single distinct centre (no spread) gives every segment `beta = 0`.
    #[test]
    fn segment_betas_span_the_centres() {
        let (alphas, betas) = segment_alphas(&[10, 20, 30, 61], 30);
        assert_eq!(alphas, [-100, -50, 0, 127]);
        assert_eq!(betas, [0, 50, 100, 255]);
        assert_eq!(segment_alphas(&[7; 4], 7).1, [0; 4]);
    }

    /// The unmodulated base quantizer is libwebp's `QualityToCompression` index: the endpoints,
    /// the default 75 (libwebp's 26), and saturation above 100.
    #[test]
    fn unmodulated_quantizer_follows_the_quality_curve() {
        let base = |q| segment_quant(quality_to_compression(q), 0.0, 0);
        assert_eq!(
            [base(0), base(50), base(75), base(100), base(255)],
            [127, 38, 26, 0, 0]
        );
        for q in 1u8..=100 {
            assert!(base(q) <= base(q - 1), "must be non-increasing at q={q}");
        }
    }
}

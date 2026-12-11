//! Autofilter: the encoder's opt-in search for the loop-filter level of each segment that brings
//! the decoded frame closest to its source (libwebp's `autofilter`, libvips' `smart_deblock`).
//!
//! VP8 intra prediction reads the *unfiltered* reconstruction, and the loop filter runs over the
//! finished frame (RFC 6386 §15), so a level changes nothing the encoder decided: the search can
//! loop-filter trial copies of the reconstruction at candidate levels and measure each against the
//! source exactly, with no re-encode.
//!
//! libwebp's `VP8StoreFilterStats` scores candidates by SSIM over each macroblock's interior
//! edges only, accumulated while macroblocks are coded. gamut has the whole frame by then, so it
//! scores the real filtered frame by squared error over every visible luma and chroma sample —
//! the quantity PSNR reports — which is why the result never scores worse than the levels
//! [`super::quant::filter_level`] derives: those levels are the search's starting point, a
//! candidate replaces them only by measuring strictly lower, and the combination is kept only if
//! the whole frame does too.
//!
//! Each candidate filters every segment at once and charges each segment the error of its own
//! macroblocks, so one trial pass scores a level for all four; the passes are a coarse grid of
//! [`COARSE_STEP`] across `0..=63`, then a refinement around each segment's best at halving steps.
//! A filter edge between two segments couples them, which a per-segment charge ignores; the final
//! whole-frame comparison is what keeps that from costing quality.

use super::header::Vp8FrameHeader;
use super::reconstruct::{FrameBuffers, apply_loop_filter};

/// Segments a frame can carry (RFC 6386 §9.3).
const NUM_SEGMENTS: usize = 4;
/// The largest loop-filter level (6 bits, RFC 6386 §9.4).
const MAX_LEVEL: u8 = 63;
/// The coarse grid's step: levels `0, 8, …, 56`.
const COARSE_STEP: usize = 8;
/// The refinement moves around each segment's best so far, down then up at halving steps from
/// half the coarse step to one, so every level in `0..=63` is reachable.
const REFINE_DELTAS: [i8; 6] = [-4, 4, -2, 2, -1, 1];

/// What the search reads besides the reconstruction: the padded source planes (same layout and
/// strides as the reconstruction), the visible frame size, and the per-macroblock inputs the loop
/// filter itself takes.
pub(super) struct Frame<'a> {
    /// Source luma, Cb and Cr, padded to whole macroblocks like the reconstruction.
    pub source: [&'a [u8]; 3],
    /// Visible width and height in pixels; padding is not scored.
    pub size: (usize, usize),
    /// Each macroblock's segment, in raster order.
    pub segment_map: &'a [usize],
    /// Whether each macroblock's interior subblock edges are filtered.
    pub filter_interior: &'a [bool],
    /// Whether each macroblock is `B_PRED`, for the mode loop-filter delta.
    pub is_bpred: &'a [bool],
}

/// Each segment's loop-filter level as `header` codes it: the frame level when segmentation is
/// off, else the frame level plus the segment's delta, clamped to `0..=63` (the encoder codes
/// deltas, never absolute values).
pub(super) fn segment_levels(header: &Vp8FrameHeader) -> [u8; NUM_SEGMENTS] {
    let frame = header.loop_filter.level;
    if !header.segmentation.enabled {
        return [frame; NUM_SEGMENTS];
    }
    header
        .segmentation
        .filter_strength
        .map(|d| (i16::from(frame) + i16::from(d)).clamp(0, i16::from(MAX_LEVEL)) as u8)
}

/// Writes `levels` into `header`: with segmentation the frame level is the largest (a zero frame
/// level would turn every segment off) and each segment carries its difference from it; without,
/// only segment 0's level exists and becomes the frame level.
pub(super) fn set_segment_levels(header: &mut Vp8FrameHeader, levels: [u8; NUM_SEGMENTS]) {
    if !header.segmentation.enabled {
        header.loop_filter.level = levels[0];
        return;
    }
    let frame = levels.into_iter().fold(0, u8::max);
    header.loop_filter.level = frame;
    header.segmentation.filter_strength = levels.map(|l| (i16::from(l) - i16::from(frame)) as i8);
}

/// Squared error of `recon` against the source over the visible samples, charged to each
/// macroblock's segment.
fn segment_sse(recon: &FrameBuffers, frame: &Frame<'_>) -> [u64; NUM_SEGMENTS] {
    let (w, h) = frame.size;
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let planes = [
        (&recon.y, frame.source[0], recon.y_stride(), 16, w, h),
        (&recon.u, frame.source[1], recon.c_stride(), 8, cw, ch),
        (&recon.v, frame.source[2], recon.c_stride(), 8, cw, ch),
    ];
    let mut sse = [0u64; NUM_SEGMENTS];
    for (i, &segment) in frame.segment_map.iter().enumerate() {
        let (mb_x, mb_y) = (i % recon.mb_cols, i / recon.mb_cols);
        for &(rec, src, stride, n, pw, ph) in &planes {
            for y in mb_y * n..((mb_y + 1) * n).min(ph) {
                for x in mb_x * n..((mb_x + 1) * n).min(pw) {
                    let d = i64::from(rec[y * stride + x]) - i64::from(src[y * stride + x]);
                    sse[segment] += (d * d) as u64;
                }
            }
        }
    }
    sse
}

/// Loop-filters a copy of the unfiltered `recon` with `header` at `levels` and returns each
/// segment's squared error.
fn trial(
    recon: &FrameBuffers,
    header: &Vp8FrameHeader,
    frame: &Frame<'_>,
    levels: [u8; NUM_SEGMENTS],
) -> [u64; NUM_SEGMENTS] {
    let mut header = *header;
    set_segment_levels(&mut header, levels);
    let mut filtered = recon.clone();
    apply_loop_filter(
        &mut filtered,
        &header.loop_filter,
        &header.segmentation,
        frame.segment_map,
        frame.filter_interior,
        frame.is_bpred,
    );
    segment_sse(&filtered, frame)
}

/// Searches each segment's loop-filter level against the source, starting from the levels
/// `header` carries, and returns the levels to code (see the module docs). `recon` is the
/// unfiltered reconstruction.
pub(super) fn search(
    recon: &FrameBuffers,
    header: &Vp8FrameHeader,
    frame: &Frame<'_>,
) -> [u8; NUM_SEGMENTS] {
    let start = segment_levels(header);
    let score = |levels| trial(recon, header, frame, levels);
    let (best, start_sse) = search_levels(start, score);
    // The per-segment charge ignores the edges segments share, so keep the combination only if
    // the whole frame measures lower; a tie keeps the derived levels, which come first.
    let total = |sse: [u64; NUM_SEGMENTS]| sse.into_iter().sum::<u64>();
    [(start, start_sse), (best, score(best))]
        .into_iter()
        .min_by_key(|&(_, sse)| total(sse))
        .map_or(start, |(levels, _)| levels)
}

/// The per-segment grid and refinement over `score`, which charges a trial's error to each
/// segment: returns each segment's best level and the error `start` scored.
fn search_levels(
    start: [u8; NUM_SEGMENTS],
    mut score: impl FnMut([u8; NUM_SEGMENTS]) -> [u64; NUM_SEGMENTS],
) -> ([u8; NUM_SEGMENTS], [u64; NUM_SEGMENTS]) {
    let mut trials = vec![(start, score(start))];
    for level in (0..=MAX_LEVEL).step_by(COARSE_STEP) {
        let levels = [level; NUM_SEGMENTS];
        trials.push((levels, score(levels)));
    }
    let mut best = best_per_segment(&trials);
    for delta in REFINE_DELTAS {
        let levels = best.map(|b| b.saturating_add_signed(delta).min(MAX_LEVEL));
        trials.push((levels, score(levels)));
        best = best_per_segment(&trials);
    }
    (best, trials[0].1)
}

/// Each segment's level from the trial that measured its error lowest; on a tie the earliest
/// trial wins, which is the starting levels when they are among the tied.
fn best_per_segment(trials: &[([u8; NUM_SEGMENTS], [u64; NUM_SEGMENTS])]) -> [u8; NUM_SEGMENTS] {
    core::array::from_fn(|s| {
        trials
            .iter()
            .min_by_key(|(_, sse)| sse[s])
            .map_or(0, |(levels, _)| levels[s])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Vp8Planes;
    use crate::vp8::decoder::decode_frame;
    use crate::vp8::encoder::{EncodeOptions, Sns, encode_frame_filtered};
    use crate::vp8::frame::fixtures::{banded, detailed, pattern, photo_like, stepped, yuv420};
    use crate::vp8::header::Segmentation;

    /// A header with the loop filter at `level` and, when `deltas` is given, segmentation on
    /// with those per-segment filter deltas.
    fn header(level: u8, deltas: Option<[i8; 4]>) -> Vp8FrameHeader {
        let mut h = Vp8FrameHeader {
            width: 16,
            height: 16,
            horizontal_scale: 0,
            vertical_scale: 0,
            version: 0,
            color_space: 0,
            clamp_required: true,
            segmentation: Segmentation::default(),
            loop_filter: Default::default(),
            token_partitions: 1,
            quant: Default::default(),
            refresh_entropy_probs: true,
            mb_no_skip_coeff: true,
            prob_skip_false: 128,
        };
        h.loop_filter.level = level;
        if let Some(d) = deltas {
            h.segmentation.enabled = true;
            h.segmentation.filter_strength = d;
        }
        h
    }

    #[test]
    fn segment_levels_read_the_frame_level_and_clamped_deltas() {
        assert_eq!(segment_levels(&header(30, None)), [30; 4]);
        assert_eq!(
            segment_levels(&header(30, Some([0, -10, 40, -40]))),
            [30, 20, 63, 0]
        );
    }

    #[test]
    fn set_segment_levels_codes_deltas_against_the_largest() {
        let mut h = header(9, Some([0; 4]));
        set_segment_levels(&mut h, [20, 35, 0, 35]);
        assert_eq!(h.loop_filter.level, 35);
        assert_eq!(h.segmentation.filter_strength, [-15, 0, -35, 0]);
        assert_eq!(segment_levels(&h), [20, 35, 0, 35]);

        // Without segmentation only segment 0 exists: the others are ignored, not maxed in.
        let mut h = header(9, None);
        set_segment_levels(&mut h, [12, 63, 63, 63]);
        assert_eq!(h.loop_filter.level, 12);
        assert_eq!(h.segmentation.filter_strength, [0; 4]);
    }

    /// Squared error is charged per macroblock to its segment over the visible samples only: a
    /// 20x18 frame is a 2x2 grid whose right column is 4 luma (2 chroma) samples wide and whose
    /// bottom row is 2 luma (1 chroma) high; the padding holds a value that would dominate if it
    /// were counted.
    #[test]
    fn segment_sse_charges_visible_samples_to_each_segment() {
        let recon = FrameBuffers::new(20, 18);
        let pad = |n: usize, w: usize, h: usize, stride: usize| -> Vec<u8> {
            (0..n)
                .map(|i| {
                    if i % stride < w && i / stride < h {
                        3
                    } else {
                        200
                    }
                })
                .collect()
        };
        let (ys, cs) = (recon.y_stride(), recon.c_stride());
        let y = pad(recon.y.len(), 20, 18, ys);
        let u = pad(recon.u.len(), 10, 9, cs);
        let frame = Frame {
            source: [&y, &u, &u],
            size: (20, 18),
            segment_map: &[0, 1, 2, 3],
            filter_interior: &[false; 4],
            is_bpred: &[false; 4],
        };
        // Per macroblock: luma + two chroma planes of visible samples, each off by 3.
        let samples = [256 + 2 * 64, 4 * 16 + 2 * 16, 16 * 2 + 2 * 8, 4 * 2 + 2 * 2];
        assert_eq!(segment_sse(&recon, &frame), samples.map(|n| n * 9));

        // Two macroblocks in one segment add up.
        let frame = Frame {
            segment_map: &[1, 1, 0, 0],
            ..frame
        };
        assert_eq!(
            segment_sse(&recon, &frame),
            [(48 + 12) * 9, (384 + 96) * 9, 0, 0]
        );
    }

    /// The module's reachability claim: against a per-segment error that falls strictly towards a
    /// target level, the grid and its refinement land every segment on its target, for every level
    /// in `0..=63`. Every refinement step is needed somewhere in that range, in both directions
    /// except the first step down: the grid breaks a tie towards the lower coarse level, so a
    /// strictly falling error never needs it (that step is pinned by
    /// `search_levels_steps_down_half_a_coarse_step_first`).
    #[test]
    fn search_levels_reaches_every_level() {
        for target in 0..=MAX_LEVEL {
            // Four distinct targets per pass, so the segments are searched independently.
            let targets = [target, MAX_LEVEL - target, target / 2, (target + 32) % 64];
            let score = |levels: [u8; NUM_SEGMENTS]| {
                core::array::from_fn(|s| u64::from(levels[s].abs_diff(targets[s])))
            };
            let start = [MAX_LEVEL; NUM_SEGMENTS];
            let (best, start_sse) = search_levels(start, score);
            assert_eq!(best, targets, "target {target}");
            assert_eq!(start_sse, score(start));
        }
    }

    /// A strictly falling error never needs the first step down, since the grid breaks a tie
    /// between two coarse levels towards the lower one; real error curves are not that tidy. A
    /// narrow minimum half a coarse step below the coarse winner, with nothing between them, is
    /// reached only by stepping down by four first.
    #[test]
    fn search_levels_steps_down_half_a_coarse_step_first() {
        let score = |levels: [u8; NUM_SEGMENTS]| {
            levels.map(|l| match l {
                20 => 0,
                24 => 1,
                _ => 100,
            })
        };
        assert_eq!(search_levels([MAX_LEVEL; NUM_SEGMENTS], score).0, [20; 4]);
    }

    /// A flat frame reconstructs exactly and no filter level moves a sample, so every trial ties
    /// and the starting levels stand, however arbitrary.
    #[test]
    fn a_frame_no_level_improves_keeps_its_starting_levels() {
        let flat = yuv420(32, 32, vec![90; 1024], vec![100; 256], vec![110; 256]);
        let opts = EncodeOptions {
            filter_strength: 0,
            ..EncodeOptions::default()
        };
        let (_, recon) = encode_frame_filtered(&flat, 40, opts).expect("encode");
        let y = flat.planes();
        let frame = Frame {
            source: [y[0], y[1], y[2]],
            size: (32, 32),
            segment_map: &[0; 4],
            filter_interior: &[true; 4],
            is_bpred: &[false; 4],
        };
        // The returned reconstruction is filtered at level 0, i.e. not at all.
        assert_eq!(search(&recon, &header(37, None), &frame), [37; 4]);
        assert_eq!(
            search(&recon, &header(37, Some([0, -5, 3, -37])), &frame),
            [37, 32, 40, 0]
        );
    }

    /// Squared error of a coded frame's reconstruction against its source, visible samples only.
    fn frame_sse(source: &Vp8Planes, recon: &FrameBuffers) -> u64 {
        let decoded = recon.to_yuv420().expect("dimensions");
        source
            .planes()
            .iter()
            .zip(decoded.planes())
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(&a, &b)| (i64::from(a) - i64::from(b)).pow(2) as u64)
            .sum()
    }

    /// The acceptance property (issue #1205): over a fixed corpus of content, quantizers, SNS and
    /// filter strengths, the autofiltered encode's YUV squared error — and so its PSNR — is never
    /// worse than the same encode without the search, and the decoder reconstructs exactly the
    /// frame the encoder measured. Some case must also strictly improve, or the search is idle.
    #[test]
    fn autofilter_never_lowers_psnr_and_decodes_to_the_searched_frame() {
        let corpus = [
            ("photo", photo_like(64, 48, 7)),
            ("banded", banded(48, 64)),
            ("detailed", detailed(40, 40)),
            ("pattern", pattern(37, 29)),
            ("stepped", stepped(48, 32)),
        ];
        let mut improved = 0;
        for (label, yuv) in &corpus {
            // A fixed quantizer, and the SNS quality of about the same coarseness.
            for (q, quality) in [(10u8, 90u8), (60, 40), (110, 10)] {
                for (sns, strength) in [(false, 0u8), (false, 60), (true, 60), (true, 100)] {
                    let encode = |autofilter: bool| {
                        let opts = EncodeOptions {
                            filter_strength: strength,
                            autofilter,
                            ..EncodeOptions::default()
                        };
                        if sns {
                            let sns = Sns {
                                quality,
                                strength: 50,
                            };
                            encode_frame_filtered(yuv, sns, opts)
                        } else {
                            encode_frame_filtered(yuv, q, opts)
                        }
                        .expect("encode")
                    };
                    let case = format!("{label} q{q} sns {sns} strength {strength}");
                    let (plain_bits, plain) = encode(false);
                    let (bits, searched) = encode(true);
                    let (off, on) = (frame_sse(yuv, &plain), frame_sse(yuv, &searched));
                    assert!(on <= off, "{case}: {on} > {off}");
                    improved += usize::from(on < off);
                    let decoded = decode_frame(&bits).expect("decode");
                    assert_eq!(
                        (&decoded.y, &decoded.u, &decoded.v),
                        (&searched.y, &searched.u, &searched.v),
                        "{case}: decoder disagrees with the searched frame"
                    );
                    // Only filter levels move: the coded macroblocks are the same.
                    assert!(bits.len().abs_diff(plain_bits.len()) <= 8, "{case}");
                }
            }
        }
        assert!(improved > 0, "the search never found a better level");
    }
}

//! VP8 key-frame encoder (RFC 6386 §9-§14 read in the writing direction): the per-macroblock mode
//! decision (rate–distortion search in [`super::rate_distortion`], or on the fast effort rungs the
//! lowest-SAD whole-block 16×16 luma / 8×8 chroma mode, or per-4×4 `B_PRED` behind the rung's gate),
//! quantizer segmentation by libwebp's macroblock analysis and spatial noise shaping
//! ([`super::analysis`]), forward transform and quantization,
//! the measured skip and coefficient probabilities, and the two-pass write of the control and token
//! partitions.
//!
//! Every decision is reconstructed through [`super::reconstruct`] exactly as the decoder will, so the
//! [`FrameBuffers`] this returns is bit-identical to any conformant decoder's output.

// The macroblock/block math indexes several fixed-size arrays in lock-step (and over partial ranges
// like `1..16`), where explicit indices read closer to the spec than iterator adaptors.
#![allow(clippy::needless_range_loop)]

use gamut_color::ChromaSubsampling;
use gamut_core::{Dimensions, Error, Result};

use super::bool_coder::BoolEncoder;
use super::cost::bit_cost;
use super::effort::{Bpred, EFFORT_TABLE, ModeSearch};
use super::frame::{
    EntropyCtx, MB_SEGMENT_TREE, MbLevels, bmode_context, bmode_propagation, clear_mb_context,
    mb_has_coeffs,
};
use super::header::{
    self, LoopFilterDeltas, LoopFilterParams, QuantIndices, Segmentation, Vp8FrameHeader,
};
use super::mode_limit::ModeLimit;
use super::prediction::{self, B_DC_PRED, B_PRED, DC_PRED, H_PRED, NUM_BMODES, TM_PRED, V_PRED};
use super::quant::{self, QuantFactors};
use super::rate_distortion::{Neighbors, Search, SourcePlanes};
use super::reconstruct::{
    FrameBuffers, above_right_source, apply_loop_filter, predict_chroma, predict_luma,
    reconstruct_chroma, reconstruct_luma, segment_quant_factors, sub_pred, subblock_neighbors,
    write_block,
};
use super::tokens::{self, CoeffProbs};
use super::transform::{fdct4x4, fwht4x4, idct4x4};
use super::{analysis, autofilter, mode_limit};
use crate::backend::Vp8Planes;
use crate::config::Effort;

/// The whole-block prediction modes the encoder considers, in signaling order.
const WHOLE_BLOCK_MODES: [usize; 4] = [DC_PRED, V_PRED, H_PRED, TM_PRED];

/// SAD margin by which per-subblock `B_PRED` must beat the best whole-block mode to be chosen — a
/// coarse stand-in for `B_PRED`'s extra mode-signaling cost, which the rate–distortion search prices.
const BPRED_SAD_PENALTY: u32 = 160;

/// Mean absolute prediction error per luma pixel above which the gated rungs will consider
/// `B_PRED`. Below it the whole-block modes already fit, and the 4x4 search would not repay its
/// cost.
const BPRED_GATE_SAD_PER_PIXEL: u32 = 6;

/// The gated rungs' `B_PRED` admission test: a macroblock is worth a 4x4 search only when the
/// whole-block prediction misses by more than [`BPRED_GATE_SAD_PER_PIXEL`] per luma pixel
/// (256 of them). Strict, so a macroblock exactly at the threshold is *not* admitted.
///
/// Split out from the mode loop because the threshold is where the rung differs from its
/// neighbours, and an inequality is only pinned by the value that sits on it.
fn bpred_gate_admits(wb_sad: u32) -> bool {
    wb_sad > BPRED_GATE_SAD_PER_PIXEL * 256
}

/// Whether the 4x4 prediction wins the macroblock: its SAD plus [`BPRED_SAD_PENALTY`] — a coarse
/// stand-in for the extra mode-signaling `B_PRED` costs — must come in strictly under the whole
/// block's. A tie keeps the whole-block mode, which is the cheaper one to signal.
fn bpred_beats_whole_block(bpred_sad: u32, wb_sad: u32) -> bool {
    bpred_sad + BPRED_SAD_PENALTY < wb_sad
}

/// The largest non-final token partition the bitstream can describe: its size is a 3-byte
/// little-endian prefix (RFC 6386 §9.5), so 16 MiB - 1. The final partition carries no prefix —
/// its length is the remainder — so it is unbounded.
pub const MAX_TOKEN_PARTITION_SIZE: u32 = (1 << 24) - 1;

/// Spatial noise shaping: the quality a frame is coded at and how strongly its quantizer is
/// modulated per segment (libwebp's `quality` and `sns_strength`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sns {
    /// The quality, `0..=100` (saturating), the segment quantizers are derived from.
    pub quality: u8,
    /// Modulation strength, `0..=100`; `0` gives every segment the base quantizer, which merges
    /// them into one and turns segmentation off.
    pub strength: u8,
}

/// How a frame picks its quantizers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameQuant {
    /// One segment at this base quantizer index (`0..=127`).
    Fixed(u8),
    /// libwebp's macroblock analysis and spatial noise shaping ([`super::analysis`]): up to four
    /// quantizer segments, the chroma quantizer deltas, and a base quantizer, all derived from
    /// the [`Sns`] quality and strength.
    Shaped(Sns),
}

impl From<u8> for FrameQuant {
    fn from(quant_index: u8) -> Self {
        Self::Fixed(quant_index)
    }
}

impl From<Sns> for FrameQuant {
    fn from(sns: Sns) -> Self {
        Self::Shaped(sns)
    }
}

/// Encoder feature toggles for a frame. Defaults to the normal loop filter, a single token
/// partition, and no per-macroblock loop-filter deltas.
#[derive(Clone, Copy)]
pub struct EncodeOptions {
    /// Use the simple loop filter instead of the normal one.
    pub simple_filter: bool,
    /// Number of DCT token partitions (1, 2, 4, or 8); macroblock rows are assigned round-robin.
    pub partitions: u8,
    /// Per-macroblock loop-filter deltas (`mb_lf_adjustments`, RFC 6386 §9.4). For key frames the
    /// intra `ref_frame[0]` delta shifts every macroblock's filter level and the `B_PRED` `mode[0]`
    /// delta shifts 4×4-predicted ones; the default (all-zero) emits the disabled record.
    pub loop_filter_deltas: LoopFilterDeltas,
    /// Compression effort: which coding tools the encoder may spend time on. Every level emits a
    /// conformant key frame, so this trades encode time for size, never correctness.
    pub effort: Effort,
    /// Loop-filter strength, `0..=100` (saturating), each segment's level is derived from
    /// ([`quant::filter_level`]); `0` turns the filter off.
    pub filter_strength: u8,
    /// Loop-filter sharpness, `0..=7` (saturating), written to the frame header.
    pub filter_sharpness: u8,
    /// The most segments an [`Sns`] frame is clustered into, `1..=4` (saturating); a fixed
    /// quantizer always codes one.
    pub segments: u8,
    /// Search each segment's loop-filter level against the source ([`autofilter`]) instead of
    /// keeping the derived one.
    pub autofilter: bool,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        Self {
            simple_filter: false,
            partitions: 1,
            loop_filter_deltas: LoopFilterDeltas::default(),
            effort: Effort::Default,
            filter_strength: 60,
            filter_sharpness: 0,
            segments: 4,
            autofilter: false,
        }
    }
}

/// One macroblock's coding decisions — everything the writing pass needs to emit its mode and token
/// bits.
///
/// Reconstruction has already happened by the time this exists, and nothing in it depends on a
/// probability: changing the frame's probabilities changes only the bit cost, never a decoded pixel.
/// That is what makes measuring the probabilities between the two passes exact rather than an
/// approximation.
#[derive(Clone)]
pub(super) struct MbRecord {
    /// The quantized coefficient levels for every block of the macroblock.
    pub(super) levels: MbLevels,
    /// The 16 `B_PRED` submodes; meaningful only when `y_mode == B_PRED`.
    pub(super) sub_modes: [usize; 16],
    /// The coded luma mode.
    pub(super) y_mode: usize,
    /// The whole-block luma mode that was considered, which the `B_PRED` context propagation needs
    /// even when `B_PRED` won.
    pub(super) wb_mode: usize,
    /// The coded chroma mode.
    pub(super) uv_mode: usize,
    /// The quantizer segment this macroblock was assigned.
    pub(super) segment: usize,
    /// Whether every block came out all-zero, so no tokens are coded.
    pub(super) skip: bool,
}

/// The probability that a macroblock is **not** skipped, measured from what the frame actually
/// produced (RFC 6386 §9.10).
///
/// The single-pass encoder had to guess this from the quantizer. Measuring it costs nothing once
/// the decisions are recorded, and it is coded once in the header against one bool per macroblock.
fn measured_skip_prob(records: &[MbRecord]) -> u8 {
    let total = records.len() as u32;
    if total == 0 {
        return 1;
    }
    let skipped = records.iter().filter(|r| r.skip).count() as u32;
    // `put_bool(prob_skip_false, skip)` codes `skip` as the *one* branch, so the stored probability
    // is that of the zero branch — not skipping.
    ((255 * (total - skipped)) / total).clamp(1, 255) as u8
}

/// The segment-id tree probabilities (RFC 6386 §9.3, §10) measured from the frame's segment map —
/// libwebp's `SetSegmentProbas`.
///
/// Each node's probability is that of its zero branch, rounded: the root splits segments `{0, 1}`
/// from `{2, 3}`, and its children split within each pair. A node no macroblock reaches keeps the
/// default `255`, which the header codes as "no update" for one flag bit. A node whose zero branch
/// is never taken measures `0`, which is still exact: the bool coder's split is `1` there and
/// only one-branches are coded against it — libwebp emits the same value.
fn measured_segment_tree_probs(segment_map: &[usize]) -> [u8; 3] {
    let mut counts = [0u32; 4];
    for &segment in segment_map {
        counts[segment] += 1;
    }
    let proba = |zeros: u32, ones: u32| {
        let total = zeros + ones;
        // `None` only for an unreached node: `zeros <= total`, so the quotient fits a `u8`.
        (255 * zeros + total / 2)
            .checked_div(total)
            .map_or(255, |p| p as u8)
    };
    let [s0, s1, s2, s3] = counts;
    [proba(s0 + s1, s2 + s3), proba(s0, s1), proba(s2, s3)]
}

/// Derives the frame's coefficient probabilities from measured token counts, adopting a measured
/// value only where it pays for its own update record (RFC 6386 §13.4).
///
/// A context that was never exercised keeps its default: there is nothing to learn from it, and
/// coding an update for it would be pure loss.
fn optimize_coeff_probs(counts: &tokens::CoeffCounts) -> tokens::CoeffProbs {
    let mut probs = tokens::DEFAULT_COEFF_PROBS;
    for plane in 0..tokens::PLANE_TYPES {
        for band in 0..tokens::COEFF_BANDS {
            for ctx in 0..3 {
                for node in 0..tokens::ENTROPY_NODES {
                    // Widened to `u64` before anything is multiplied: these are frame-wide
                    // tallies, and a single hot context on a large frame holds millions of
                    // events. At up to 2048 cost units each (`bit_cost`'s maximum), the product
                    // leaves `u32` around two million events — well inside the canvas sizes
                    // WebP allows, so `u32` here is an overflow, not a bound.
                    let [zeros, ones] = counts[plane][band][ctx][node].map(u64::from);
                    let total = zeros + ones;
                    if total == 0 {
                        continue;
                    }
                    let old = tokens::DEFAULT_COEFF_PROBS[plane][band][ctx][node];
                    let new = ((zeros * 255) / total).clamp(1, 255) as u8;
                    if new == old {
                        continue;
                    }
                    let update_prob = tokens::COEFF_UPDATE_PROBS[plane][band][ctx][node];
                    let old_cost = zeros * u64::from(bit_cost(false, old))
                        + ones * u64::from(bit_cost(true, old))
                        + u64::from(bit_cost(false, update_prob));
                    // Adopting costs the "yes, update" flag plus the eight literal bits of the new
                    // value, on top of coding every token at the new probability.
                    let new_cost = zeros * u64::from(bit_cost(false, new))
                        + ones * u64::from(bit_cost(true, new))
                        + u64::from(bit_cost(true, update_prob))
                        + 8 * 256;
                    if new_cost < old_cost {
                        probs[plane][band][ctx][node] = new;
                    }
                }
            }
        }
    }
    probs
}

/// Builds the minimal key-frame header for the given dimensions, base quantizer, and filter type,
/// with the loop filter at `level` and `sharpness` (saturated to its 3-bit field).
fn frame_header(
    width: u32,
    height: u32,
    quant_index: u8,
    simple_filter: bool,
    level: u8,
    sharpness: u8,
) -> Vp8FrameHeader {
    Vp8FrameHeader {
        width: width as u16,
        height: height as u16,
        horizontal_scale: 0,
        vertical_scale: 0,
        version: 0,
        color_space: 0,
        clamp_required: true,
        segmentation: Segmentation::default(),
        loop_filter: LoopFilterParams {
            simple: simple_filter,
            level,
            sharpness: sharpness.min(7),
            deltas: LoopFilterDeltas::default(),
        },
        token_partitions: 1,
        quant: QuantIndices {
            y_ac: quant_index,
            ..QuantIndices::default()
        },
        refresh_entropy_probs: true,
        // Enable per-macroblock skip coding. The skip-false probability falls with the quantizer,
        // since coarser quantization yields more all-zero (skippable) macroblocks.
        mb_no_skip_coeff: true,
        prob_skip_false: (255 - quant_index).max(1),
    }
}

/// Replicates `src` (`sw × sh`) into a `dw × dh` plane, extending the right and bottom edges.
pub(super) fn pad_plane(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    let mut dst = vec![0u8; dw * dh];
    for y in 0..dh {
        let sy = y.min(sh - 1);
        for x in 0..dw {
            dst[y * dw + x] = src[sy * sw + x.min(sw - 1)];
        }
    }
    dst
}

/// Reads a 4×4 block at `(x, y)` of `plane` as 16-bit samples.
pub(super) fn read_block(plane: &[u8], stride: usize, x: usize, y: usize) -> [i16; 16] {
    let mut b = [0i16; 16];
    for r in 0..4 {
        for c in 0..4 {
            b[r * 4 + c] = i16::from(plane[(y + r) * stride + x + c]);
        }
    }
    b
}

/// Sum of absolute differences between an `n`×`n` prediction and the source macroblock.
fn block_sad(pred: &[u8], src: &[u8], stride: usize, mb_x: usize, mb_y: usize, n: usize) -> u32 {
    let mut sad = 0u32;
    for r in 0..n {
        for c in 0..n {
            let s = i32::from(src[(mb_y * n + r) * stride + mb_x * n + c]);
            sad += s.abs_diff(i32::from(pred[r * n + c]));
        }
    }
    sad
}

/// Selects the lowest-SAD whole-block luma mode.
fn select_luma_mode(
    recon: &FrameBuffers,
    src: &[u8],
    stride: usize,
    mb_x: usize,
    mb_y: usize,
) -> usize {
    let mut best = (DC_PRED, u32::MAX);
    for mode in WHOLE_BLOCK_MODES {
        let sad = block_sad(
            &predict_luma(recon, mb_x, mb_y, mode),
            src,
            stride,
            mb_x,
            mb_y,
            16,
        );
        if sad < best.1 {
            best = (mode, sad);
        }
    }
    best.0
}

/// Selects the lowest-combined-SAD chroma mode (shared by U and V).
fn select_chroma_mode(
    recon: &FrameBuffers,
    src_u: &[u8],
    src_v: &[u8],
    stride: usize,
    mb_x: usize,
    mb_y: usize,
) -> usize {
    let mut best = (DC_PRED, u32::MAX);
    for mode in WHOLE_BLOCK_MODES {
        let su = block_sad(
            &predict_chroma(&recon.u, recon.c_stride(), mb_x, mb_y, mode),
            src_u,
            stride,
            mb_x,
            mb_y,
            8,
        );
        let sv = block_sad(
            &predict_chroma(&recon.v, recon.c_stride(), mb_x, mb_y, mode),
            src_v,
            stride,
            mb_x,
            mb_y,
            8,
        );
        if su + sv < best.1 {
            best = (mode, su + sv);
        }
    }
    best.0
}

/// Transforms + quantizes one luma macroblock against its prediction, returning the Y2 and per
/// sub-block AC levels.
fn quantize_luma(
    src: &[u8],
    stride: usize,
    mb_x: usize,
    mb_y: usize,
    pred: &[u8; 256],
    qf: &QuantFactors,
    levels: &mut MbLevels,
) {
    let mut y_coeffs = [[0i16; 16]; 16];
    let mut y_dc = [0i16; 16];
    for i in 0..16 {
        let (sc, sr) = (i % 4, i / 4);
        let block = read_block(src, stride, mb_x * 16 + sc * 4, mb_y * 16 + sr * 4);
        let p = sub_pred(pred, 16, sc * 4, sr * 4);
        let residue: [i16; 16] = core::array::from_fn(|k| block[k] - p[k]);
        y_coeffs[i] = fdct4x4(&residue);
        y_dc[i] = y_coeffs[i][0];
    }
    let y2_coeffs = fwht4x4(&y_dc);
    levels.y2[0] = quant::quantize(y2_coeffs[0], qf.y2_dc);
    for k in 1..16 {
        levels.y2[k] = quant::quantize(y2_coeffs[k], qf.y2_ac);
    }
    for i in 0..16 {
        for k in 1..16 {
            levels.y[i][k] = quant::quantize(y_coeffs[i][k], qf.y1_ac);
        }
    }
}

/// Transforms + quantizes one chroma plane's four sub-blocks against its prediction.
fn quantize_chroma(
    src: &[u8],
    stride: usize,
    mb_x: usize,
    mb_y: usize,
    pred: &[u8; 64],
    qf: &QuantFactors,
) -> [[i16; 16]; 4] {
    let mut levels = [[0i16; 16]; 4];
    for i in 0..4 {
        let (sc, sr) = (i % 2, i / 2);
        let block = read_block(src, stride, mb_x * 8 + sc * 4, mb_y * 8 + sr * 4);
        let p = sub_pred(pred, 8, sc * 4, sr * 4);
        let residue: [i16; 16] = core::array::from_fn(|k| block[k] - p[k]);
        let coeffs = fdct4x4(&residue);
        levels[i][0] = quant::quantize(coeffs[0], qf.uv_dc);
        for k in 1..16 {
            levels[i][k] = quant::quantize(coeffs[k], qf.uv_ac);
        }
    }
    levels
}

/// Encodes the luma plane of a `B_PRED` macroblock: per subblock (raster order), selects the
/// lowest-SAD submode, quantizes the residual (plane 3 — DC included, no Y2), and reconstructs in
/// place so the next subblock predicts from it. Returns the 16 submodes, their quantized levels, and
/// the total prediction SAD (for the macroblock mode decision).
fn encode_bpred_luma(
    recon: &mut FrameBuffers,
    src: &[u8],
    stride: usize,
    mb_x: usize,
    mb_y: usize,
    qf: &QuantFactors,
    above_right: &[u8; 4],
) -> ([usize; 16], [[i16; 16]; 16], u32) {
    let (px, py, rstride) = (mb_x * 16, mb_y * 16, recon.y_stride());
    let mut sub_modes = [B_DC_PRED; 16];
    let mut levels = [[0i16; 16]; 16];
    let mut total_sad = 0u32;
    for i in 0..16 {
        let (r, c) = (i / 4, i % 4);
        let (sx, sy) = (px + c * 4, py + r * 4);
        let (a, l, corner) = subblock_neighbors(recon, sx, sy, c, above_right);
        let src_sub = read_block(src, stride, sx, sy);
        let mut best = (B_DC_PRED, u32::MAX, [0u8; 16]);
        for m in 0..NUM_BMODES {
            let pred = prediction::subblock_predict(m, &a, &l, corner);
            let sad: u32 = (0..16)
                .map(|k| i32::from(src_sub[k]).abs_diff(i32::from(pred[k])))
                .sum();
            if sad < best.1 {
                best = (m, sad, pred);
            }
        }
        let (mode, sad, pred) = best;
        sub_modes[i] = mode;
        total_sad += sad;

        let residue: [i16; 16] = core::array::from_fn(|k| src_sub[k] - i16::from(pred[k]));
        let coeffs = fdct4x4(&residue);
        levels[i][0] = quant::quantize(coeffs[0], qf.y1_dc);
        for k in 1..16 {
            levels[i][k] = quant::quantize(coeffs[k], qf.y1_ac);
        }
        let mut dq = [0i16; 16];
        dq[0] = quant::dequantize(levels[i][0], qf.y1_dc);
        for k in 1..16 {
            dq[k] = quant::dequantize(levels[i][k], qf.y1_ac);
        }
        let residue = idct4x4(&dq);
        let pred_i16: [i16; 16] = core::array::from_fn(|k| i16::from(pred[k]));
        write_block(&mut recon.y, rstride, sx, sy, &pred_i16, &residue);
    }
    (sub_modes, levels, total_sad)
}

/// Writes the 16 `B_PRED` submodes, each tree-coded with its neighbor context (RFC 6386 §11.3).
fn write_bmodes(
    modes: &mut BoolEncoder,
    sub_modes: &[usize; 16],
    above_col: &[usize; 4],
    left_col: &[usize; 4],
) {
    for i in 0..16 {
        let (a, l) = bmode_context(sub_modes, above_col, left_col, i);
        modes.put_tree(
            prediction::BMODE_TREE,
            &prediction::KF_BMODE_PROB[a][l],
            sub_modes[i],
        );
    }
}

/// Codes one macroblock's coefficient blocks in Y2 → Y → U → V order, threading the `above`/`left`
/// non-zero context (RFC 6386 §13.3). A `B_PRED` macroblock has no Y2 block (its context persists)
/// and codes luma with plane 3 (DC included); otherwise luma uses plane 0 (DC carried by Y2).
fn encode_mb_tokens(
    enc: &mut BoolEncoder,
    above: &mut EntropyCtx,
    left: &mut EntropyCtx,
    probs: &CoeffProbs,
    levels: &MbLevels,
    is_bpred: bool,
) {
    if !is_bpred {
        let ctx = usize::from(above.y2) + usize::from(left.y2);
        let has = tokens::encode_block(enc, &levels.y2, 1, ctx, probs);
        above.y2 = has;
        left.y2 = has;
    }
    let plane = if is_bpred { 3 } else { 0 };
    for i in 0..16 {
        let (r, c) = (i / 4, i % 4);
        let ctx = usize::from(above.y[c]) + usize::from(left.y[r]);
        let has = tokens::encode_block(enc, &levels.y[i], plane, ctx, probs);
        above.y[c] = has;
        left.y[r] = has;
    }
    encode_chroma_tokens(enc, above, left, probs, levels);
}

/// Tallies the branches a macroblock's coefficient tokens would take, threading the same above/left
/// contexts [`encode_mb_tokens`] does.
///
/// Deliberately mirrors that function's *shape* while sharing its per-block tokenization through
/// [`tokens::count_block`], so the two cannot disagree about which bits exist.
fn count_mb_tokens(
    counts: &mut tokens::CoeffCounts,
    above: &mut EntropyCtx,
    left: &mut EntropyCtx,
    levels: &MbLevels,
    is_bpred: bool,
) {
    if !is_bpred {
        let ctx = usize::from(above.y2) + usize::from(left.y2);
        let has = tokens::count_block(counts, &levels.y2, 1, ctx);
        above.y2 = has;
        left.y2 = has;
    }
    let plane = if is_bpred { 3 } else { 0 };
    for i in 0..16 {
        let (r, c) = (i / 4, i % 4);
        let ctx = usize::from(above.y[c]) + usize::from(left.y[r]);
        let has = tokens::count_block(counts, &levels.y[i], plane, ctx);
        above.y[c] = has;
        left.y[r] = has;
    }
    for (plane_levels, above_ctx, left_ctx) in [
        (&levels.u, &mut above.u, &mut left.u),
        (&levels.v, &mut above.v, &mut left.v),
    ] {
        for i in 0..4 {
            let (r, c) = (i / 2, i % 2);
            let ctx = usize::from(above_ctx[c]) + usize::from(left_ctx[r]);
            let has = tokens::count_block(counts, &plane_levels[i], 2, ctx);
            above_ctx[c] = has;
            left_ctx[r] = has;
        }
    }
}

/// Codes a macroblock's U then V chroma blocks (plane 2).
fn encode_chroma_tokens(
    enc: &mut BoolEncoder,
    above: &mut EntropyCtx,
    left: &mut EntropyCtx,
    probs: &CoeffProbs,
    levels: &MbLevels,
) {
    for (plane_levels, above_ctx, left_ctx) in [
        (&levels.u, &mut above.u, &mut left.u),
        (&levels.v, &mut above.v, &mut left.v),
    ] {
        for i in 0..4 {
            let (r, c) = (i / 2, i % 2);
            let ctx = usize::from(above_ctx[c]) + usize::from(left_ctx[r]);
            let has = tokens::encode_block(enc, &plane_levels[i], 2, ctx, probs);
            above_ctx[c] = has;
            left_ctx[r] = has;
        }
    }
}

/// How a frame's macroblocks are decided.
enum Decider<'a> {
    /// By lowest prediction error.
    Sad(SadDecider<'a>),
    /// By rate–distortion search.
    Search(Box<Search<'a>>),
}

/// Macroblocks between refreshes of the token prices a rate–distortion search decides under:
/// libwebp's `VP8EncTokenLoop` interval, an eighth of the frame but at least 96.
fn refresh_interval(macroblocks: usize) -> usize {
    (macroblocks / 8).max(96)
}

/// The lowest-prediction-error decision of the fast effort rungs.
struct SadDecider<'a> {
    src: SourcePlanes<'a>,
    /// The segments' dequantization factors.
    factors: &'a [QuantFactors; 4],
    /// When the rung considers `B_PRED`.
    bpred: Bpred,
    limit: ModeLimit,
}

impl SadDecider<'_> {
    /// Decides macroblock `(mb_x, mb_y)` of `segment` and leaves its reconstruction in `recon`: the
    /// closest whole-block luma mode, `B_PRED` where the rung and the [`ModeLimit`] admit it and it
    /// predicts better by a margin, and the closest chroma mode, every coefficient rounded to
    /// nearest.
    fn decide(
        &self,
        recon: &mut FrameBuffers,
        mb_x: usize,
        mb_y: usize,
        segment: usize,
        near: &Neighbors<'_>,
    ) -> MbRecord {
        let (src, qf) = (&self.src, &self.factors[segment]);
        let (yw, cw) = (src.y_stride, src.c_stride);
        let dc_only = self.limit.dc_rivals().is_empty();
        let uv_mode = if dc_only {
            DC_PRED
        } else {
            select_chroma_mode(recon, src.u, src.v, cw, mb_x, mb_y)
        };
        let u_pred = predict_chroma(&recon.u, cw, mb_x, mb_y, uv_mode);
        let v_pred = predict_chroma(&recon.v, cw, mb_x, mb_y, uv_mode);

        // Whole-block luma candidate and its prediction SAD.
        let wb_mode = if dc_only {
            DC_PRED
        } else {
            select_luma_mode(recon, src.y, yw, mb_x, mb_y)
        };
        let wb_pred = predict_luma(recon, mb_x, mb_y, wb_mode);
        let wb_sad = block_sad(&wb_pred, src.y, yw, mb_x, mb_y, 16);

        // B_PRED candidate — scribbles its reconstruction into recon.y while selecting submodes, so
        // it is only run when the rung and the limit allow it. Searching ten submodes across
        // sixteen subblocks is the most expensive thing this decision does, and the fast rungs buy
        // their speed almost entirely by skipping it.
        let cap = self.limit.bpred_cap();
        let consider_bpred = cap > 0
            && match self.bpred {
                Bpred::Off => false,
                // A macroblock the whole-block modes already predict well is very unlikely to
                // profit from 4x4 prediction, so the gate skips the search there.
                Bpred::Gated => bpred_gate_admits(wb_sad),
                Bpred::Always => true,
            };
        let bpred = consider_bpred
            .then(|| {
                let above_right = above_right_source(recon, mb_x, mb_y);
                encode_bpred_luma(recon, src.y, yw, mb_x, mb_y, qf, &above_right)
            })
            .filter(|(sub_modes, _, sad)| {
                bpred_beats_whole_block(*sad, wb_sad)
                    && (cap == u32::MAX
                        || mode_limit::bmodes_cost(sub_modes, near.above_bmodes, near.left_bmodes)
                            <= cap)
            });

        let mut levels = MbLevels {
            u: quantize_chroma(src.u, cw, mb_x, mb_y, &u_pred, qf),
            v: quantize_chroma(src.v, cw, mb_x, mb_y, &v_pred, qf),
            ..Default::default()
        };
        let (y_mode, sub_modes) = if let Some((sub_modes, bpred_levels, _)) = bpred {
            // Already reconstructed during submode selection.
            levels.y = bpred_levels;
            (B_PRED, sub_modes)
        } else {
            quantize_luma(src.y, yw, mb_x, mb_y, &wb_pred, qf, &mut levels);
            reconstruct_luma(recon, mb_x, mb_y, &wb_pred, &levels, qf);
            (wb_mode, [B_DC_PRED; 16])
        };
        reconstruct_chroma(&mut recon.u, cw, mb_x, mb_y, &u_pred, &levels.u, qf);
        reconstruct_chroma(&mut recon.v, cw, mb_x, mb_y, &v_pred, &levels.v, qf);
        let skip = !mb_has_coeffs(&levels);
        MbRecord {
            levels,
            sub_modes,
            y_mode,
            wb_mode,
            uv_mode,
            segment,
            skip,
        }
    }
}

/// Encodes 4:2:0 [`Vp8Planes`] as a VP8 key-frame bitstream (the `VP8 ` chunk payload), returning the
/// bitstream and the encoder's reconstruction (the tier-2 oracle: it must equal any decoder's output).
/// Uses the normal loop filter. Test-only: the crate's own encoder always passes explicit
/// [`EncodeOptions`] to [`encode_frame_filtered`].
///
/// # Errors
///
/// As [`encode_frame_filtered`].
#[cfg(test)]
pub fn encode_frame(yuv: &Vp8Planes, quant_index: u8) -> Result<(Vec<u8>, FrameBuffers)> {
    encode_frame_filtered(yuv, quant_index, EncodeOptions::default())
}

/// Encodes a frame at `quant` — a fixed base quantizer index (`u8`), or [`Sns`] segmentation —
/// with explicit [`EncodeOptions`]. `encode_frame` uses a fixed index and the defaults (normal
/// filter, one partition). This lets the differential oracle drive the alternative encoder paths.
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error when a
/// non-final token partition outgrows its 24-bit size field ([`MAX_TOKEN_PARTITION_SIZE`], RFC 6386
/// §9.5). One partition, the default, has no such field.
///
/// The control partition has a size field too, of 19 bits ([`header::MAX_FIRST_PARTITION_SIZE`],
/// §9.1), but no frame fails on it: one whose modes outgrow it is coded again under a tighter
/// [`ModeLimit`], down to one no canvas outgrows.
///
/// `yuv` is 4:2:0, the only layout VP8 codes (RFC 6386 §9.2), by the construction of
/// [`Vp8Planes`], so its chroma planes are read at that geometry without a check here.
pub fn encode_frame_filtered(
    yuv: &Vp8Planes,
    quant: impl Into<FrameQuant>,
    opts: EncodeOptions,
) -> Result<(Vec<u8>, FrameBuffers)> {
    encode_within(yuv, quant.into(), opts, header::MAX_FIRST_PARTITION_SIZE)
}

/// [`encode_frame_filtered`] with a control partition of at most `max_modes` bytes. Split out so a
/// test can overflow it without a frame of tens of megapixels.
pub(super) fn encode_within(
    yuv: &Vp8Planes,
    quant: FrameQuant,
    opts: EncodeOptions,
    max_modes: u32,
) -> Result<(Vec<u8>, FrameBuffers)> {
    let dimensions = yuv.dimensions();
    let (width, height) = (dimensions.width(), dimensions.height());
    let (mb_cols, mb_rows) = (width.div_ceil(16) as usize, height.div_ceil(16) as usize);
    let (yw, yh, cw, ch) = (mb_cols * 16, mb_rows * 16, mb_cols * 8, mb_rows * 8);
    let [y_plane, u_plane, v_plane] = yuv.planes();
    let src_y = pad_plane(y_plane, width as usize, height as usize, yw, yh);
    let (vcw, vch) = ChromaSubsampling::Cs420.chroma_dimensions(width, height);
    let (vcw, vch) = (vcw as usize, vch as usize);
    let src_u = pad_plane(u_plane, vcw, vch, cw, ch);
    let src_v = pad_plane(v_plane, vcw, vch, cw, ch);
    let source = SourcePlanes {
        y: &src_y,
        u: &src_u,
        v: &src_v,
        y_stride: yw,
        c_stride: cw,
    };

    let mut limit = ModeLimit::NONE;
    let (mut header, mut segment_map) = plan_frame(&source, dimensions, quant, &opts);
    // How far under `max_modes` a repeat aims. Dropping `B_PRED` from one macroblock changes what
    // its neighbours choose and pay, so the aim is not exact; a miss doubles the margin, which
    // bounds the repeats.
    let mut margin = max_modes / 32;
    loop {
        let coded = code_frame(
            &source,
            dimensions,
            header,
            &segment_map,
            quant,
            &opts,
            limit,
        );
        if coded.modes.len() <= max_modes as usize || limit == ModeLimit::DcOnly {
            return coded.assemble(&segment_map);
        }
        let excess = coded.modes.len() - max_modes.saturating_sub(margin) as usize;
        margin = margin.saturating_mul(2);
        limit = mode_limit::tighten(&coded.records, mb_cols, excess);
        if limit == ModeLimit::DcOnly {
            let one_segment = EncodeOptions {
                segments: 1,
                ..opts
            };
            (header, segment_map) = plan_frame(&source, dimensions, quant, &one_segment);
            header.mb_no_skip_coeff = false;
        }
    }
}

/// The frame header `opts` and `quant` ask for, and the segment of every macroblock.
fn plan_frame(
    src: &SourcePlanes<'_>,
    dimensions: Dimensions,
    quant: FrameQuant,
    opts: &EncodeOptions,
) -> (Vp8FrameHeader, Vec<usize>) {
    let mb_cols = dimensions.width().div_ceil(16) as usize;
    let mb_rows = dimensions.height().div_ceil(16) as usize;
    let plan = match quant {
        FrameQuant::Fixed(quant_index) => Err(quant_index),
        FrameQuant::Shaped(sns) => {
            let source = analysis::Source {
                y: src.y,
                u: src.u,
                v: src.v,
                y_stride: src.y_stride,
                c_stride: src.c_stride,
                mb_cols,
                mb_rows,
            };
            // libwebp's `method <= 1` analysis skips the luma predictors.
            let fast = opts.effort.level() <= 1;
            Ok(analysis::plan_segments(
                &source,
                sns.quality,
                sns.strength,
                opts.filter_strength,
                opts.segments,
                fast,
            ))
        }
    };
    let base_q = plan.as_ref().map_or_else(|&q| q, |p| p.quant[0]);
    // The frame level is the largest segment level, as libwebp's header carries it: a frame level
    // of 0 turns the filter off for every segment, so it must be 0 only when every segment is.
    // A fixed quantizer is one segment of complexity `beta = 0` (libwebp's `ResetAllMBInfo`).
    let level = plan.as_ref().map_or_else(
        |&q| quant::filter_level(q, 0, opts.filter_strength),
        |p| p.filter.into_iter().fold(0, u8::max),
    );
    let mut header = frame_header(
        dimensions.width(),
        dimensions.height(),
        base_q,
        opts.simple_filter,
        level,
        opts.filter_sharpness,
    );
    let segment_map = match plan {
        Ok(plan) => {
            header.quant.uv_dc_delta = plan.uv_dc_delta;
            header.quant.uv_ac_delta = plan.uv_ac_delta;
            let mut map = plan.map;
            if plan.count > 1 {
                // Delta mode, the quantizers against segment 0's, which is the frame's base, and
                // the filter levels against the frame level: the per-segment values libwebp
                // writes absolutely.
                let tree_probs = measured_segment_tree_probs(&map);
                // Every node measuring `255` means the map is not sent (libwebp's
                // `SetSegmentProbas`), so the decoder reads every macroblock as segment 0. That
                // happens not only for an all-zero map but whenever the macroblocks outside
                // segment 0 are about 1 in 510 or fewer, so those few must be moved to segment 0
                // here too (`ResetSegments`), or they would be quantized with a quantizer the
                // decoder never applies to them.
                let update_map = tree_probs != [255; 3];
                if !update_map {
                    map.fill(0);
                }
                header.segmentation = Segmentation {
                    enabled: true,
                    update_map,
                    abs_delta: false,
                    quantizer: plan.quant.map(|q| (i16::from(q) - i16::from(base_q)) as i8),
                    filter_strength: plan.filter.map(|f| (i16::from(f) - i16::from(level)) as i8),
                    tree_probs,
                };
            }
            map
        }
        Err(_) => vec![0; mb_rows * mb_cols],
    };
    header.token_partitions = opts.partitions.max(1);
    header.loop_filter.deltas = opts.loop_filter_deltas;
    (header, segment_map)
}

/// A frame decided and its modes written: what is left is its tokens and its loop filter.
struct CodedFrame {
    header: Vp8FrameHeader,
    records: Vec<MbRecord>,
    /// The reconstruction before the loop filter.
    recon: FrameBuffers,
    probs: CoeffProbs,
    filter_interior: Vec<bool>,
    is_bpred_map: Vec<bool>,
    /// The control partition.
    modes: Vec<u8>,
}

/// Decides and reconstructs every macroblock under `limit` and writes the control partition. The
/// frame's own header is `header` with what only the decided frame can tell it filled in.
fn code_frame(
    source: &SourcePlanes<'_>,
    dimensions: Dimensions,
    mut header: Vp8FrameHeader,
    segment_map: &[usize],
    quant: FrameQuant,
    opts: &EncodeOptions,
    limit: ModeLimit,
) -> CodedFrame {
    let tools = EFFORT_TABLE[opts.effort.level() as usize];
    let mut recon = FrameBuffers::new(dimensions.width(), dimensions.height());
    let seg_qf = segment_quant_factors(&header);
    let sns_strength = match quant {
        FrameQuant::Fixed(_) => 0,
        FrameQuant::Shaped(sns) => sns.strength.min(100),
    };
    let search = |trellis| {
        Decider::Search(Box::new(Search::new(
            *source,
            &seg_qf,
            sns_strength,
            trellis,
            limit,
        )))
    };
    let mut decider = match tools.search {
        ModeSearch::Sad(bpred) => Decider::Sad(SadDecider {
            src: *source,
            factors: &seg_qf,
            bpred,
            limit,
        }),
        ModeSearch::RateDistortion => search(false),
        ModeSearch::Trellis => search(true),
    };
    let refresh = refresh_interval(segment_map.len());

    let mut filter_interior = vec![false; recon.mb_cols * recon.mb_rows];
    let mut is_bpred_map = vec![false; recon.mb_cols * recon.mb_rows];
    // Pass 1 decides and reconstructs; nothing is written yet. A rate–distortion decision weighs
    // its bits under an estimate of the frame's probabilities, but what it settles on -- modes,
    // levels, and so every decoded pixel -- no longer depends on them, which is exactly why the
    // probabilities can be measured afterwards and still describe the stream that gets written.
    let mut records: Vec<MbRecord> = Vec::with_capacity(recon.mb_cols * recon.mb_rows);
    let mut counts = tokens::EMPTY_COUNTS;
    let mut above = vec![EntropyCtx::default(); recon.mb_cols];
    let mut above_bmodes = vec![[B_DC_PRED; 4]; recon.mb_cols];
    for mb_y in 0..recon.mb_rows {
        let mut left = EntropyCtx::default();
        let mut left_bmodes = [B_DC_PRED; 4];
        for mb_x in 0..recon.mb_cols {
            let mb = mb_y * recon.mb_cols + mb_x;
            let segment = segment_map[mb];
            let near = Neighbors {
                above: &above[mb_x],
                left: &left,
                above_bmodes: &above_bmodes[mb_x],
                left_bmodes: &left_bmodes,
            };
            let record = match &mut decider {
                Decider::Sad(sad) => sad.decide(&mut recon, mb_x, mb_y, segment, &near),
                Decider::Search(search) => search.decide(&mut recon, mb_x, mb_y, segment, &near),
            };
            let use_bpred = record.y_mode == B_PRED;
            filter_interior[mb] = use_bpred || !record.skip;
            is_bpred_map[mb] = use_bpred;
            if header.mb_no_skip_coeff && record.skip {
                clear_mb_context(&mut above[mb_x], &mut left, use_bpred);
            } else {
                let (above, levels) = (&mut above[mb_x], &record.levels);
                count_mb_tokens(&mut counts, above, &mut left, levels, use_bpred);
            }
            (above_bmodes[mb_x], left_bmodes) =
                bmode_propagation(use_bpred, record.wb_mode, &record.sub_modes);
            records.push(record);
            if let Decider::Search(search) = &mut decider
                && records.len().is_multiple_of(refresh)
            {
                search.set_probs(&optimize_coeff_probs(&counts));
            }
        }
    }

    // Between the passes: measure what pass 1 actually produced, so the header can describe it.
    if opts.autofilter {
        let frame = autofilter::Frame {
            source: [source.y, source.u, source.v],
            size: (dimensions.width() as usize, dimensions.height() as usize),
            segment_map,
            filter_interior: &filter_interior,
            is_bpred: &is_bpred_map,
        };
        let levels = autofilter::search(&recon, &header, &frame);
        autofilter::set_segment_levels(&mut header, levels);
    }
    if tools.measured_skip_prob {
        header.prob_skip_false = measured_skip_prob(&records);
    }
    let probs = if tools.two_pass_probs {
        optimize_coeff_probs(&counts)
    } else {
        tokens::DEFAULT_COEFF_PROBS
    };

    let modes = write_modes(&header, &probs, &records, recon.mb_cols);
    CodedFrame {
        header,
        records,
        recon,
        probs,
        filter_interior,
        is_bpred_map,
        modes,
    }
}

/// Writes the control partition: the frame header, which carries the probabilities the mode and
/// token bits are coded against, then every macroblock's segment, skip flag and modes.
fn write_modes(
    header: &Vp8FrameHeader,
    probs: &CoeffProbs,
    records: &[MbRecord],
    mb_cols: usize,
) -> Vec<u8> {
    let mut modes = BoolEncoder::new();
    header::write_frame_header(&mut modes, header, probs);
    let mut above_bmodes = vec![[B_DC_PRED; 4]; mb_cols];
    for row in records.chunks(mb_cols) {
        let mut left_bmodes = [B_DC_PRED; 4];
        for (above_bmodes, record) in above_bmodes.iter_mut().zip(row) {
            let use_bpred = record.y_mode == B_PRED;
            if header.segmentation.update_map {
                modes.put_tree(
                    MB_SEGMENT_TREE,
                    &header.segmentation.tree_probs,
                    record.segment,
                );
            }
            if header.mb_no_skip_coeff {
                modes.put_bool(header.prob_skip_false, record.skip);
            }
            modes.put_tree(
                prediction::KF_YMODE_TREE,
                &prediction::KF_YMODE_PROB,
                record.y_mode,
            );
            if use_bpred {
                write_bmodes(&mut modes, &record.sub_modes, above_bmodes, &left_bmodes);
            }
            modes.put_tree(
                prediction::KF_UV_MODE_TREE,
                &prediction::KF_UV_MODE_PROB,
                record.uv_mode,
            );
            (*above_bmodes, left_bmodes) =
                bmode_propagation(use_bpred, record.wb_mode, &record.sub_modes);
        }
    }
    modes.finish()
}

impl CodedFrame {
    /// Codes the tokens, filters the reconstruction, and joins the partitions into the bitstream.
    ///
    /// # Errors
    ///
    /// As [`encode_frame_filtered`].
    fn assemble(self, segment_map: &[usize]) -> Result<(Vec<u8>, FrameBuffers)> {
        let (header, mut recon) = (&self.header, self.recon);
        let n = header.token_partitions as usize;
        let mut residuals: Vec<BoolEncoder> = (0..n).map(|_| BoolEncoder::new()).collect();
        let mut above = vec![EntropyCtx::default(); recon.mb_cols];
        for (mb_y, row) in self.records.chunks(recon.mb_cols).enumerate() {
            let mut left = EntropyCtx::default();
            for (above, record) in above.iter_mut().zip(row) {
                let use_bpred = record.y_mode == B_PRED;
                if header.mb_no_skip_coeff && record.skip {
                    clear_mb_context(above, &mut left, use_bpred);
                } else {
                    let (enc, levels) = (&mut residuals[mb_y % n], &record.levels);
                    encode_mb_tokens(enc, above, &mut left, &self.probs, levels, use_bpred);
                }
            }
        }

        apply_loop_filter(
            &mut recon,
            &header.loop_filter,
            &header.segmentation,
            segment_map,
            &self.filter_interior,
            &self.is_bpred_map,
        );

        let token_parts: Vec<Vec<u8>> = residuals.into_iter().map(BoolEncoder::finish).collect();
        let mut out = Vec::new();
        let part0_len = u32::try_from(self.modes.len()).unwrap_or(u32::MAX);
        header::write_uncompressed_chunk(header, part0_len, &mut out)?;
        out.extend_from_slice(&self.modes);
        // The first N-1 token-partition sizes are stored as 3-byte little-endian prefixes (§9.5); the
        // last partition's size is implied by the remainder — which is why only the first N-1 are
        // bounded here.
        for part in &token_parts[..n - 1] {
            let len = token_partition_size(part.len())?;
            // The low three bytes of the little-endian `u32`, rather than three hand-cut shifts. The
            // shifted form put each byte in its own lane, where the operator has slack no test could
            // see: with every partition under 64 KiB the top byte is zero either way (#110). This is
            // `split_token_partitions`' read, spelled the same way round.
            out.extend_from_slice(&len.to_le_bytes()[..3]);
        }
        for part in &token_parts {
            out.extend_from_slice(part);
        }
        Ok((out, recon))
    }
}

/// The 3-byte little-endian size prefix for a non-final token partition (RFC 6386 §9.5).
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error when `len`
/// exceeds [`MAX_TOKEN_PARTITION_SIZE`], which the prefix cannot describe. Split out from the
/// writer so the ceiling is reachable from a test without building a 16 MiB partition.
fn token_partition_size(len: usize) -> Result<u32> {
    match u32::try_from(len) {
        Ok(len) if len <= MAX_TOKEN_PARTITION_SIZE => Ok(len),
        _ => Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "VP8: token partition exceeds the 3-byte size prefix",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vp8::decoder::decode_frame;
    use crate::vp8::frame::fixtures::{banded, chroma_dims, yuv420};

    /// The segmented stream is pinned byte for byte, because nothing else can see the segment
    /// each macroblock was assigned.
    ///
    /// `segment_map[mb_y * mb_cols + mb_x]` can be indexed with `mb_y / mb_cols` instead and every
    /// consistency check still passes (#110). The segment the encoder used is recorded in
    /// `MbRecord::segment` and transmitted from there, so the stream stays internally coherent:
    /// both decoders read the same declared map, agree with each other, and agree with the
    /// encoder's reconstruction. The loop filter does read the true map, and since issue #1205
    /// segments carry their own filter levels, but where two segments' levels agree that cannot
    /// separate them either.
    ///
    /// What changes is only *which quantizer each macroblock got* -- a worse encode that is still
    /// a valid one. That is the same blind spot the tiff codecs had, and it needs the same answer:
    /// assert the output, not its self-consistency.
    ///
    /// Re-pinning is expected when the encoder legitimately improves; the commit that moves this
    /// number says why. Same contract as `tests/default_bytes.rs`. Issue #1205 moved it 937 → 940
    /// bytes: the per-segment filter levels in the segment header, and the frame level
    /// `SetupFilterStrength` derives in place of `quantizer / 2`. Issue
    /// #1284 moved it 940 → 888: the default rung decides modes by rate and distortion.
    /// Pinned from the current encoder; see `segmented_stream_is_byte_stable`.
    const SEGMENTED_GOLDEN_LEN: usize = 888;
    /// FNV-1a over the same bytes.
    const SEGMENTED_GOLDEN_DIGEST: u64 = 9_385_936_169_653_104_268;

    /// `SetSegmentProbas`' rounding at each node, its untouched-node default, and a zero branch
    /// that is never taken measuring `0`.
    #[test]
    fn segment_tree_probs_are_measured_per_node() {
        assert_eq!(measured_segment_tree_probs(&[]), [255; 3]);
        // Counts 1/2/3/4: the root splits 3 from 7, its children 1 from 2 and 3 from 4.
        let map = [0, 1, 1, 2, 2, 2, 3, 3, 3, 3];
        assert_eq!(measured_segment_tree_probs(&map), [77, 85, 109]);
        // Only segment 2: the root's zero branch and segment 3 never occur; the {0, 1} node is
        // never reached.
        assert_eq!(measured_segment_tree_probs(&[2; 5]), [0, 255, 255]);
    }

    #[test]
    fn segmented_stream_is_byte_stable() {
        let sns = Sns {
            quality: 60,
            strength: 100,
        };
        // Banded content over four macroblock rows, so the segment genuinely varies by row.
        let (bits, _) =
            encode_frame_filtered(&banded(64, 64), sns, EncodeOptions::default()).expect("encode");

        let digest = bits.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        });
        assert_eq!(
            (bits.len(), digest),
            (SEGMENTED_GOLDEN_LEN, SEGMENTED_GOLDEN_DIGEST),
            "segmented encode drifted"
        );
    }

    #[test]
    fn token_prices_refresh_every_eighth_of_a_large_frame() {
        assert_eq!(refresh_interval(1), 96);
        assert_eq!(refresh_interval(8 * 97 - 1), 96);
        assert_eq!(refresh_interval(8 * 97), 97);
    }

    /// A frame of 256 macroblocks refreshes its token prices twice, which a smaller fixture never
    /// does. Prices only steer decisions, so nothing but the bytes shows whether they were
    /// refreshed.
    #[test]
    fn a_stream_with_refreshed_prices_is_byte_stable() {
        let texture =
            |x: usize, y: usize| ((x * x / 7 + y * 5 + x * y / 11) % 61 + x / 4 + 60) as u8;
        let y = (0..256 * 256).map(|i| texture(i % 256, i / 256)).collect();
        let yuv = yuv420(256, 256, y, vec![120; 128 * 128], vec![140; 128 * 128]);
        let (bits, _) = encode_frame_filtered(&yuv, 40, EncodeOptions::default()).expect("encode");
        let digest = bits.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        });
        assert_eq!(
            (bits.len(), digest),
            (14_628, 9_230_379_881_779_139_922),
            "encode drifted"
        );
    }

    /// Position-weighted checksum: changes if any value *or* its index changes, so it pins both the
    /// magnitudes and the layout of a coefficient block in a single comparison.
    fn weighted_checksum(values: impl IntoIterator<Item = i16>) -> i64 {
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i as i64 + 1) * i64::from(v))
            .sum()
    }

    #[test]
    fn quantize_luma_pins_transform_and_quantization() {
        // A fixed source macroblock and (varying) prediction, quantized at a known factor. fdct +
        // fwht + per-band quantize are deterministic, so the exact Y2/AC levels pin the sub-block
        // indexing (`i % 4`, `i / 4`), the block and prediction read offsets, and the residual
        // subtraction — none of which a symmetric encode→decode round-trip can catch.
        let mut src = [0u8; 1024]; // a 32×32 plane, so a non-zero macroblock position is exercised
        for (i, s) in src.iter_mut().enumerate() {
            *s = ((i * 13 + 7) % 251) as u8;
        }
        let mut pred = [0u8; 256];
        for (i, p) in pred.iter_mut().enumerate() {
            *p = ((i * 7 + 17) % 251) as u8;
        }
        let qf = QuantFactors::new(16, &QuantIndices::default());
        let mut levels = MbLevels::default();
        // Quantize macroblock (1, 1) so the `mb_x * 16` and `mb_y * 16` read offsets are non-zero.
        quantize_luma(&src, 32, 1, 1, &pred, &qf, &mut levels);
        assert_eq!(weighted_checksum(levels.y2), 707);
        assert_eq!(weighted_checksum(levels.y.into_iter().flatten()), -22284);
    }

    #[test]
    fn quantize_chroma_pins_transform_and_quantization() {
        // Same idea for the four chroma sub-blocks: the exact levels pin the prediction read offset.
        let mut src = [0u8; 64];
        for (i, s) in src.iter_mut().enumerate() {
            *s = ((i * 11 + 5) % 251) as u8;
        }
        let mut pred = [0u8; 64];
        for (i, p) in pred.iter_mut().enumerate() {
            *p = ((i * 5 + 3) % 251) as u8;
        }
        let qf = QuantFactors::new(16, &QuantIndices::default());
        let levels = quantize_chroma(&src, 8, 0, 0, &pred, &qf);
        assert_eq!(weighted_checksum(levels.into_iter().flatten()), -1085);
    }

    #[test]
    fn encode_bpred_luma_pins_residual() {
        // The per-subblock residual (source minus the chosen submode prediction) feeds these levels;
        // flipping the subtraction to addition changes the coefficients.
        let mut recon = FrameBuffers::new(16, 16);
        let mut src = [0u8; 256];
        for (i, s) in src.iter_mut().enumerate() {
            *s = ((i * 11 + 3) % 251) as u8;
        }
        let qf = QuantFactors::new(12, &QuantIndices::default());
        let (_, levels, _) = encode_bpred_luma(&mut recon, &src, 16, 0, 0, &qf, &[0; 4]);
        assert_eq!(weighted_checksum(levels.into_iter().flatten()), -3083);
    }

    #[test]
    fn frame_header_carries_quant_index_and_filter_type() {
        // The minimal key-frame header must carry the requested base quantizer and filter type:
        // deleting either struct field would silently fall back to the default (y_ac 0 / normal).
        let simple = frame_header(176, 144, 100, true, 20, 3);
        assert_eq!(
            simple.quant.y_ac, 100,
            "base quantizer index must be stored"
        );
        assert!(
            simple.loop_filter.simple,
            "the simple-filter request must be stored"
        );
        assert_eq!(
            (simple.loop_filter.level, simple.loop_filter.sharpness),
            (20, 3)
        );
        assert!(
            !frame_header(176, 144, 100, false, 20, 3).loop_filter.simple,
            "a normal-filter request must not set the simple flag"
        );
        // Sharpness is a 3-bit field: a larger request saturates rather than wrapping.
        assert_eq!(
            frame_header(16, 16, 0, false, 0, 8).loop_filter.sharpness,
            7
        );
        assert_eq!(
            frame_header(16, 16, 0, false, 0, 7).loop_filter.sharpness,
            7
        );
    }

    #[test]
    fn interior_edges_filter_on_coefficients_not_only_bpred() {
        // A gentle quadratic bowl: smooth enough that whole-block prediction is chosen (not B_PRED)
        // yet curved enough to leave a residual, so macroblocks carry coefficients. The §15.1 rule
        // then filters their interior subblock edges (`use_bpred || mb_has_coeffs`); `||` flipped to
        // `&&` would skip it for these non-B_PRED macroblocks, desyncing the encoder reconstruction
        // from the decoder. (A strong filter level — q = 40 — makes the divergence observable.)
        let (w, h) = (32u32, 32u32);
        let y: Vec<u8> = (0..(w * h) as usize)
            .map(|i| {
                let (x, yy) = (i % w as usize, i / w as usize);
                (128 + (x * x + yy * yy) / 64) as u8
            })
            .collect();
        let (cw, ch) = chroma_dims(w, h);
        let yuv = yuv420(w, h, y, vec![128; cw * ch], vec![128; cw * ch]);
        let (bits, recon) = encode_frame_filtered(&yuv, 40, EncodeOptions::default())
            .expect("fixture fits the partition-size fields");
        let dec = decode_frame(&bits).expect("decode");
        assert_eq!(
            recon.to_yuv420().unwrap().planes()[0],
            dec.to_yuv420().unwrap().planes()[0]
        );
    }

    /// The 3-byte size prefix (RFC 6386 §9.5) tops out at 16 MiB - 1, and the writer packs the
    /// value into exactly those three bytes — so a length one past the ceiling would be written
    /// truncated, pointing the decoder at a boundary that is not there. Both sides of the edge are
    /// pinned, and the constant is checked against the field it describes rather than against
    /// itself.
    #[test]
    fn token_partition_size_stops_at_the_three_byte_prefix() {
        // The ceiling is what three little-endian bytes can hold, derived independently.
        assert_eq!(
            MAX_TOKEN_PARTITION_SIZE,
            u32::from_le_bytes([0xFF, 0xFF, 0xFF, 0])
        );
        assert_eq!(token_partition_size(0).expect("empty"), 0);
        let max = MAX_TOKEN_PARTITION_SIZE as usize;
        assert_eq!(
            token_partition_size(max).expect("the ceiling"),
            MAX_TOKEN_PARTITION_SIZE
        );
        let err = token_partition_size(max + 1).expect_err("one past the ceiling");
        assert!(
            err.to_string().contains("token partition"),
            "unexpected error: {err}"
        );
        // And a length that does not even fit `u32` is the same refusal, not a wrapped success.
        let err = token_partition_size(usize::MAX).expect_err("absurd length");
        assert!(err.to_string().contains("token partition"));
    }

    /// The probability optimizer only adopts a measured value when it pays for its own update
    /// record: the "yes, update" flag plus eight literal bits, which is 2048 cost units on top of
    /// re-coding every token. That trade is the entire point of the function, so it is pinned at
    /// its boundary from both sides — a context whose saving clears the record cost adopts, and an
    /// otherwise identical context whose saving does not clear it keeps the default.
    ///
    /// Both cases use one context of the frame, and the counts are chosen so the *only* thing
    /// separating them is the size of the saving; a mis-sized record cost, or an adopt/reject
    /// comparison that admits ties, moves one of them.
    #[test]
    fn probability_updates_must_pay_for_their_own_record() {
        /// Cost, in 1/256 bit, of coding `zeros`/`ones` at probability `p`.
        fn coding_cost(zeros: u64, ones: u64, p: u8) -> u64 {
            zeros * u64::from(bit_cost(false, p)) + ones * u64::from(bit_cost(true, p))
        }
        // Find a context whose default probability is far from an even split, so a measured 50/50
        // has something to save.
        let (plane, band, ctx, node) = (0, 1, 0, 0);
        let old = tokens::DEFAULT_COEFF_PROBS[plane][band][ctx][node];
        let update_prob = tokens::COEFF_UPDATE_PROBS[plane][band][ctx][node];
        // Saving of the measured probability over the default, at an even split of `n` each way.
        let saving = |n: u64| -> i64 {
            let new = 127u8;
            let keep = coding_cost(n, n, old) + u64::from(bit_cost(false, update_prob));
            let adopt = coding_cost(n, n, new) + u64::from(bit_cost(true, update_prob)) + 8 * 256;
            keep as i64 - adopt as i64
        };
        // Grow the count until adopting is worth it; `n - 1` is then the last count that is not.
        let mut n = 1u64;
        while saving(n) <= 0 && n < 1 << 20 {
            n += 1;
        }
        assert!(n > 1, "the boundary must be interior to the search");
        let mut counts: tokens::CoeffCounts = tokens::EMPTY_COUNTS;

        // Just over the boundary: adopted.
        counts[plane][band][ctx][node] = [n as u32, n as u32];
        assert_eq!(
            optimize_coeff_probs(&counts)[plane][band][ctx][node],
            127,
            "a saving that clears the update record must be adopted"
        );

        // Just under it: the default survives.
        counts[plane][band][ctx][node] = [(n - 1) as u32, (n - 1) as u32];
        assert_eq!(
            optimize_coeff_probs(&counts)[plane][band][ctx][node],
            old,
            "a saving that does not clear the update record must be rejected"
        );
    }

    /// Both `B_PRED` decisions are inequalities, and an inequality is only pinned by the value
    /// that sits exactly on it. The gate admits a macroblock whose whole-block prediction misses
    /// by *more* than the per-pixel threshold, and the 4x4 mode wins only by coming in *under*
    /// the whole-block cost — a tie keeps the whole-block mode, which is cheaper to signal.
    #[test]
    fn bpred_decisions_are_strict_at_their_thresholds() {
        let threshold = BPRED_GATE_SAD_PER_PIXEL * 256;
        assert!(!bpred_gate_admits(threshold - 1));
        assert!(
            !bpred_gate_admits(threshold),
            "the threshold itself is not admitted"
        );
        assert!(bpred_gate_admits(threshold + 1));

        // A tie goes to the whole-block mode.
        let wb = 5_000;
        assert!(bpred_beats_whole_block(wb - BPRED_SAD_PENALTY - 1, wb));
        assert!(
            !bpred_beats_whole_block(wb - BPRED_SAD_PENALTY, wb),
            "an exact tie must keep the whole-block mode"
        );
        assert!(!bpred_beats_whole_block(wb - BPRED_SAD_PENALTY + 1, wb));
    }

    /// A saving that exactly equals the update record's cost is not a saving: the record buys
    /// nothing and the default survives. The optimizer's comparison is strict for that reason, and
    /// a tie is the only input that tells a strict comparison from a permissive one.
    ///
    /// The tie is solved for rather than hardcoded — at an even split the measured probability is
    /// 127, whose per-event cost is exactly 256 either way, so the boundary count is
    /// `(update_yes + record - update_no) / (default_cost - 512)` wherever that divides exactly.
    /// If a future probability table leaves no context with an exact solution the search says so
    /// instead of passing vacuously.
    #[test]
    fn a_probability_update_that_exactly_breaks_even_is_not_taken() {
        const RECORD: u64 = 8 * 256;
        let mut solved = None;
        'search: for plane in 0..tokens::PLANE_TYPES {
            for band in 0..tokens::COEFF_BANDS {
                for ctx in 0..3 {
                    for node in 0..tokens::ENTROPY_NODES {
                        let old = tokens::DEFAULT_COEFF_PROBS[plane][band][ctx][node];
                        if old == 127 {
                            continue;
                        }
                        let up = tokens::COEFF_UPDATE_PROBS[plane][band][ctx][node];
                        let per_event_old =
                            u64::from(bit_cost(false, old)) + u64::from(bit_cost(true, old));
                        // The measured 127 costs exactly one bit each way: 256 + 256.
                        let Some(gain) = per_event_old.checked_sub(512) else {
                            continue;
                        };
                        if gain == 0 {
                            continue;
                        }
                        let need =
                            u64::from(bit_cost(true, up)) + RECORD - u64::from(bit_cost(false, up));
                        if need.is_multiple_of(gain)
                            && need / gain > 0
                            && need / gain < u64::from(u32::MAX)
                        {
                            solved = Some((plane, band, ctx, node, old, (need / gain) as u32));
                            break 'search;
                        }
                    }
                }
            }
        }
        let (plane, band, ctx, node, old, n) =
            solved.expect("some context must admit an exact break-even count");

        let mut counts: tokens::CoeffCounts = tokens::EMPTY_COUNTS;
        counts[plane][band][ctx][node] = [n, n];
        assert_eq!(
            optimize_coeff_probs(&counts)[plane][band][ctx][node],
            old,
            "breaking even must keep the default, not spend a record to buy nothing"
        );
        // One event more and the saving is real, so the same context does adopt — which is what
        // shows the tie above is the boundary and not simply an unreachable context.
        counts[plane][band][ctx][node] = [n + 1, n + 1];
        assert_eq!(
            optimize_coeff_probs(&counts)[plane][band][ctx][node],
            127,
            "one event past break-even must adopt"
        );
    }

    /// The probability optimizer accumulates frame-wide token tallies, so its cost arithmetic must
    /// survive counts a large frame really produces. A 4000x4000 encode puts well over two million
    /// events into a single hot context, and at `bit_cost`'s maximum of 2048 units each the product
    /// leaves `u32` — which used to abort the encode under overflow checks (and silently invert the
    /// adopt/reject decision without them). Driving one context past that boundary pins the `u64`
    /// accumulator without needing a sixteen-megapixel fixture.
    #[test]
    fn probability_costs_survive_large_frame_counts() {
        // Above u32::MAX / 2048, so any context whose default probability is extreme overflows.
        const HUGE: u32 = 4_000_000;
        let mut counts: tokens::CoeffCounts = tokens::EMPTY_COUNTS;
        for plane in counts.iter_mut() {
            for band in plane.iter_mut() {
                for ctx in band.iter_mut() {
                    for node in ctx.iter_mut() {
                        *node = [HUGE, HUGE];
                    }
                }
            }
        }
        let probs = optimize_coeff_probs(&counts);
        // Every context saw an even split, so the measured probability is 127 wherever adopting it
        // pays for the update record — and nothing may be left at a wildly mispredicting default.
        assert!(
            probs
                .iter()
                .flatten()
                .flatten()
                .flatten()
                .any(|&p| p == 127),
            "an even split must be adopted somewhere"
        );
        // The counts are symmetric, so no adopted value may sit outside the codable range.
        assert!(probs.iter().flatten().flatten().flatten().all(|&p| p >= 1));
    }
}

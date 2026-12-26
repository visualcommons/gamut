//! Rate–distortion macroblock decisions: libwebp 1.5.0's `PickBestIntra16`, `PickBestIntra4`,
//! `PickBestUV` and `TrellisQuantizeBlock` (`src/enc/quant_enc.c`).
//!
//! Every candidate mode is coded for real — predicted, transformed, quantized and reconstructed —
//! and scored as `lambda · (R + H) + 256 · (D + SD)`: `R` the exact cost of its coefficient
//! tokens ([`LevelCosts`]), `H` the cost of signalling the mode, `D` the squared error of the
//! reconstruction, and `SD` a spectral distortion that penalises losing texture even where the
//! squared error is low. The `lambda`s follow the square of the segment's quantizer step.
//!
//! Chroma DC is coarse and its steps show as colour bands, so each chroma block's DC quantization
//! error is diffused into the blocks to its right and below (`CorrectDCValues`), across macroblocks
//! too.
//!
//! Tokens are priced under a running estimate of the frame's coefficient probabilities, which the
//! encoder refreshes as it goes. The estimate only steers decisions: the stream stays exact
//! whatever it is.

use gamut_dsp::math::round_div_nearest;

use super::cost::{LevelCosts, bit_cost, tree_cost};
use super::encoder::{MbRecord, read_block};
use super::frame::{EntropyCtx, MbLevels, bmode_context, mb_has_coeffs};
use super::mode_limit::ModeLimit;
use super::prediction::{self, B_DC_PRED, B_PRED, B_TM_PRED, DC_PRED, NUM_BMODES};
use super::quant::{self, MatrixKind, QuantFactors, QuantMatrix};
use super::reconstruct::{
    FrameBuffers, above_right_source, predict_chroma, predict_luma, reconstruct_chroma,
    reconstruct_luma, sub_pred, subblock_neighbors, write_block,
};
use super::tokens::{self, CoeffProbs};
use super::transform::{fdct4x4, fwht4x4, idct4x4};

/// The distortion multiplier every score uses (`RD_DISTO_MULT`).
const DISTORTION_MULTIPLIER: i64 = 256;
/// Nonzero AC levels up to which a `B_PRED` subblock counts as flat (`FLATNESS_LIMIT_I4`).
const FLATNESS_LIMIT_I4: usize = 3;
/// Nonzero AC levels up to which a macroblock's chroma counts as flat (`FLATNESS_LIMIT_UV`).
const FLATNESS_LIMIT_UV: usize = 2;
/// Rate charged per flat block to a directional mode (`FLATNESS_PENALTY`): about half a bit,
/// which keeps flat areas from being predicted by a mode that only fits their noise.
const FLATNESS_PENALTY: u32 = 140;
/// Spectral-distortion weight of each transform coefficient, raster order (`kWeightY`).
const SPECTRAL_WEIGHTS: [i32; 16] = [38, 32, 20, 9, 32, 28, 17, 7, 20, 17, 10, 4, 9, 7, 4, 2];
/// Trellis distortion weight of each coefficient, raster order (`kWeightTrellis`).
const TRELLIS_WEIGHTS: [i64; 16] = [30, 27, 19, 11, 27, 24, 17, 10, 19, 17, 12, 8, 11, 10, 8, 6];

/// One segment's quantizers and Lagrange multipliers (`SetupMatrices`).
struct SegmentParams {
    factors: QuantFactors,
    y1: QuantMatrix,
    y2: QuantMatrix,
    uv: QuantMatrix,
    /// Whole-block luma modes against each other.
    lambda_i16: i64,
    /// `B_PRED` submodes against each other.
    lambda_i4: i64,
    /// Chroma modes against each other.
    lambda_uv: i64,
    /// Whole-block luma against `B_PRED`.
    lambda_mode: i64,
    trellis_i16: i64,
    trellis_i4: i64,
    /// Spectral-distortion strength, in 256ths.
    spectral: i64,
}

impl SegmentParams {
    fn new(factors: QuantFactors, sns_strength: u8) -> Self {
        let y1 = QuantMatrix::new(factors.y1_dc, factors.y1_ac, MatrixKind::Luma);
        let y2 = QuantMatrix::new(factors.y2_dc, factors.y2_ac, MatrixKind::LumaDc);
        let uv = QuantMatrix::new(factors.uv_dc, factors.uv_ac, MatrixKind::Chroma);
        let (q_i4, q_i16, q_uv) = (y1.average(), y2.average(), uv.average());
        // libwebp floors every multiplier at 1; the ones without a floor here cannot reach 0, the
        // finest luma and Y2 factors being 4 and 8.
        Self {
            factors,
            y1,
            y2,
            uv,
            lambda_i16: 3 * q_i16 * q_i16,
            lambda_i4: (3 * q_i4 * q_i4 / 128).max(1),
            lambda_uv: (3 * q_uv * q_uv / 64).max(1),
            lambda_mode: (q_i4 * q_i4 / 128).max(1),
            trellis_i16: q_i16 * q_i16 / 4,
            trellis_i4: 7 * q_i4 * q_i4 / 8,
            spectral: (i64::from(sns_strength) * q_i4 / 32).max(1),
        }
    }
}

/// What one candidate costs and how far it is from the source.
#[derive(Clone, Copy, Default)]
struct Score {
    /// Squared error plus spectral distortion.
    distortion: i64,
    /// Mode and coefficient bits, in 1/256 of a bit.
    rate: u32,
}

impl Score {
    fn weigh(self, lambda: i64) -> i64 {
        i64::from(self.rate) * lambda + DISTORTION_MULTIPLIER * self.distortion
    }

    /// Whether this score replaces `best`. A tie keeps the candidate tried first.
    fn beats(self, best: Self, lambda: i64) -> bool {
        self.weigh(lambda) < best.weigh(lambda)
    }
}

/// The padded source planes and their strides.
#[derive(Clone, Copy)]
pub(super) struct SourcePlanes<'a> {
    pub(super) y: &'a [u8],
    pub(super) u: &'a [u8],
    pub(super) v: &'a [u8],
    pub(super) y_stride: usize,
    pub(super) c_stride: usize,
}

/// The already coded neighbours a macroblock's bits are priced against.
pub(super) struct Neighbors<'a> {
    pub(super) above: &'a EntropyCtx,
    pub(super) left: &'a EntropyCtx,
    /// The submodes along the bottom of the macroblock above.
    pub(super) above_bmodes: &'a [usize; 4],
    /// The submodes along the right of the macroblock to the left.
    pub(super) left_bmodes: &'a [usize; 4],
}

/// Chroma DC quantization error waiting to be diffused into the next macroblock, halved, as
/// `[plane][subblock row or column]`.
type DcErrors = [[i32; 2]; 2];

/// A frame's rate–distortion search: its source, its segments, and the current bit prices.
pub(super) struct Search<'a> {
    src: SourcePlanes<'a>,
    segments: [SegmentParams; 4],
    costs: LevelCosts,
    /// `[above][left][submode]` signalling costs.
    bmode_costs: Vec<[[u32; NUM_BMODES]; NUM_BMODES]>,
    trellis: bool,
    limit: ModeLimit,
    /// The errors each macroblock column hands down.
    above_errors: Vec<DcErrors>,
    /// The errors the macroblock to the left hands on.
    left_errors: DcErrors,
}

/// A `B_PRED` macroblock that beat its whole-block rival.
struct BpredChoice {
    sub_modes: [usize; 16],
    levels: [[i16; 16]; 16],
}

impl<'a> Search<'a> {
    /// A search over `src` at the segments' dequantization `factors`. `trellis` chooses every luma
    /// level outside Y2 by trellis instead of by rounding, and `limit` bounds the modes.
    pub(super) fn new(
        src: SourcePlanes<'a>,
        factors: &[QuantFactors; 4],
        sns_strength: u8,
        trellis: bool,
        limit: ModeLimit,
    ) -> Self {
        let bmode_costs = prediction::KF_BMODE_PROB
            .iter()
            .map(|above| {
                core::array::from_fn(|left| {
                    core::array::from_fn(|mode| {
                        tree_cost(prediction::BMODE_TREE, &above[left], mode)
                    })
                })
            })
            .collect();
        Self {
            src,
            segments: factors.map(|f| SegmentParams::new(f, sns_strength)),
            costs: LevelCosts::new(&tokens::DEFAULT_COEFF_PROBS),
            bmode_costs,
            trellis,
            limit,
            above_errors: vec![DcErrors::default(); src.c_stride / 8],
            left_errors: DcErrors::default(),
        }
    }

    /// Prices tokens under `probs` from here on.
    pub(super) fn set_probs(&mut self, probs: &CoeffProbs) {
        self.costs = LevelCosts::new(probs);
    }

    /// Decides macroblock `(mb_x, mb_y)` of `segment` and leaves its reconstruction in `recon`
    /// (`VP8Decimate`). Macroblocks are decided in raster order: the chroma DC errors carry over.
    pub(super) fn decide(
        &mut self,
        recon: &mut FrameBuffers,
        mb_x: usize,
        mb_y: usize,
        segment: usize,
        near: &Neighbors<'_>,
    ) -> MbRecord {
        let params = &self.segments[segment];
        let (wb_mode, wb_levels, wb_score) = self.pick_whole_block(recon, mb_x, mb_y, params, near);
        let bpred = self.pick_bpred(recon, mb_x, mb_y, params, near, wb_score);
        let (y_mode, sub_modes, mut levels) = match bpred {
            Some(choice) => {
                let levels = MbLevels {
                    y: choice.levels,
                    ..MbLevels::default()
                };
                (B_PRED, choice.sub_modes, levels)
            }
            None => {
                // The losing candidates scribbled over the macroblock.
                let pred = predict_luma(recon, mb_x, mb_y, wb_mode);
                reconstruct_luma(recon, mb_x, mb_y, &pred, &wb_levels, &params.factors);
                (wb_mode, [B_DC_PRED; 16], wb_levels)
            }
        };
        if mb_x == 0 {
            self.left_errors = DcErrors::default();
        }
        let (uv_mode, [u, v], errors) = self.pick_chroma(recon, mb_x, mb_y, params, near);
        (self.above_errors[mb_x], self.left_errors) = errors;
        (levels.u, levels.v) = (u, v);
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

    /// The best whole-block luma mode, its levels, and its score against `B_PRED`
    /// (`PickBestIntra16`).
    fn pick_whole_block(
        &self,
        recon: &mut FrameBuffers,
        mb_x: usize,
        mb_y: usize,
        params: &SegmentParams,
        near: &Neighbors<'_>,
    ) -> (usize, MbLevels, i64) {
        let (x, y, stride) = (mb_x * 16, mb_y * 16, self.src.y_stride);
        let source: [[i16; 16]; 16] =
            core::array::from_fn(|i| read_block(self.src.y, stride, x + i % 4 * 4, y + i / 4 * 4));
        let spectra = source.map(|b| spectrum(&b));
        // Starts as whether the source is one flat colour and stays set only while every mode so
        // far left no AC level at all.
        let mut flat = source.iter().flatten().all(|&p| p == source[0][0]);
        let mut candidate = |mode: usize| {
            let pred = predict_luma(recon, mb_x, mb_y, mode);
            let levels = self.quantize_whole_block(&source, &pred, params, near);
            reconstruct_luma(recon, mb_x, mb_y, &pred, &levels, &params.factors);
            let (mut squared, mut spectral) = (0, 0);
            for i in 0..16 {
                let coded = read_block(&recon.y, stride, x + i % 4 * 4, y + i / 4 * 4);
                squared += squared_error(&source[i], &coded);
                spectral += spectral_distortion(spectra[i], &coded);
            }
            let mut distortion = squared + weigh_spectral(params.spectral, spectral);
            flat = flat && nonzero_ac(&levels.y) == 0;
            if flat {
                // Banding is most visible on a flat macroblock, so distortion counts double.
                distortion *= 2;
            }
            let mode_cost = tree_cost(prediction::KF_YMODE_TREE, &prediction::KF_YMODE_PROB, mode);
            let rate = mode_cost + self.whole_block_cost(&levels, near);
            (mode, levels, Score { distortion, rate })
        };
        let mut best = candidate(DC_PRED);
        for &mode in self.limit.dc_rivals() {
            let rival = candidate(mode);
            if rival.2.beats(best.2, params.lambda_i16) {
                best = rival;
            }
        }
        let (mode, levels, score) = best;
        (mode, levels, score.weigh(params.lambda_mode))
    }

    /// Transforms and quantizes a whole-block luma residual into Y2 and AC levels
    /// (`ReconstructIntra16`).
    fn quantize_whole_block(
        &self,
        source: &[[i16; 16]; 16],
        pred: &[u8; 256],
        params: &SegmentParams,
        near: &Neighbors<'_>,
    ) -> MbLevels {
        let coeffs: [[i16; 16]; 16] = core::array::from_fn(|i| {
            fdct4x4(&residual(
                &source[i],
                &sub_pred(pred, 16, i % 4 * 4, i / 4 * 4),
            ))
        });
        let y2 = fwht4x4(&core::array::from_fn(|i| coeffs[i][0]));
        let (mut above, mut left) = (near.above.y, near.left.y);
        MbLevels {
            y2: params.y2.quantize(&y2, 0),
            y: core::array::from_fn(|i| {
                let (r, c) = (i / 4, i % 4);
                let ctx = usize::from(above[c]) + usize::from(left[r]);
                let levels =
                    self.quantize_block(&coeffs[i], 0, ctx, &params.y1, params.trellis_i16);
                (above[c], left[r]) = (has_coeffs(&levels), has_coeffs(&levels));
                levels
            }),
            ..MbLevels::default()
        }
    }

    /// The token cost of a whole-block macroblock's Y2 and luma blocks (`VP8GetCostLuma16`).
    fn whole_block_cost(&self, levels: &MbLevels, near: &Neighbors<'_>) -> u32 {
        let y2_ctx = usize::from(near.above.y2) + usize::from(near.left.y2);
        let (mut above, mut left) = (near.above.y, near.left.y);
        self.costs.block(&levels.y2, 1, y2_ctx)
            + self.plane_cost(&levels.y, 0, &mut above, &mut left)
    }

    /// The token cost of a plane's `N × N` blocks, threading the non-zero contexts through them.
    fn plane_cost<const N: usize>(
        &self,
        blocks: &[[i16; 16]],
        plane: usize,
        above: &mut [bool; N],
        left: &mut [bool; N],
    ) -> u32 {
        let mut cost = 0;
        for (i, block) in blocks.iter().enumerate() {
            let (r, c) = (i / N, i % N);
            let ctx = usize::from(above[c]) + usize::from(left[r]);
            cost += self.costs.block(block, plane, ctx);
            (above[c], left[r]) = (has_coeffs(block), has_coeffs(block));
        }
        cost
    }

    /// The best submode of every subblock, reconstructed in place, or `None` as soon as the
    /// running score reaches `rival` or the submodes outgrow the frame's [`ModeLimit`]
    /// (`PickBestIntra4`, whose `max_i4_header_bits_` is the same cap).
    fn pick_bpred(
        &self,
        recon: &mut FrameBuffers,
        mb_x: usize,
        mb_y: usize,
        params: &SegmentParams,
        near: &Neighbors<'_>,
        rival: i64,
    ) -> Option<BpredChoice> {
        let cap = self.limit.bpred_cap()?;
        let stride = self.src.y_stride;
        let above_right = above_right_source(recon, mb_x, mb_y);
        let (mut above, mut left) = (near.above.y, near.left.y);
        let mut sub_modes = [B_DC_PRED; 16];
        let mut levels = [[0; 16]; 16];
        // The bit that says `B_PRED`.
        let mut total = Score {
            distortion: 0,
            rate: bit_cost(false, prediction::KF_YMODE_PROB[0]),
        };
        let mut mode_rate = 0;
        for i in 0..16 {
            let (r, c) = (i / 4, i % 4);
            let (x, y) = (mb_x * 16 + c * 4, mb_y * 16 + r * 4);
            let edges = subblock_neighbors(recon, x, y, c, &above_right);
            let source = read_block(self.src.y, stride, x, y);
            let (a, l) = bmode_context(&sub_modes, near.above_bmodes, near.left_bmodes, i);
            let ctx = usize::from(above[c]) + usize::from(left[r]);
            let mode_costs = &self.bmode_costs[a][l];
            let best = self.pick_submode(&source, &edges, mode_costs, ctx, params);
            write_block(&mut recon.y, stride, x, y, &best.coded, &[0; 16]);
            sub_modes[i] = best.mode;
            levels[i] = best.levels;
            (above[c], left[r]) = (has_coeffs(&best.levels), has_coeffs(&best.levels));
            total.distortion += best.score.distortion;
            total.rate += best.score.rate;
            mode_rate += mode_costs[best.mode];
            if mode_rate > cap || total.weigh(params.lambda_mode) >= rival {
                return None;
            }
        }
        Some(BpredChoice { sub_modes, levels })
    }

    /// The best submode of one subblock.
    fn pick_submode(
        &self,
        source: &[i16; 16],
        (above, left, corner): &([u8; 8], [u8; 4], u8),
        mode_costs: &[u32; NUM_BMODES],
        ctx: usize,
        params: &SegmentParams,
    ) -> Submode {
        let source_spectrum = spectrum(source);
        let candidate = |mode: usize| {
            let pred = prediction::subblock_predict(mode, above, left, *corner).map(i16::from);
            let coeffs = fdct4x4(&residual(source, &pred));
            let levels = self.quantize_block(&coeffs, 3, ctx, &params.y1, params.trellis_i4);
            let coded = decode_block(&pred, &levels, &params.y1.factor);
            let spectral = spectral_distortion(source_spectrum, &coded);
            let flatness = match mode {
                B_DC_PRED => 0,
                _ if nonzero_ac(&[levels]) <= FLATNESS_LIMIT_I4 => FLATNESS_PENALTY,
                _ => 0,
            };
            Submode {
                mode,
                levels,
                coded,
                score: Score {
                    distortion: squared_error(source, &coded)
                        + weigh_spectral(params.spectral, spectral),
                    rate: mode_costs[mode] + flatness + self.costs.block(&levels, 3, ctx),
                },
            }
        };
        let mut best = candidate(B_DC_PRED);
        for mode in B_TM_PRED..NUM_BMODES {
            let rival = candidate(mode);
            if rival.score.beats(best.score, params.lambda_i4) {
                best = rival;
            }
        }
        best
    }

    /// The best chroma mode and its U and V levels, reconstructed in place (`PickBestUV`).
    fn pick_chroma(
        &self,
        recon: &mut FrameBuffers,
        mb_x: usize,
        mb_y: usize,
        params: &SegmentParams,
        near: &Neighbors<'_>,
    ) -> (usize, [[[i16; 16]; 4]; 2], (DcErrors, DcErrors)) {
        let stride = self.src.c_stride;
        let at = |i: usize| (mb_x * 8 + i % 2 * 4, mb_y * 8 + i / 2 * 4);
        let source = [self.src.u, self.src.v].map(|plane| {
            core::array::from_fn::<_, 4, _>(|i| read_block(plane, stride, at(i).0, at(i).1))
        });
        let contexts = [(near.above.u, near.left.u), (near.above.v, near.left.v)];
        let candidate = |mode: usize| {
            let mode_cost = tree_cost(
                prediction::KF_UV_MODE_TREE,
                &prediction::KF_UV_MODE_PROB,
                mode,
            );
            let mut score = Score {
                distortion: 0,
                rate: mode_cost,
            };
            let mut levels = [[[0; 16]; 4]; 2];
            let mut errors = (DcErrors::default(), DcErrors::default());
            for (p, plane) in [&recon.u, &recon.v].into_iter().enumerate() {
                let pred = predict_chroma(plane, stride, mb_x, mb_y, mode);
                let (mut above, mut left) = contexts[p];
                let (mut down, mut right) = (self.above_errors[mb_x][p], self.left_errors[p]);
                for i in 0..4 {
                    let (r, c) = (i / 2, i % 2);
                    let pred = sub_pred(&pred, 8, c * 4, r * 4);
                    let mut coeffs = fdct4x4(&residual(&source[p][i], &pred));
                    let ctx = usize::from(above[c]) + usize::from(left[r]);
                    // Never by trellis: libwebp ships its chroma trellis disabled (`DO_TRELLIS_UV`).
                    coeffs[0] += ((7 * down[c] + 8 * right[r]) >> 3) as i16;
                    let block = params.uv.quantize(&coeffs, 0);
                    let error =
                        i32::from(coeffs[0] - quant::dequantize(block[0], params.uv.factor[0]))
                            >> 1;
                    (down[c], right[r]) = (error, error);
                    (above[c], left[r]) = (has_coeffs(&block), has_coeffs(&block));
                    score.rate += self.costs.block(&block, 2, ctx);
                    // No spectral term: on chroma it tends to flatten areas.
                    let coded = decode_block(&pred, &block, &params.uv.factor);
                    score.distortion += squared_error(&source[p][i], &coded);
                    levels[p][i] = block;
                }
                // The corner block's error is split, a quarter down and the rest right.
                let corner = down[1];
                right[1] = (3 * corner) >> 2;
                down[1] = corner - right[1];
                (errors.0[p], errors.1[p]) = (down, right);
            }
            if mode != DC_PRED && nonzero_ac(levels.as_flattened()) <= FLATNESS_LIMIT_UV {
                score.rate += FLATNESS_PENALTY * 8;
            }
            (mode, levels, score, errors)
        };
        let mut best = candidate(DC_PRED);
        for &mode in self.limit.dc_rivals() {
            let rival = candidate(mode);
            if rival.2.beats(best.2, params.lambda_uv) {
                best = rival;
            }
        }
        let (mode, levels, _, errors) = best;
        for (plane, levels) in [&mut recon.u, &mut recon.v].into_iter().zip(&levels) {
            let pred = predict_chroma(plane, stride, mb_x, mb_y, mode);
            reconstruct_chroma(plane, stride, mb_x, mb_y, &pred, levels, &params.factors);
        }
        (mode, levels, errors)
    }

    /// Quantizes one luma block's coded coefficients, by trellis where the search uses one.
    fn quantize_block(
        &self,
        coeffs: &[i16; 16],
        plane: usize,
        ctx: usize,
        matrix: &QuantMatrix,
        lambda: i64,
    ) -> [i16; 16] {
        if self.trellis {
            trellis_quantize(coeffs, plane, ctx, matrix, lambda, &self.costs)
        } else {
            matrix.quantize(coeffs, tokens::first_coeff(plane))
        }
    }
}

/// One subblock's candidate.
struct Submode {
    mode: usize,
    levels: [i16; 16],
    /// The reconstructed samples.
    coded: [i16; 16],
    score: Score,
}

/// A trellis state: a level at one scan position and the best way to have reached it.
#[derive(Clone, Copy)]
struct Node {
    score: i64,
    /// The level's magnitude.
    level: i32,
    /// Which node of the previous position leads here.
    prev: usize,
}

/// Chooses the levels of one block that minimise `lambda · rate + 256 · weighted squared error`
/// over two candidates per position, the magnitude rounded down and rounded to nearest
/// (`TrellisQuantizeBlock`).
fn trellis_quantize(
    coeffs: &[i16; 16],
    plane: usize,
    ctx: usize,
    matrix: &QuantMatrix,
    lambda: i64,
    costs: &LevelCosts,
) -> [i16; 16] {
    let first = tokens::first_coeff(plane);
    let mut out = [0; 16];
    let magnitude = |j: usize| i32::from(coeffs[j]).abs() + i32::from(matrix.sharpen[j]);
    let nearest = |j: usize| round_div_nearest(magnitude(j), i32::from(matrix.factor[j]));
    // Past the last coefficient that can keep a level there is nothing to choose.
    let Some(last) = (first..16).rev().find(|&n| nearest(tokens::ZIGZAG[n]) != 0) else {
        return out;
    };

    let price = |rate: u32| lambda * i64::from(rate);
    // The best score so far and the node that ends the block there; at first the empty block, whose
    // error is the zero point all scores are relative to. A tie goes to the shorter block.
    let mut best = (price(costs.end(plane, first, ctx)), None);
    let mut nodes: [[Option<Node>; 2]; 16] = [[None; 2]; 16];
    for n in first..=last {
        let j = tokens::ZIGZAG[n];
        let step = i32::from(matrix.factor[j]);
        let magnitude = magnitude(j);
        for (m, level) in (magnitude / step..=nearest(j)).enumerate() {
            let error = i64::from(magnitude - level * step).pow(2) - i64::from(magnitude).pow(2);
            let distortion = DISTORTION_MULTIPLIER * TRELLIS_WEIGHTS[j] * error;
            let reached = if n == first {
                let rate = costs.start(plane, ctx) + costs.level(plane, n, ctx, level);
                Some((price(rate), 0))
            } else {
                // `min_by_key` keeps the first of equals, the lower level.
                (0..2)
                    .filter_map(|p| {
                        let prev = nodes[n - 1][p]?;
                        let ctx = tokens::complexity(prev.level);
                        Some((prev.score + price(costs.level(plane, n, ctx, level)), p))
                    })
                    .min_by_key(|&(score, _)| score)
            };
            let Some((score, prev)) = reached else {
                continue;
            };
            let score = score + distortion;
            nodes[n][m] = Some(Node { score, level, prev });
            if level != 0 {
                let ended = score + price(costs.end(plane, n + 1, tokens::complexity(level)));
                best = best.min((ended, Some((n, m))));
            }
        }
    }

    let (_, Some((end, mut m))) = best else {
        return out;
    };
    for n in (first..=end).rev() {
        let Some(node) = nodes[n][m] else { break };
        let j = tokens::ZIGZAG[n];
        out[j] = node.level as i16 * coeffs[j].signum();
        m = node.prev;
    }
    out
}

/// `source - pred`.
fn residual(source: &[i16; 16], pred: &[i16; 16]) -> [i16; 16] {
    core::array::from_fn(|k| source[k] - pred[k])
}

/// The samples a decoder reconstructs from `levels` over `pred`, for a block that carries its own
/// DC.
fn decode_block(pred: &[i16; 16], levels: &[i16; 16], factor: &[i16; 16]) -> [i16; 16] {
    let residue = idct4x4(&core::array::from_fn(|k| {
        quant::dequantize(levels[k], factor[k])
    }));
    core::array::from_fn(|k| (pred[k] + residue[k]).clamp(0, 255))
}

/// Whether a block has any non-zero level.
fn has_coeffs(levels: &[i16; 16]) -> bool {
    levels.iter().any(|&l| l != 0)
}

/// Nonzero AC levels over `blocks` (what `IsFlat` counts).
fn nonzero_ac(blocks: &[[i16; 16]]) -> usize {
    blocks
        .iter()
        .flat_map(|b| &b[1..])
        .filter(|&&l| l != 0)
        .count()
}

/// The sum of squared differences of two blocks.
fn squared_error(a: &[i16; 16], b: &[i16; 16]) -> i64 {
    a.iter()
        .zip(b)
        .map(|(&a, &b)| i64::from(a.abs_diff(b)).pow(2))
        .sum()
}

/// The weighted magnitude of a block's Hadamard transform (`TTransform`).
fn spectrum(block: &[i16; 16]) -> i32 {
    /// One 4-point Hadamard transform, in libwebp's coefficient order.
    fn butterfly([a, b, c, d]: [i32; 4]) -> [i32; 4] {
        let (a0, a1, a2, a3) = (a + c, b + d, b - d, a - c);
        [a0 + a1, a3 + a2, a3 - a2, a0 - a1]
    }
    let rows: [[i32; 4]; 4] =
        core::array::from_fn(|r| butterfly(core::array::from_fn(|c| i32::from(block[r * 4 + c]))));
    let columns: [[i32; 4]; 4] =
        core::array::from_fn(|c| butterfly(core::array::from_fn(|r| rows[r][c])));
    (0..16)
        .map(|k| SPECTRAL_WEIGHTS[k] * columns[k % 4][k / 4].abs())
        .sum()
}

/// How far a coded block's spectrum is from the source's (`VP8TDisto4x4`).
fn spectral_distortion(source_spectrum: i32, coded: &[i16; 16]) -> i64 {
    i64::from((spectrum(coded) - source_spectrum).abs() / 32)
}

/// A spectral distortion at `strength` 256ths, rounded (`MULT_8B`).
fn weigh_spectral(strength: i64, distortion: i64) -> i64 {
    (strength * distortion + 128) / 256
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vp8::header::QuantIndices;
    use crate::vp8::mode_limit::bmodes_cost;

    fn factors(q: i32) -> QuantFactors {
        QuantFactors::new(q, &QuantIndices::default())
    }

    /// `SetupMatrices` by hand at quantizer index 40 (y1 37/44, y2 74/68, uv 37/44 — averages 44,
    /// 68 and 44) and SNS strength 50, then its floor at the finest quantizer with SNS off.
    #[test]
    fn multipliers_follow_the_square_of_the_quantizer_step() {
        let p = SegmentParams::new(factors(40), 50);
        assert_eq!(
            (p.y1.average(), p.y2.average(), p.uv.average()),
            (44, 68, 44)
        );
        assert_eq!(p.lambda_i16, 3 * 68 * 68);
        assert_eq!(p.lambda_i4, 45);
        assert_eq!(p.lambda_uv, 90);
        assert_eq!(p.lambda_mode, 15);
        assert_eq!(p.trellis_i16, 1156);
        assert_eq!(p.trellis_i4, 1694);
        assert_eq!(p.spectral, 68);
        let p = SegmentParams::new(factors(0), 0);
        assert_eq!(
            (p.lambda_i4, p.lambda_uv, p.lambda_mode, p.spectral),
            (1, 1, 1, 1)
        );
    }

    #[test]
    fn a_tie_keeps_the_first_candidate() {
        let score = |distortion, rate| Score { distortion, rate };
        // 256 of rate at a multiplier of 2 is worth 2 of distortion.
        assert!(!score(1, 256).beats(score(3, 0), 2));
        assert!(score(1, 255).beats(score(3, 0), 2));
        assert!(!score(1, 257).beats(score(3, 0), 2));
    }

    /// On a macroblock of one flat colour a mode that codes no AC level has its distortion counted
    /// twice; one odd pixel is enough to count it once.
    #[test]
    fn a_flat_macroblock_counts_its_distortion_twice() {
        let flat = [120; 256];
        let mut speck = flat;
        speck[255] = 121;
        let ctx = EntropyCtx::default();
        let near = Neighbors {
            above: &ctx,
            left: &ctx,
            above_bmodes: &[B_DC_PRED; 4],
            left_bmodes: &[B_DC_PRED; 4],
        };
        for (y, weight) in [(flat, 2), (speck, 1)] {
            let src = SourcePlanes {
                y: &y,
                u: &[128; 64],
                v: &[128; 64],
                y_stride: 16,
                c_stride: 8,
            };
            let search = Search::new(src, &[factors(127); 4], 50, false, ModeLimit::NONE);
            let params = &search.segments[0];
            let mut recon = FrameBuffers::new(16, 16);
            let (mode, levels, score) = search.pick_whole_block(&mut recon, 0, 0, params, &near);
            assert_eq!(nonzero_ac(&levels.y), 0);

            let pred = predict_luma(&recon, 0, 0, mode);
            reconstruct_luma(&mut recon, 0, 0, &pred, &levels, &params.factors);
            let (mut squared, mut spectral) = (0, 0);
            for i in 0..16 {
                let at = |plane: &[u8]| read_block(plane, 16, i % 4 * 4, i / 4 * 4);
                squared += squared_error(&at(&y), &at(&recon.y));
                spectral += spectral_distortion(spectrum(&at(&y)), &at(&recon.y));
            }
            assert!(squared > 0, "the coarsest quantizer leaves an error");
            let distortion = squared + weigh_spectral(params.spectral, spectral);
            let rate = tree_cost(prediction::KF_YMODE_TREE, &prediction::KF_YMODE_PROB, mode)
                + search.whole_block_cost(&levels, &near);
            let want = Score {
                distortion: weight * distortion,
                rate,
            };
            assert_eq!(score, want.weigh(params.lambda_mode), "weight {weight}");
        }
    }

    /// Submodes that cost exactly the frame's cap are kept, and a cap one lower rules them out.
    #[test]
    fn submodes_may_cost_as_much_as_the_cap() {
        let y: [u8; 256] = core::array::from_fn(|i| (i * i * 37 % 251) as u8);
        let src = SourcePlanes {
            y: &y,
            u: &[128; 64],
            v: &[128; 64],
            y_stride: 16,
            c_stride: 8,
        };
        let ctx = EntropyCtx::default();
        let near = Neighbors {
            above: &ctx,
            left: &ctx,
            above_bmodes: &[B_DC_PRED; 4],
            left_bmodes: &[B_DC_PRED; 4],
        };
        // No whole-block score to beat, so only the cap can refuse.
        let pick = |limit| {
            let search = Search::new(src, &[factors(20); 4], 50, false, limit);
            let mut recon = FrameBuffers::new(16, 16);
            search
                .pick_bpred(&mut recon, 0, 0, &search.segments[0], &near, i64::MAX)
                .map(|choice| choice.sub_modes)
        };
        let sub_modes = pick(ModeLimit::NONE).expect("no cap");
        let cost = bmodes_cost(&sub_modes, near.above_bmodes, near.left_bmodes);
        assert_eq!(pick(ModeLimit::Bpred(cost)), Some(sub_modes));
        assert_eq!(pick(ModeLimit::Bpred(cost - 1)), None);
    }

    /// The trellis is exact: over every choice of rounding each coefficient down or to nearest,
    /// ending the block anywhere, none scores below the one it returns. Checked by enumeration on
    /// blocks with seven coded positions, in every luma plane type and context.
    #[test]
    fn the_trellis_finds_the_cheapest_block() {
        let costs = LevelCosts::new(&tokens::DEFAULT_COEFF_PROBS);
        let matrix = QuantMatrix::new(20, 24, MatrixKind::Luma);
        let score = |coeffs: &[i16; 16], levels: &[i16; 16], plane, ctx, lambda: i64| -> i64 {
            let distortion: i64 = (tokens::first_coeff(plane)..16)
                .map(|n| {
                    let j = tokens::ZIGZAG[n];
                    let magnitude = i64::from(coeffs[j].abs()) + i64::from(matrix.sharpen[j]);
                    let step = i64::from(matrix.factor[j]);
                    let left = magnitude - i64::from(levels[j].abs()) * step;
                    TRELLIS_WEIGHTS[j] * (left * left - magnitude * magnitude)
                })
                .sum();
            lambda * i64::from(costs.block(levels, plane, ctx)) + 256 * distortion
        };
        let blocks: [[i16; 7]; 5] = [
            [90, -35, 14, 40, -13, 18, 33],
            [15, 15, -15, 15, 15, -15, 15],
            [500, 0, 0, -13, 0, 0, 37],
            [-47, 23, -60, 11, 35, 13, -14],
            [5, 8, 1, 2, 9, 3, 4],
        ];
        for (scan, lambda) in blocks.iter().flat_map(|b| [(b, 40), (b, 300), (b, 1500)]) {
            for (plane, ctx) in [(0, 0), (0, 2), (3, 0), (3, 1)] {
                let mut coeffs = [0i16; 16];
                for (n, &c) in scan.iter().enumerate() {
                    coeffs[tokens::ZIGZAG[n]] = c;
                }
                let got = trellis_quantize(&coeffs, plane, ctx, &matrix, lambda, &costs);
                let mut best = i64::MAX;
                // One bit per position picks its rounding; `end` truncates the block.
                for (choice, end) in (0..1 << 7).flat_map(|c| (0..=7).map(move |e| (c, e))) {
                    let mut levels = [0i16; 16];
                    for n in tokens::first_coeff(plane)..end {
                        let j = tokens::ZIGZAG[n];
                        let magnitude = coeffs[j].abs() + matrix.sharpen[j] as i16;
                        let step = matrix.factor[j];
                        let up = i16::from(choice >> n & 1 == 1 && magnitude % step >= step / 2);
                        levels[j] = (magnitude / step + up) * coeffs[j].signum();
                    }
                    best = best.min(score(&coeffs, &levels, plane, ctx, lambda));
                }
                assert_eq!(
                    score(&coeffs, &got, plane, ctx, lambda),
                    best,
                    "plane {plane} ctx {ctx} lambda {lambda} {scan:?}: {got:?}"
                );
            }
        }
    }

    /// `TTransform` on one block per axis: a flat block has only its DC term, a step along either
    /// axis adds that axis's term at the weight libwebp gives it.
    #[test]
    fn a_spectrum_weighs_each_hadamard_term() {
        assert_eq!(spectrum(&[10; 16]), 38 * 160);
        let right: [i16; 16] = core::array::from_fn(|k| if k % 4 < 2 { 0 } else { 10 });
        assert_eq!(spectrum(&right), 38 * 80 + 32 * 80);
        let down: [i16; 16] = core::array::from_fn(|k| if k < 8 { 0 } else { 10 });
        assert_eq!(spectrum(&down), 38 * 80 + 32 * 80);
        // Alternating columns and rows reach the last weights of a row and a column.
        let fine: [i16; 16] = core::array::from_fn(|k| if k % 2 == 0 { 0 } else { 10 });
        assert_eq!(spectrum(&fine), 38 * 80 + 9 * 80);
        assert_eq!(spectral_distortion(38 * 160, &[9; 16]), 19);
        assert_eq!(weigh_spectral(128, 3), 2);
    }
}

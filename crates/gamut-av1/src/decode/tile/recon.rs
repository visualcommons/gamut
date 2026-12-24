//! The reconstruct process (§7.12.3) for one transform block: dequantize at the block's segment
//! quantizer and the plane's quantizer matrix, inverse-transform — the Walsh–Hadamard transform
//! when the block is lossless — and add the residual to the prediction already in `CurrFrame`.

use gamut_dsp::av1::inverse_wht4x4;

use super::super::dequant::QuantizerMatrix;
use super::super::header::get_qindex;
use super::{Block, TileDecoder};
use crate::quant::{ac_q, dc_q, dequant};
use crate::transform::{TxSize, TxType, inverse_transform_2d};

/// The residual of a lossless 4×4 transform block (§7.13.3 with `Lossless = 1`) from its coded
/// coefficients, row-major, dequantized at the steps `dc` and `ac`.
///
/// `LosslessArray` (§5.9.2) is decided by `get_qindex( 1, segmentId )`, which ignores
/// `CurrentQIndex`, while the dequantization (§7.12.3) reads `get_qindex( 0, segment_id )`. Under
/// `delta_q_present` that is `Clip3( 0, 255, CurrentQIndex + ALT_Q )` and can be non-zero in a
/// lossless segment — §7.12.2's note warns of exactly this — so the steps are the block's own,
/// `dc_q(0) = ac_q(0) = 4` only when that index is 0. `dqDenom` is 1 (`TX_4X4`), and the
/// `DeltaQ*` offsets are all 0 in a lossless segment. The row pass's `shift = 2` divides each
/// dequantized value `D` by 4 before the butterfly; [`inverse_wht4x4`] takes the coded level and
/// multiplies it by 4 itself, so handing it `D >> 2` reproduces `(D >> 2) * 4 >> 2 = D >> 2`
/// exactly, `dequant`'s 24-bit mask and clamp included.
///
/// §7.13.3 also clips `Residual` to `colClampRange` between the passes. That clip never binds on a
/// conformant stream — §7.13.3 requires a lossless `Residual` to fit `1 + BitDepth` bits — and
/// libaom's and dav1d's lossless transforms omit it too, so this takes `gamut-dsp`'s shared
/// transform as is rather than a second copy with the clip.
fn lossless_residual(quant: &[i32], (dc, ac): (i32, i32), bit_depth: u32) -> [i32; 16] {
    let levels: [i32; 16] = std::array::from_fn(|i| {
        let q = if i == 0 { dc } else { ac };
        dequant(quant[i], q, 1, bit_depth) >> 2
    });
    inverse_wht4x4(&levels)
}

impl TileDecoder<'_, '_> {
    /// `get_qindex( 0, segment_id )` (§7.12.2): the block's quantizer index, after its segment's
    /// `SEG_LVL_ALT_Q` and, under `delta_q_present`, the superblock's `CurrentQIndex`.
    fn qindex(&self, segment: usize) -> i32 {
        let current = self.f.delta_q_present.then_some(self.current_qindex);
        get_qindex(&self.f.segmentation, self.f.base_q_idx, segment, current)
    }

    /// The `dcQ` and `acQ` steps of §7.12.3's dequantization for a block of `segment` in
    /// `plane`: `get_dc_quant` / `get_ac_quant` at `get_qindex( 0, segment_id )` plus the plane's
    /// `DeltaQ*` offsets. A lossless block reads them too (see [`lossless_residual`]).
    fn steps(&self, segment: usize, plane: usize) -> (i32, i32) {
        let bd = self.f.bit_depth;
        let qindex = self.qindex(segment);
        let [dc_delta, ac_delta] = self.f.delta_q[plane];
        (dc_q(bd, qindex + dc_delta), ac_q(bd, qindex + ac_delta))
    }

    /// The residual of one transform block (§7.12.3, §7.13.3): its coded `quant` dequantized at
    /// `segment`'s steps and inverse-transformed, row-major at the transform width.
    fn tx_residual(
        &self,
        (segment, lossless): (usize, bool),
        plane: usize,
        (tx, tx_type): (TxSize, TxType),
        quant: &[i32],
    ) -> Vec<i32> {
        let bd = self.f.bit_depth;
        let (dc, ac) = self.steps(segment, plane);
        if lossless {
            // `read_tx_size` and `residual` force `TX_4X4`, and `compute_tx_type` `DCT_DCT`, so
            // neither a flip nor a larger size reaches this arm. Nor does a quantizer matrix:
            // §5.9.2 sets a lossless segment's `SegQMLevel` to 15.
            return lossless_residual(quant, (dc, ac), bd).to_vec();
        }
        let w = tx.width();
        let (tw, th) = (w.min(32), tx.height().min(32));
        let denom = tx.dq_denom();
        let matrix = QuantizerMatrix::new(self.f.qm_level[plane], plane, tx, tx_type);
        let mut coeffs = vec![0i32; w * tx.height()];
        for i in 0..th {
            for j in 0..tw {
                let q = if i == 0 && j == 0 { dc } else { ac };
                let q = matrix.map_or(q, |m| m.scale(q, (i, j)));
                coeffs[i * w + j] = dequant(quant[i * tw + j], q, denom, bd);
            }
        }
        inverse_transform_2d(&coeffs, tx, tx_type, bd)
    }

    /// The reconstruct process (§7.12.3): dequantize, inverse-transform and add.
    pub(super) fn reconstruct(
        &mut self,
        b: &Block,
        plane: usize,
        (x, y): (usize, usize),
        (tx, tx_type): (TxSize, TxType),
        quant: &[i32],
    ) {
        let bd = self.f.bit_depth;
        let (w, h) = (tx.width(), tx.height());
        let residual = self.tx_residual((b.segment, b.lossless), plane, (tx, tx_type), quant);
        let stride = self.f.strides[plane];
        let max = (1i32 << bd) - 1;
        // §7.13.3's `FlipUD` / `FlipLR` never apply: no intra transform set holds a FLIPADST type
        // (`TX_SET_INTRA_1`/`_2` are DCT, ADST and identity combinations), so the residual adds
        // in raster order.
        for i in 0..h {
            for j in 0..w {
                let at = (y + i) * stride + x + j;
                let v = i32::from(self.f.planes[plane][at]) + residual[i * w + j];
                self.f.planes[plane][at] = v.clamp(0, max) as u16;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lossless_dc_level_spreads_evenly_over_the_block() {
        // The WHT's DC basis: a lone DC level `n` decodes to a flat residual of `n / 4` per
        // sample on the `(a + c) / 2` lifting path, so 8 gives 2 everywhere.
        let mut quant = [0; 16];
        quant[0] = 8;
        let flat = lossless_residual(&quant, (4, 4), 8);
        assert_eq!(flat, [2; 16]);
    }

    #[test]
    fn lossless_levels_round_trip_through_the_shared_forward_transform() {
        // The decoder's inverse undoes `gamut-dsp`'s forward WHT, which gamut's own lossless
        // encoder codes with: every residual inside the 8-bit range comes back unchanged.
        let residual: [i32; 16] = std::array::from_fn(|i| (i as i32 * 37) % 511 - 255);
        let levels = gamut_dsp::av1::forward_wht4x4(&residual);
        assert_eq!(lossless_residual(&levels, (4, 4), 8), residual);
    }

    #[test]
    fn a_lossless_level_dequantizes_through_the_clamp() {
        // `dequant` clips `level * 4` to `±2^(7 + BitDepth)` before the row pass divides by 4:
        // at 8 bits both 2^14 and 2^13 saturate at 2^15 - 1, while 2^13 - 4 stays below it.
        let at = |level: i32| {
            let mut quant = [0; 16];
            quant[0] = level;
            lossless_residual(&quant, (4, 4), 8)
        };
        assert_eq!(at(1 << 14), at(1 << 13));
        assert_ne!(at((1 << 13) - 4), at(1 << 13));
    }

    #[test]
    fn a_lossless_dc_level_dequantizes_at_the_dc_step_and_the_rest_at_the_ac_step() {
        // A DC level 8 at `dcQ = 8` is `64 >> 2 = 16` into the WHT, a flat 4; at the AC step
        // 4 it would be the flat 2 of the step-4 case above.
        let mut quant = [0; 16];
        quant[0] = 8;
        assert_eq!(lossless_residual(&quant, (8, 4), 8), [4; 16]);
        assert_eq!(lossless_residual(&quant, (4, 8), 8), [2; 16]);
    }

    #[test]
    fn a_lossless_segment_dequantizes_at_its_delta_q_qindex() {
        // §7.12.2's note: `LosslessArray` ignores `CurrentQIndex`, but the dequantization reads
        // `get_qindex( 0, segment_id ) = Clip3( 0, 255, CurrentQIndex + ALT_Q )`, here
        // `100 - 40 = 60`, so a lossless block of segment 1 dequantizes at index 60's steps and
        // not at `dc_q(0) = ac_q(0) = 4`.
        use super::super::FrameDecoder;
        use crate::decode::Av1Decoder;
        use crate::decode::testutil::StillBuilder;

        let still = StillBuilder::default().temporal_unit();
        let (seq, fh, _) = Av1Decoder::new().parse_frame(&still, 1).unwrap();
        // `SEG_LVL_ALT_Q` is feature 0 (§3); the header keeps the constant private.
        const SEG_LVL_ALT_Q: usize = 0;
        let mut f = FrameDecoder::new(&seq, &fh).unwrap();
        f.delta_q_present = true;
        f.delta_q = [[0; 2]; 3];
        f.segmentation.enabled = true;
        f.segmentation.feature_enabled[1][SEG_LVL_ALT_Q] = true;
        f.segmentation.feature_data[1][SEG_LVL_ALT_Q] = -40;
        let mut t = TileDecoder::new(&mut f, &[], (0, 1), (0, 1));
        t.current_qindex = 100;
        let mut quant = [0; 16];
        (quant[0], quant[5]) = (3, -2);
        let tx = (TxSize::Tx4x4, TxType::DctDct);
        let got = t.tx_residual((1, true), 0, tx, &quant);
        let at_60 = lossless_residual(&quant, (dc_q(8, 60), ac_q(8, 60)), 8);
        assert_eq!(got, at_60);
        assert_ne!(got, lossless_residual(&quant, (4, 4), 8));
    }

    /// The residual of a 4×4 block of `plane` whose levels are all 2, at `qm_level`, base index
    /// 60 and no `DeltaQ*`.
    fn residual_at(qm_level: [u8; 3], plane: usize, lossless: bool, tx_type: TxType) -> Vec<i32> {
        use super::super::FrameDecoder;
        use crate::decode::Av1Decoder;
        use crate::decode::testutil::StillBuilder;

        let still = StillBuilder::default().temporal_unit();
        let (seq, fh, _) = Av1Decoder::new().parse_frame(&still, 1).unwrap();
        let mut f = FrameDecoder::new(&seq, &fh).unwrap();
        f.base_q_idx = 60;
        f.delta_q = [[0; 2]; 3];
        f.qm_level = qm_level;
        let t = TileDecoder::new(&mut f, &[], (0, 1), (0, 1));
        t.tx_residual((0, lossless), plane, (TxSize::Tx4x4, tx_type), &[2; 16])
    }

    #[test]
    fn each_plane_dequantizes_through_its_own_matrix_level() {
        // §7.12.3 step b: every coefficient's step, DC included, is weighted before it multiplies
        // the level.
        let levels = [2, 5, 9];
        for (plane, level) in levels.into_iter().enumerate() {
            let (tx, tx_type) = (TxSize::Tx4x4, TxType::DctDct);
            let m = QuantizerMatrix::new(level, plane, tx, tx_type).unwrap();
            let coeffs: Vec<i32> = (0..16)
                .map(|at| {
                    let q = if at == 0 { dc_q(8, 60) } else { ac_q(8, 60) };
                    2 * m.scale(q, (at / 4, at % 4))
                })
                .collect();
            let expected = inverse_transform_2d(&coeffs, tx, tx_type, 8);
            assert_eq!(residual_at(levels, plane, false, tx_type), expected);
            assert_ne!(residual_at([15; 3], plane, false, tx_type), expected);
        }
    }

    #[test]
    fn a_lossless_block_or_an_identity_transform_takes_no_matrix() {
        for (lossless, tx_type) in [(true, TxType::DctDct), (false, TxType::Idtx)] {
            assert_eq!(
                residual_at([0; 3], 0, lossless, tx_type),
                residual_at([15; 3], 0, lossless, tx_type)
            );
        }
    }
}

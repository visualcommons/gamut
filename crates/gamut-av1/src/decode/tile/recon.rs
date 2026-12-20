//! The reconstruct process (§7.12.3) for one transform block: dequantize at the block's segment
//! quantizer, inverse-transform — the Walsh–Hadamard transform when the block is lossless — and
//! add the residual to the prediction already in `CurrFrame`.

use gamut_dsp::av1::inverse_wht4x4;

use super::super::header::get_qindex;
use super::{Block, TileDecoder};
use crate::quant::{ac_q, dc_q, dequant};
use crate::transform::{TxSize, TxType, inverse_transform_2d};

/// The residual of a lossless 4×4 transform block (§7.13.3 with `Lossless = 1`) from its coded
/// coefficients, row-major.
///
/// A lossless block's `qindex` is 0 with every delta 0 (§5.9.2), so both quantizer steps are
/// `dc_q(0) = ac_q(0) = 4` and `dqDenom` is 1. The row pass's `shift = 2` divides each dequantized
/// value `D` by 4 before the butterfly; [`inverse_wht4x4`] takes the coded level and multiplies it
/// by 4 itself, so handing it `D >> 2` reproduces `(D >> 2) * 4 >> 2 = D >> 2` exactly, `dequant`'s
/// 24-bit mask and clamp included.
///
/// §7.13.3 also clips `Residual` to `colClampRange` between the passes. That clip never binds on a
/// conformant stream — §7.13.3 requires a lossless `Residual` to fit `1 + BitDepth` bits — and
/// libaom's and dav1d's lossless transforms omit it too, so this takes `gamut-dsp`'s shared
/// transform as is rather than a second copy with the clip.
fn lossless_residual(quant: &[i32], bit_depth: u32) -> [i32; 16] {
    let step = dc_q(bit_depth, 0);
    let levels: [i32; 16] = std::array::from_fn(|i| dequant(quant[i], step, 1, bit_depth) >> 2);
    inverse_wht4x4(&levels)
}

impl TileDecoder<'_, '_> {
    /// `get_qindex( 0, segment_id )` (§7.12.2): the block's quantizer index, after its segment's
    /// `SEG_LVL_ALT_Q` and, under `delta_q_present`, the superblock's `CurrentQIndex`.
    fn qindex(&self, segment: usize) -> i32 {
        let current = self.f.delta_q_present.then_some(self.current_qindex);
        get_qindex(&self.f.segmentation, self.f.base_q_idx, segment, current)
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
        let residual = if b.lossless {
            // `read_tx_size` and `residual` force `TX_4X4`, and `compute_tx_type` `DCT_DCT`, so
            // neither a flip nor a larger size reaches this arm.
            lossless_residual(quant, bd).to_vec()
        } else {
            let qindex = self.qindex(b.segment);
            let [dc_delta, ac_delta] = self.f.delta_q[plane];
            let dc = dc_q(bd, qindex + dc_delta);
            let ac = ac_q(bd, qindex + ac_delta);
            let (tw, th) = (w.min(32), h.min(32));
            let denom = tx.dq_denom();
            let mut coeffs = vec![0i32; w * h];
            for i in 0..th {
                for j in 0..tw {
                    let q = if i == 0 && j == 0 { dc } else { ac };
                    coeffs[i * w + j] = dequant(quant[i * tw + j], q, denom, bd);
                }
            }
            inverse_transform_2d(&coeffs, tx, tx_type, bd)
        };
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
        let flat = lossless_residual(&quant, 8);
        assert_eq!(flat, [2; 16]);
    }

    #[test]
    fn lossless_levels_round_trip_through_the_shared_forward_transform() {
        // The decoder's inverse undoes `gamut-dsp`'s forward WHT, which gamut's own lossless
        // encoder codes with: every residual inside the 8-bit range comes back unchanged.
        let residual: [i32; 16] = std::array::from_fn(|i| (i as i32 * 37) % 511 - 255);
        let levels = gamut_dsp::av1::forward_wht4x4(&residual);
        assert_eq!(lossless_residual(&levels, 8), residual);
    }

    #[test]
    fn a_lossless_level_dequantizes_through_the_clamp() {
        // `dequant` clips `level * 4` to `±2^(7 + BitDepth)` before the row pass divides by 4:
        // at 8 bits both 2^14 and 2^13 saturate at 2^15 - 1, while 2^13 - 4 stays below it.
        let at = |level: i32| {
            let mut quant = [0; 16];
            quant[0] = level;
            lossless_residual(&quant, 8)
        };
        assert_eq!(at(1 << 14), at(1 << 13));
        assert_ne!(at((1 << 13) - 4), at(1 << 13));
    }
}

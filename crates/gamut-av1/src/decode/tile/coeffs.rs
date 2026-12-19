//! The coefficient syntax of one transform block: `coeffs` (§5.11.39) with its `all_zero` and
//! `dc_sign` contexts (§8.3.2), and the intra transform type it reads or derives
//! (`transform_type` §5.11.47, `compute_tx_type` §5.11.40, `get_tx_set` §5.11.48).
//!
//! A `TX_SET_INTRA_1` transform type is refused here, where it is read, with a typed error.

use gamut_core::{Error, Result};

use super::super::ORIGIN;
use super::super::block::{h4, tx_size_sqr, tx_size_sqr_up, w4};
use super::{Block, TileDecoder};
use crate::cdf;
use crate::geom::plane_residual_size;
use crate::tile::{
    CoeffCdf, SCANS, coeff_base_ctx, coeff_base_eob_ctx, coeff_br_ctx, eob_pt_class,
};
use crate::transform::{TxSize, TxType};

/// `NUM_BASE_LEVELS` (§3).
const NUM_BASE_LEVELS: i32 = 2;
/// `COEFF_BASE_RANGE` (§3).
const COEFF_BASE_RANGE: i32 = 12;
/// `BR_CDF_SIZE` (§3).
const BR_CDF_SIZE: i32 = 4;
/// The longest Golomb prefix accepted: a longer one codes a level no conformant stream reaches
/// (the decoded level is masked to 20 bits), so it is refused rather than looped on.
const MAX_GOLOMB_LENGTH: u32 = 32;
/// `Mode_To_Txfm[UV_INTRA_MODES_CFL_ALLOWED]` (§5.11.40), for the chroma transform type.
const MODE_TO_TXFM: [TxType; 14] = [
    TxType::DctDct,
    TxType::AdstDct,
    TxType::DctAdst,
    TxType::DctDct,
    TxType::AdstAdst,
    TxType::AdstDct,
    TxType::DctAdst,
    TxType::DctAdst,
    TxType::AdstDct,
    TxType::AdstAdst,
    TxType::AdstDct,
    TxType::DctAdst,
    TxType::AdstAdst,
    TxType::DctDct,
];
/// `Tx_Type_Intra_Inv_Set2` (§5.11.47).
const TX_TYPE_INTRA_INV_SET2: [TxType; 5] = [
    TxType::Idtx,
    TxType::DctDct,
    TxType::AdstAdst,
    TxType::AdstDct,
    TxType::DctAdst,
];

/// `get_tx_set` (§5.11.48) for an intra block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TxSet {
    /// `TX_SET_DCTONLY`.
    DctOnly,
    /// `TX_SET_INTRA_1`.
    Intra1,
    /// `TX_SET_INTRA_2`.
    Intra2,
}

/// `get_tx_set( txSz )` for `is_inter = 0`.
fn tx_set(tx: TxSize, reduced_tx_set: bool) -> TxSet {
    let (sqr, sqr_up) = (tx_size_sqr(tx), tx_size_sqr_up(tx));
    // TX_32X32 is index 3: anything reaching 32 or 64 on its longer side is DCT-only for intra.
    if sqr_up >= 3 {
        TxSet::DctOnly
    } else if reduced_tx_set || sqr == 2 {
        TxSet::Intra2
    } else {
        TxSet::Intra1
    }
}

impl TileDecoder<'_, '_> {
    /// `coeffs` (§5.11.39): the transform block's coefficients in the coded region (stride
    /// `Min(32, w)`), its end of block, and its `PlaneTxType`.
    pub(super) fn coeffs(
        &mut self,
        b: &mut Block,
        plane: usize,
        (start_x, start_y): (usize, usize),
        tx: TxSize,
    ) -> Result<(usize, Vec<i32>, TxType)> {
        let (x4, y4) = (start_x >> 2, start_y >> 2);
        let (w4t, h4t) = (tx.width() >> 2, tx.height() >> 2);
        let tx_ctx = (tx_size_sqr(tx) + tx_size_sqr_up(tx) + 1) >> 1;
        let ptype = usize::from(plane > 0);
        let (code_w, code_h) = (tx.width().min(32), tx.height().min(32));
        let mut quant = vec![0i32; code_w * code_h];

        let skip_ctx = self.txb_skip_ctx(b, plane, (x4, y4), tx);
        let all_zero = self.read(|c| CoeffCdf::TxbSkip(tx_ctx, skip_ctx).slot(c)) == 1;
        let mut eob = 0usize;
        let mut cul_level = 0i32;
        let mut dc_category = 0u8;
        let mut plane_tx_type = TxType::DctDct;
        if all_zero {
            if plane == 0 {
                b.luma_tx_type = TxType::DctDct;
            }
        } else {
            if plane == 0 {
                b.luma_tx_type = self.transform_type(b, tx)?;
            }
            plane_tx_type = self.compute_tx_type(b, plane, tx);
            let bwl = code_w.trailing_zeros() as usize;
            let area = code_w * code_h;
            let scan: &[usize] = &SCANS[bwl - 2][code_h.trailing_zeros() as usize - 2];
            let eob_pt = self.read(|c| CoeffCdf::EobPt(eob_pt_class(tx), ptype).slot(c)) + 1;
            eob = if eob_pt < 2 {
                eob_pt
            } else {
                (1 << (eob_pt - 2)) + 1
            };
            if eob_pt >= 3 {
                let shift = eob_pt - 3;
                if self.read(|c| CoeffCdf::EobExtra(tx_ctx, ptype, eob_pt - 3).slot(c)) == 1 {
                    eob += 1 << shift;
                }
                for i in 1..eob_pt - 2 {
                    if self.literal(1) == 1 {
                        eob += 1 << (eob_pt - 3 - i);
                    }
                }
            }
            // `Coeff_Base_Ctx_Offset[txSz]`: the spec's 19 tables are four distinct patterns —
            // wide, tall, TX_4X4 and the larger squares — once the rows and columns a size cannot
            // reach are set aside.
            let offset: &[[u8; 5]; 5] = match tx.width().cmp(&tx.height()) {
                std::cmp::Ordering::Greater => &cdf::COEFF_BASE_CTX_OFFSET_WIDE,
                std::cmp::Ordering::Less => &cdf::COEFF_BASE_CTX_OFFSET_TALL,
                std::cmp::Ordering::Equal if tx == TxSize::Tx4x4 => &cdf::COEFF_BASE_CTX_OFFSET_4X4,
                std::cmp::Ordering::Equal => &cdf::COEFF_BASE_CTX_OFFSET_8X8,
            };
            let br_ctx_size = tx_ctx.min(3);
            for c in (0..eob).rev() {
                let pos = scan[c];
                let mut level = if c == eob - 1 {
                    let ctx = coeff_base_eob_ctx(c, area);
                    self.read(|cd| CoeffCdf::BaseEob(tx_ctx, ptype, ctx).slot(cd)) as i32 + 1
                } else {
                    let ctx = coeff_base_ctx(pos, &quant, bwl, code_w, code_h, offset);
                    self.read(|cd| CoeffCdf::Base(tx_ctx, ptype, ctx).slot(cd)) as i32
                };
                if level > NUM_BASE_LEVELS {
                    let ctx = coeff_br_ctx(pos, &quant, bwl, code_w, code_h);
                    for _ in 0..COEFF_BASE_RANGE / (BR_CDF_SIZE - 1) {
                        let br =
                            self.read(|cd| CoeffCdf::Br(br_ctx_size, ptype, ctx).slot(cd)) as i32;
                        level += br;
                        if br < BR_CDF_SIZE - 1 {
                            break;
                        }
                    }
                }
                quant[pos] = level;
            }
            let dc_ctx = self.dc_sign_ctx(plane, (x4, y4), (w4t, h4t));
            for (c, &pos) in scan.iter().enumerate().take(eob) {
                let mut negative = false;
                if quant[pos] != 0 {
                    negative = if c == 0 {
                        self.read(|cd| CoeffCdf::DcSign(ptype, dc_ctx).slot(cd)) == 1
                    } else {
                        self.literal(1) == 1
                    };
                }
                if quant[pos] > NUM_BASE_LEVELS + COEFF_BASE_RANGE {
                    let mut length = 0u32;
                    loop {
                        length += 1;
                        if self.literal(1) == 1 {
                            break;
                        }
                        if length >= MAX_GOLOMB_LENGTH {
                            return Err(Error::invalid_input(
                                ORIGIN,
                                "AV1 decode: coefficient Golomb prefix is too long",
                            ));
                        }
                    }
                    let mut x = 1i64;
                    for _ in 0..length - 1 {
                        x = (x << 1) | i64::from(self.literal(1));
                    }
                    quant[pos] = (x + i64::from(COEFF_BASE_RANGE + NUM_BASE_LEVELS))
                        .min(i64::from(i32::MAX)) as i32;
                }
                if pos == 0 && quant[pos] > 0 {
                    dc_category = if negative { 1 } else { 2 };
                }
                quant[pos] &= 0xF_FFFF;
                cul_level += quant[pos];
                if negative {
                    quant[pos] = -quant[pos];
                }
            }
            cul_level = cul_level.min(63);
        }
        for i in 0..w4t {
            self.above_level[plane][x4 + i] = cul_level as u8;
            self.above_dc[plane][x4 + i] = dc_category;
        }
        for i in 0..h4t {
            self.left_level[plane][y4 + i] = cul_level as u8;
            self.left_dc[plane][y4 + i] = dc_category;
        }
        Ok((eob, quant, plane_tx_type))
    }

    /// `transform_type` (§5.11.47) for a luma transform block of an intra block.
    fn transform_type(&mut self, b: &Block, tx: TxSize) -> Result<TxType> {
        let set = tx_set(tx, self.f.reduced_tx_set);
        if set == TxSet::DctOnly || self.f.base_q_idx == 0 {
            return Ok(TxType::DctDct);
        }
        if set == TxSet::Intra1 {
            return Err(Error::unsupported(
                ORIGIN,
                "AV1 decode: the TX_SET_INTRA_1 transform set (reduced_tx_set = 0) is not implemented",
            ));
        }
        let sqr = cdf::tx_sqr_class(tx.width().min(tx.height()));
        let dir = usize::from(b.y_mode);
        let symbol = self.read(|c| CoeffCdf::TxType(sqr, dir).slot(c));
        Ok(TX_TYPE_INTRA_INV_SET2[symbol])
    }

    /// `compute_tx_type` (§5.11.40) for an intra block.
    fn compute_tx_type(&self, b: &Block, plane: usize, tx: TxSize) -> TxType {
        if tx_size_sqr_up(tx) > 3 {
            return TxType::DctDct;
        }
        if plane == 0 {
            return b.luma_tx_type;
        }
        // Every Mode_To_Txfm entry is in both intra sets, so only TX_SET_DCTONLY overrides it.
        match tx_set(tx, self.f.reduced_tx_set) {
            TxSet::DctOnly => TxType::DctDct,
            _ => MODE_TO_TXFM[usize::from(b.uv_mode)],
        }
    }

    /// The `all_zero` context (§8.3.2).
    fn txb_skip_ctx(&self, b: &Block, plane: usize, (x4, y4): (usize, usize), tx: TxSize) -> usize {
        let (sx, sy) = self.sub(plane);
        let max_x4 = self.f.mi_cols >> sx;
        let max_y4 = self.f.mi_rows >> sy;
        let (w, h) = (tx.width(), tx.height());
        let (w4t, h4t) = (w >> 2, h >> 2);
        let (bw, bh) =
            plane_residual_size(4 * w4(b.size), 4 * h4(b.size), plane, self.subsampling())
                .unwrap_or((w, h));
        let aboves = (0..w4t).filter(|k| x4 + k < max_x4).map(|k| x4 + k);
        let lefts = (0..h4t).filter(|k| y4 + k < max_y4).map(|k| y4 + k);
        if plane == 0 {
            let top = aboves.map(|i| self.above_level[0][i]).max().unwrap_or(0);
            let left = lefts.map(|i| self.left_level[0][i]).max().unwrap_or(0);
            if bw == w && bh == h {
                0
            } else if top == 0 && left == 0 {
                1
            } else if top == 0 || left == 0 {
                2 + usize::from(top.max(left) > 3)
            } else if top.max(left) <= 3 {
                4
            } else if top.min(left) <= 3 {
                5
            } else {
                6
            }
        } else {
            let above = aboves.fold(0, |a, i| {
                a | self.above_level[plane][i] | self.above_dc[plane][i]
            });
            let left = lefts.fold(0, |a, i| {
                a | self.left_level[plane][i] | self.left_dc[plane][i]
            });
            7 + usize::from(above != 0)
                + usize::from(left != 0)
                + if bw * bh > w * h { 3 } else { 0 }
        }
    }

    /// The `dc_sign` context (§8.3.2).
    fn dc_sign_ctx(
        &self,
        plane: usize,
        (x4, y4): (usize, usize),
        (w4t, h4t): (usize, usize),
    ) -> usize {
        let (sx, sy) = self.sub(plane);
        let max_x4 = self.f.mi_cols >> sx;
        let max_y4 = self.f.mi_rows >> sy;
        let vote = |s: u8| match s {
            1 => -1,
            2 => 1,
            _ => 0,
        };
        let sum: i32 = (0..w4t)
            .filter(|k| x4 + k < max_x4)
            .map(|k| vote(self.above_dc[plane][x4 + k]))
            .chain(
                (0..h4t)
                    .filter(|k| y4 + k < max_y4)
                    .map(|k| vote(self.left_dc[plane][y4 + k])),
            )
            .sum();
        match sum.cmp(&0) {
            std::cmp::Ordering::Less => 1,
            std::cmp::Ordering::Greater => 2,
            std::cmp::Ordering::Equal => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intra_transform_sets_follow_get_tx_set() {
        assert_eq!(tx_set(TxSize::Tx64x64, false), TxSet::DctOnly);
        assert_eq!(tx_set(TxSize::Tx16x64, true), TxSet::DctOnly);
        assert_eq!(tx_set(TxSize::Tx32x32, true), TxSet::DctOnly);
        assert_eq!(tx_set(TxSize::Tx8x32, false), TxSet::DctOnly);
        assert_eq!(tx_set(TxSize::Tx16x16, false), TxSet::Intra2);
        assert_eq!(tx_set(TxSize::Tx16x8, false), TxSet::Intra1);
        assert_eq!(tx_set(TxSize::Tx16x8, true), TxSet::Intra2);
        assert_eq!(tx_set(TxSize::Tx4x4, false), TxSet::Intra1);
    }
}

//! The coefficient syntax of one transform block: `coeffs` (§5.11.39) with its `all_zero` and
//! `dc_sign` contexts (§8.3.2), and the intra transform type it reads or derives
//! (`transform_type` §5.11.47, `compute_tx_type` §5.11.40, `get_tx_set` §5.11.48).
//!
//! The one-dimensional transform types of `TX_SET_INTRA_1` (`V_DCT`, `H_DCT`) select their own
//! scan (`get_scan` §5.11.41), `eob_pt` context and `coeff_base`/`coeff_br` neighbourhoods
//! (§8.3.2); a `TX_CLASS_2D` type keeps the encoder's shared derivations.

use gamut_core::{Error, Result};

use super::super::ORIGIN;
use super::super::block::{h4, tx_size_sqr, tx_size_sqr_up, w4};
use super::super::header::get_qindex;
use super::{Block, TileDecoder};
use crate::cdf;
use crate::geom::plane_residual_size;
use crate::tile::{
    CoeffCdf, FILTER_INTRA_MODE_TO_INTRA_DIR, SCANS, coeff_base_ctx, coeff_base_eob_ctx,
    coeff_br_ctx, eob_pt_class,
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
/// `Tx_Type_Intra_Inv_Set1` (§5.11.47).
const TX_TYPE_INTRA_INV_SET1: [TxType; 7] = [
    TxType::Idtx,
    TxType::DctDct,
    TxType::VDct,
    TxType::HDct,
    TxType::AdstAdst,
    TxType::AdstDct,
    TxType::DctAdst,
];
/// `Tx_Type_Intra_Inv_Set2` (§5.11.47).
const TX_TYPE_INTRA_INV_SET2: [TxType; 5] = [
    TxType::Idtx,
    TxType::DctDct,
    TxType::AdstAdst,
    TxType::AdstDct,
    TxType::DctAdst,
];
/// `SIG_COEF_CONTEXTS_2D` (§3): where the one-dimensional classes' `coeff_base` contexts start.
const SIG_COEF_CONTEXTS_2D: usize = 26;

/// `get_tx_class` (§8.3.2), for the one-dimensional classes; `None` is `TX_CLASS_2D`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TxClass1d {
    /// `TX_CLASS_HORIZ`: `H_DCT`, `H_ADST`, `H_FLIPADST` (identity down the columns).
    Horiz,
    /// `TX_CLASS_VERT`: `V_DCT`, `V_ADST`, `V_FLIPADST` (identity along the rows).
    Vert,
}

impl TxClass1d {
    /// The class of `tx_type`, `None` for `TX_CLASS_2D`.
    fn of(tx_type: TxType) -> Option<Self> {
        match tx_type {
            TxType::HDct | TxType::HAdst | TxType::HFlipadst => Some(Self::Horiz),
            TxType::VDct | TxType::VAdst | TxType::VFlipadst => Some(Self::Vert),
            _ => None,
        }
    }

    /// The `(row, col)` step `k` places along the class's direction: along the row for
    /// `TX_CLASS_HORIZ`, down the column for `TX_CLASS_VERT`.
    fn along(self, k: usize) -> (usize, usize) {
        match self {
            Self::Horiz => (0, k),
            Self::Vert => (k, 0),
        }
    }

    /// The coordinate the class's contexts are keyed by: the column for `TX_CLASS_HORIZ`, the row
    /// for `TX_CLASS_VERT`.
    fn position(self, (row, col): (usize, usize)) -> usize {
        match self {
            Self::Horiz => col,
            Self::Vert => row,
        }
    }

    /// The scan (`get_mcol_scan` / `get_mrow_scan`, §5.11.41) for a `w × h` coded region: a
    /// `TX_CLASS_VERT` type walks it row by row (`Mrow_Scan`), a `TX_CLASS_HORIZ` type column by
    /// column (`Mcol_Scan`).
    fn scan(self, w: usize, h: usize) -> Vec<usize> {
        match self {
            Self::Vert => (0..w * h).collect(),
            Self::Horiz => (0..w)
                .flat_map(|c| (0..h).map(move |r| r * w + c))
                .collect(),
        }
    }

    /// `get_coeff_base_ctx` (§8.3.2) for a non-EOB coefficient: the magnitudes at
    /// `Sig_Ref_Diff_Offset[txClass]` — the two adjacent neighbours and three more along the
    /// class's direction — keyed by `Coeff_Base_Pos_Ctx_Offset`.
    fn coeff_base_ctx(self, pos: usize, quant: &[i32], (w, h): (usize, usize)) -> usize {
        let (row, col) = (pos / w, pos % w);
        let mut mag = 0;
        for (dr, dc) in [(0, 1), (1, 0), self.along(2), self.along(3), self.along(4)] {
            let (rr, cc) = (row + dr, col + dc);
            if rr < h && cc < w {
                mag += quant[rr * w + cc].abs().min(3);
            }
        }
        let ctx = ((mag + 1) >> 1).min(4) as usize;
        ctx + SIG_COEF_CONTEXTS_2D + 5 * self.position((row, col)).min(2)
    }

    /// `get_br_ctx` (§8.3.2): the magnitudes at `Mag_Ref_Offset_With_Tx_Class[txClass]`, keyed by
    /// whether the coefficient opens its line of the class's direction.
    fn coeff_br_ctx(self, pos: usize, quant: &[i32], (w, h): (usize, usize)) -> usize {
        let (row, col) = (pos / w, pos % w);
        let mut mag = 0;
        for (dr, dc) in [(0, 1), (1, 0), self.along(2)] {
            let (rr, cc) = (row + dr, col + dc);
            if rr < h && cc < w {
                // `Min(Quant, COEFF_BASE_RANGE + NUM_BASE_LEVELS + 1)` = 15, as a literal like the
                // 2-D `coeff_br_ctx`'s: any clamp of 11 or more saturates the `Min(.., 6)` below
                // alike, so spelling it as the constants' sum only bred equivalent mutants.
                mag += quant[rr * w + cc].min(15);
            }
        }
        let mag = ((mag + 1) >> 1).min(6) as usize;
        if pos == 0 {
            mag
        } else if self.position((row, col)) == 0 {
            mag + 7
        } else {
            mag + 14
        }
    }
}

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
                b.luma_tx_type = self.transform_type(b, tx);
            }
            plane_tx_type = self.compute_tx_type(b, plane, tx);
            let class = TxClass1d::of(plane_tx_type);
            let bwl = code_w.trailing_zeros() as usize;
            let area = code_w * code_h;
            let scan_1d;
            let scan: &[usize] = match class {
                Some(class) => {
                    scan_1d = class.scan(code_w, code_h);
                    &scan_1d
                }
                None => &SCANS[bwl - 2][code_h.trailing_zeros() as usize - 2],
            };
            let eob_ctx = usize::from(class.is_some());
            let eob_pt =
                self.read(|c| CoeffCdf::EobPt(eob_pt_class(tx), ptype, eob_ctx).slot(c)) + 1;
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
                    let ctx = match class {
                        Some(class) => class.coeff_base_ctx(pos, &quant, (code_w, code_h)),
                        None => coeff_base_ctx(pos, &quant, bwl, code_w, code_h, offset),
                    };
                    self.read(|cd| CoeffCdf::Base(tx_ctx, ptype, ctx).slot(cd)) as i32
                };
                if level > NUM_BASE_LEVELS {
                    let ctx = match class {
                        Some(class) => class.coeff_br_ctx(pos, &quant, (code_w, code_h)),
                        None => coeff_br_ctx(pos, &quant, bwl, code_w, code_h),
                    };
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
    fn transform_type(&mut self, b: &Block, tx: TxSize) -> TxType {
        let set = tx_set(tx, self.f.reduced_tx_set);
        // `get_qindex( 1, segment_id )`, which is `base_q_idx` when segmentation is off.
        let qindex = get_qindex(&self.f.segmentation, self.f.base_q_idx, b.segment, None);
        if set == TxSet::DctOnly || qindex == 0 {
            return TxType::DctDct;
        }
        let sqr = tx_size_sqr(tx);
        // `intraDir`: a filter-intra block keys the CDF by its filter mode's direction.
        let dir = usize::from(
            b.filter_intra
                .map_or(b.y_mode, |m| FILTER_INTRA_MODE_TO_INTRA_DIR[usize::from(m)]),
        );
        if set == TxSet::Intra1 {
            // `get_tx_set` puts a 16-sample shorter side in TX_SET_INTRA_2, so `sqr` is 0 or 1.
            let symbol = self.read(|c| c.intra_tx_type_set1[sqr][dir].slot());
            TX_TYPE_INTRA_INV_SET1[symbol]
        } else {
            let symbol = self.read(|c| CoeffCdf::TxType(sqr, dir).slot(c));
            TX_TYPE_INTRA_INV_SET2[symbol]
        }
    }

    /// `compute_tx_type` (§5.11.40) for an intra block.
    ///
    /// The spec's `txSzSqrUp > TX_32X32` early return is left to [`tx_set`]: a 64-sample side is
    /// `TX_SET_DCTONLY`, which yields `DCT_DCT` for chroma below and for luma through
    /// `transform_type`, so the guard had no input on which it decided anything.
    fn compute_tx_type(&self, b: &Block, plane: usize, tx: TxSize) -> TxType {
        if b.lossless {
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

    #[test]
    fn one_dimensional_classes_follow_get_tx_class() {
        assert_eq!(TxClass1d::of(TxType::VDct), Some(TxClass1d::Vert));
        assert_eq!(TxClass1d::of(TxType::VAdst), Some(TxClass1d::Vert));
        assert_eq!(TxClass1d::of(TxType::VFlipadst), Some(TxClass1d::Vert));
        assert_eq!(TxClass1d::of(TxType::HDct), Some(TxClass1d::Horiz));
        assert_eq!(TxClass1d::of(TxType::HAdst), Some(TxClass1d::Horiz));
        assert_eq!(TxClass1d::of(TxType::HFlipadst), Some(TxClass1d::Horiz));
        assert_eq!(TxClass1d::of(TxType::Idtx), None);
        assert_eq!(TxClass1d::of(TxType::DctDct), None);
    }

    #[test]
    fn one_dimensional_scans_are_the_spec_tables() {
        // `Mrow_Scan_8x4` and `Mcol_Scan_8x4` (§9.2), an 8-wide, 4-high region.
        assert_eq!(TxClass1d::Vert.scan(8, 4), (0..32).collect::<Vec<_>>());
        assert_eq!(
            TxClass1d::Horiz.scan(8, 4),
            [
                0, 8, 16, 24, 1, 9, 17, 25, 2, 10, 18, 26, 3, 11, 19, 27, 4, 12, 20, 28, 5, 13, 21,
                29, 6, 14, 22, 30, 7, 15, 23, 31
            ]
        );
        // `Mcol_Scan_4x8`.
        assert_eq!(
            TxClass1d::Horiz.scan(4, 8),
            [
                0, 4, 8, 12, 16, 20, 24, 28, 1, 5, 9, 13, 17, 21, 25, 29, 2, 6, 10, 14, 18, 22, 26,
                30, 3, 7, 11, 15, 19, 23, 27, 31
            ]
        );
    }

    #[test]
    fn one_dimensional_coeff_base_ctx_reads_along_the_class() {
        // A 4×4 region with one level at each place a neighbourhood might read; Min(|q|, 3) caps
        // the 7, and each class keys on its own coordinate.
        let mut quant = vec![0i32; 16];
        quant[1] = 1; // (0, 1)
        quant[4] = 7; // (1, 0)
        quant[2] = 2; // (0, 2): read by HORIZ only
        quant[8] = 2; // (2, 0): read by VERT only
        // At pos 0: HORIZ sums 1 + 3 + 2 (+ 0, 0) = 6 → ctx 3, at column 0.
        assert_eq!(TxClass1d::Horiz.coeff_base_ctx(0, &quant, (4, 4)), 3 + 26);
        // VERT sums 1 + 3 + 2 = 6 too, at row 0.
        assert_eq!(TxClass1d::Vert.coeff_base_ctx(0, &quant, (4, 4)), 3 + 26);
        // At (0, 3) on an empty row: HORIZ keys column 3 → offset 10, VERT row 0 → offset 0.
        let empty = vec![0i32; 16];
        assert_eq!(TxClass1d::Horiz.coeff_base_ctx(3, &empty, (4, 4)), 26 + 10);
        assert_eq!(TxClass1d::Vert.coeff_base_ctx(3, &empty, (4, 4)), 26);
        // At (1, 0): VERT keys row 1 → offset 5; HORIZ column 0.
        assert_eq!(TxClass1d::Vert.coeff_base_ctx(4, &empty, (4, 4)), 26 + 5);
        assert_eq!(TxClass1d::Horiz.coeff_base_ctx(4, &empty, (4, 4)), 26);
        // Neighbours past the region's edge are skipped, not wrapped: (0, 3) in a 4-wide region
        // has no (0, 4), which would alias (1, 0).
        assert_eq!(TxClass1d::Horiz.coeff_base_ctx(3, &quant, (4, 4)), 26 + 10);
    }

    #[test]
    fn one_dimensional_coeff_br_ctx_reads_along_the_class() {
        let mut quant = vec![0i32; 16];
        quant[1] = 20; // (0, 1): capped at 15
        quant[2] = 4; // (0, 2): HORIZ only
        quant[8] = 6; // (2, 0): VERT only
        // pos 0 takes the bare magnitude: HORIZ (15 + 4 + 1) >> 1 = 10 → 6; VERT (15 + 6 + 1) >> 1.
        assert_eq!(TxClass1d::Horiz.coeff_br_ctx(0, &quant, (4, 4)), 6);
        assert_eq!(TxClass1d::Vert.coeff_br_ctx(0, &quant, (4, 4)), 6);
        let mut one = vec![0i32; 16];
        one[6] = 1; // (1, 2)
        // (1, 1) reads (1, 2) for both classes: mag (1 + 1) >> 1 = 1. HORIZ: column 1 → +14.
        assert_eq!(TxClass1d::Horiz.coeff_br_ctx(5, &one, (4, 4)), 1 + 14);
        // (0, 1): HORIZ column 1 → +14, VERT row 0 → +7.
        assert_eq!(TxClass1d::Horiz.coeff_br_ctx(1, &one, (4, 4)), 14);
        assert_eq!(TxClass1d::Vert.coeff_br_ctx(1, &one, (4, 4)), 7);
        // (1, 0): HORIZ reads (1, 2) and keys column 0 → 1 + 7; VERT reads (3, 0) instead and keys
        // row 1 → +14.
        assert_eq!(TxClass1d::Horiz.coeff_br_ctx(4, &one, (4, 4)), 1 + 7);
        assert_eq!(TxClass1d::Vert.coeff_br_ctx(4, &one, (4, 4)), 14);
    }
}

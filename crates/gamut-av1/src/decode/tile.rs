//! The tile decoding process for an intra frame: `decode_tile` (§5.11.2) down through the block,
//! mode-info, transform-size, residual and coefficient syntax (§5.11.4–§5.11.39), with each
//! transform block predicted (§7.11.2, via [`super::predict`]) and reconstructed (§7.12.3) as the
//! syntax reaches it.
//!
//! [`FrameDecoder`] holds what outlives a tile: `CurrFrame` and the per-MI-cell arrays the syntax
//! reads across tile and superblock boundaries. [`TileDecoder`] holds what a tile owns: its symbol
//! decoder and adapting CDFs, the above/left coefficient contexts and the `BlockDecoded` flags.
//!
//! The tools [`FrameDecoder::new`]'s caller has not refused are implemented in full here; a
//! tool signalled at block level that is not implemented (palette, `TX_SET_INTRA_1`) is refused
//! with a typed error where it is read, never approximated.

use gamut_bitstream::SymbolDecoder;
use gamut_color::ChromaSubsampling;
use gamut_core::{Error, Result};

use super::ORIGIN;
use super::block::{
    BLOCK_4X4, BLOCK_8X8, BLOCK_64X64, Partition, h4, max_tx_depth, max_tx_size, mi_height_log2,
    mi_width_log2, split_tx_size, tx_size_sqr, tx_size_sqr_up, w4,
};
use super::header::{FrameHeader, TxMode};
use super::obu::SequenceHeader;
use super::predict::{
    DC_PRED, IntraEdges, IntraMode, LumaExtent, PlaneRef, UV_CFL_PRED, chroma_from_luma,
    is_directional, is_smooth, predict_intra,
};
use crate::cdf::{self, CdfContext};
use crate::geom::plane_residual_size;
use crate::quant::{ac_q, dc_q, dequant};
use crate::tile::{
    CoeffCdf, SCANS, chroma_tx_size, coeff_base_ctx, coeff_base_eob_ctx, coeff_br_ctx,
    eob_pt_class, qctx_for, split_or_horz_cdf, split_or_vert_cdf,
};
use crate::transform::{TxSize, TxType, inverse_transform_2d};

/// The superblock side in MI units (`BLOCK_64X64`; 128×128 superblocks are refused upstream).
const SB_MI: usize = 16;
/// `MAX_ANGLE_DELTA` (§3).
const MAX_ANGLE_DELTA: i32 = 3;
/// `DELTA_Q_SMALL` (§3).
const DELTA_Q_SMALL: usize = 3;
/// `NUM_BASE_LEVELS` (§3).
const NUM_BASE_LEVELS: i32 = 2;
/// `COEFF_BASE_RANGE` (§3).
const COEFF_BASE_RANGE: i32 = 12;
/// `BR_CDF_SIZE` (§3).
const BR_CDF_SIZE: i32 = 4;
/// The longest Golomb prefix accepted: a longer one codes a level no conformant stream reaches
/// (the decoded level is masked to 20 bits), so it is refused rather than looped on.
const MAX_GOLOMB_LENGTH: u32 = 32;
/// `Intra_Mode_Context[INTRA_MODES]` (§8.3.2).
const INTRA_MODE_CONTEXT: [usize; 13] = [0, 1, 2, 3, 4, 4, 4, 4, 3, 0, 1, 2, 0];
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

/// What one MI cell remembers for the blocks decoded after it (the spec's `MiSizes`, `YModes`,
/// `UVModes`, `Skips` and `InterTxSizes` arrays at that position).
#[derive(Clone, Copy)]
struct MiCell {
    /// `MiSizes`.
    size: u8,
    /// `YModes`.
    y_mode: u8,
    /// `UVModes`.
    uv_mode: u8,
    /// `Skips`.
    skip: bool,
    /// `InterTxSizes`.
    tx_size: TxSize,
}

/// The frame-level decoding state: `CurrFrame` and the MI-cell arrays.
pub(super) struct FrameDecoder {
    /// `CurrFrame`, one buffer per plane, padded to whole superblocks.
    planes: [Vec<u16>; 3],
    /// Row stride of each plane.
    strides: [usize; 3],
    /// `NumPlanes`.
    num_planes: usize,
    /// `(subsampling_x, subsampling_y)`.
    ss: (u32, u32),
    /// `BitDepth`.
    bit_depth: u32,
    /// `MiRows`, `MiCols`.
    mi_rows: usize,
    mi_cols: usize,
    /// The MI-cell arrays, `mi_stride` cells per row, padded to whole superblocks.
    mi: Vec<MiCell>,
    mi_stride: usize,
    /// The frame header values the tile syntax reads.
    base_q_idx: i32,
    delta_q: [[i32; 2]; 3],
    delta_q_present: bool,
    delta_q_res: u32,
    tx_mode_select: bool,
    reduced_tx_set: bool,
    allow_screen_content_tools: bool,
    adapt_cdfs: bool,
    /// `cdef_bits` when `read_cdef` reads an index (`enable_cdef` and not coded-lossless).
    cdef_bits: Option<u32>,
    edge_filter: bool,
}

/// The per-block state the syntax builds up in `decode_block` (§5.11.5).
struct Block {
    r: usize,
    c: usize,
    size: usize,
    has_chroma: bool,
    avail_u: bool,
    avail_l: bool,
    avail_u_chroma: bool,
    avail_l_chroma: bool,
    skip: bool,
    y_mode: u8,
    uv_mode: u8,
    angle_y: i32,
    angle_uv: i32,
    cfl_alpha: [i32; 2],
    tx_size: TxSize,
    /// The luma transform type of the transform block being decoded (`TxTypes` at its position).
    luma_tx_type: TxType,
    /// `MaxLumaW`, `MaxLumaH`.
    luma_extent: LumaExtent,
}

impl FrameDecoder {
    /// The decoding state for one frame, with `CurrFrame` allocated for its padded MI grid.
    ///
    /// The caller has applied the decoder's limits and refused every tool the tile syntax here
    /// does not implement; what is left is read from the headers.
    pub(super) fn new(seq: &SequenceHeader, fh: &FrameHeader) -> Self {
        let mi_rows = fh.mi_rows as usize;
        let mi_cols = fh.mi_cols as usize;
        let padded_rows = mi_rows.next_multiple_of(SB_MI);
        let padded_cols = mi_cols.next_multiple_of(SB_MI);
        let sub = seq.color.subsampling;
        let factors = sub.factors();
        let ss = (
            factors.width().trailing_zeros(),
            factors.height().trailing_zeros(),
        );
        let num_planes = sub.num_planes();
        let luma = (padded_cols * 4, padded_rows * 4);
        let strides = [luma.0, luma.0 >> ss.0, luma.0 >> ss.0];
        let rows = [luma.1, luma.1 >> ss.1, luma.1 >> ss.1];
        let planes = std::array::from_fn(|p| {
            if p < num_planes {
                vec![0; strides[p] * rows[p]]
            } else {
                Vec::new()
            }
        });
        let q = &fh.quant;
        Self {
            planes,
            strides,
            num_planes,
            ss,
            bit_depth: u32::from(seq.color.bit_depth.bits()),
            mi_rows,
            mi_cols,
            mi: vec![
                MiCell {
                    size: 0,
                    y_mode: DC_PRED,
                    uv_mode: DC_PRED,
                    skip: false,
                    tx_size: TxSize::Tx4x4,
                };
                padded_rows * padded_cols
            ],
            mi_stride: padded_cols,
            base_q_idx: i32::from(q.base_q_idx),
            delta_q: [
                [q.delta_q_y_dc, 0],
                [q.delta_q_u_dc, q.delta_q_u_ac],
                [q.delta_q_v_dc, q.delta_q_v_ac],
            ],
            delta_q_present: fh.delta_q_present,
            delta_q_res: fh.delta_q_res,
            tx_mode_select: fh.tx_mode == TxMode::Select,
            reduced_tx_set: fh.reduced_tx_set,
            allow_screen_content_tools: fh.allow_screen_content_tools,
            adapt_cdfs: !fh.disable_cdf_update,
            cdef_bits: (seq.enable_cdef && !fh.coded_lossless).then_some(fh.cdef.bits),
            edge_filter: seq.enable_intra_edge_filter,
        }
    }

    /// Decodes one tile's coded bytes into `CurrFrame` (§5.11.1's per-tile loop body).
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error for a block-level
    /// tool this decoder does not implement, and an
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for a tile whose
    /// syntax is malformed or whose trailing bits fail §8.2.4.
    pub(super) fn decode_tile(
        &mut self,
        data: &[u8],
        rows: (usize, usize),
        cols: (usize, usize),
    ) -> Result<()> {
        let mut t = TileDecoder::new(self, data, rows, cols);
        t.decode()?;
        if !t.sym.exit_symbol() {
            return Err(Error::invalid_input(
                ORIGIN,
                "AV1 decode: tile data does not end in conformant trailing bits",
            ));
        }
        Ok(())
    }

    /// The decoded frame cropped to `width × height`: one row-major plane per component, chroma at
    /// its subsampled size.
    pub(super) fn into_planes(
        self,
        width: usize,
        height: usize,
        sub: ChromaSubsampling,
    ) -> [Vec<u16>; 3] {
        let (cw, ch) = sub.chroma_dimensions(width as u32, height as u32);
        let dims = [
            (width, height),
            (cw as usize, ch as usize),
            (cw as usize, ch as usize),
        ];
        let mut out: [Vec<u16>; 3] = Default::default();
        for p in 0..self.num_planes {
            let (w, h) = dims[p];
            out[p] = (0..h)
                .flat_map(|y| &self.planes[p][y * self.strides[p]..y * self.strides[p] + w])
                .copied()
                .collect();
        }
        out
    }

    /// The MI cell at `(r, c)`.
    fn cell(&self, r: usize, c: usize) -> &MiCell {
        &self.mi[r * self.mi_stride + c]
    }
}

/// The per-tile decoding state.
struct TileDecoder<'f, 'd> {
    f: &'f mut FrameDecoder,
    sym: SymbolDecoder<'d>,
    cdfs: CdfContext,
    /// `MiRowStart..MiRowEnd`, `MiColStart..MiColEnd`.
    rows: (usize, usize),
    cols: (usize, usize),
    /// `AboveLevelContext`, `AboveDcContext`, `LeftLevelContext`, `LeftDcContext`, per plane,
    /// indexed by the plane's absolute 4-sample column (row) and padded past the frame edge.
    above_level: [Vec<u8>; 3],
    above_dc: [Vec<u8>; 3],
    left_level: [Vec<u8>; 3],
    left_dc: [Vec<u8>; 3],
    /// `BlockDecoded[plane][y][x]` for `y, x` in `-1..=16`, stored from index 0.
    block_decoded: [[[bool; BD_SIDE]; BD_SIDE]; 3],
    /// Whether this superblock's `cdef_idx` has been read (`cdef_idx[][] != -1`).
    cdef_read: bool,
    /// `ReadDeltas`.
    read_deltas: bool,
    /// `CurrentQIndex`.
    current_qindex: i32,
}

/// The side of the `BlockDecoded` grid: the superblock's 16 MI cells plus one on each side.
const BD_SIDE: usize = SB_MI + 2;

impl<'f, 'd> TileDecoder<'f, 'd> {
    fn new(
        f: &'f mut FrameDecoder,
        data: &'d [u8],
        rows: (usize, usize),
        cols: (usize, usize),
    ) -> Self {
        let ctx_len = |n: usize, s: u32| (n.next_multiple_of(SB_MI) >> s) + SB_MI;
        let above = |f: &FrameDecoder| -> [Vec<u8>; 3] {
            std::array::from_fn(|p| vec![0; ctx_len(f.mi_cols, if p > 0 { f.ss.0 } else { 0 })])
        };
        let left = |f: &FrameDecoder| -> [Vec<u8>; 3] {
            std::array::from_fn(|p| vec![0; ctx_len(f.mi_rows, if p > 0 { f.ss.1 } else { 0 })])
        };
        let (above_level, above_dc) = (above(f), above(f));
        let (left_level, left_dc) = (left(f), left(f));
        let cdfs = CdfContext::new(qctx_for(f.base_q_idx));
        let current_qindex = f.base_q_idx;
        Self {
            f,
            sym: SymbolDecoder::new(data),
            cdfs,
            rows,
            cols,
            above_level,
            above_dc,
            left_level,
            left_dc,
            block_decoded: [[[false; BD_SIDE]; BD_SIDE]; 3],
            cdef_read: false,
            read_deltas: false,
            current_qindex,
        }
    }

    /// Decodes a symbol against an adapting CDF.
    fn read(&mut self, slot: impl FnOnce(&mut CdfContext) -> cdf::CdfSlot<'_>) -> usize {
        let adapt = self.f.adapt_cdfs;
        cdf::decode(&mut self.sym, slot(&mut self.cdfs), adapt)
    }

    /// `L(n)`.
    fn literal(&mut self, n: u32) -> u32 {
        self.sym.decode_literal(n)
    }

    /// `(subsampling_x, subsampling_y)` for `plane`.
    fn sub(&self, plane: usize) -> (u32, u32) {
        if plane == 0 { (0, 0) } else { self.f.ss }
    }

    /// `is_inside` for the row above / column left of an MI position, within this tile.
    fn inside(&self, r: isize, c: isize) -> bool {
        r >= self.rows.0 as isize
            && r < self.rows.1 as isize
            && c >= self.cols.0 as isize
            && c < self.cols.1 as isize
    }

    /// `decode_tile` (§5.11.2).
    fn decode(&mut self) -> Result<()> {
        for r in (self.rows.0..self.rows.1).step_by(SB_MI) {
            // clear_left_context
            for p in 0..3 {
                self.left_level[p].fill(0);
                self.left_dc[p].fill(0);
            }
            for c in (self.cols.0..self.cols.1).step_by(SB_MI) {
                self.read_deltas = self.f.delta_q_present;
                self.cdef_read = false;
                self.clear_block_decoded(r, c);
                self.decode_partition(r, c, BLOCK_64X64)?;
            }
        }
        Ok(())
    }

    /// `clear_block_decoded_flags` (§5.11.3).
    fn clear_block_decoded(&mut self, r: usize, c: usize) {
        for plane in 0..self.f.num_planes {
            let (sx, sy) = self.sub(plane);
            let sb_w4 = ((self.cols.1 - c) >> sx) as isize;
            let sb_h4 = ((self.rows.1 - r) >> sy) as isize;
            let grid = &mut self.block_decoded[plane];
            for y in -1..=(SB_MI >> sy) as isize {
                for x in -1..=(SB_MI >> sx) as isize {
                    grid[(y + 1) as usize][(x + 1) as usize] =
                        (y < 0 && x < sb_w4) || (x < 0 && y >= 0 && y < sb_h4);
                }
            }
            grid[(SB_MI >> sy) + 1][0] = false;
        }
    }

    /// `BlockDecoded[plane][y][x]`, `false` outside the grid.
    fn decoded(&self, plane: usize, y: isize, x: isize) -> bool {
        let (y, x) = (y + 1, x + 1);
        (0..BD_SIDE as isize).contains(&y)
            && (0..BD_SIDE as isize).contains(&x)
            && self.block_decoded[plane][y as usize][x as usize]
    }

    /// `decode_partition` (§5.11.4).
    fn decode_partition(&mut self, r: usize, c: usize, bsize: usize) -> Result<()> {
        let (mi_rows, mi_cols) = (self.f.mi_rows, self.f.mi_cols);
        if r >= mi_rows || c >= mi_cols {
            return Ok(());
        }
        let avail_u = self.inside(r as isize - 1, c as isize);
        let avail_l = self.inside(r as isize, c as isize - 1);
        let num4x4 = w4(bsize);
        let half = num4x4 >> 1;
        let quarter = half >> 1;
        let has_rows = r + half < mi_rows;
        let has_cols = c + half < mi_cols;
        let bsl = mi_width_log2(bsize);
        let ctx = {
            let above = avail_u && mi_width_log2(usize::from(self.f.cell(r - 1, c).size)) < bsl;
            let left = avail_l && mi_height_log2(usize::from(self.f.cell(r, c - 1).size)) < bsl;
            usize::from(left) * 2 + usize::from(above)
        };
        let partition = if bsize < BLOCK_8X8 {
            Partition::None
        } else if has_rows && has_cols {
            Partition::from_symbol(self.read(|c| c.partition(bsl, ctx)))
        } else if has_cols {
            let cdf = split_or_horz_cdf(self.cdfs.partition_probs(bsl, ctx));
            if self.sym.decode_symbol(&cdf) == 1 {
                Partition::Split
            } else {
                Partition::Horz
            }
        } else if has_rows {
            let cdf = split_or_vert_cdf(self.cdfs.partition_probs(bsl, ctx));
            if self.sym.decode_symbol(&cdf) == 1 {
                Partition::Split
            } else {
                Partition::Vert
            }
        } else {
            Partition::Split
        };
        let sub = partition.subsize(bsize).ok_or_else(|| {
            Error::invalid_input(ORIGIN, "AV1 decode: partition with no block size")
        })?;
        let split = Partition::Split.subsize(bsize).unwrap_or(BLOCK_4X4);
        match partition {
            Partition::None => self.decode_block(r, c, sub)?,
            Partition::Horz => {
                self.decode_block(r, c, sub)?;
                if has_rows {
                    self.decode_block(r + half, c, sub)?;
                }
            }
            Partition::Vert => {
                self.decode_block(r, c, sub)?;
                if has_cols {
                    self.decode_block(r, c + half, sub)?;
                }
            }
            Partition::Split => {
                self.decode_partition(r, c, sub)?;
                self.decode_partition(r, c + half, sub)?;
                self.decode_partition(r + half, c, sub)?;
                self.decode_partition(r + half, c + half, sub)?;
            }
            Partition::HorzA => {
                self.decode_block(r, c, split)?;
                self.decode_block(r, c + half, split)?;
                self.decode_block(r + half, c, sub)?;
            }
            Partition::HorzB => {
                self.decode_block(r, c, sub)?;
                self.decode_block(r + half, c, split)?;
                self.decode_block(r + half, c + half, split)?;
            }
            Partition::VertA => {
                self.decode_block(r, c, split)?;
                self.decode_block(r + half, c, split)?;
                self.decode_block(r, c + half, sub)?;
            }
            Partition::VertB => {
                self.decode_block(r, c, sub)?;
                self.decode_block(r, c + half, split)?;
                self.decode_block(r + half, c + half, split)?;
            }
            Partition::Horz4 => {
                for k in 0..4 {
                    if k < 3 || r + quarter * 3 < mi_rows {
                        self.decode_block(r + quarter * k, c, sub)?;
                    }
                }
            }
            Partition::Vert4 => {
                for k in 0..4 {
                    if k < 3 || c + quarter * 3 < mi_cols {
                        self.decode_block(r, c + quarter * k, sub)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// `decode_block` (§5.11.5) for an intra frame.
    fn decode_block(&mut self, r: usize, c: usize, size: usize) -> Result<()> {
        let (bw4, bh4) = (w4(size), h4(size));
        let (sx, sy) = self.f.ss;
        let has_chroma = self.f.num_planes > 1
            && !(bh4 == 1 && sy == 1 && r.is_multiple_of(2))
            && !(bw4 == 1 && sx == 1 && c.is_multiple_of(2));
        let avail_u = self.inside(r as isize - 1, c as isize);
        let avail_l = self.inside(r as isize, c as isize - 1);
        let (avail_u_chroma, avail_l_chroma) = if has_chroma {
            (
                if sy == 1 && bh4 == 1 {
                    self.inside(r as isize - 2, c as isize)
                } else {
                    avail_u
                },
                if sx == 1 && bw4 == 1 {
                    self.inside(r as isize, c as isize - 2)
                } else {
                    avail_l
                },
            )
        } else {
            (false, false)
        };
        let mut b = Block {
            r,
            c,
            size,
            has_chroma,
            avail_u,
            avail_l,
            avail_u_chroma,
            avail_l_chroma,
            skip: false,
            y_mode: DC_PRED,
            uv_mode: DC_PRED,
            angle_y: 0,
            angle_uv: 0,
            cfl_alpha: [0, 0],
            tx_size: TxSize::Tx4x4,
            luma_tx_type: TxType::DctDct,
            luma_extent: LumaExtent { max_w: 0, max_h: 0 },
        };
        self.intra_frame_mode_info(&mut b)?;
        self.read_tx_size(&mut b);
        if b.skip {
            self.reset_block_context(&b);
        }
        let (rows_end, cols_end) = (r + bh4, c + bw4);
        for y in r..rows_end {
            for x in c..cols_end {
                let cell = &mut self.f.mi[y * self.f.mi_stride + x];
                cell.y_mode = b.y_mode;
                if has_chroma {
                    cell.uv_mode = b.uv_mode;
                }
                cell.tx_size = b.tx_size;
            }
        }
        self.residual(&mut b)?;
        for y in r..rows_end {
            for x in c..cols_end {
                let cell = &mut self.f.mi[y * self.f.mi_stride + x];
                cell.size = size as u8;
                cell.skip = b.skip;
            }
        }
        Ok(())
    }

    /// `intra_frame_mode_info` (§5.11.7), with segmentation, intra block copy, delta-LF and
    /// filter-intra refused upstream.
    fn intra_frame_mode_info(&mut self, b: &mut Block) -> Result<()> {
        let skip_ctx = usize::from(b.avail_u && self.f.cell(b.r - 1, b.c).skip)
            + usize::from(b.avail_l && self.f.cell(b.r, b.c - 1).skip);
        b.skip = self.read(|c| c.skip[skip_ctx].slot()) == 1;
        self.read_cdef(b);
        self.read_delta_qindex(b);
        self.read_deltas = false;

        let above = if b.avail_u {
            self.f.cell(b.r - 1, b.c).y_mode
        } else {
            DC_PRED
        };
        let left = if b.avail_l {
            self.f.cell(b.r, b.c - 1).y_mode
        } else {
            DC_PRED
        };
        let (actx, lctx) = (
            INTRA_MODE_CONTEXT[usize::from(above)],
            INTRA_MODE_CONTEXT[usize::from(left)],
        );
        b.y_mode = self.read(|c| c.intra_frame_y_mode[actx][lctx].slot()) as u8;
        b.angle_y = self.read_angle_delta(b.size, b.y_mode);
        if b.has_chroma {
            let y = usize::from(b.y_mode);
            let cfl_allowed = (4 * w4(b.size)).max(4 * h4(b.size)) <= 32;
            b.uv_mode = if cfl_allowed {
                self.read(|c| c.uv_mode_cfl_allowed[y].slot())
            } else {
                self.read(|c| c.uv_mode_cfl_not_allowed[y].slot())
            } as u8;
            if b.uv_mode == UV_CFL_PRED {
                b.cfl_alpha = self.read_cfl_alphas();
            }
            b.angle_uv = self.read_angle_delta(b.size, b.uv_mode);
        }
        if b.size >= BLOCK_8X8
            && w4(b.size) <= 16
            && h4(b.size) <= 16
            && self.f.allow_screen_content_tools
        {
            self.palette_mode_info(b)?;
        }
        Ok(())
    }

    /// `intra_angle_info_y` / `intra_angle_info_uv` (§5.11.42/43).
    fn read_angle_delta(&mut self, size: usize, mode: u8) -> i32 {
        if size >= BLOCK_8X8 && is_directional(mode) {
            let dir = usize::from(mode) - 1;
            self.read(|c| c.angle_delta[dir].slot()) as i32 - MAX_ANGLE_DELTA
        } else {
            0
        }
    }

    /// `read_cfl_alphas` (§5.11.45): `[CflAlphaU, CflAlphaV]`.
    fn read_cfl_alphas(&mut self) -> [i32; 2] {
        let signs = self.read(|c| c.cfl_sign.slot()) + 1;
        let (sign_u, sign_v) = (signs / 3, signs % 3);
        let mut alpha = [0; 2];
        for (k, (sign, other)) in [(sign_u, sign_v), (sign_v, sign_u)].into_iter().enumerate() {
            // CFL_SIGN_ZERO = 0, CFL_SIGN_NEG = 1, CFL_SIGN_POS = 2; the context pairs this
            // component's sign with the other's.
            if sign != 0 {
                let ctx = (sign - 1) * 3 + other;
                let magnitude = self.read(|c| c.cfl_alpha[ctx].slot()) as i32 + 1;
                alpha[k] = if sign == 1 { -magnitude } else { magnitude };
            }
        }
        alpha
    }

    /// `palette_mode_info` (§5.11.46), as far as a block that codes no palette reads it.
    fn palette_mode_info(&mut self, b: &Block) -> Result<()> {
        let bsize_ctx = mi_width_log2(b.size) + mi_height_log2(b.size) - 2;
        // No block in a frame this decoder accepts carries a palette, so the neighbour context
        // (above / left palette present) is always 0.
        if b.y_mode == DC_PRED && self.read(|c| c.palette_y_mode[bsize_ctx][0].slot()) == 1 {
            return Err(Error::unsupported(
                ORIGIN,
                "AV1 decode: palette mode is not implemented",
            ));
        }
        if b.has_chroma && b.uv_mode == DC_PRED && self.read(|c| c.palette_uv_mode[0].slot()) == 1 {
            return Err(Error::unsupported(
                ORIGIN,
                "AV1 decode: chroma palette mode is not implemented",
            ));
        }
        Ok(())
    }

    /// `read_cdef` (§5.11.56). Only the index's presence matters here: a frame whose CDEF
    /// strengths are not all zero is refused upstream, so the value read selects a no-op.
    fn read_cdef(&mut self, b: &Block) {
        if b.skip || self.cdef_read {
            return;
        }
        if let Some(bits) = self.f.cdef_bits {
            self.literal(bits);
            self.cdef_read = true;
        }
    }

    /// `read_delta_qindex` (§5.11.12).
    fn read_delta_qindex(&mut self, b: &Block) {
        if (b.size == BLOCK_64X64 && b.skip) || !self.read_deltas {
            return;
        }
        let mut abs = self.read(|c| c.delta_q.slot());
        if abs == DELTA_Q_SMALL {
            let rem_bits = self.literal(3) + 1;
            abs = self.literal(rem_bits) as usize + (1 << rem_bits) + 1;
        }
        if abs != 0 {
            let negative = self.literal(1) == 1;
            let reduced = if negative { -(abs as i32) } else { abs as i32 };
            self.current_qindex =
                (self.current_qindex + (reduced << self.f.delta_q_res)).clamp(1, 255);
        }
    }

    /// `read_block_tx_size` / `read_tx_size` (§5.11.15/16) for an intra block.
    fn read_tx_size(&mut self, b: &mut Block) {
        let max_rect = max_tx_size(b.size);
        b.tx_size = max_rect;
        if b.size > BLOCK_4X4 && self.f.tx_mode_select {
            let above_w = if b.avail_u {
                self.f.cell(b.r - 1, b.c).tx_size.width()
            } else {
                0
            };
            let left_h = if b.avail_l {
                self.f.cell(b.r, b.c - 1).tx_size.height()
            } else {
                0
            };
            let ctx =
                usize::from(above_w >= max_rect.width()) + usize::from(left_h >= max_rect.height());
            let depth = match max_tx_depth(b.size) {
                4 => self.read(|c| c.tx_size_64x64[ctx].slot()),
                3 => self.read(|c| c.tx_size_32x32[ctx].slot()),
                2 => self.read(|c| c.tx_size_16x16[ctx].slot()),
                _ => self.read(|c| c.tx_size_8x8[ctx].slot()),
            };
            for _ in 0..depth {
                b.tx_size = split_tx_size(b.tx_size);
            }
        }
    }

    /// `reset_block_context` (§5.11.5).
    fn reset_block_context(&mut self, b: &Block) {
        let planes = if b.has_chroma { 3 } else { 1 };
        for plane in 0..planes {
            let (sx, sy) = self.sub(plane);
            for i in (b.c >> sx)..((b.c + w4(b.size)) >> sx) {
                self.above_level[plane][i] = 0;
                self.above_dc[plane][i] = 0;
            }
            for i in (b.r >> sy)..((b.r + h4(b.size)) >> sy) {
                self.left_level[plane][i] = 0;
                self.left_dc[plane][i] = 0;
            }
        }
    }

    /// `residual` (§5.11.34) for an intra block.
    fn residual(&mut self, b: &mut Block) -> Result<()> {
        let (bw, bh) = (4 * w4(b.size), 4 * h4(b.size));
        let width_chunks = (bw >> 6).max(1);
        let height_chunks = (bh >> 6).max(1);
        let chunk_size = if width_chunks > 1 || height_chunks > 1 {
            BLOCK_64X64
        } else {
            b.size
        };
        let sub = self.subsampling();
        for chunk_y in 0..height_chunks {
            for chunk_x in 0..width_chunks {
                for plane in 0..if b.has_chroma { 3 } else { 1 } {
                    let (sx, sy) = self.sub(plane);
                    let tx = if plane == 0 {
                        b.tx_size
                    } else {
                        let (rw, rh) =
                            plane_residual_size(4 * w4(b.size), 4 * h4(b.size), plane, sub)
                                .ok_or_else(invalid_chroma_block)?;
                        chroma_tx_size(rw, rh)
                    };
                    let (step_x, step_y) = (tx.width() >> 2, tx.height() >> 2);
                    let (pw, ph) =
                        plane_residual_size(4 * w4(chunk_size), 4 * h4(chunk_size), plane, sub)
                            .ok_or_else(invalid_chroma_block)?;
                    let base_x = (b.c >> sx) * 4;
                    let base_y = (b.r >> sy) * 4;
                    for y in (0..ph / 4).step_by(step_y) {
                        for x in (0..pw / 4).step_by(step_x) {
                            let x = x + ((chunk_x << 4) >> sx);
                            let y = y + ((chunk_y << 4) >> sy);
                            self.transform_block(b, plane, (base_x, base_y), tx, (x, y))?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The frame's chroma subsampling.
    fn subsampling(&self) -> ChromaSubsampling {
        match self.f.ss {
            (0, 0) => ChromaSubsampling::Cs444,
            (1, 0) => ChromaSubsampling::Cs422,
            _ => ChromaSubsampling::Cs420,
        }
    }

    /// `transform_block` (§5.11.35): predict, then decode and add the residual.
    fn transform_block(
        &mut self,
        b: &mut Block,
        plane: usize,
        (base_x, base_y): (usize, usize),
        tx: TxSize,
        (x, y): (usize, usize),
    ) -> Result<()> {
        let start_x = base_x + 4 * x;
        let start_y = base_y + 4 * y;
        let (sx, sy) = self.sub(plane);
        let row = (start_y << sy) >> 2;
        let col = (start_x << sx) >> 2;
        let sb_row = (row & (SB_MI - 1)) as isize;
        let sb_col = (col & (SB_MI - 1)) as isize;
        let step_x = tx.width() >> 2;
        let step_y = tx.height() >> 2;
        let max_x = (self.f.mi_cols * 4) >> sx;
        let max_y = (self.f.mi_rows * 4) >> sy;
        if start_x >= max_x || start_y >= max_y {
            return Ok(());
        }
        let is_cfl = plane > 0 && b.uv_mode == UV_CFL_PRED;
        let mode = match plane {
            0 => b.y_mode,
            _ if is_cfl => DC_PRED,
            _ => b.uv_mode,
        };
        let (avail_l, avail_u) = if plane == 0 {
            (b.avail_l, b.avail_u)
        } else {
            (b.avail_l_chroma, b.avail_u_chroma)
        };
        let (gy, gx) = (sb_row >> sy, sb_col >> sx);
        let edges = IntraEdges {
            x: start_x,
            y: start_y,
            log2w: tx.log2_width(),
            log2h: tx.log2_height(),
            have_left: avail_l || x > 0,
            have_above: avail_u || y > 0,
            have_above_right: self.decoded(plane, gy - 1, gx + step_x as isize),
            have_below_left: self.decoded(plane, gy + step_y as isize, gx - 1),
            max_x: max_x - 1,
            max_y: max_y - 1,
            bit_depth: self.f.bit_depth,
        };
        let intra = IntraMode {
            mode,
            angle_delta: if plane == 0 { b.angle_y } else { b.angle_uv },
            edge_filter: self.f.edge_filter,
            smooth_neighbour: self.filter_type(b, plane),
        };
        let stride = self.f.strides[plane];
        let mut pred = predict_intra(
            PlaneRef {
                samples: &self.f.planes[plane],
                stride,
            },
            &edges,
            &intra,
        );
        if is_cfl {
            chroma_from_luma(
                &mut pred,
                PlaneRef {
                    samples: &self.f.planes[0],
                    stride: self.f.strides[0],
                },
                (start_x, start_y),
                (tx.log2_width(), tx.log2_height()),
                (sx, sy),
                b.luma_extent,
                b.cfl_alpha[plane - 1],
                self.f.bit_depth,
            );
        }
        let w = tx.width();
        for (i, row_pred) in pred.chunks_exact(w).enumerate() {
            let at = (start_y + i) * stride + start_x;
            self.f.planes[plane][at..at + w].copy_from_slice(row_pred);
        }
        if plane == 0 {
            b.luma_extent = LumaExtent {
                max_w: start_x + step_x * 4,
                max_h: start_y + step_y * 4,
            };
        }
        if !b.skip {
            let (eob, quant, tx_type) = self.coeffs(b, plane, (start_x, start_y), tx)?;
            if eob > 0 {
                self.reconstruct(plane, (start_x, start_y), tx, tx_type, &quant);
            }
        }
        for i in 0..step_y as isize {
            for j in 0..step_x as isize {
                let (yy, xx) = (gy + i + 1, gx + j + 1);
                if (0..BD_SIDE as isize).contains(&yy) && (0..BD_SIDE as isize).contains(&xx) {
                    self.block_decoded[plane][yy as usize][xx as usize] = true;
                }
            }
        }
        Ok(())
    }

    /// `get_filter_type` (§7.11.2.8): whether the block above or to the left predicts smoothly.
    fn filter_type(&self, b: &Block, plane: usize) -> bool {
        let (sx, sy) = self.f.ss;
        let mode_at = |r: usize, c: usize| {
            let cell = self.f.cell(r, c);
            if plane == 0 {
                cell.y_mode
            } else {
                cell.uv_mode
            }
        };
        let above = if if plane == 0 {
            b.avail_u
        } else {
            b.avail_u_chroma
        } {
            let mut r = b.r - 1;
            let mut c = b.c;
            if plane > 0 {
                if sx == 1 && b.c.is_multiple_of(2) {
                    c += 1;
                }
                if sy == 1 && b.r % 2 == 1 {
                    r -= 1;
                }
            }
            is_smooth(mode_at(r, c))
        } else {
            false
        };
        let left = if if plane == 0 {
            b.avail_l
        } else {
            b.avail_l_chroma
        } {
            let mut r = b.r;
            let mut c = b.c - 1;
            if plane > 0 {
                if sx == 1 && b.c % 2 == 1 {
                    c -= 1;
                }
                if sy == 1 && b.r.is_multiple_of(2) {
                    r += 1;
                }
            }
            is_smooth(mode_at(r, c))
        } else {
            false
        };
        above || left
    }

    /// `coeffs` (§5.11.39): the transform block's coefficients in the coded region (stride
    /// `Min(32, w)`), its end of block, and its `PlaneTxType`.
    fn coeffs(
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

    /// The reconstruct process (§7.12.3): dequantize, inverse-transform and add.
    fn reconstruct(
        &mut self,
        plane: usize,
        (x, y): (usize, usize),
        tx: TxSize,
        tx_type: TxType,
        quant: &[i32],
    ) {
        let bd = self.f.bit_depth;
        let qindex = if self.f.delta_q_present {
            self.current_qindex
        } else {
            self.f.base_q_idx
        };
        let [dc_delta, ac_delta] = self.f.delta_q[plane];
        let dc = dc_q(bd, qindex + dc_delta);
        let ac = ac_q(bd, qindex + ac_delta);
        let (w, h) = (tx.width(), tx.height());
        let (tw, th) = (w.min(32), h.min(32));
        let denom = tx.dq_denom();
        let mut coeffs = vec![0i32; w * h];
        for i in 0..th {
            for j in 0..tw {
                let q = if i == 0 && j == 0 { dc } else { ac };
                coeffs[i * w + j] = dequant(quant[i * tw + j], q, denom, bd);
            }
        }
        let residual = inverse_transform_2d(&coeffs, tx, tx_type, bd);
        let stride = self.f.strides[plane];
        let max = (1i32 << bd) - 1;
        for i in 0..h {
            let yy = if tx_type.flip_ud() { h - 1 - i } else { i };
            for j in 0..w {
                let xx = if tx_type.flip_lr() { w - 1 - j } else { j };
                let at = (y + yy) * stride + x + xx;
                let v = i32::from(self.f.planes[plane][at]) + residual[i * w + j];
                self.f.planes[plane][at] = v.clamp(0, max) as u16;
            }
        }
    }
}

/// The error for a block whose chroma residual is `BLOCK_INVALID` (§6.10.4).
fn invalid_chroma_block() -> Error {
    Error::invalid_input(
        ORIGIN,
        "AV1 decode: block size has no chroma residual block at this subsampling",
    )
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

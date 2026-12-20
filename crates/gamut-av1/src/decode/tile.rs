//! The tile decoding process for an intra frame: `decode_tile` (§5.11.2) down through the block,
//! mode-info, transform-size, residual and coefficient syntax (§5.11.4–§5.11.39), with each
//! transform block predicted (§7.11.2, via [`super::predict`]) and reconstructed (§7.12.3) as the
//! syntax reaches it. One transform block's coefficient syntax and transform type sit in
//! [`coeffs`].
//!
//! [`FrameDecoder`] holds what outlives a tile: `CurrFrame` and the per-MI-cell arrays the syntax
//! reads across tile and superblock boundaries. [`TileDecoder`] holds what a tile owns: its symbol
//! decoder and adapting CDFs, the above/left coefficient contexts and the `BlockDecoded` flags.
//!
//! The tools [`FrameDecoder::new`]'s caller has not refused are implemented in full here; a
//! tool signalled at block level that is not implemented (palette) is refused
//! with a typed error where it is read, never approximated.

use gamut_bitstream::SymbolDecoder;
use gamut_color::ChromaSubsampling;
use gamut_core::{Error, Result};

use super::ORIGIN;
use super::block::{
    BLOCK_4X4, BLOCK_8X8, BLOCK_64X64, Partition, h4, max_tx_depth, max_tx_size, mi_height_log2,
    mi_width_log2, split_tx_size, w4,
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
use crate::tile::{chroma_tx_size, qctx_for, split_or_horz_cdf, split_or_vert_cdf};
use crate::transform::{TxSize, TxType, inverse_transform_2d};

mod coeffs;

/// The superblock side in MI units (`BLOCK_64X64`; 128×128 superblocks are refused upstream).
const SB_MI: usize = 16;
/// `MAX_ANGLE_DELTA` (§3).
const MAX_ANGLE_DELTA: i32 = 3;
/// `DELTA_Q_SMALL` (§3).
const DELTA_Q_SMALL: usize = 3;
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

/// The frame-level decoding state: `CurrFrame` and the MI-cell arrays, which the in-loop filters
/// (`super::loopfilter`, `super::cdef`) read once every tile is decoded.
pub(super) struct FrameDecoder {
    /// `CurrFrame`, one buffer per plane, padded to whole superblocks.
    pub(super) planes: [Vec<u16>; 3],
    /// Row stride of each plane.
    pub(super) strides: [usize; 3],
    /// `NumPlanes`.
    pub(super) num_planes: usize,
    /// `(subsampling_x, subsampling_y)`.
    pub(super) ss: (u32, u32),
    /// `BitDepth`.
    pub(super) bit_depth: u32,
    /// `MiRows`, `MiCols`.
    pub(super) mi_rows: usize,
    pub(super) mi_cols: usize,
    /// `LoopfilterTxSizes[plane]`, one entry per 4×4 unit of the plane (`transform_block`).
    lf_tx: [Vec<TxSize>; 3],
    /// `cdef_idx` per 64×64 superblock, raster order. A superblock whose blocks all skip keeps 0
    /// for the spec's `-1`: every one of its 8×8 blocks is then skipped by §7.15.1's own test, so
    /// the two values filter identically.
    cdef_idx: Vec<u8>,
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
    enable_filter_intra: bool,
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
    /// `filter_intra_mode` when `use_filter_intra` is 1.
    filter_intra: Option<u8>,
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
            lf_tx: std::array::from_fn(|p| vec![TxSize::Tx4x4; (strides[p] * rows[p]) >> 4]),
            cdef_idx: vec![0; (padded_rows / SB_MI) * (padded_cols / SB_MI)],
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
            enable_filter_intra: seq.enable_filter_intra,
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

    /// The decoded 8-bit frame cropped to `width × height`: one row-major plane per component,
    /// chroma at its subsampled size.
    ///
    /// Crops and narrows in one pass, so a decode's peak holds `CurrFrame` and the 8-bit output
    /// and never a second, 16-bit copy of the frame. The narrowing is lossless: the caller decodes
    /// only 8-bit streams (`FrameHeader::reject_unsupported_tools`), and every sample written to
    /// `CurrFrame` lies in `0..=(1 << BitDepth) - 1`: a prediction blends in-range samples (and
    /// chroma-from-luma clips), and `TileDecoder::reconstruct` clamps.
    pub(super) fn into_planes8(
        self,
        width: usize,
        height: usize,
        sub: ChromaSubsampling,
    ) -> [Vec<u8>; 3] {
        let (cw, ch) = sub.chroma_dimensions(width as u32, height as u32);
        let dims = [
            (width, height),
            (cw as usize, ch as usize),
            (cw as usize, ch as usize),
        ];
        let mut out: [Vec<u8>; 3] = Default::default();
        for p in 0..self.num_planes {
            let (w, h) = dims[p];
            out[p] = (0..h)
                .flat_map(|y| &self.planes[p][y * self.strides[p]..y * self.strides[p] + w])
                .map(|&s| s as u8)
                .collect();
        }
        out
    }

    /// The MI cell at `(r, c)`.
    fn cell(&self, r: usize, c: usize) -> &MiCell {
        &self.mi[r * self.mi_stride + c]
    }

    /// `Skips[r][c]`.
    pub(super) fn skip(&self, r: usize, c: usize) -> bool {
        self.cell(r, c).skip
    }

    /// Sets `Skips[r][c]`, for the in-loop filters' unit tests.
    #[cfg(test)]
    pub(super) fn set_skip(&mut self, r: usize, c: usize) {
        self.mi[r * self.mi_stride + c].skip = true;
    }

    /// `LoopfilterTxSizes[plane][y4][x4]`, at the plane's 4×4 unit `(y4, x4)`.
    pub(super) fn lf_tx(&self, plane: usize, y4: usize, x4: usize) -> TxSize {
        self.lf_tx[plane][y4 * (self.strides[plane] >> 2) + x4]
    }

    /// `cdef_idx` of the superblock holding MI cell `(r, c)`.
    pub(super) fn cdef_idx(&self, r: usize, c: usize) -> usize {
        usize::from(self.cdef_idx[self.superblock(r, c)])
    }

    /// The raster index of the superblock holding MI cell `(r, c)`.
    fn superblock(&self, r: usize, c: usize) -> usize {
        (r / SB_MI) * (self.mi_stride / SB_MI) + c / SB_MI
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
            filter_intra: None,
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

    /// `intra_frame_mode_info` (§5.11.7), with segmentation, intra block copy and delta-LF refused
    /// upstream.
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
            cdf::INTRA_MODE_CONTEXT[usize::from(above)],
            cdf::INTRA_MODE_CONTEXT[usize::from(left)],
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
        self.filter_intra_mode_info(b);
        Ok(())
    }

    /// `filter_intra_mode_info` (§5.11.24). A block reaching it codes no palette (palette blocks
    /// are refused where they are read).
    fn filter_intra_mode_info(&mut self, b: &mut Block) {
        if self.f.enable_filter_intra
            && b.y_mode == DC_PRED
            && w4(b.size).max(h4(b.size)) <= 8
            && self.read(|c| c.filter_intra[b.size].slot()) == 1
        {
            b.filter_intra = Some(self.read(|c| c.filter_intra_mode.slot()) as u8);
        }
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

    /// `read_cdef` (§5.11.56), for 64×64 superblocks: the first non-skip block reads the
    /// superblock's `cdef_idx`.
    fn read_cdef(&mut self, b: &Block) {
        if b.skip || self.cdef_read {
            return;
        }
        if let Some(bits) = self.f.cdef_bits {
            let sb = self.f.superblock(b.r, b.c);
            self.f.cdef_idx[sb] = self.literal(bits) as u8;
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
            filter_intra: if plane == 0 { b.filter_intra } else { None },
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
        let lf_stride = stride >> 2;
        for i in 0..step_y as isize {
            for j in 0..step_x as isize {
                let unit = (start_y / 4 + i as usize) * lf_stride + start_x / 4 + j as usize;
                self.f.lf_tx[plane][unit] = tx;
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

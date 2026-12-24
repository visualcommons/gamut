//! The tile decoding process for an intra frame: `decode_tile` (§5.11.2) down through the block,
//! mode-info, transform-size, residual and coefficient syntax (§5.11.4–§5.11.39), with each
//! transform block predicted (§7.11.2, via [`super::predict`]) and reconstructed (§7.12.3) as the
//! syntax reaches it. One transform block's coefficient syntax and transform type sit in
//! [`coeffs`], the dequantization and inverse transform in [`recon`], the angle deltas, CfL alphas
//! and filter-intra mode in [`mode_info`], the segment ID and deltas in [`segment`], the
//! superblock walk and `cdef_idx` in [`superblock`], `read_lr` in [`restoration`], and palette
//! mode in [`palette`].
//!
//! [`FrameDecoder`] holds what outlives a tile: `CurrFrame` and the per-MI-cell arrays the syntax
//! reads across tile and superblock boundaries. [`TileDecoder`] holds what a tile owns: its symbol
//! decoder and adapting CDFs, the above/left coefficient contexts and the `BlockDecoded` flags.
//! What [`FrameDecoder::new`]'s caller has not refused is implemented in full, never approximated.

use gamut_bitstream::SymbolDecoder;
use gamut_color::ChromaSubsampling;
use gamut_core::{Error, Result};

use super::ORIGIN;
use super::block::{
    BLOCK_4X4, BLOCK_8X8, BLOCK_64X64, BLOCK_128X128, Partition, h4, max_tx_depth, max_tx_size,
    mi_height_log2, mi_width_log2, split_tx_size, w4,
};
use super::header::{FrameHeader, MAX_SEGMENTS, SEG_LVL_SKIP, SegmentationParams, TxMode};
use super::obu::SequenceHeader;
use super::predict::{
    DC_PRED, IntraEdges, IntraMode, LumaExtent, PlaneRef, UV_CFL_PRED, chroma_from_luma, is_smooth,
    predict_intra,
};
use crate::cdf::{self, CdfContext};
use crate::geom::plane_residual_size;
use crate::tile::{chroma_tx_size, qctx_for, split_or_horz_cdf, split_or_vert_cdf};
use crate::transform::{TxSize, TxType};

mod coeffs;
mod mode_info;
mod palette;
mod recon;
mod restoration;
mod segment;
mod superblock;

use palette::{PALETTE_COLORS, PaletteContext, predict_palette};

/// The largest superblock side in MI units (`BLOCK_128X128`), which sizes the buffers a superblock
/// indexes.
const SB_MI: usize = 32;
/// The side of a 64×64 unit in MI units, the granularity of `cdef_idx` (§5.11.56) whatever the
/// superblock size.
const UNIT64_MI: usize = 16;
/// `DELTA_Q_SMALL` (§3).
const DELTA_Q_SMALL: usize = 3;
/// `FRAME_LF_COUNT` (§3).
const FRAME_LF_COUNT: usize = 4;
/// What one MI cell remembers for the blocks decoded after it (the spec's `MiSizes`, `YModes`,
/// `UVModes`, `Skips` and `InterTxSizes` arrays there; `PaletteSizes` and `PaletteColors` are
/// read only at the above and left neighbours, so the tile keeps them in [`PaletteContext`]).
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
    /// `SegmentIds`.
    segment: u8,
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
    /// `cdef_idx` per 64×64 unit, raster order. A unit whose blocks all skip keeps 0 for the
    /// spec's `-1`: every one of its 8×8 blocks is then skipped by §7.15.1's own test, so the two
    /// values filter identically.
    cdef_idx: Vec<u8>,
    /// `DeltaLFs` per 64×64 unit, in the same raster as `cdef_idx`: `read_delta_lf` reads only in
    /// a superblock's first block (`ReadDeltas`), so every MI cell of a superblock holds the same
    /// `DeltaLF` and one entry stands for them all. Each lane lies in `±MAX_LOOP_FILTER`
    /// (§5.11.13's clip), so fits an `i8`.
    delta_lf: Vec<[i8; FRAME_LF_COUNT]>,
    /// The MI-cell arrays, `mi_stride` cells per row, padded to whole superblocks.
    mi: Vec<MiCell>,
    mi_stride: usize,
    /// The frame header values the tile syntax reads.
    base_q_idx: i32,
    delta_q: [[i32; 2]; 3],
    /// `SegQMLevel[plane]` (§5.9.2) of every lossy segment.
    qm_level: [u8; 3],
    delta_q_present: bool,
    delta_q_res: u32,
    /// `delta_lf_present`, `delta_lf_res`, `delta_lf_multi`.
    delta_lf_present: bool,
    delta_lf_res: u32,
    pub(super) delta_lf_multi: bool,
    /// `segmentation_params()`.
    pub(super) segmentation: SegmentationParams,
    /// `LosslessArray`.
    lossless: [bool; MAX_SEGMENTS],
    /// `sbSize4` and `sbSize`: the superblock side in MI units and its `BLOCK_*` index.
    sb_mi: usize,
    sb_size: usize,
    tx_mode_select: bool,
    reduced_tx_set: bool,
    allow_screen_content_tools: bool,
    enable_filter_intra: bool,
    adapt_cdfs: bool,
    /// `cdef_bits` when `read_cdef` reads an index (`enable_cdef` and not coded-lossless).
    cdef_bits: Option<u32>,
    edge_filter: bool,
    /// `lr_params()` and the restoration units `read_lr` reads.
    pub(super) lr: super::restoration::LrFrame,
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
    /// `segment_id`, always inside `0..=LastActiveSegId`.
    segment: usize,
    /// `Lossless`: `LosslessArray[segment_id]`.
    lossless: bool,
    y_mode: u8,
    uv_mode: u8,
    angle_y: i32,
    angle_uv: i32,
    cfl_alpha: [i32; 2],
    /// `filter_intra_mode` when `use_filter_intra` is 1.
    filter_intra: Option<u8>,
    /// `PaletteSizeY`, `PaletteSizeUV` (0: no palette).
    palette_size: [usize; 2],
    /// `palette_colors_y`, `palette_colors_u`, `palette_colors_v`.
    palette_colors: [[u16; PALETTE_COLORS]; 3],
    /// `ColorMapY`, `ColorMapUV`, row-major at `color_map_stride`.
    color_map: [Vec<u8>; 2],
    color_map_stride: [usize; 2],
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
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error when the padded or
    /// the superres-upscaled luma plane would exceed `isize::MAX` bytes, which only a 32-bit
    /// target with raised limits reaches.
    pub(super) fn new(seq: &SequenceHeader, fh: &FrameHeader) -> Result<Self> {
        // `MiRows`/`MiCols` are at most 2¹⁴ (`frame_*_bits ≤ 16`), so these sums stay in `usize`.
        let mi_rows = fh.mi_rows as usize;
        let mi_cols = fh.mi_cols as usize;
        let (sb_mi, sb_size) = if seq.use_128x128_superblock {
            (32, BLOCK_128X128)
        } else {
            (16, BLOCK_64X64)
        };
        let padded_rows = mi_rows.next_multiple_of(sb_mi);
        let padded_cols = mi_cols.next_multiple_of(sb_mi);
        let luma = (padded_cols * 4, padded_rows * 4);
        // `validate` holds the *returned* bytes to the limits; these planes are padded, hold `u16`
        // and grow by superres. On a 32-bit target a caller-raised limit can admit a frame past
        // `isize::MAX` bytes, where `vec!` panics, or `usize::MAX` samples, where the products
        // below wrap and later indices run off a short plane. The chroma planes, `lf_tx` and the
        // MI array are no larger, so this one check bounds every size product of the decode.
        let upscaled = (fh.upscaled_width as usize, fh.frame_height as usize);
        if !super::planes_fit(luma, upscaled) {
            return Err(Error::unsupported(
                ORIGIN,
                "AV1 decode: the padded or upscaled frame does not fit this target's address space",
            ));
        }
        let units64 = (padded_rows / UNIT64_MI) * (padded_cols / UNIT64_MI);
        let sub = seq.color.subsampling;
        let factors = sub.factors();
        let ss = (
            factors.width().trailing_zeros(),
            factors.height().trailing_zeros(),
        );
        let num_planes = sub.num_planes();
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
        Ok(Self {
            planes,
            strides,
            num_planes,
            ss,
            bit_depth: u32::from(seq.color.bit_depth.bits()),
            mi_rows,
            mi_cols,
            lf_tx: std::array::from_fn(|p| vec![TxSize::Tx4x4; (strides[p] * rows[p]) >> 4]),
            cdef_idx: vec![0; units64],
            delta_lf: vec![[0; FRAME_LF_COUNT]; units64],
            mi: vec![
                MiCell {
                    size: 0,
                    y_mode: DC_PRED,
                    uv_mode: DC_PRED,
                    skip: false,
                    tx_size: TxSize::Tx4x4,
                    segment: 0,
                };
                padded_rows * padded_cols
            ],
            mi_stride: padded_cols,
            base_q_idx: i32::from(q.base_q_idx),
            delta_q: super::dequant::plane_delta_q(q),
            qm_level: super::dequant::plane_qm_level(q),
            delta_q_present: fh.delta_q_present,
            delta_q_res: fh.delta_q_res,
            delta_lf_present: fh.delta_lf_present,
            delta_lf_res: fh.delta_lf_res,
            delta_lf_multi: fh.delta_lf_multi,
            segmentation: fh.segmentation,
            lossless: fh.lossless_array,
            sb_mi,
            sb_size,
            tx_mode_select: fh.tx_mode == TxMode::Select,
            reduced_tx_set: fh.reduced_tx_set,
            allow_screen_content_tools: fh.allow_screen_content_tools,
            enable_filter_intra: seq.enable_filter_intra,
            adapt_cdfs: !fh.disable_cdf_update,
            cdef_bits: (seq.enable_cdef && !fh.coded_lossless).then_some(fh.cdef.bits),
            edge_filter: seq.enable_intra_edge_filter,
            lr: super::restoration::LrFrame::new(fh, ss),
        })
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

    /// The decoded frame cropped to `width × height`: one row-major plane per component, chroma
    /// at its subsampled size, each sample passed through `sample`.
    ///
    /// Crops and converts in one pass, so an 8-bit decode's peak holds `CurrFrame` and the 8-bit
    /// output and never a second, 16-bit copy of the frame. Every sample written to `CurrFrame`
    /// lies in `0..=(1 << BitDepth) - 1` — a prediction blends in-range samples (and
    /// chroma-from-luma clips), and `TileDecoder::reconstruct` clamps — so narrowing an 8-bit
    /// frame's samples to `u8` is lossless.
    pub(super) fn into_planes<T>(
        self,
        (width, height): (usize, usize),
        sub: ChromaSubsampling,
        sample: impl Fn(u16) -> T,
    ) -> [Vec<T>; 3] {
        let (cw, ch) = sub.chroma_dimensions(width as u32, height as u32);
        let dims = [
            (width, height),
            (cw as usize, ch as usize),
            (cw as usize, ch as usize),
        ];
        let mut out: [Vec<T>; 3] = Default::default();
        for p in 0..self.num_planes {
            let (w, h) = dims[p];
            // Reserved whole: doubling could pass the `isize::MAX` bytes a 32-bit `Vec` panics at.
            out[p].reserve_exact(w * h);
            for row in self.planes[p].chunks_exact(self.strides[p]).take(h) {
                out[p].extend(row[..w].iter().map(|&s| sample(s)));
            }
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

    /// `SegmentIds[r][c]` and `DeltaLFs[r][c]`, what the loop filter's level (§7.14.4) reads.
    pub(super) fn lf_inputs(&self, r: usize, c: usize) -> (usize, [i8; FRAME_LF_COUNT]) {
        let segment = usize::from(self.cell(r, c).segment);
        (segment, self.delta_lf[self.unit64(r, c)])
    }

    /// Sets `SegmentIds[r][c]`, for the loop filter's unit tests.
    #[cfg(test)]
    pub(super) fn set_segment(&mut self, r: usize, c: usize, segment: u8) {
        self.mi[r * self.mi_stride + c].segment = segment;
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

    /// `cdef_idx` of the 64×64 unit holding MI cell `(r, c)`.
    pub(super) fn cdef_idx(&self, r: usize, c: usize) -> usize {
        usize::from(self.cdef_idx[self.unit64(r, c)])
    }

    /// The raster index of the 64×64 unit holding MI cell `(r, c)`.
    fn unit64(&self, r: usize, c: usize) -> usize {
        (r / UNIT64_MI) * (self.mi_stride / UNIT64_MI) + c / UNIT64_MI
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
    /// `BlockDecoded[plane][y][x]` for `y, x` in `-1..=sbSize4`, stored from index 0.
    block_decoded: [[[bool; BD_SIDE]; BD_SIDE]; 3],
    /// The above and left neighbours' palettes.
    palette: PaletteContext,
    /// Whether each 64×64 quadrant of this superblock has had its `cdef_idx` read
    /// (`cdef_idx[][] != -1`), in raster order; a 64×64 superblock uses the first.
    cdef_read: [bool; 4],
    /// `ReadDeltas`.
    read_deltas: bool,
    /// `CurrentQIndex`.
    current_qindex: i32,
    /// `DeltaLF`, reset to zero at the start of each tile (§5.11.2).
    delta_lf: [i32; FRAME_LF_COUNT],
    /// `RefLrWiener` and `RefSgrXqd`, reset with `DeltaLF`.
    lr_refs: restoration::LrRefs,
}

/// The side of the `BlockDecoded` grid: the largest superblock's MI cells plus one on each side.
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
        let palette = PaletteContext::new(f.mi_cols);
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
            palette,
            cdef_read: [false; 4],
            read_deltas: false,
            current_qindex,
            delta_lf: [0; FRAME_LF_COUNT],
            lr_refs: restoration::LrRefs::new(),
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
            segment: 0,
            lossless: self.f.lossless[0],
            y_mode: DC_PRED,
            uv_mode: DC_PRED,
            angle_y: 0,
            angle_uv: 0,
            cfl_alpha: [0, 0],
            filter_intra: None,
            palette_size: [0; 2],
            palette_colors: [[0; PALETTE_COLORS]; 3],
            color_map: Default::default(),
            color_map_stride: [0; 2],
            tx_size: TxSize::Tx4x4,
            luma_tx_type: TxType::DctDct,
            luma_extent: LumaExtent { max_w: 0, max_h: 0 },
        };
        self.intra_frame_mode_info(&mut b)?;
        self.palette_tokens(&mut b);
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
                cell.segment = b.segment as u8;
            }
        }
        self.palette.record(&b);
        Ok(())
    }

    /// `intra_frame_mode_info` (§5.11.7), with intra block copy refused upstream.
    fn intra_frame_mode_info(&mut self, b: &mut Block) -> Result<()> {
        let pre_skip = self.f.segmentation.seg_id_pre_skip;
        if pre_skip {
            self.intra_segment_id(b)?;
        }
        // read_skip (§5.11.11).
        b.skip = if pre_skip && self.f.segmentation.feature_active(b.segment, SEG_LVL_SKIP) {
            true
        } else {
            let skip_ctx = usize::from(b.avail_u && self.f.cell(b.r - 1, b.c).skip)
                + usize::from(b.avail_l && self.f.cell(b.r, b.c - 1).skip);
            self.read(|c| c.skip[skip_ctx].slot()) == 1
        };
        if !pre_skip {
            self.intra_segment_id(b)?;
        }
        self.read_cdef(b);
        self.read_delta_qindex(b);
        self.read_delta_lf(b);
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
            // The `uv_mode` CDF selection (§8.3.2): a lossless block allows CfL exactly when its
            // chroma residual is 4×4, any other block when neither side exceeds 32.
            let cfl_allowed = if b.lossless {
                plane_residual_size(4 * w4(b.size), 4 * h4(b.size), 1, self.subsampling())
                    == Some((4, 4))
            } else {
                (4 * w4(b.size)).max(4 * h4(b.size)) <= 32
            };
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
            self.palette_mode_info(b);
        }
        self.filter_intra_mode_info(b);
        Ok(())
    }

    /// `read_block_tx_size` / `read_tx_size` (§5.11.15/16) for an intra block.
    fn read_tx_size(&mut self, b: &mut Block) {
        if b.lossless {
            b.tx_size = TxSize::Tx4x4;
            return;
        }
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
                    let tx = if plane == 0 || b.lossless {
                        // `Lossless ? TX_4X4 : get_tx_size(plane, TxSize)`: a lossless block's
                        // luma `TxSize` is already `TX_4X4` (`read_tx_size`).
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
        let sb_row = (row & (self.f.sb_mi - 1)) as isize;
        let sb_col = (col & (self.f.sb_mi - 1)) as isize;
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
        let group = plane.min(1);
        let mut pred = if b.palette_size[group] > 0 {
            let map = (&b.color_map[group][..], b.color_map_stride[group]);
            predict_palette(
                &b.palette_colors[plane],
                map,
                (x, y),
                (tx.width(), tx.height()),
            )
        } else {
            predict_intra(
                PlaneRef {
                    samples: &self.f.planes[plane],
                    stride,
                },
                &edges,
                &intra,
            )
        };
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
            // An all-zero block would add a zero residual; `!=` rather than `>` leaves no
            // equivalent `>=` mutant behind.
            if eob != 0 {
                self.reconstruct(b, plane, (start_x, start_y), (tx, tx_type), &quant);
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
}

/// The error for a block whose chroma residual is `BLOCK_INVALID` (§6.10.4).
fn invalid_chroma_block() -> Error {
    Error::invalid_input(
        ORIGIN,
        "AV1 decode: block size has no chroma residual block at this subsampling",
    )
}

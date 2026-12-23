//! Palette mode (§5.11.46–§5.11.50, §7.11.4): a block's luma and chroma palettes, read against the
//! colours its above and left neighbours carry (`get_palette_cache`), its colour index maps, read in
//! anti-diagonal order against the neighbour-derived `ColorOrder`, and the prediction that copies
//! `palette[map]` into a transform block.
//!
//! The colour context (`get_palette_color_context`) and `CeilLog2` are the encoder's own
//! transcriptions, shared rather than restated.

use super::super::block::{h4, mi_height_log2, mi_width_log2, w4};
use super::super::predict::DC_PRED;
use super::{Block, SB_MI, TileDecoder};
use crate::tile::{ceil_log2, palette_color_context};

/// `PALETTE_COLORS` (§3): the largest palette.
pub(super) const PALETTE_COLORS: usize = 8;

/// One block's palettes as its neighbours read them: `PaletteSizes[0..2]` and
/// `PaletteColors[0..2]` (luma, and the chroma palette's U colours; nothing reads V across blocks).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct NeighbourPalette {
    size: [u8; 2],
    colors: [[u16; PALETTE_COLORS]; 2],
}

/// The spec's `PaletteSizes` and `PaletteColors` arrays, kept only where they are read: the
/// syntax reads them solely at `(MiRow - 1, MiCol)` and `(MiRow, MiCol - 1)`, so the tile holds
/// the last block's palettes per MI column (above) and per MI row of the superblock row (left),
/// as libaom's above/left contexts do, rather than a copy in every MI cell of the frame.
///
/// That is exact because decoding order is top-to-bottom within an MI column and left-to-right
/// within an MI row: the last block written at column `c` before `(r, c)` is the one covering
/// `(r - 1, c)`, and the last at row `r` the one covering `(r, c - 1)`. Entries for positions
/// outside the tile are never read (`AvailU`/`AvailL` are tile-local), so none is reset.
///
/// The `q16-128x128-2x2tiles-palette` fixture of `tests/decode_profile0.rs` codes palette blocks on
/// both sides of a tile column and a tile row edge. It fails only when a read ignores the tile
/// bound *and* one context is shared across tiles: `TileDecoder::new` builds a fresh context per
/// tile, and the fixture's tiles are one superblock each, so there an unguarded read alone finds an
/// empty entry and decodes unchanged.
pub(super) struct PaletteContext {
    /// Indexed by absolute MI column, padded to whole superblocks.
    above: Vec<NeighbourPalette>,
    /// Indexed by MI row modulo the largest superblock side (a block never crosses a superblock
    /// row, at either superblock size).
    left: [NeighbourPalette; SB_MI],
}

impl PaletteContext {
    /// An empty context for a frame `mi_cols` MI columns wide.
    pub(super) fn new(mi_cols: usize) -> Self {
        Self {
            above: vec![NeighbourPalette::default(); mi_cols.next_multiple_of(SB_MI)],
            left: [NeighbourPalette::default(); SB_MI],
        }
    }

    /// The palettes of the block covering `(r - 1, c)`.
    fn above(&self, c: usize) -> &NeighbourPalette {
        &self.above[c]
    }

    /// The palettes of the block covering `(r, c - 1)`.
    fn left(&self, r: usize) -> &NeighbourPalette {
        &self.left[r % SB_MI]
    }

    /// Records `b`'s palettes as the above entry of its columns and the left entry of its rows.
    pub(super) fn record(&mut self, b: &Block) {
        let entry = NeighbourPalette {
            size: b.palette_size.map(|n| n as u8),
            colors: [b.palette_colors[0], b.palette_colors[1]],
        };
        self.fill((b.r, b.c), b.size, entry);
    }

    /// Makes `entry` the above entry of a `size` block at MI `(r, c)`'s columns and the left
    /// entry of its rows.
    fn fill(&mut self, (r, c): (usize, usize), size: usize, entry: NeighbourPalette) {
        self.above[c..c + w4(size)].fill(entry);
        let row = r % SB_MI;
        self.left[row..row + h4(size)].fill(entry);
    }
}

impl TileDecoder<'_, '_> {
    /// `palette_mode_info` (§5.11.46).
    pub(super) fn palette_mode_info(&mut self, b: &mut Block) {
        // The caller admits `BLOCK_8X8` (3) and up with sides of at most 16 MI, whose logs sum to
        // `2..=8`: `bsize_ctx` is in `0..=6`, the CDFs' seven rows.
        let bsize_ctx = mi_width_log2(b.size) + mi_height_log2(b.size) - 2;
        if b.y_mode == DC_PRED {
            let ctx = usize::from(b.avail_u && self.palette.above(b.c).size[0] > 0)
                + usize::from(b.avail_l && self.palette.left(b.r).size[0] > 0);
            if self.read(|c| c.palette_y_mode[bsize_ctx][ctx].slot()) == 1 {
                let n = self.read(|c| c.palette_y_size[bsize_ctx].slot()) + 2;
                let cache = self.palette_cache(b, 0);
                b.palette_colors[0] = self.palette_colors(n, &cache, 1);
                b.palette_size[0] = n;
            }
        }
        if b.has_chroma && b.uv_mode == DC_PRED {
            let ctx = usize::from(b.palette_size[0] > 0);
            if self.read(|c| c.palette_uv_mode[ctx].slot()) == 1 {
                let n = self.read(|c| c.palette_uv_size[bsize_ctx].slot()) + 2;
                let cache = self.palette_cache(b, 1);
                b.palette_colors[1] = self.palette_colors(n, &cache, 0);
                b.palette_colors[2] = self.palette_colors_v(n);
                b.palette_size[1] = n;
            }
        }
    }

    /// `get_palette_cache( plane )`: the above (within this superblock row) and left neighbours'
    /// palettes, merged in ascending order without repeats — the spec's merge of two sorted lists,
    /// which its own note equates to this sort and dedup.
    fn palette_cache(&self, b: &Block, plane: usize) -> Vec<u16> {
        let palette = |n: &NeighbourPalette| n.colors[plane][..usize::from(n.size[plane])].to_vec();
        let mut cache = Vec::with_capacity(2 * PALETTE_COLORS);
        if !b.r.is_multiple_of(16) {
            cache.extend(palette(self.palette.above(b.c)));
        }
        if b.avail_l {
            cache.extend(palette(self.palette.left(b.r)));
        }
        cache.sort_unstable();
        cache.dedup();
        cache
    }

    /// `palette_colors_y` (`step = 1`) or `palette_colors_u` (`step = 0`), read by
    /// [`palette_colors`].
    fn palette_colors(&mut self, n: usize, cache: &[u16], step: u32) -> [u16; PALETTE_COLORS] {
        let bd = self.f.bit_depth;
        palette_colors(|k| self.literal(k), (n, bd), cache, step)
    }

    /// `palette_colors_v`, read by [`palette_colors_v`].
    fn palette_colors_v(&mut self, n: usize) -> [u16; PALETTE_COLORS] {
        let bd = self.f.bit_depth;
        palette_colors_v(|k| self.literal(k), (n, bd))
    }

    /// `palette_tokens` (§5.11.49): the colour index maps of the planes `b` codes a palette for.
    pub(super) fn palette_tokens(&mut self, b: &mut Block) {
        let left = (self.f.mi_cols - b.c, self.f.mi_rows - b.r);
        for plane in 0..2 {
            if b.palette_size[plane] > 0 {
                let ss = if plane == 0 { (0, 0) } else { self.f.ss };
                let (block, onscreen) = map_extents(b.size, left, ss);
                b.color_map[plane] = self.color_map(b.palette_size[plane], block, onscreen, plane);
                b.color_map_stride[plane] = block.0;
            }
        }
    }

    /// One plane's `ColorMapY` / `ColorMapUV`: `color_index_map` then each further on-screen
    /// index in anti-diagonal order, as a position in the neighbour-derived `ColorOrder`; then the
    /// off-screen part ([`extend_offscreen`]).
    fn color_map(
        &mut self,
        n: usize,
        (bw, bh): (usize, usize),
        onscreen: (usize, usize),
        plane: usize,
    ) -> Vec<u8> {
        // Every index written is under `n <= 8`: `decode_ns(n)` is, and a symbol of the `n`-ary
        // CDF picks one of `order`'s first `n` entries, a permutation of `0..n`. So neither the
        // colour context's scores nor `predict_palette`'s lookup can run past 8 entries.
        let mut map = vec![0u8; bw * bh];
        map[0] = self.sym.decode_ns(n as u32) as u8;
        for (r, c) in diagonal_order(onscreen).into_iter().skip(1) {
            let (order, ctx) = palette_color_context(&map, bw, r, c, n);
            let symbol = if plane == 0 {
                self.read(|cd| cd.palette_color_y(n, ctx))
            } else {
                self.read(|cd| cd.palette_color_uv(n, ctx))
            };
            map[r * bw + c] = order[symbol] as u8;
        }
        extend_offscreen(&mut map, bw, onscreen);
        map
    }
}

/// The `palette_colors_y` (`step = 1`) or `palette_colors_u` (`step = 0`) syntax over a source of
/// `L(k)` reads, for an `n`-colour palette at `BitDepth` `bd`: cache reuse flags, a literal first
/// new colour, then ascending deltas whose width narrows to the range left above each colour;
/// sorted. The two planes differ only in that a luma delta is coded less one
/// (`palette_delta_y++`) and so its range stops one short.
fn palette_colors(
    mut literal: impl FnMut(u32) -> u32,
    (n, bd): (usize, u32),
    cache: &[u16],
    step: u32,
) -> [u16; PALETTE_COLORS] {
    let mut colors = [0u16; PALETTE_COLORS];
    let mut idx = 0;
    for &cached in cache {
        if idx == n {
            break;
        }
        if literal(1) == 1 {
            colors[idx] = cached;
            idx += 1;
        }
    }
    if idx < n {
        colors[idx] = literal(bd) as u16;
        idx += 1;
    }
    if idx < n {
        let mut bits = bd - 3 + literal(2);
        for i in idx..n {
            let delta = literal(bits) + step;
            colors[i] = clip1(u32::from(colors[i - 1]) + delta, bd);
            // `Clip1` keeps the colour at or below `(1 << bd) - 1` and `step` is at most 1.
            let range = (1usize << bd) - usize::from(colors[i]) - step as usize;
            bits = bits.min(ceil_log2(range));
        }
    }
    colors[..n].sort_unstable();
    colors
}

/// The `palette_colors_v` syntax over a source of `L(k)` reads: literal colours, or a literal first
/// colour and signed deltas that wrap around the sample range.
fn palette_colors_v(
    mut literal: impl FnMut(u32) -> u32,
    (n, bd): (usize, u32),
) -> [u16; PALETTE_COLORS] {
    let mut colors = [0u16; PALETTE_COLORS];
    if literal(1) == 1 {
        let max = 1i32 << bd;
        let bits = bd - 4 + literal(2);
        colors[0] = literal(bd) as u16;
        for i in 1..n {
            let mut delta = literal(bits) as i32;
            if delta != 0 && literal(1) == 1 {
                delta = -delta;
            }
            // One wrap suffices: |delta| < 2^(BitDepth - 1), so the sum stays in -max..2 * max.
            let val = (i32::from(colors[i - 1]) + delta).rem_euclid(max);
            colors[i] = val as u16;
        }
    } else {
        for color in &mut colors[..n] {
            *color = literal(bd) as u16;
        }
    }
    colors
}

/// `Clip1` (§4.7) for a non-negative value at `BitDepth` `bd`.
fn clip1(v: u32, bd: u32) -> u16 {
    v.min((1 << bd) - 1) as u16
}

/// `palette_tokens`' `(blockWidth, blockHeight)` and `(onscreenWidth, onscreenHeight)` for a block
/// of `size` with `left = (MiCols - MiCol, MiRows - MiRow)` MI columns and rows left in the frame,
/// on a plane subsampled by `(sx, sy)`.
///
/// The spec widens a chroma side under 4 by `+= 2`. That side is always 2 (a 4-sample luma side,
/// subsampled), so the result is 4. Its on-screen part is 2 as well: `MiCols` and `MiRows` are
/// even, so a block never crosses the frame edge along a 4-sample side. In the other direction,
/// a side of 8 or more starts on an even MI position, so at least 8 luma samples, and so 4
/// chroma samples, of it are on screen. Every side the MI grid allows therefore meets the spec
/// when floored at 4. The floor is written that way because `+ 2` and `* 2` agree on 2, so the
/// spec's form only produced mutants no input could tell apart.
fn map_extents(
    size: usize,
    (cols, rows): (usize, usize),
    (sx, sy): (u32, u32),
) -> ((usize, usize), (usize, usize)) {
    let side =
        |luma: usize, left: usize, s: u32| ((luma >> s).max(4), (luma.min(4 * left) >> s).max(4));
    let (bw, ow) = side(4 * w4(size), cols, sx);
    let (bh, oh) = side(4 * h4(size), rows, sy);
    ((bw, bh), (ow, oh))
}

/// The on-screen `(row, column)` positions of a colour map in `palette_tokens`' order: by
/// anti-diagonal, and down each one from its top-right end.
fn diagonal_order((ow, oh): (usize, usize)) -> Vec<(usize, usize)> {
    let mut order: Vec<_> = (0..oh).flat_map(|r| (0..ow).map(move |c| (r, c))).collect();
    order.sort_unstable_by_key(|&(r, c)| (r + c, r));
    order
}

/// The off-screen part of a `bw`-wide colour map whose top-left `(ow, oh)` is decoded: each
/// on-screen row copies its last on-screen index rightwards, then each row below copies the last
/// on-screen row.
fn extend_offscreen(map: &mut [u8], bw: usize, (ow, oh): (usize, usize)) {
    for row in map.chunks_exact_mut(bw).take(oh) {
        let last = row[ow - 1];
        row[ow..].fill(last);
    }
    let (on, off) = map.split_at_mut(oh * bw);
    for row in off.chunks_exact_mut(bw) {
        row.copy_from_slice(&on[(oh - 1) * bw..]);
    }
}

/// The palette prediction process (§7.11.4): the `w × h` transform block at `(x, y)` (in 4×4 units
/// from the block's top-left) is `palette[map]`, row-major.
///
/// The transform block lies inside the map: both are laid out over the same `Block_Width` ×
/// `Block_Height` plane block, a chroma side floored at 4 in each (`map_extents`,
/// `plane_residual_size`), and `residual` refuses a block with no chroma residual size first.
pub(super) fn predict_palette(
    palette: &[u16; PALETTE_COLORS],
    (map, stride): (&[u8], usize),
    (x, y): (usize, usize),
    (w, h): (usize, usize),
) -> Vec<u16> {
    (0..h)
        .flat_map(|i| {
            let row = &map[(4 * y + i) * stride + 4 * x..][..w];
            row.iter().map(|&k| palette[usize::from(k)])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::super::block::{BLOCK_8X8, BLOCK_64X64};
    use super::super::MiCell;
    use super::*;

    #[test]
    fn palette_storage_is_one_row_of_columns_and_one_superblock_of_rows() {
        // The frame-sized MI grid carries no palette: a cell stays at its six mode bytes, so
        // palette state no longer scales with the frame area.
        assert!(
            size_of::<MiCell>() <= 8,
            "MiCell is {} bytes",
            size_of::<MiCell>()
        );
        // The tile's palette context is one entry per (superblock-padded) MI column above and
        // one per MI row of a superblock to the left.
        let ctx = PaletteContext::new(17);
        assert_eq!(ctx.above.len(), 32);
        assert_eq!(ctx.left.len(), SB_MI);
    }

    #[test]
    fn palette_context_records_a_block_over_its_columns_and_superblock_rows() {
        let mut ctx = PaletteContext::new(64);
        let entry = NeighbourPalette {
            size: [3, 2],
            colors: [[1, 2, 3, 0, 0, 0, 0, 0], [4, 5, 0, 0, 0, 0, 0, 0]],
        };
        // BLOCK_16X8 (4×2 MI) at MI (18, 8): columns 8..12, superblock rows 2..4.
        ctx.fill((18, 8), 5, entry);
        let empty = NeighbourPalette::default();
        let above: Vec<_> = (7..13).map(|c| *ctx.above(c) == entry).collect();
        assert_eq!(above, [false, true, true, true, true, false]);
        let left: Vec<_> = (17..21).map(|r| *ctx.left(r) == entry).collect();
        assert_eq!(left, [false, true, true, false]);
        assert_eq!(*ctx.left(1), empty);
        // A row reads its entry modulo the largest superblock's 32 rows: row 50 is row 18 of the
        // next 128-row band, row 2 (a 64×64 superblock row away) is not.
        assert_eq!(*ctx.left(50), entry);
        assert_eq!(*ctx.left(2), empty);
    }

    /// Runs `read` against scripted `L(k)` values, returning its result and each `k` it asked for.
    fn scripted<T>(
        values: &[u32],
        read: impl FnOnce(&mut dyn FnMut(u32) -> u32) -> T,
    ) -> (T, Vec<u32>) {
        let mut widths = Vec::new();
        let mut values = values.iter();
        let out = read(&mut |k| {
            widths.push(k);
            *values.next().expect("the script ran out of L(k) values")
        });
        (out, widths)
    }

    #[test]
    fn luma_palette_delta_width_narrows_to_the_range_left_above_a_colour() {
        // L(8) = 100; L(2) = 3 → 8-bit deltas; 26 + 1 → 127, leaving 256 - 127 - 1 = 128
        // values above it, so the next delta is CeilLog2(128) = 7 bits wide: 4 + 1 → 132.
        let (colors, widths) = scripted(&[100, 3, 26, 4], |l| palette_colors(l, (3, 8), &[], 1));
        assert_eq!(&colors[..3], &[100, 127, 132]);
        assert_eq!(widths, [8, 2, 8, 7]);
    }

    #[test]
    fn luma_palette_reuses_flagged_cache_colours_then_sorts() {
        // Flags take 10 and 90 of the cache, then L(8) = 30 and one 5-bit delta 4 + 1 → 35.
        let read = |l: &mut dyn FnMut(u32) -> u32| palette_colors(l, (4, 8), &[10, 50, 90], 1);
        let (colors, widths) = scripted(&[1, 0, 1, 30, 0, 4], read);
        assert_eq!(&colors[..4], &[10, 30, 35, 90]);
        assert_eq!(widths, [1, 1, 1, 8, 2, 5]);
    }

    #[test]
    fn palette_colour_past_the_sample_range_clips_to_its_top() {
        // 250 + (20 + 1) = 271, which Clip1 brings to 255 at 8 bits.
        let (colors, _) = scripted(&[250, 0, 20], |l| palette_colors(l, (2, 8), &[], 1));
        assert_eq!(&colors[..2], &[250, 255]);
    }

    #[test]
    fn delta_coded_v_palette_reads_signed_deltas_that_wrap() {
        // delta_encode = 1; L(2) = 1 → 5-bit deltas; L(8) = 10; then 0 (no sign read), -20
        // (10 - 20 wraps to 246) and +15 (246 + 15 wraps to 5).
        let read = |l: &mut dyn FnMut(u32) -> u32| palette_colors_v(l, (4, 8));
        let (colors, widths) = scripted(&[1, 1, 10, 0, 20, 1, 15, 0], read);
        assert_eq!(&colors[..4], &[10, 10, 246, 5]);
        assert_eq!(widths, [1, 2, 8, 5, 5, 1, 5, 1]);
    }

    #[test]
    fn map_extents_clip_to_the_frame_and_subsample() {
        // A 64×64 block with 10 MI columns and 6 MI rows left: 40×24 of it is on screen.
        assert_eq!(
            map_extents(BLOCK_64X64, (10, 6), (0, 0)),
            ((64, 64), (40, 24))
        );
        assert_eq!(
            map_extents(BLOCK_64X64, (10, 6), (1, 1)),
            ((32, 32), (20, 12))
        );
        assert_eq!(map_extents(BLOCK_8X8, (16, 16), (0, 0)), ((8, 8), (8, 8)));
    }

    #[test]
    fn map_extents_widen_a_chroma_side_under_four_by_two() {
        // BLOCK_4X16 (16) at 4:2:0: 2 chroma columns widen to 4; 8 rows stay. An 8×8's 4 stay 4.
        assert_eq!(map_extents(16, (16, 16), (1, 1)), ((4, 8), (4, 8)));
        assert_eq!(map_extents(BLOCK_8X8, (16, 16), (1, 1)), ((4, 4), (4, 4)));
    }

    #[test]
    fn colour_map_order_walks_anti_diagonals_from_their_top_right() {
        let order = diagonal_order((3, 2));
        assert_eq!(order, [(0, 0), (0, 1), (1, 0), (0, 2), (1, 1), (1, 2)]);
    }

    #[test]
    fn offscreen_map_copies_the_last_onscreen_column_then_row() {
        // A 4×3 map whose top-left 2×2 is decoded.
        let mut map = vec![1, 2, 0, 0, 3, 4, 0, 0, 0, 0, 0, 0];
        extend_offscreen(&mut map, 4, (2, 2));
        assert_eq!(map, [1, 2, 2, 2, 3, 4, 4, 4, 3, 4, 4, 4]);
    }

    #[test]
    fn palette_prediction_indexes_the_map_from_the_transform_block() {
        let palette = [10, 20, 30, 40, 0, 0, 0, 0];
        // An 8-wide map whose sample at (col, row) is (col + row) % 4.
        let map: Vec<u8> = (0..8 * 8).map(|k| ((k % 8 + k / 8) % 4) as u8).collect();
        // The 4×4 transform block one unit right and one down starts at map (4, 4): index 0.
        let pred = predict_palette(&palette, (&map, 8), (1, 1), (4, 4));
        assert_eq!(&pred[..4], &[10, 20, 30, 40]);
        assert_eq!(&pred[12..], &[40, 10, 20, 30]);
    }
}

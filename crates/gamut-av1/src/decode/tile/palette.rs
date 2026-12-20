//! Palette mode (§5.11.46–§5.11.50, §7.11.4): a block's luma and chroma palettes, read against the
//! colours its above and left neighbours carry (`get_palette_cache`), its colour index maps, read in
//! anti-diagonal order against the neighbour-derived `ColorOrder`, and the prediction that copies
//! `palette[map]` into a transform block.
//!
//! The colour context (`get_palette_color_context`) and `CeilLog2` are the encoder's own
//! transcriptions, shared rather than restated.

use super::super::block::{h4, mi_height_log2, mi_width_log2, w4};
use super::super::predict::DC_PRED;
use super::{Block, TileDecoder};
use crate::tile::{ceil_log2, palette_color_context};

/// `PALETTE_COLORS` (§3): the largest palette.
pub(super) const PALETTE_COLORS: usize = 8;

impl TileDecoder<'_, '_> {
    /// `palette_mode_info` (§5.11.46).
    pub(super) fn palette_mode_info(&mut self, b: &mut Block) {
        let bsize_ctx = mi_width_log2(b.size) + mi_height_log2(b.size) - 2;
        if b.y_mode == DC_PRED {
            let ctx = usize::from(b.avail_u && self.f.cell(b.r - 1, b.c).palette_size[0] > 0)
                + usize::from(b.avail_l && self.f.cell(b.r, b.c - 1).palette_size[0] > 0);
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
        let palette = |r: usize, c: usize| {
            let cell = self.f.cell(r, c);
            cell.palette_colors[plane][..usize::from(cell.palette_size[plane])].to_vec()
        };
        let mut cache = Vec::with_capacity(2 * PALETTE_COLORS);
        if !b.r.is_multiple_of(16) {
            cache.extend(palette(b.r - 1, b.c));
        }
        if b.avail_l {
            cache.extend(palette(b.r, b.c - 1));
        }
        cache.sort_unstable();
        cache.dedup();
        cache
    }

    /// The `palette_colors_y` (`step = 1`) or `palette_colors_u` (`step = 0`) syntax: cache
    /// reuse flags, a literal first new colour, then ascending deltas whose width narrows to the
    /// range left above each colour; sorted. The two planes differ only in that a luma delta is
    /// coded less one (`palette_delta_y++`) and so its range stops one short.
    fn palette_colors(&mut self, n: usize, cache: &[u16], step: u32) -> [u16; PALETTE_COLORS] {
        let bd = self.f.bit_depth;
        let mut colors = [0u16; PALETTE_COLORS];
        let mut idx = 0;
        for &cached in cache {
            if idx == n {
                break;
            }
            if self.literal(1) == 1 {
                colors[idx] = cached;
                idx += 1;
            }
        }
        if idx < n {
            colors[idx] = self.literal(bd) as u16;
            idx += 1;
        }
        if idx < n {
            let mut bits = bd - 3 + self.literal(2);
            for i in idx..n {
                let delta = self.literal(bits) + step;
                colors[i] = self.clip1(u32::from(colors[i - 1]) + delta);
                let range = (1usize << bd) - usize::from(colors[i]) - step as usize;
                bits = bits.min(ceil_log2(range));
            }
        }
        colors[..n].sort_unstable();
        colors
    }

    /// The `palette_colors_v` syntax: literal colours, or a literal first colour and signed
    /// deltas that wrap around the sample range.
    fn palette_colors_v(&mut self, n: usize) -> [u16; PALETTE_COLORS] {
        let bd = self.f.bit_depth;
        let mut colors = [0u16; PALETTE_COLORS];
        if self.literal(1) == 1 {
            let max = 1i32 << bd;
            let bits = bd - 4 + self.literal(2);
            colors[0] = self.literal(bd) as u16;
            for i in 1..n {
                let mut delta = self.literal(bits) as i32;
                if delta != 0 && self.literal(1) == 1 {
                    delta = -delta;
                }
                // One wrap suffices: |delta| < 2^(BitDepth - 1), so the sum stays in -max..2 * max.
                let val = (i32::from(colors[i - 1]) + delta).rem_euclid(max);
                colors[i] = val as u16;
            }
        } else {
            for color in &mut colors[..n] {
                *color = self.literal(bd) as u16;
            }
        }
        colors
    }

    /// `Clip1` (§4.7) for a non-negative value.
    fn clip1(&self, v: u32) -> u16 {
        v.min((1 << self.f.bit_depth) - 1) as u16
    }

    /// `palette_tokens` (§5.11.49): the colour index maps of the planes `b` codes a palette for.
    pub(super) fn palette_tokens(&mut self, b: &mut Block) {
        let block = (4 * w4(b.size), 4 * h4(b.size));
        let onscreen = (
            block.0.min((self.f.mi_cols - b.c) * 4),
            block.1.min((self.f.mi_rows - b.r) * 4),
        );
        if b.palette_size[0] > 0 {
            b.color_map[0] = self.color_map(b.palette_size[0], block, onscreen, false);
            b.color_map_stride[0] = block.0;
        }
        if b.palette_size[1] > 0 {
            let (sx, sy) = self.f.ss;
            // A 4-sample-wide luma block's subsampled map is widened to 4 by the spec's `+= 2`.
            let widen = |n: usize, s: u32| {
                let m = n >> s;
                if m < 4 { m + 2 } else { m }
            };
            let (bw, bh) = (block.0 >> sx, block.1 >> sy);
            let block_uv = (widen(block.0, sx), widen(block.1, sy));
            let onscreen_uv = (
                (onscreen.0 >> sx) + block_uv.0 - bw,
                (onscreen.1 >> sy) + block_uv.1 - bh,
            );
            b.color_map[1] = self.color_map(b.palette_size[1], block_uv, onscreen_uv, true);
            b.color_map_stride[1] = block_uv.0;
        }
    }

    /// One plane's `ColorMapY` / `ColorMapUV`: `color_index_map` then each further on-screen
    /// index in anti-diagonal order, as a position in the neighbour-derived `ColorOrder`; the
    /// off-screen part copies the last on-screen column, then the last on-screen row.
    fn color_map(
        &mut self,
        n: usize,
        (bw, bh): (usize, usize),
        (ow, oh): (usize, usize),
        chroma: bool,
    ) -> Vec<u8> {
        let mut map = vec![0u8; bw * bh];
        map[0] = self.sym.decode_ns(n as u32) as u8;
        for i in 1..ow + oh - 1 {
            for j in ((i + 1).saturating_sub(oh)..=i.min(ow - 1)).rev() {
                let (order, ctx) = palette_color_context(&map, bw, i - j, j, n);
                let symbol = if chroma {
                    self.read(|c| c.palette_color_uv(n, ctx))
                } else {
                    self.read(|c| c.palette_color_y(n, ctx))
                };
                map[(i - j) * bw + j] = order[symbol] as u8;
            }
        }
        for row in map.chunks_exact_mut(bw).take(oh) {
            let last = row[ow - 1];
            row[ow..].fill(last);
        }
        let (on, off) = map.split_at_mut(oh * bw);
        for row in off.chunks_exact_mut(bw) {
            row.copy_from_slice(&on[(oh - 1) * bw..]);
        }
        map
    }
}

/// The palette prediction process (§7.11.4): the `w × h` transform block at `(x, y)` (in 4×4 units
/// from the block's top-left) is `palette[map]`, row-major.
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
    use super::*;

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

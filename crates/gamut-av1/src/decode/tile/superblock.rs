//! The superblock walk of `decode_tile` (§5.11.2) at either superblock size, the
//! `clear_block_decoded_flags` (§5.11.3) it runs before each superblock, and the per-64×64
//! `read_cdef` (§5.11.56) a 128×128 superblock reads up to four times.

//!
//! This walk is what bounds the tile layer's MI positions. A tile starts on a superblock boundary
//! (`TileInfo::parse`), so every superblock visited is a whole one of the grid
//! `FrameDecoder::new` padded each plane, the MI cells, `lf_tx` and the 64×64 units to, and a
//! partition only divides its block: a block that starts inside the frame lies inside that grid,
//! as does each transform block in it. A cell above or to the left is read only under `AvailU` /
//! `AvailL`, and never precedes the tile. Block sides are at most 32 MI and coordinates under
//! 2¹⁵, so no sum here nears `usize`.

use gamut_core::{Error, Result};

use super::super::ORIGIN;
use super::super::block::{h4, w4};
use super::{Block, TileDecoder, UNIT64_MI};

impl TileDecoder<'_, '_> {
    /// `decode_tile` (§5.11.2).
    pub(super) fn decode(&mut self) -> Result<()> {
        let step = self.f.sb_mi;
        for r in (self.rows.0..self.rows.1).step_by(step) {
            // clear_left_context
            for p in 0..3 {
                self.left_level[p].fill(0);
                self.left_dc[p].fill(0);
            }
            for c in (self.cols.0..self.cols.1).step_by(step) {
                self.read_deltas = self.f.delta_q_present;
                self.cdef_read = [false; 4];
                self.clear_block_decoded(r, c);
                self.read_lr(r, c);
                self.decode_partition(r, c, self.f.sb_size)?;
                // §8.2.4 requires `SymbolMaxBits >= -14` at `exit_symbol`, and `SymbolMaxBits`
                // only decreases, so a tile past that floor is already non-conformant. Stopping
                // here bounds a tile's work by its coded bytes, where decoding on padding zeros
                // to the tile's end would be bounded only by `DecodeLimits`.
                if self.sym.is_overrun() {
                    return Err(Error::invalid_input(
                        ORIGIN,
                        "AV1 decode: tile data ran out before the tile's last superblock",
                    ));
                }
                // `DeltaLF` is clipped to `±MAX_LOOP_FILTER` (§5.11.13), so each lane fits, and
                // it is constant over the superblock (`ReadDeltas`).
                let lanes = self.delta_lf.map(|d| d as i8);
                for y in (r..r + step).step_by(UNIT64_MI) {
                    for x in (c..c + step).step_by(UNIT64_MI) {
                        let unit = self.f.unit64(y, x);
                        self.f.delta_lf[unit] = lanes;
                    }
                }
            }
        }
        Ok(())
    }

    /// `clear_block_decoded_flags` (§5.11.3).
    fn clear_block_decoded(&mut self, r: usize, c: usize) {
        let sb4 = self.f.sb_mi;
        for plane in 0..self.f.num_planes {
            let (sx, sy) = self.sub(plane);
            let sb_w4 = ((self.cols.1 - c) >> sx) as isize;
            let sb_h4 = ((self.rows.1 - r) >> sy) as isize;
            let grid = &mut self.block_decoded[plane];
            // The spec's `y >= 0` in the left-column clause is dropped: the one cell it excludes,
            // the corner (-1, -1), is set by the above-row clause anyway (`sbWidth4 > 0`).
            for y in -1..=(sb4 >> sy) as isize {
                for x in -1..=(sb4 >> sx) as isize {
                    grid[(y + 1) as usize][(x + 1) as usize] =
                        (y < 0 && x < sb_w4) || (x < 0 && y < sb_h4);
                }
            }
            grid[(sb4 >> sy) + 1][0] = false;
        }
    }

    /// `read_cdef` (§5.11.56): the first non-skip block of each 64×64 unit reads its `cdef_idx`,
    /// and a block larger than 64×64 hands the value to every unit it covers.
    pub(super) fn read_cdef(&mut self, b: &Block) {
        let Some(bits) = self.f.cdef_bits else {
            return;
        };
        // The unit's raster position inside its superblock: always 0 under 64×64 superblocks.
        // The masks keep it under 4 whatever the block, and `bits` is at most 3, so `idx < 8`.
        let mask = self.f.sb_mi - 1;
        let quadrant = |r: usize, c: usize| (r & mask) / UNIT64_MI * 2 + (c & mask) / UNIT64_MI;
        let (r0, c0) = (b.r & !(UNIT64_MI - 1), b.c & !(UNIT64_MI - 1));
        if b.skip || self.cdef_read[quadrant(r0, c0)] {
            return;
        }
        let idx = self.literal(bits) as u8;
        for r in (r0..r0 + h4(b.size)).step_by(UNIT64_MI) {
            for c in (c0..c0 + w4(b.size)).step_by(UNIT64_MI) {
                let unit = self.f.unit64(r, c);
                self.f.cdef_idx[unit] = idx;
                self.cdef_read[quadrant(r, c)] = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::FrameDecoder;
    use super::*;
    use crate::decode::Av1Decoder;
    use crate::decode::testutil::{BuilderColour, StillBuilder};

    #[test]
    fn a_tile_whose_bytes_run_out_stops_after_the_superblock_that_overran() {
        // An empty tile starts at `SymbolMaxBits = -15`, already past §8.2.4's floor, so the walk
        // must refuse it after its first superblock rather than decode the other three of this
        // 128×128 frame on padding zeros. The sample at x = 64 lies in the second superblock,
        // which must never have been reconstructed (a decoded one is never 0 there: DC_PRED with
        // no neighbours is `1 << (BitDepth - 1)` and a lossless empty residual keeps it).
        let still = StillBuilder {
            width: 128,
            height: 128,
            width_bits: 7,
            height_bits: 7,
            ..StillBuilder::default()
        }
        .temporal_unit();
        let (seq, fh, _) = Av1Decoder::new().parse_frame(&still, 1).unwrap();
        let mut f = FrameDecoder::new(&seq, &fh).unwrap();
        let err = f.decode_tile(&[], (0, 32), (0, 32)).unwrap_err();
        assert_eq!(
            err.static_message(),
            Some("AV1 decode: tile data ran out before the tile's last superblock")
        );
        assert_ne!(f.planes[0][0], 0, "the first superblock is decoded");
        assert_eq!(f.planes[0][64], 0, "the second superblock is not");
    }

    #[test]
    fn block_decoded_marks_the_row_above_and_column_left_up_to_the_tile_edge() {
        // §5.11.3: above the superblock at MI (16, 16) of a tile ending at MI column 26 and row
        // 28, `sbWidth4 = (26 - 16) >> subX` cells are decoded, and left of it
        // `sbHeight4 = (28 - 16) >> subY`; past those the neighbours lie outside the tile.
        let still = StillBuilder {
            colour: BuilderColour::Yuv420,
            ..StillBuilder::default()
        }
        .temporal_unit();
        let (seq, fh, _) = Av1Decoder::new().parse_frame(&still, 1).unwrap();
        let mut f = FrameDecoder::new(&seq, &fh).unwrap();
        let mut t = TileDecoder::new(&mut f, &[], (0, 28), (0, 26));
        t.clear_block_decoded(16, 16);
        // (plane, last decoded above x, last decoded left y)
        for (plane, w4, h4) in [(0, 10, 12), (1, 5, 6)] {
            let above: Vec<_> = (w4 - 1..=w4).map(|x| t.decoded(plane, -1, x)).collect();
            let left: Vec<_> = (h4 - 1..=h4).map(|y| t.decoded(plane, y, -1)).collect();
            assert_eq!(
                (above, left),
                (vec![true, false], vec![true, false]),
                "plane {plane}"
            );
            // Nothing inside the superblock is decoded yet, its top-left cell included.
            assert!(!t.decoded(plane, 0, 0), "plane {plane}");
        }
        // In a tile reaching past the superblock's bottom, the left column is decoded down to the
        // superblock's last row and not the one below it, which the next superblock row holds.
        let mut t = TileDecoder::new(&mut f, &[], (0, 40), (0, 40));
        t.clear_block_decoded(0, 0);
        let left: Vec<_> = (14..=16).map(|y| t.decoded(0, y, -1)).collect();
        assert_eq!(left, [true, true, false]);
    }
}

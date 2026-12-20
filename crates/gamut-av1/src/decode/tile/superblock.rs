//! The superblock walk of `decode_tile` (§5.11.2) at either superblock size, the
//! `clear_block_decoded_flags` (§5.11.3) it runs before each superblock, and the per-64×64
//! `read_cdef` (§5.11.56) a 128×128 superblock reads up to four times.

use gamut_core::Result;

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
                self.decode_partition(r, c, self.f.sb_size)?;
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
        let mut f = FrameDecoder::new(&seq, &fh);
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

//! The per-block segmentation and superblock syntax `intra_frame_mode_info` (§5.11.7) reads
//! around `skip`: `intra_segment_id` / `read_segment_id` (§5.11.8/§5.11.9) with its spatial
//! prediction, then the superblock's `read_cdef` (§5.11.56) and `read_delta_qindex` /
//! `read_delta_lf` (§5.11.12/§5.11.13), which only its first blocks read.

use gamut_core::{Error, Result};

use super::super::ORIGIN;
use super::{Block, DELTA_Q_SMALL, FRAME_LF_COUNT, TileDecoder};
use crate::cdf::{CdfContext, CdfSlot};

/// `MAX_LOOP_FILTER` (§3), the bound §5.11.13 clips each `DeltaLF` to.
const MAX_LOOP_FILTER: i32 = 63;

/// `neg_deinterleave( diff, ref, max )` (§5.11.9): the segment ID a coded `diff` names relative to
/// the predicted `reference`, with `max = LastActiveSegId + 1`.
///
/// The result can fall outside `0..max` for a `diff` no conformant encoder codes; the caller
/// refuses it.
fn neg_deinterleave(diff: i32, reference: i32, max: i32) -> i32 {
    if reference == 0 {
        return diff;
    }
    if reference >= max - 1 {
        return max - diff - 1;
    }
    // Inside the window around `reference` the IDs alternate either side of it; past the window
    // they run on from its far edge, upward when `reference` sits in the lower half of `0..max`.
    let window = 2 * reference.min(max - reference - 1);
    if diff <= window {
        if diff & 1 == 1 {
            reference + ((diff + 1) >> 1)
        } else {
            reference - (diff >> 1)
        }
    } else if 2 * reference < max {
        diff
    } else {
        max - (diff + 1)
    }
}

impl TileDecoder<'_, '_> {
    /// `intra_segment_id` (§5.11.8): `segment_id` and the block's `Lossless`.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for a coded
    /// `segment_id` that names no segment in `0..=LastActiveSegId` — libaom's refusal; the spec's
    /// arrays have no entry for it.
    pub(super) fn intra_segment_id(&mut self, b: &mut Block) -> Result<()> {
        if self.f.segmentation.enabled {
            b.segment = self.read_segment_id(b)?;
        }
        b.lossless = self.f.lossless[b.segment];
        Ok(())
    }

    /// `read_segment_id` (§5.11.9).
    fn read_segment_id(&mut self, b: &Block) -> Result<usize> {
        let at = |r: usize, c: usize| i32::from(self.f.cell(r, c).segment);
        let prev_ul = if b.avail_u && b.avail_l {
            at(b.r - 1, b.c - 1)
        } else {
            -1
        };
        let prev_u = if b.avail_u { at(b.r - 1, b.c) } else { -1 };
        let prev_l = if b.avail_l { at(b.r, b.c - 1) } else { -1 };
        // The spec's two arms that yield `prevU` (no left neighbour, or `prevUL == prevU`) are one.
        let pred = if prev_u == -1 {
            prev_l.max(0)
        } else if prev_l != -1 && prev_ul != prev_u {
            prev_l
        } else {
            prev_u
        };
        if b.skip {
            // A neighbour's ID was itself checked against `LastActiveSegId` when decoded.
            return Ok(pred as usize);
        }
        // The `segment_id` CDF context (§8.3.2). `prevUL` is -1 exactly when `prevU` or `prevL`
        // is, so that one test covers all three.
        let ctx = if prev_ul < 0 {
            0
        } else if prev_ul == prev_u && prev_ul == prev_l {
            2
        } else if prev_ul == prev_u || prev_ul == prev_l || prev_u == prev_l {
            1
        } else {
            0
        };
        let coded = self.read(|c| c.segment_id[ctx].slot()) as i32;
        let max = i32::from(self.f.segmentation.last_active_seg_id) + 1;
        let segment = neg_deinterleave(coded, pred, max);
        if !(0..max).contains(&segment) {
            return Err(Error::invalid_input(
                ORIGIN,
                "AV1 decode: segment_id names no active segment",
            ));
        }
        Ok(segment as usize)
    }

    /// `read_cdef` (§5.11.56), for 64×64 superblocks: the first non-skip block reads the
    /// superblock's `cdef_idx`.
    pub(super) fn read_cdef(&mut self, b: &Block) {
        if b.skip || self.cdef_read {
            return;
        }
        if let Some(bits) = self.f.cdef_bits {
            let sb = self.f.superblock(b.r, b.c);
            self.f.cdef_idx[sb] = self.literal(bits) as u8;
            self.cdef_read = true;
        }
    }

    /// Whether this block reads the superblock's deltas: §5.11.12/§5.11.13 skip a skipped block
    /// that fills the whole superblock, and every block after the superblock's first
    /// (`ReadDeltas`).
    fn reads_deltas(&self, b: &Block) -> bool {
        self.read_deltas && !(b.size == self.f.sb_size && b.skip)
    }

    /// One signed delta in the shape `delta_q_abs` and `delta_lf_abs` share (§5.11.12/§5.11.13):
    /// a symbol under `slot`'s CDF, extended past `DELTA_Q_SMALL` (`DELTA_LF_SMALL`, the same 3)
    /// by `L(3) + 1` further literal bits, then a sign bit when non-zero — the spec's
    /// `reducedDeltaQIndex` / `reducedDeltaLfLevel`.
    fn read_delta(&mut self, slot: impl FnOnce(&mut CdfContext) -> CdfSlot<'_>) -> i32 {
        let mut abs = self.read(slot) as i32;
        if abs == DELTA_Q_SMALL as i32 {
            let n = self.literal(3) + 1;
            abs = self.literal(n) as i32 + (1 << n) + 1;
        }
        if abs != 0 && self.literal(1) == 1 {
            -abs
        } else {
            abs
        }
    }

    /// `read_delta_qindex` (§5.11.12).
    ///
    /// A zero delta leaves `CurrentQIndex` as it is without the spec's `if ( delta_q_abs )`:
    /// `ReadDeltas` is set only under `delta_q_present`, which §5.9.17 codes only when
    /// `base_q_idx > 0`, so `CurrentQIndex` is already inside the `Clip3(1, 255, ..)`.
    pub(super) fn read_delta_qindex(&mut self, b: &Block) {
        if self.reads_deltas(b) {
            let reduced = self.read_delta(|c| c.delta_q.slot());
            self.current_qindex =
                (self.current_qindex + (reduced << self.f.delta_q_res)).clamp(1, 255);
        }
    }

    /// `read_delta_lf` (§5.11.13).
    ///
    /// A zero delta leaves `DeltaLF[i]` as it is without the spec's `if ( deltaLfAbs )`: each
    /// lane starts at 0 (§5.11.2) and only ever holds a clipped value, already inside the clip.
    pub(super) fn read_delta_lf(&mut self, b: &Block) {
        if !self.f.delta_lf_present || !self.reads_deltas(b) {
            return;
        }
        let count = match (self.f.delta_lf_multi, self.f.num_planes > 1) {
            (false, _) => 1,
            (true, true) => FRAME_LF_COUNT,
            (true, false) => FRAME_LF_COUNT - 2,
        };
        for i in 0..count {
            let reduced = if self.f.delta_lf_multi {
                self.read_delta(|c| c.delta_lf_multi[i].slot())
            } else {
                self.read_delta(|c| c.delta_lf.slot())
            };
            self.delta_lf[i] = (self.delta_lf[i] + (reduced << self.f.delta_lf_res))
                .clamp(-MAX_LOOP_FILTER, MAX_LOOP_FILTER);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::header::SEG_LVL_SKIP;
    use super::super::FrameDecoder;
    use super::*;
    use crate::decode::Av1Decoder;
    use crate::decode::testutil::StillBuilder;

    /// Decodes a 64×64 4:4:4 tile of `byte` repeated under the builder's headers with
    /// segmentation on and `edit` applied to it, returning the first block's `Skips` entry or the
    /// refusal.
    fn first_block(
        byte: u8,
        edit: impl Fn(&mut super::super::SegmentationParams),
    ) -> std::result::Result<bool, Option<&'static str>> {
        let still = StillBuilder::default().temporal_unit();
        let (seq, mut fh, _) = Av1Decoder::new().parse_frame(&still).unwrap();
        fh.segmentation.enabled = true;
        edit(&mut fh.segmentation);
        let mut f = FrameDecoder::new(&seq, &fh);
        // Arbitrary bytes rarely end in §8.2.4's trailing bits; that refusal comes after every
        // block is decoded, so it still leaves the first block's state to read.
        let trailing = Some("AV1 decode: tile data does not end in conformant trailing bits");
        match f.decode_tile(&[byte; 64], (0, 16), (0, 16)) {
            Err(e) if e.static_message() != trailing => Err(e.static_message()),
            _ => Ok(f.skip(0, 0)),
        }
    }

    #[test]
    fn a_segment_id_past_the_last_active_segment_is_refused() {
        // `LastActiveSegId = 0` leaves one segment: with no neighbour `pred` is 0, so any coded
        // `segment_id` but 0 names a segment that does not exist.
        let refused = (0..=255u8)
            .filter(|&byte| {
                first_block(byte, |_| {})
                    == Err(Some("AV1 decode: segment_id names no active segment"))
            })
            .count();
        assert!(refused > 0, "no byte codes a segment_id past segment 0");
    }

    #[test]
    fn a_pre_skip_skip_feature_skips_without_reading_skip() {
        // §5.11.11: with `SegIdPreSkip` and the segment's SEG_LVL_SKIP, `skip` is 1 uncoded. The
        // same bytes code a non-skip first block when the feature is off. All eight segments are
        // active, so no coded `segment_id` is refused.
        let pre_skip_only = |s: &mut super::super::SegmentationParams| {
            s.seg_id_pre_skip = true;
            s.last_active_seg_id = 7;
        };
        let skip_feature = |s: &mut super::super::SegmentationParams| {
            pre_skip_only(s);
            for segment in &mut s.feature_enabled {
                segment[SEG_LVL_SKIP] = true;
            }
        };
        for byte in 0..=255u8 {
            assert_eq!(
                first_block(byte, skip_feature),
                Ok(true),
                "byte {byte:#04x}"
            );
        }
        assert!((0..=255u8).any(|byte| first_block(byte, pre_skip_only) == Ok(false)));
    }

    /// §5.11.9's `neg_deinterleave`, transcribed branch for branch as the spec writes it.
    fn spec_neg_deinterleave(diff: i32, r: i32, max: i32) -> i32 {
        if r == 0 {
            return diff;
        }
        if r >= max - 1 {
            return max - diff - 1;
        }
        if 2 * r < max {
            if diff <= 2 * r {
                if diff & 1 == 1 {
                    return r + ((diff + 1) >> 1);
                }
                return r - (diff >> 1);
            }
            return diff;
        }
        if diff <= 2 * (max - r - 1) {
            if diff & 1 == 1 {
                return r + ((diff + 1) >> 1);
            }
            return r - (diff >> 1);
        }
        max - (diff + 1)
    }

    #[test]
    fn neg_deinterleave_matches_the_spec_on_every_input() {
        for max in 1..=8 {
            for r in 0..max {
                for diff in 0..8 {
                    assert_eq!(
                        neg_deinterleave(diff, r, max),
                        spec_neg_deinterleave(diff, r, max),
                        "diff {diff} ref {r} max {max}"
                    );
                }
            }
        }
    }

    #[test]
    fn neg_deinterleave_is_a_permutation_of_the_active_segments() {
        // For a conformant `diff` in `0..max` every ID in `0..max` is named exactly once.
        for max in 1..=8 {
            for r in 0..max {
                let mut ids: Vec<i32> = (0..max).map(|d| neg_deinterleave(d, r, max)).collect();
                ids.sort_unstable();
                assert_eq!(ids, (0..max).collect::<Vec<_>>(), "ref {r} max {max}");
            }
        }
    }
}

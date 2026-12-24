//! The per-block segmentation and delta syntax `intra_frame_mode_info` (§5.11.7) reads around
//! `skip`: `intra_segment_id` / `read_segment_id` (§5.11.8/§5.11.9) with its spatial prediction,
//! and the superblock's `read_delta_qindex` / `read_delta_lf` (§5.11.12/§5.11.13), which only its
//! first block reads.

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
///
/// The spec's two early returns, `ref == 0` and `ref >= max - 1`, are the general form at a window
/// of 0 (`diff == 0` names `ref`; past it IDs run upward from 0 or downward from `max - 1`), so
/// they are not written out: as branches their mutants had no input to tell them apart.
fn neg_deinterleave(diff: i32, reference: i32, max: i32) -> i32 {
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
        // `segment <= LastActiveSegId <= 7`: `read_segment_id` refuses any other, and every
        // neighbour it predicts from passed the same check.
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

    /// Whether this block reads the superblock's deltas.
    fn reads_deltas(&self, b: &Block) -> bool {
        reads_deltas(self.read_deltas, self.f.sb_size, (b.size, b.skip))
    }

    /// One signed delta in the shape `delta_q_abs` and `delta_lf_abs` share (§5.11.12/§5.11.13):
    /// a symbol under `slot`'s CDF, extended past `DELTA_Q_SMALL` (`DELTA_LF_SMALL`, the same 3)
    /// by `L(3) + 1` further literal bits, then a sign bit when non-zero — the spec's
    /// `reducedDeltaQIndex` / `reducedDeltaLfLevel`.
    fn read_delta(&mut self, slot: impl FnOnce(&mut CdfContext) -> CdfSlot<'_>) -> i32 {
        let mut abs = self.read(slot) as i32;
        if abs == DELTA_Q_SMALL as i32 {
            // `n <= 8`, so the magnitude is at most 512 and, shifted by a 2-bit resolution, at
            // most 4096: no sum it enters can wrap.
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
        for i in 0..delta_lf_count(self.f.delta_lf_multi, self.f.num_planes) {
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

/// §5.11.12/§5.11.13's read condition: the superblock's first block reads the deltas
/// (`ReadDeltas`) unless it is a skipped block filling the whole superblock.
fn reads_deltas(read_deltas: bool, sb_size: usize, (size, skip): (usize, bool)) -> bool {
    read_deltas && !(size == sb_size && skip)
}

/// How many `DeltaLF` lanes `read_delta_lf` reads (§5.11.13): one shared lane, or with
/// `delta_lf_multi` one per lane — `FRAME_LF_COUNT`, less the two chroma lanes for a single plane.
fn delta_lf_count(multi: bool, num_planes: usize) -> usize {
    if !multi {
        1
    } else if num_planes > 1 {
        FRAME_LF_COUNT
    } else {
        // `FRAME_LF_COUNT - 2`, written as the value: `4 / 2` equals it.
        2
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
        let (seq, mut fh, _) = Av1Decoder::new().parse_frame(&still, 1).unwrap();
        fh.segmentation.enabled = true;
        edit(&mut fh.segmentation);
        let mut f = FrameDecoder::new(&seq, &fh).unwrap();
        // Arbitrary bytes rarely end in §8.2.4's trailing bits; that refusal, and the overrun one
        // a tile reaches when its bytes run out, come after the tile's one superblock is decoded,
        // so they still leave the first block's state to read.
        let framing = [
            Some("AV1 decode: tile data does not end in conformant trailing bits"),
            Some("AV1 decode: tile data ran out before the tile's last superblock"),
        ];
        match f.decode_tile(&[byte; 64], (0, 16), (0, 16)) {
            Err(e) if !framing.contains(&e.static_message()) => Err(e.static_message()),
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
    fn only_a_skipped_whole_superblock_block_skips_the_deltas() {
        use super::super::super::block::{BLOCK_64X64, BLOCK_128X128};
        assert!(!reads_deltas(true, BLOCK_64X64, (BLOCK_64X64, true)));
        assert!(reads_deltas(true, BLOCK_64X64, (BLOCK_64X64, false)));
        assert!(reads_deltas(true, BLOCK_128X128, (BLOCK_64X64, true)));
        assert!(!reads_deltas(false, BLOCK_64X64, (BLOCK_64X64, false)));
    }

    #[test]
    fn multi_delta_lf_reads_a_lane_per_loop_filter_level_of_each_plane() {
        assert_eq!(delta_lf_count(false, 3), 1);
        assert_eq!(delta_lf_count(true, 3), 4);
        assert_eq!(delta_lf_count(true, 1), 2);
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

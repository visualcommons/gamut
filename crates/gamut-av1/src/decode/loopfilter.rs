//! The loop filter process (§7.14): deblocking `CurrFrame` in place once every tile is decoded.
//!
//! The edge loop (§7.14.1/§7.14.2) and the level selection (§7.14.4/§7.14.5) are here; the
//! sample filtering process (§7.14.6) is the encoder's, shared through
//! [`filter_sample`](crate::filter::filter_sample).
//!
//! Every block of a frame this decoder accepts is intra, with one segment and no `delta_lf`
//! (both refused upstream), which collapses two of the spec's per-edge derivations:
//!
//! - `applyFilter` is `isTxEdge`: `isIntra` is 1, so `isBlockEdge` and `skip` never matter;
//! - `lvl` depends only on the plane and pass: `segment` is 0 with no feature active, `deltaLF` is
//!   0 and `ref` is `INTRA_FRAME` at every MI cell, so §7.14.5 yields one level per
//!   `(plane, pass)`, and §7.14.2's fallback to the level across the edge yields the same one.

use super::header::LoopFilterParams;
use super::tile::FrameDecoder;
use crate::filter::{Strength, filter_sample};

/// `MAX_LOOP_FILTER` (§3).
const MAX_LOOP_FILTER: i32 = 63;
/// `INTRA_FRAME` (§3): the reference frame every intra block records.
const INTRA_FRAME: usize = 0;

/// The adaptive filter strength selection (§7.14.5) for an intra block with no segment feature and
/// no `deltaLF`: the level of every edge of `plane` in `pass`.
fn level(lf: &LoopFilterParams, plane: usize, pass: usize) -> i32 {
    let i = if plane == 0 { pass } else { plane + 1 };
    // `baseFilterLevel = Clip3(0, MAX_LOOP_FILTER, deltaLF + loop_filter_level[i])` with
    // `deltaLF = 0`: the level is an `f(6)` (§5.9.11), already inside the clip.
    let lvl_seg = i32::from(lf.level[i]);
    if lf.delta_enabled {
        let n_shift = lvl_seg >> 5;
        let delta = i32::from(lf.ref_deltas[INTRA_FRAME]) << n_shift;
        (lvl_seg + delta).clamp(0, MAX_LOOP_FILTER)
    } else {
        lvl_seg
    }
}

/// The loop filter process (§7.14.1) over `f`'s `CurrFrame`, for a frame of `(FrameWidth,
/// FrameHeight)`.
pub(super) fn deblock(f: &mut FrameDecoder, lf: &LoopFilterParams, (frame_w, frame_h): (u32, u32)) {
    // §7.4 step 1 runs the process only when `loop_filter_level[0]` or `[1]` is non-zero, and
    // §7.14.1 filters a chroma plane only when `loop_filter_level[1 + plane]` is: one switch per
    // plane. (With both luma levels zero §5.9.11 codes no chroma level, so those are zero too.)
    // The switch is not the level: with `loop_filter_delta_enabled` a zero level still filters.
    let enabled = [lf.level[0] | lf.level[1], lf.level[2], lf.level[3]];
    let frame = (frame_w as usize, frame_h as usize);
    for (plane, &switch) in enabled.iter().enumerate().take(f.num_planes) {
        if switch == 0 {
            continue;
        }
        let (sx, sy) = if plane == 0 { (0, 0) } else { f.ss };
        for pass in 0..2 {
            let lvl = level(lf, plane, pass);
            if lvl > 0 {
                filter_pass(f, (plane, pass), (sx, sy), frame, lvl, lf.sharpness);
            }
        }
    }
}

/// Every edge of one plane in one pass (§7.14.2), at the plane's 4×4 units `(y4, x4)` — the
/// spec's `row >> subY`, `col >> subX` after `row | subY`, `col | subX`. The neighbour across the
/// edge, `prevRow >> subY` / `prevCol >> subX`, is then the adjacent unit.
fn filter_pass(
    f: &mut FrameDecoder,
    (plane, pass): (usize, usize),
    (sx, sy): (u32, u32),
    (frame_w, frame_h): (usize, usize),
    lvl: i32,
    sharpness: u8,
) {
    let strength = Strength::new(lvl, sharpness, f.bit_depth);
    let cap = if plane == 0 { 16 } else { 8 };
    let stride = f.strides[plane];
    // `onScreen`: the unit's luma origin `((x4 << subX) * 4, (y4 << subY) * 4)` lies inside the
    // frame, and off its first column (pass 0) or row (pass 1). The walk visits exactly those
    // units rather than the spec's whole `MiRows × MiCols` grid with a test per edge; the frame
    // lies inside that grid, so no unit beyond it is reached.
    let (cols, rows) = (frame_w.div_ceil(4 << sx), frame_h.div_ceil(4 << sy));
    let (first_row, first_col) = if pass == 0 { (0, 1) } else { (1, 0) };
    for y4 in first_row..rows {
        for x4 in first_col..cols {
            let tx = f.lf_tx(plane, y4, x4);
            let (size, prev, edge) = if pass == 0 {
                let prev = f.lf_tx(plane, y4, x4 - 1);
                (tx.width(), prev.width(), x4 * 4)
            } else {
                let prev = f.lf_tx(plane, y4 - 1, x4);
                (tx.height(), prev.height(), y4 * 4)
            };
            // `isTxEdge` (§7.14.2), then the filter size process (§7.14.3).
            if edge % size != 0 {
                continue;
            }
            let filter_size = size.min(prev).min(cap);
            let (step, along) = if pass == 0 { (1, stride) } else { (stride, 1) };
            let base = y4 * 4 * stride + x4 * 4;
            for i in 0..4 {
                let at = base + i * along;
                filter_sample(
                    &mut f.planes[plane],
                    at,
                    step,
                    filter_size,
                    plane == 0,
                    strength,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::Av1Decoder;
    use crate::decode::testutil::StillBuilder;

    /// Whether [`deblock`] at `lf` changes each plane of a 64×64 4:4:4 frame (every transform
    /// `TX_4X4`) whose samples alternate 100/102 in 4-sample bands — columns when `vertical`, so
    /// only pass 0 (vertical edges) can change it, else rows, so only pass 1 can.
    fn changed(lf: &LoopFilterParams, vertical: bool) -> [bool; 3] {
        let still = StillBuilder::default().temporal_unit();
        let (seq, fh, _) = Av1Decoder::new().parse_frame(&still).unwrap();
        let mut f = FrameDecoder::new(&seq, &fh);
        let stride = f.strides[0];
        for plane in &mut f.planes {
            for (i, s) in plane.iter_mut().enumerate() {
                let band = if vertical { i % stride } else { i / stride } / 4;
                *s = 100 + 2 * (band % 2) as u16;
            }
        }
        let before = f.planes.clone();
        deblock(&mut f, lf, (64, 64));
        std::array::from_fn(|p| f.planes[p] != before[p])
    }

    #[test]
    fn each_luma_pass_filters_on_its_own_level() {
        // A non-zero level filters a 2-step band edge (`blimit` far above it); level 0 does not.
        let vert_only = params([20, 0, 0, 0], false, 1);
        assert!(changed(&vert_only, true)[0]);
        assert!(!changed(&vert_only, false)[0]);
        let horz_only = params([0, 20, 0, 0], false, 1);
        assert!(!changed(&horz_only, true)[0]);
        assert!(changed(&horz_only, false)[0]);
        let both = params([20, 20, 0, 0], false, 1);
        assert!(changed(&both, true)[0]);
        assert!(changed(&both, false)[0]);
    }

    #[test]
    fn a_zero_switch_skips_a_plane_the_reference_delta_would_filter() {
        // With the deltas on, a zero level still yields level 1, which filters these edges — yet
        // §7.4 skips the whole process when both luma levels are zero, and §7.14.1 skips a chroma
        // plane whose own level is zero.
        assert_eq!(changed(&params([0; 4], true, 1), true), [false; 3]);
        assert_eq!(
            changed(&params([20, 20, 0, 9], true, 1), true),
            [true, false, true]
        );
        assert_eq!(
            changed(&params([20, 20, 9, 0], true, 1), false),
            [true, true, false]
        );
    }

    fn params(level: [u8; 4], delta_enabled: bool, intra_delta: i8) -> LoopFilterParams {
        LoopFilterParams {
            level,
            sharpness: 0,
            delta_enabled,
            ref_deltas: [intra_delta, 0, 0, 0, -1, 0, -1, -1],
            mode_deltas: [0; 2],
        }
    }

    #[test]
    fn each_plane_and_pass_takes_its_own_level() {
        let lf = params([10, 20, 30, 40], false, 1);
        assert_eq!(level(&lf, 0, 0), 10);
        assert_eq!(level(&lf, 0, 1), 20);
        // Chroma takes `loop_filter_level[plane + 1]` for both passes.
        assert_eq!(level(&lf, 1, 0), 30);
        assert_eq!(level(&lf, 1, 1), 30);
        assert_eq!(level(&lf, 2, 1), 40);
    }

    #[test]
    fn the_intra_ref_delta_scales_with_the_level_and_clips() {
        // Below 32 the shift is 0: the delta adds as signalled.
        assert_eq!(level(&params([31, 0, 0, 0], true, 1), 0, 0), 32);
        // From 32 the delta doubles (`nShift = lvlSeg >> 5`).
        assert_eq!(level(&params([32, 0, 0, 0], true, 3), 0, 0), 38);
        // A level of 0 still gains the delta: the plane's edges filter at level 1.
        assert_eq!(level(&params([0, 0, 0, 0], true, 1), 0, 0), 1);
        // Clipped to `0..=MAX_LOOP_FILTER` on both sides.
        assert_eq!(level(&params([62, 0, 0, 0], true, 7), 0, 0), 63);
        assert_eq!(level(&params([5, 0, 0, 0], true, -9), 0, 0), 0);
        // With the deltas off, `ref_deltas` is ignored.
        assert_eq!(level(&params([5, 0, 0, 0], false, -9), 0, 0), 5);
    }
}

//! The loop filter process (§7.14): deblocking `CurrFrame` in place once every tile is decoded.
//!
//! The edge loop (§7.14.1/§7.14.2) and the level selection (§7.14.4/§7.14.5) are here; the
//! sample filtering process (§7.14.6) is the encoder's, shared through
//! [`filter_sample`](crate::filter::filter_sample).
//!
//! Every block of a frame this decoder accepts is intra, which collapses two of the spec's
//! per-edge derivations:
//!
//! - `applyFilter` is `isTxEdge`: `isIntra` is 1, so `isBlockEdge` and `skip` never matter;
//! - `ref` is `INTRA_FRAME` and `modeType` 0 at every MI cell, so §7.14.5's level depends only on
//!   the cell's segment and `DeltaLFs`, and the plane and pass.

use super::header::{LoopFilterParams, SEG_LVL_ALT_LF_Y_V, SegmentationParams};
use super::tile::FrameDecoder;
use crate::filter::{Strength, filter_sample};

/// `MAX_LOOP_FILTER` (§3).
const MAX_LOOP_FILTER: i32 = 63;
/// `INTRA_FRAME` (§3): the reference frame every intra block records.
const INTRA_FRAME: usize = 0;

/// What §7.14.5 reads beyond the frame's `loop_filter_params()`: the segmentation features and
/// `delta_lf_multi`, frame-wide, and one MI cell's `SegmentIds` and `DeltaLFs` entries.
#[derive(Clone, Copy)]
struct LevelInputs<'a> {
    segmentation: &'a SegmentationParams,
    delta_lf_multi: bool,
    segment: usize,
    delta_lf: [i8; 4],
}

/// The adaptive filter strength selection (§7.14.5) for an intra block: the level of an edge of
/// `plane` in `pass` whose MI cell carries `at`'s segment and loop-filter deltas.
fn level(lf: &LoopFilterParams, at: LevelInputs<'_>, plane: usize, pass: usize) -> i32 {
    let i = if plane == 0 { pass } else { plane + 1 };
    let delta = i32::from(at.delta_lf[if at.delta_lf_multi { i } else { 0 }]);
    let mut lvl_seg = (delta + i32::from(lf.level[i])).clamp(0, MAX_LOOP_FILTER);
    let feature = SEG_LVL_ALT_LF_Y_V + i;
    if at.segmentation.feature_active(at.segment, feature) {
        let data = at.segmentation.feature_data[at.segment][feature];
        lvl_seg = (lvl_seg + data).clamp(0, MAX_LOOP_FILTER);
    }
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
            filter_pass(f, lf, (plane, pass), (sx, sy), frame);
        }
    }
}

/// The level of the edge at the plane's 4×4 unit `(y4, x4)` (§7.14.2): §7.14.4 at the unit's MI
/// cell `(row | subY, col | subX)`, or, where that is 0, at the cell across the edge.
fn edge_level(
    f: &FrameDecoder,
    lf: &LoopFilterParams,
    (plane, pass): (usize, usize),
    (sx, sy): (u32, u32),
    (y4, x4): (usize, usize),
) -> i32 {
    let at = |row: usize, col: usize| {
        let (segment, delta_lf) = f.lf_inputs(row, col);
        let inputs = LevelInputs {
            segmentation: &f.segmentation,
            delta_lf_multi: f.delta_lf_multi,
            segment,
            delta_lf,
        };
        level(lf, inputs, plane, pass)
    };
    // The spec's `| subY` sets a bit `<< subY` has just cleared, so it is the sum written as `+`,
    // which leaves the `^` mutant no equivalent twin.
    // Both cells exist: the unit starts inside the frame and `MiRows` / `MiCols` are even
    // (§5.9.9), and the neighbour is taken only in a pass that starts at unit 1 (`filter_pass`).
    let (row, col) = ((y4 << sy) + sy as usize, (x4 << sx) + sx as usize);
    match at(row, col) {
        // `prevRow = row - (dy << subY)`, `prevCol = col - (dx << subX)`.
        0 if pass == 0 => at(row, col - (1 << sx)),
        0 => at(row - (1 << sy), col),
        lvl => lvl,
    }
}

/// Every edge of one plane in one pass (§7.14.2), at the plane's 4×4 units `(y4, x4)` — the
/// spec's `row >> subY`, `col >> subX` after `row | subY`, `col | subX`. The neighbour across the
/// edge, `prevRow >> subY` / `prevCol >> subX`, is then the adjacent unit.
fn filter_pass(
    f: &mut FrameDecoder,
    lf: &LoopFilterParams,
    (plane, pass): (usize, usize),
    (sx, sy): (u32, u32),
    (frame_w, frame_h): (usize, usize),
) {
    let strengths: Vec<Strength> = (0..=MAX_LOOP_FILTER)
        .map(|lvl| Strength::new(lvl, lf.sharpness, f.bit_depth))
        .collect();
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
            let lvl = edge_level(f, lf, (plane, pass), (sx, sy), (y4, x4));
            if lvl == 0 {
                continue;
            }
            // `level` clips to `0..=MAX_LOOP_FILTER`, one entry each.
            let strength = strengths[lvl as usize];
            let filter_size = size.min(prev).min(cap);
            // `filter_sample` reads at most `filter_size` samples either side of the edge. The
            // edge is a non-zero multiple of `size >= filter_size`, so they exist before it; the
            // plane is padded to whole superblocks, a multiple of `size`, so they exist after it.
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
        let (seq, fh, _) = Av1Decoder::new().parse_frame(&still, 1).unwrap();
        let mut f = FrameDecoder::new(&seq, &fh).unwrap();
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

    const NO_SEGMENTS: SegmentationParams = SegmentationParams::disabled();

    /// §7.14.5 at an MI cell of segment 0 with no `DeltaLFs`, under no segmentation.
    fn plain_level(lf: &LoopFilterParams, plane: usize, pass: usize) -> i32 {
        let at = LevelInputs {
            segmentation: &NO_SEGMENTS,
            delta_lf_multi: false,
            segment: 0,
            delta_lf: [0; 4],
        };
        level(lf, at, plane, pass)
    }

    #[test]
    fn the_cell_delta_lf_moves_the_level_and_clips_before_the_segment_feature() {
        let lf = params([10, 20, 30, 40], false, 1);
        let cell = |multi: bool, delta_lf: [i8; 4], segmentation: &SegmentationParams| {
            let at = LevelInputs {
                segmentation,
                delta_lf_multi: multi,
                segment: 3,
                delta_lf,
            };
            [(0, 0), (0, 1), (1, 0), (2, 1)].map(|(plane, pass)| level(&lf, at, plane, pass))
        };
        // Single delta: lane 0 applies to every plane and pass.
        assert_eq!(cell(false, [5, 9, 9, 9], &NO_SEGMENTS), [15, 25, 35, 45]);
        // `delta_lf_multi`: lane `pass` for luma, `plane + 1` for chroma.
        assert_eq!(cell(true, [1, 2, 3, 4], &NO_SEGMENTS), [11, 22, 33, 44]);
        // `baseFilterLevel` clips to `0..=MAX_LOOP_FILTER` before the segment feature adds.
        let mut seg = SegmentationParams::disabled();
        seg.enabled = true;
        for i in 0..4 {
            seg.feature_enabled[3][SEG_LVL_ALT_LF_Y_V + i] = true;
            seg.feature_data[3][SEG_LVL_ALT_LF_Y_V + i] = -10 * i as i32;
        }
        assert_eq!(cell(false, [-63, 0, 0, 0], &seg), [0, 0, 0, 0]);
        assert_eq!(cell(false, [63, 0, 0, 0], &seg), [63, 53, 43, 33]);
        // The feature's own clip.
        seg.feature_data[3][SEG_LVL_ALT_LF_Y_V] = 60;
        assert_eq!(cell(false, [10, 0, 0, 0], &seg)[0], 63);
        // An inactive segment, or a disabled segmentation, ignores the feature data.
        seg.feature_enabled[3][SEG_LVL_ALT_LF_Y_V] = false;
        assert_eq!(cell(false, [0; 4], &seg)[0], 10);
    }

    #[test]
    fn a_zero_level_edge_takes_the_level_across_it() {
        // §7.14.2: an edge whose own cell yields level 0 filters at the level of the cell on the
        // other side. Segment 1's ALT_LF features zero the luma level; a cell of segment 1 right
        // of (or below) a segment 0 cell still filters their shared edge, and a lone segment 1
        // frame filters nothing.
        let still = StillBuilder::default().temporal_unit();
        let (seq, fh, _) = Av1Decoder::new().parse_frame(&still, 1).unwrap();
        let lf = params([20, 20, 0, 0], false, 1);
        let run = |zeroed: &dyn Fn(usize, usize) -> bool, vertical: bool| {
            let mut f = FrameDecoder::new(&seq, &fh).unwrap();
            f.segmentation.enabled = true;
            f.segmentation.feature_enabled[1][SEG_LVL_ALT_LF_Y_V] = true;
            f.segmentation.feature_enabled[1][SEG_LVL_ALT_LF_Y_V + 1] = true;
            f.segmentation.feature_data[1][SEG_LVL_ALT_LF_Y_V] = -20;
            f.segmentation.feature_data[1][SEG_LVL_ALT_LF_Y_V + 1] = -20;
            for r in 0..16 {
                for c in 0..16 {
                    f.set_segment(r, c, u8::from(zeroed(r, c)));
                }
            }
            let stride = f.strides[0];
            for (i, s) in f.planes[0].iter_mut().enumerate() {
                let band = if vertical { i % stride } else { i / stride } / 4;
                *s = 100 + 2 * (band % 2) as u16;
            }
            let before = f.planes[0].clone();
            deblock(&mut f, &lf, (64, 64));
            // The samples either side of the first interior edge, column (row) 4.
            let edge = |k: usize| if vertical { k } else { k * stride };
            (
                f.planes[0][edge(3)] != before[edge(3)],
                f.planes[0] != before,
            )
        };
        // Everything zeroed: nothing filters.
        assert_eq!(run(&|_, _| true, true), (false, false));
        // Only column 1 (row 1) zeroed: its left (upper) edge takes column 0's (row 0's) level.
        assert!(run(&|_, c| c == 1, true).0);
        assert!(run(&|r, _| r == 1, false).0);
    }

    #[test]
    fn a_subsampled_edge_reads_the_odd_mi_cell_and_falls_back_one_chroma_unit() {
        // §7.14.2 at 4:2:0: the chroma unit (1, 1) reads MI cell (3, 3); where that cell's level
        // is 0 the vertical edge takes cell (3, 1) and the horizontal edge cell (1, 3). Each of
        // those cells is given its own Cb level so a wrong cell shows as a wrong level.
        let still = StillBuilder::default().temporal_unit();
        let (seq, fh, _) = Av1Decoder::new().parse_frame(&still, 1).unwrap();
        let lf = params([20, 20, 30, 30], false, 1);
        let mut f = FrameDecoder::new(&seq, &fh).unwrap();
        f.segmentation.enabled = true;
        let cb = SEG_LVL_ALT_LF_Y_V + 2;
        for (segment, delta) in [(1, -30), (2, -5), (3, -7)] {
            f.segmentation.feature_enabled[segment][cb] = true;
            f.segmentation.feature_data[segment][cb] = delta;
        }
        f.set_segment(3, 3, 1);
        f.set_segment(3, 1, 2);
        f.set_segment(1, 3, 3);
        let level = |pass: usize| edge_level(&f, &lf, (1, pass), (1, 1), (1, 1));
        assert_eq!((level(0), level(1)), (25, 23));
        // Unsubsampled, unit (3, 3) is the zeroed cell itself and falls back one MI cell.
        assert_eq!(edge_level(&f, &lf, (1, 0), (0, 0), (3, 3)), 30);
    }

    #[test]
    fn each_plane_and_pass_takes_its_own_level() {
        let lf = params([10, 20, 30, 40], false, 1);
        assert_eq!(plain_level(&lf, 0, 0), 10);
        assert_eq!(plain_level(&lf, 0, 1), 20);
        // Chroma takes `loop_filter_level[plane + 1]` for both passes.
        assert_eq!(plain_level(&lf, 1, 0), 30);
        assert_eq!(plain_level(&lf, 1, 1), 30);
        assert_eq!(plain_level(&lf, 2, 1), 40);
    }

    #[test]
    fn the_intra_ref_delta_scales_with_the_level_and_clips() {
        // Below 32 the shift is 0: the delta adds as signalled.
        assert_eq!(plain_level(&params([31, 0, 0, 0], true, 1), 0, 0), 32);
        // From 32 the delta doubles (`nShift = lvlSeg >> 5`).
        assert_eq!(plain_level(&params([32, 0, 0, 0], true, 3), 0, 0), 38);
        // A level of 0 still gains the delta: the plane's edges filter at level 1.
        assert_eq!(plain_level(&params([0, 0, 0, 0], true, 1), 0, 0), 1);
        // Clipped to `0..=MAX_LOOP_FILTER` on both sides.
        assert_eq!(plain_level(&params([62, 0, 0, 0], true, 7), 0, 0), 63);
        assert_eq!(plain_level(&params([5, 0, 0, 0], true, -9), 0, 0), 0);
        // With the deltas off, `ref_deltas` is ignored.
        assert_eq!(plain_level(&params([5, 0, 0, 0], false, -9), 0, 0), 5);
    }
}

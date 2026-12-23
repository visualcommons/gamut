//! The intra prediction process (§7.11.2) and chroma-from-luma (§7.11.5): the one transcription the
//! encoder and the decoder both predict with.
//!
//! Each function here is a transcription of its spec process over plain sample arrays: the caller
//! hands over the plane being predicted and the availability flags `transform_block` (§5.11.35)
//! derives, and gets the predicted `w × h` block back. Nothing reads tile state, so every rule is
//! testable at the sample level.
//!
//! The process is general in `w × h`, as the spec's is: rectangular transforms take the same
//! directional, smooth and Paeth paths as square ones, and the §7.11.2.7–§7.11.2.12 edge
//! preparation (corner filter, edge filter, upsampling) runs whenever the sequence enables it.

use gamut_dsp::math::{clip_pixel, round2_signed};

use crate::cdf;

/// `DC_PRED` (§6.10.22).
pub(crate) const DC_PRED: u8 = 0;
/// `V_PRED`.
const V_PRED: u8 = 1;
/// `D67_PRED`, the last directional mode.
const D67_PRED: u8 = 8;
/// `SMOOTH_PRED`.
pub(crate) const SMOOTH_PRED: u8 = 9;
/// `SMOOTH_V_PRED`.
const SMOOTH_V_PRED: u8 = 10;
/// `SMOOTH_H_PRED`.
pub(crate) const SMOOTH_H_PRED: u8 = 11;
/// `PAETH_PRED`.
const PAETH_PRED: u8 = 12;

/// `ANGLE_STEP` (§3).
const ANGLE_STEP: i32 = 3;

/// Where `AboveRow[0]` / `LeftCol[0]` sit in the edge buffers: the spec indexes both from `-2`
/// (`-1` is the corner, `-2` the slot upsampling writes), so the buffers start that far early.
const EDGE_ORIGIN: usize = 16;
/// Edge buffer length: the origin (16) plus the `w + h = 128` samples of the largest (64 × 64)
/// transform, the last index any process touches (upsampling doubles only runs of 16 or fewer).
/// Written as the sum rather than as arithmetic: an over-long buffer is not observable, so an
/// operator here would carry mutants no test can kill.
const EDGE_LEN: usize = 144;

/// `Intra_Edge_Kernel[INTRA_EDGE_KERNELS][INTRA_EDGE_TAPS]` (§7.11.2.12).
const INTRA_EDGE_KERNEL: [[i32; 5]; 3] = [[0, 4, 8, 4, 0], [0, 5, 6, 5, 0], [2, 4, 4, 4, 2]];

/// `is_directional_mode` (§5.11.44).
pub(crate) const fn is_directional(mode: u8) -> bool {
    V_PRED <= mode && mode <= D67_PRED
}

/// `is_smooth` (§7.11.2.8) on a mode already looked up.
pub(crate) const fn is_smooth(mode: u8) -> bool {
    SMOOTH_PRED <= mode && mode <= SMOOTH_H_PRED
}

/// One plane of `CurrFrame`, row-major at `stride`.
#[derive(Clone, Copy)]
pub(crate) struct PlaneRef<'a> {
    /// The samples.
    pub(crate) samples: &'a [u16],
    /// The row stride, in samples.
    pub(crate) stride: usize,
}

impl PlaneRef<'_> {
    /// `CurrFrame[plane][y][x]`.
    pub(crate) fn at(self, x: usize, y: usize) -> i32 {
        i32::from(self.samples[y * self.stride + x])
    }
}

/// The inputs `predict_intra` (§7.11.2.1) takes from `transform_block`, plus the frame-level
/// values its processes read.
#[derive(Clone, Copy)]
pub(crate) struct IntraEdges {
    /// Top-left sample of the transform block in the plane.
    pub(crate) x: usize,
    /// Top-left sample row.
    pub(crate) y: usize,
    /// `log2W`.
    pub(crate) log2w: u32,
    /// `log2H`.
    pub(crate) log2h: u32,
    /// `haveLeft`.
    pub(crate) have_left: bool,
    /// `haveAbove`.
    pub(crate) have_above: bool,
    /// `haveAboveRight`.
    pub(crate) have_above_right: bool,
    /// `haveBelowLeft`.
    pub(crate) have_below_left: bool,
    /// `maxX`: the last valid column of the plane's MI-grid extent.
    pub(crate) max_x: usize,
    /// `maxY`.
    pub(crate) max_y: usize,
    /// `BitDepth`.
    pub(crate) bit_depth: u32,
}

/// The prediction mode and the directional-path inputs.
#[derive(Clone, Copy)]
pub(crate) struct IntraMode {
    /// The intra mode (`DC_PRED`..`PAETH_PRED`; CfL predicts as `DC_PRED`).
    pub(crate) mode: u8,
    /// `AngleDeltaY` or `AngleDeltaUV`, in `-3..=3`.
    pub(crate) angle_delta: i32,
    /// `enable_intra_edge_filter` (§5.5.1).
    pub(crate) edge_filter: bool,
    /// `filterType` (§7.11.2.8), which the caller derives from the neighbours' modes. Read only on
    /// the directional path with the edge filter enabled.
    pub(crate) smooth_neighbour: bool,
    /// `filter_intra_mode` when the block is luma with `use_filter_intra = 1`: the recursive
    /// process (§7.11.2.3) then replaces `mode`'s.
    pub(crate) filter_intra: Option<u8>,
}

/// The `AboveRow` / `LeftCol` arrays (§7.11.2.1), each addressable from `-2`.
///
/// Every process indexes them by the transform's own `w` and `h` (at most 64) and never by a coded
/// value: `gather` writes `0..w + h`, the edge filter covers at most `w + h + 1` samples from
/// `-1`, upsampling doubles a run of at most 16, and the directional reads end at `w + h - 1`
/// (twice that when upsampled).
struct Edges {
    above: [i32; EDGE_LEN],
    left: [i32; EDGE_LEN],
}

impl Edges {
    /// `AboveRow[i]`.
    fn above(&self, i: i32) -> i32 {
        self.above[(EDGE_ORIGIN as i32 + i) as usize]
    }

    /// `LeftCol[i]`.
    fn left(&self, i: i32) -> i32 {
        self.left[(EDGE_ORIGIN as i32 + i) as usize]
    }

    /// The `AboveRow` (`dir == 0`) or `LeftCol` (`dir == 1`) buffer.
    fn buf(&mut self, left: bool) -> &mut [i32; EDGE_LEN] {
        if left {
            &mut self.left
        } else {
            &mut self.above
        }
    }

    /// Builds both arrays for a `w × h` block (§7.11.2.1) from the reconstructed plane, whose
    /// sample at `(x, y)` is `at(x, y)`.
    fn gather(at: impl Fn(usize, usize) -> i32, e: &IntraEdges) -> Self {
        let (w, h) = (1usize << e.log2w, 1usize << e.log2h);
        let n = w + h;
        let mid = 1i32 << (e.bit_depth - 1);
        let mut above = [0i32; EDGE_LEN];
        let mut left = [0i32; EDGE_LEN];
        let row = &mut above[EDGE_ORIGIN..EDGE_ORIGIN + n];
        if e.have_above {
            let reach = if e.have_above_right { 2 * w } else { w };
            let limit = e.max_x.min(e.x + reach - 1);
            for (i, a) in row.iter_mut().enumerate() {
                *a = at(limit.min(e.x + i), e.y - 1);
            }
        } else if e.have_left {
            row.fill(at(e.x - 1, e.y));
        } else {
            row.fill(mid - 1);
        }
        let col = &mut left[EDGE_ORIGIN..EDGE_ORIGIN + n];
        if e.have_left {
            let reach = if e.have_below_left { 2 * h } else { h };
            let limit = e.max_y.min(e.y + reach - 1);
            for (i, l) in col.iter_mut().enumerate() {
                *l = at(e.x - 1, limit.min(e.y + i));
            }
        } else if e.have_above {
            col.fill(at(e.x, e.y - 1));
        } else {
            col.fill(mid + 1);
        }
        let corner = match (e.have_above, e.have_left) {
            (true, true) => at(e.x - 1, e.y - 1),
            (true, false) => at(e.x, e.y - 1),
            (false, true) => at(e.x - 1, e.y),
            (false, false) => mid,
        };
        above[EDGE_ORIGIN - 1] = corner;
        left[EDGE_ORIGIN - 1] = corner;
        Self { above, left }
    }

    /// The intra edge filter process (§7.11.2.12) over `sz` samples starting at index `-1`.
    fn filter(&mut self, sz: usize, strength: usize, left: bool) {
        if strength == 0 {
            return;
        }
        let buf = self.buf(left);
        let edge: Vec<i32> = buf[EDGE_ORIGIN - 1..][..sz].to_vec();
        for i in 1..sz {
            let mut s = 0;
            for (j, &tap) in INTRA_EDGE_KERNEL[strength - 1].iter().enumerate() {
                let k = (i + j).saturating_sub(2).min(sz - 1);
                s += tap * edge[k];
            }
            buf[EDGE_ORIGIN + i - 1] = (s + 8) >> 4;
        }
    }

    /// The intra edge upsample process (§7.11.2.11) over `num_px` samples.
    fn upsample(&mut self, num_px: usize, left: bool, bit_depth: u32) {
        let buf = self.buf(left);
        let mut dup = vec![0i32; num_px + 3];
        dup[0] = buf[EDGE_ORIGIN - 1];
        dup[1..num_px + 2].copy_from_slice(&buf[EDGE_ORIGIN - 1..EDGE_ORIGIN + num_px]);
        dup[num_px + 2] = buf[EDGE_ORIGIN + num_px - 1];
        buf[EDGE_ORIGIN - 2] = dup[0];
        for i in 0..num_px {
            let s = -dup[i] + 9 * dup[i + 1] + 9 * dup[i + 2] - dup[i + 3];
            buf[EDGE_ORIGIN + 2 * i - 1] = i32::from(clip_pixel((s + 8) >> 4, bit_depth));
            buf[EDGE_ORIGIN + 2 * i] = dup[i + 2];
        }
    }
}

/// The intra edge filter strength selection process (§7.11.2.9).
fn edge_strength(w: usize, h: usize, smooth: bool, delta: i32) -> usize {
    let d = delta.abs();
    let blk_wh = w + h;
    if smooth {
        match blk_wh {
            0..=8 => usize::from(d >= 40) + usize::from(d >= 64),
            9..=16 => usize::from(d >= 20) + usize::from(d >= 48),
            17..=24 => {
                if d >= 4 {
                    3
                } else {
                    0
                }
            }
            _ => 3,
        }
    } else {
        match blk_wh {
            0..=8 => usize::from(d >= 56),
            9..=16 => usize::from(d >= 40),
            17..=24 => usize::from(d >= 8) + usize::from(d >= 16) + usize::from(d >= 32),
            25..=32 => 1 + usize::from(d >= 4) + usize::from(d >= 32),
            _ => 3,
        }
    }
}

/// The intra edge upsample selection process (§7.11.2.10).
fn use_upsample(w: usize, h: usize, smooth: bool, delta: i32) -> bool {
    let d = delta.abs();
    if d == 0 || d >= 40 {
        return false;
    }
    w + h <= if smooth { 8 } else { 16 }
}

/// `Sm_Weights_Tx_*` (§7.11.2.6) for a `1 << log2`-sample axis.
fn sm_weights(log2: u32) -> &'static [i32] {
    match log2 {
        2 => &cdf::SM_WEIGHTS_4X4,
        3 => &cdf::SM_WEIGHTS_8X8,
        4 => &cdf::SM_WEIGHTS_16X16,
        5 => &cdf::SM_WEIGHTS_32X32,
        _ => &cdf::SM_WEIGHTS_64X64,
    }
}

/// `predict_intra` (§7.11.2.1): the `w × h` prediction, row-major, for the transform block `e`
/// describes, under `m`.
pub(crate) fn predict_intra(plane: PlaneRef<'_>, e: &IntraEdges, m: &IntraMode) -> Vec<u16> {
    let (w, h) = (1usize << e.log2w, 1usize << e.log2h);
    let mut edges = Edges::gather(|x, y| plane.at(x, y), e);
    let pred: Vec<i32> = if let Some(mode) = m.filter_intra {
        recursive(&edges, w, h, mode, e.bit_depth)
    } else if is_directional(m.mode) {
        directional(&mut edges, e, m)
    } else if is_smooth(m.mode) {
        smooth(&edges, m.mode, e.log2w, e.log2h)
    } else if m.mode == DC_PRED {
        vec![dc(&edges, e); w * h]
    } else {
        debug_assert_eq!(m.mode, PAETH_PRED);
        paeth(&edges, w, h)
    };
    // Every process yields an in-range sample (each is an average, a weighted blend or a copy of
    // in-range samples), so the narrowing is exact.
    pred.into_iter().map(|v| v as u16).collect()
}

/// The value `DC_PRED` (§7.11.2.5) fills the block `e` describes with, over a plane whose sample at
/// `(x, y)` is `at(x, y)`: for the encoder, which asks for the value alone and, coding losslessly,
/// reads the source in place of a reconstruction.
pub(crate) fn predict_dc(at: impl Fn(usize, usize) -> i32, e: &IntraEdges) -> i32 {
    dc(&Edges::gather(at, e), e)
}

/// The recursive intra prediction process (§7.11.2.3): the block is filled in 4×2 cells, top to
/// bottom then left to right, each cell's eight samples a `Intra_Filter_Taps[mode]` blend of the
/// seven samples above and to its left — edge samples for the first row and column of cells,
/// already-predicted ones inside.
fn recursive(edges: &Edges, w: usize, h: usize, mode: u8, bit_depth: u32) -> Vec<i32> {
    let taps = &cdf::INTRA_FILTER_TAPS[usize::from(mode)];
    let mut pred = vec![0i32; w * h];
    for i2 in 0..h / 2 {
        for j4 in 0..w / 4 {
            let (row, col) = (2 * i2, 4 * j4);
            // p[0..5] runs along the row above the cell (from its top-left corner), p[5..7] down
            // the column to its left.
            let p: [i32; 7] = std::array::from_fn(|i| {
                if i < 5 {
                    let x = col + i;
                    match (row, x) {
                        (0, _) => edges.above(x as i32 - 1),
                        (_, 0) => edges.left(row as i32 - 1),
                        _ => pred[(row - 1) * w + x - 1],
                    }
                } else {
                    let y = row + i - 5;
                    if col == 0 {
                        edges.left(y as i32)
                    } else {
                        pred[y * w + col - 1]
                    }
                }
            });
            for (k, tap_row) in taps.iter().enumerate() {
                let pr: i32 = tap_row
                    .iter()
                    .zip(&p)
                    .map(|(&t, &s)| i32::from(t) * s)
                    .sum();
                let (i1, j1) = (k / 4, k % 4);
                pred[(row + i1) * w + col + j1] =
                    i32::from(clip_pixel(round2_signed(pr, 4), bit_depth));
            }
        }
    }
    pred
}

/// The basic (Paeth) intra prediction process (§7.11.2.2).
fn paeth(edges: &Edges, w: usize, h: usize) -> Vec<i32> {
    let top_left = edges.above(-1);
    let mut pred = Vec::with_capacity(w * h);
    for i in 0..h as i32 {
        let left = edges.left(i);
        for j in 0..w as i32 {
            let above = edges.above(j);
            let base = above + left - top_left;
            let p_left = (base - left).abs();
            let p_top = (base - above).abs();
            let p_top_left = (base - top_left).abs();
            pred.push(if p_left <= p_top && p_left <= p_top_left {
                left
            } else if p_top <= p_top_left {
                above
            } else {
                top_left
            });
        }
    }
    pred
}

/// The DC intra prediction process (§7.11.2.5): the one value the whole block takes.
fn dc(edges: &Edges, e: &IntraEdges) -> i32 {
    let (w, h) = (1i32 << e.log2w, 1i32 << e.log2h);
    let above_sum: i32 = (0..w).map(|k| edges.above(k)).sum();
    let left_sum: i32 = (0..h).map(|k| edges.left(k)).sum();
    match (e.have_left, e.have_above) {
        (true, true) => (above_sum + left_sum + ((w + h) >> 1)) / (w + h),
        (true, false) => (left_sum + (h >> 1)) >> e.log2h,
        (false, true) => (above_sum + (w >> 1)) >> e.log2w,
        (false, false) => 1 << (e.bit_depth - 1),
    }
}

/// The smooth intra prediction process (§7.11.2.6).
fn smooth(edges: &Edges, mode: u8, log2w: u32, log2h: u32) -> Vec<i32> {
    let (w, h) = (1usize << log2w, 1usize << log2h);
    let (wx, wy) = (sm_weights(log2w), sm_weights(log2h));
    let bottom = edges.left(h as i32 - 1);
    let right = edges.above(w as i32 - 1);
    let mut pred = Vec::with_capacity(w * h);
    for (i, &weight_y) in wy.iter().enumerate().take(h) {
        for (j, &weight_x) in wx.iter().enumerate().take(w) {
            let (above, left) = (edges.above(j as i32), edges.left(i as i32));
            let vertical = weight_y * above + (256 - weight_y) * bottom;
            let horizontal = weight_x * left + (256 - weight_x) * right;
            pred.push(match mode {
                SMOOTH_PRED => (vertical + horizontal + 256) >> 9,
                SMOOTH_V_PRED => (vertical + 128) >> 8,
                _ => (horizontal + 128) >> 8,
            });
        }
    }
    pred
}

/// The directional intra prediction process (§7.11.2.4), edge preparation included.
fn directional(edges: &mut Edges, e: &IntraEdges, m: &IntraMode) -> Vec<i32> {
    let (w, h) = (1usize << e.log2w, 1usize << e.log2h);
    let p_angle = cdf::MODE_TO_ANGLE[usize::from(m.mode)] + m.angle_delta * ANGLE_STEP;
    // How far past the block each edge is read: zone 1 runs on along the above row, zone 3 down the
    // left column. Decided once, by range, as is zone 2 below: spelled as comparisons at each use,
    // the `<=` and `>=` twins agree wherever the cardinal angles were already ruled out. The
    // comparisons' killable mutants went with them.
    let (past_above, past_left) = match p_angle {
        ..=89 => (h, 0),
        181.. => (0, w),
        _ => (0, 0),
    };
    let mut up_above = 0u32;
    let mut up_left = 0u32;
    if m.edge_filter {
        if p_angle != 90 && p_angle != 180 {
            if (91..180).contains(&p_angle) && w + h >= 24 {
                // The filter corner process (§7.11.2.7).
                let s = edges.left(0) * 5 + edges.above(-1) * 6 + edges.above(0) * 5;
                let corner = (s + 8) >> 4;
                edges.above[EDGE_ORIGIN - 1] = corner;
                edges.left[EDGE_ORIGIN - 1] = corner;
            }
            if e.have_above {
                let strength = edge_strength(w, h, m.smooth_neighbour, p_angle - 90);
                let num_px = w.min(e.max_x - e.x + 1) + past_above + 1;
                edges.filter(num_px, strength, false);
            }
            if e.have_left {
                let strength = edge_strength(w, h, m.smooth_neighbour, p_angle - 180);
                let num_px = h.min(e.max_y - e.y + 1) + past_left + 1;
                edges.filter(num_px, strength, true);
            }
        }
        if use_upsample(w, h, m.smooth_neighbour, p_angle - 90) {
            up_above = 1;
            edges.upsample(w + past_above, false, e.bit_depth);
        }
        if use_upsample(w, h, m.smooth_neighbour, p_angle - 180) {
            up_left = 1;
            edges.upsample(h + past_left, true, e.bit_depth);
        }
    }
    let blend = |a: i32, b: i32, shift: i32| (a * (32 - shift) + b * shift + 16) >> 5;
    let mut pred = Vec::with_capacity(w * h);
    for i in 0..h as i32 {
        for j in 0..w as i32 {
            let v = if p_angle < 90 {
                let dx = cdf::DR_INTRA_DERIVATIVE[p_angle as usize];
                let idx = (i + 1) * dx;
                let base = (idx >> (6 - up_above)) + (j << up_above);
                let shift = ((idx << up_above) >> 1) & 0x1F;
                let max_base_x = ((w + h - 1) as i32) << up_above;
                if base < max_base_x {
                    blend(edges.above(base), edges.above(base + 1), shift)
                } else {
                    edges.above(max_base_x)
                }
            } else if p_angle == 90 {
                edges.above(j)
            } else if p_angle < 180 {
                let dx = cdf::DR_INTRA_DERIVATIVE[(180 - p_angle) as usize];
                let idx = (j << 6) - (i + 1) * dx;
                let base = idx >> (6 - up_above);
                if base >= -(1 << up_above) {
                    let shift = ((idx << up_above) >> 1) & 0x1F;
                    blend(edges.above(base), edges.above(base + 1), shift)
                } else {
                    let dy = cdf::DR_INTRA_DERIVATIVE[(p_angle - 90) as usize];
                    let idx = (i << 6) - (j + 1) * dy;
                    let base = idx >> (6 - up_left);
                    let shift = ((idx << up_left) >> 1) & 0x1F;
                    blend(edges.left(base), edges.left(base + 1), shift)
                }
            } else if p_angle == 180 {
                edges.left(i)
            } else {
                let dy = cdf::DR_INTRA_DERIVATIVE[(270 - p_angle) as usize];
                let idx = (j + 1) * dy;
                let base = (idx >> (6 - up_left)) + (i << up_left);
                let shift = ((idx << up_left) >> 1) & 0x1F;
                blend(edges.left(base), edges.left(base + 1), shift)
            };
            pred.push(v);
        }
    }
    pred
}

/// The luma footprint chroma-from-luma reads (§7.11.5): `MaxLumaW` / `MaxLumaH`, the right and
/// bottom edges of the last luma transform block the current block predicted.
#[derive(Clone, Copy)]
pub(crate) struct LumaExtent {
    /// `MaxLumaW`.
    pub(crate) max_w: usize,
    /// `MaxLumaH`.
    pub(crate) max_h: usize,
}

/// The predict chroma from luma process (§7.11.5): adds `alpha`-scaled luma AC to the chroma DC
/// prediction `pred` (`w × h` at chroma `(start_x, start_y)`) in place.
#[allow(clippy::too_many_arguments)]
pub(crate) fn chroma_from_luma(
    pred: &mut [u16],
    luma: PlaneRef<'_>,
    (start_x, start_y): (usize, usize),
    (log2w, log2h): (u32, u32),
    (sub_x, sub_y): (u32, u32),
    extent: LumaExtent,
    alpha: i32,
    bit_depth: u32,
) {
    let (w, h) = (1usize << log2w, 1usize << log2h);
    let mut l = Vec::with_capacity(w * h);
    let mut sum = 0i64;
    for i in 0..h {
        let luma_y = ((start_y + i) << sub_y).min(extent.max_h - (1 << sub_y));
        for j in 0..w {
            let luma_x = ((start_x + j) << sub_x).min(extent.max_w - (1 << sub_x));
            let mut t = 0;
            for dy in 0..=sub_y as usize {
                for dx in 0..=sub_x as usize {
                    t += luma.at(luma_x + dx, luma_y + dy);
                }
            }
            let v = t << (3 - sub_x - sub_y);
            l.push(v);
            sum += i64::from(v);
        }
    }
    let n = log2w + log2h;
    let avg = ((sum + (1 << (n - 1))) >> n) as i32;
    for (p, &v) in pred.iter_mut().zip(&l) {
        let scaled = round2_signed(alpha * (v - avg), 6);
        *p = clip_pixel(i32::from(*p) + scaled, bit_depth);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An 8-bit plane whose sample at `(x, y)` is `f(x, y)`, `stride` wide and `rows` tall.
    fn plane(stride: usize, rows: usize, f: impl Fn(usize, usize) -> u16) -> Vec<u16> {
        (0..rows)
            .flat_map(|y| (0..stride).map(move |x| (x, y)))
            .map(|(x, y)| f(x, y))
            .collect()
    }

    fn edges_at(x: usize, y: usize, log2w: u32, log2h: u32) -> IntraEdges {
        IntraEdges {
            x,
            y,
            log2w,
            log2h,
            have_left: x > 0,
            have_above: y > 0,
            have_above_right: false,
            have_below_left: false,
            max_x: 31,
            max_y: 31,
            bit_depth: 8,
        }
    }

    fn mode(mode: u8) -> IntraMode {
        IntraMode {
            mode,
            angle_delta: 0,
            edge_filter: false,
            smooth_neighbour: false,
            filter_intra: None,
        }
    }

    #[test]
    fn recursive_prediction_reads_the_edges_then_its_own_cells() {
        // FILTER_DC (§7.11.2.3) over an 8×4 block with AboveRow = 100.., LeftCol = 50.., corner 80:
        // the first cell's top-left sample is the tap row 0 blend of p = [80, 100, 101, 102, 103,
        // 50, 51] — and each tap row sums to 16, so a flat neighbourhood would stay flat.
        let samples = plane(32, 32, |x, y| match (x, y) {
            (3, 3) => 80,
            (4.., 3) => 100 + x as u16 - 4,
            (3, 4..) => 50 + y as u16 - 4,
            _ => 0,
        });
        let p = PlaneRef {
            samples: &samples,
            stride: 32,
        };
        let e = edges_at(4, 4, 3, 2);
        let edges = Edges::gather(|x, y| p.at(x, y), &e);
        let pred = recursive(&edges, 8, 4, 0, 8);
        let taps = cdf::INTRA_FILTER_TAPS[0];
        let blend = |row: usize, p: [i32; 7]| -> i32 {
            let s: i32 = taps[row]
                .iter()
                .zip(&p)
                .map(|(&t, &v)| i32::from(t) * v)
                .sum();
            i32::from(clip_pixel(round2_signed(s, 4), 8))
        };
        let first = [80, 100, 101, 102, 103, 50, 51];
        assert_eq!(pred[0], blend(0, first));
        assert_eq!(pred[8 + 3], blend(7, first));
        // The second cell along reads the first cell's right column as its left neighbours.
        let second = [103, 104, 105, 106, 107, pred[3], pred[8 + 3]];
        assert_eq!(pred[4], blend(0, second));
        // The cell below reads the row the first cell predicted, and LeftCol from row 1 on.
        let below = [51, pred[8], pred[9], pred[10], pred[11], 52, 53];
        assert_eq!(pred[16], blend(0, below));
        // The cell below-right reads predicted samples only.
        let inner = [
            pred[8 + 3],
            pred[12],
            pred[13],
            pred[14],
            pred[15],
            pred[16 + 3],
            pred[24 + 3],
        ];
        assert_eq!(pred[16 + 4], blend(0, inner));
    }

    #[test]
    fn unavailable_edges_take_the_spec_fallbacks() {
        // §7.11.2.1: with neither edge available, AboveRow is 127, LeftCol 129, the corner 128.
        let samples = plane(32, 32, |_, _| 7);
        let p = PlaneRef {
            samples: &samples,
            stride: 32,
        };
        let edges = Edges::gather(|x, y| p.at(x, y), &edges_at(0, 0, 2, 2));
        assert_eq!(edges.above(0), 127);
        assert_eq!(edges.left(3), 129);
        assert_eq!(edges.above(-1), 128);
        assert_eq!(edges.left(-1), 128);
        // DC with nothing available is the mid-grey, whatever the plane holds.
        assert_eq!(dc(&edges, &edges_at(0, 0, 2, 2)), 128);
    }

    #[test]
    fn the_above_row_stops_at_the_above_right_limit() {
        // Without the above-right block decoded, AboveRow repeats its w-th sample; with it, the row
        // reads on to 2w, and maxX caps both.
        let samples = plane(32, 32, |x, _| x as u16);
        let p = PlaneRef {
            samples: &samples,
            stride: 32,
        };
        let mut e = edges_at(4, 4, 2, 2);
        let near = Edges::gather(|x, y| p.at(x, y), &e);
        assert_eq!((near.above(3), near.above(7)), (7, 7));
        e.have_above_right = true;
        let far = Edges::gather(|x, y| p.at(x, y), &e);
        assert_eq!((far.above(4), far.above(7)), (8, 11));
        e.max_x = 9;
        let capped = Edges::gather(|x, y| p.at(x, y), &e);
        assert_eq!(capped.above(7), 9);
    }

    #[test]
    fn the_left_column_stops_at_the_below_left_limit() {
        let samples = plane(32, 32, |_, y| y as u16);
        let p = PlaneRef {
            samples: &samples,
            stride: 32,
        };
        let mut e = edges_at(4, 4, 2, 2);
        assert_eq!(Edges::gather(|x, y| p.at(x, y), &e).left(6), 7);
        e.have_below_left = true;
        assert_eq!(Edges::gather(|x, y| p.at(x, y), &e).left(6), 10);
        e.max_y = 8;
        assert_eq!(Edges::gather(|x, y| p.at(x, y), &e).left(6), 8);
    }

    #[test]
    fn a_missing_edge_copies_the_other_ones_nearest_sample() {
        let samples = plane(32, 32, |x, y| (10 * y + x) as u16);
        let p = PlaneRef {
            samples: &samples,
            stride: 32,
        };
        // Only the left edge: AboveRow is CurrFrame[y][x - 1], the corner the same sample.
        let left_only = Edges::gather(|x, y| p.at(x, y), &edges_at(4, 0, 2, 2));
        assert_eq!((left_only.above(2), left_only.above(-1)), (3, 3));
        // Only the above edge: LeftCol is CurrFrame[y - 1][x], the corner the same sample.
        let above_only = Edges::gather(|x, y| p.at(x, y), &edges_at(0, 4, 2, 2));
        assert_eq!((above_only.left(2), above_only.left(-1)), (30, 30));
        // Both: the corner is the diagonal neighbour.
        assert_eq!(
            Edges::gather(|x, y| p.at(x, y), &edges_at(4, 4, 2, 2)).above(-1),
            33
        );
    }

    #[test]
    fn dc_averages_whichever_edges_exist_with_rounding() {
        // A 4x8 block: above row of 4 at 10, left column of 8 at 20.
        let samples = plane(32, 32, |x, y| {
            if y == 3 {
                10
            } else if x == 3 {
                20
            } else {
                0
            }
        });
        let p = PlaneRef {
            samples: &samples,
            stride: 32,
        };
        let both = edges_at(4, 4, 2, 3);
        let e = Edges::gather(|x, y| p.at(x, y), &both);
        // (40 + 160 + 6) / 12 = 17 (integer division after the half-sum bias).
        assert_eq!(dc(&e, &both), 17);
        let left_only = IntraEdges {
            have_above: false,
            ..both
        };
        assert_eq!(dc(&e, &left_only), 20);
        let above_only = IntraEdges {
            have_left: false,
            ..both
        };
        assert_eq!(dc(&e, &above_only), 10);
    }

    #[test]
    fn paeth_picks_the_closest_of_left_top_and_corner() {
        let mut e = Edges {
            above: [0; EDGE_LEN],
            left: [0; EDGE_LEN],
        };
        e.above[EDGE_ORIGIN - 1] = 50;
        e.above[EDGE_ORIGIN] = 60; // base = 60 + 40 - 50 = 50: the corner wins
        e.left[EDGE_ORIGIN] = 40;
        e.above[EDGE_ORIGIN + 1] = 90; // base = 90 + 40 - 50 = 80: top (90, |10|) beats left (|40|)
        assert_eq!(&paeth(&e, 2, 1), &[50, 90]);
        // A tie between left and top resolves to left.
        e.above[EDGE_ORIGIN] = 40;
        e.above[EDGE_ORIGIN - 1] = 40;
        assert_eq!(paeth(&e, 1, 1)[0], 40);
    }

    #[test]
    fn smooth_modes_blend_toward_the_far_edges() {
        let mut e = Edges {
            above: [0; EDGE_LEN],
            left: [0; EDGE_LEN],
        };
        e.above[EDGE_ORIGIN..EDGE_ORIGIN + 4].copy_from_slice(&[100, 100, 100, 200]);
        e.left[EDGE_ORIGIN..EDGE_ORIGIN + 4].copy_from_slice(&[0, 0, 0, 40]);
        // Row 0, column 0 of a 4x4: weights 255 on the near edges.
        // SMOOTH_V: (255*100 + 1*40 + 128) >> 8 = 100.
        assert_eq!(smooth(&e, SMOOTH_V_PRED, 2, 2)[0], 100);
        // SMOOTH_H: (255*0 + 1*200 + 128) >> 8 = 1.
        assert_eq!(smooth(&e, SMOOTH_H_PRED, 2, 2)[0], 1);
        // SMOOTH at (3, 3): weights 64 everywhere: (64*200 + 192*40 + 64*40 + 192*200 + 256) >> 9.
        assert_eq!(
            smooth(&e, SMOOTH_PRED, 2, 2)[15],
            (64 * 200 + 192 * 40 + 64 * 40 + 192 * 200 + 256) >> 9
        );
    }

    #[test]
    fn cardinal_directions_copy_one_edge() {
        let samples = plane(32, 32, |x, y| (3 * x + 5 * y) as u16);
        let p = PlaneRef {
            samples: &samples,
            stride: 32,
        };
        let e = edges_at(8, 8, 2, 3);
        let v = predict_intra(p, &e, &mode(V_PRED));
        assert!(
            v.chunks(4)
                .all(|row| row == [24 + 35, 27 + 35, 30 + 35, 33 + 35])
        );
        let h = predict_intra(p, &e, &mode(2));
        for (i, row) in h.chunks(4).enumerate() {
            assert!(row.iter().all(|&s| usize::from(s) == 21 + 5 * (8 + i)));
        }
    }

    #[test]
    fn zone_one_and_three_interpolate_their_edge() {
        // D45 (zone 1, dx = 64): sample (i, j) is AboveRow[i + j + 1]. D203 (zone 3, dy = 27 at
        // 270-203 = 67) is checked against its formula.
        let samples = plane(32, 32, |x, y| (x + 2 * y) as u16);
        let p = PlaneRef {
            samples: &samples,
            stride: 32,
        };
        let mut e = edges_at(8, 8, 2, 2);
        e.have_above_right = true;
        let d45 = predict_intra(p, &e, &mode(3));
        let above = |k: usize| (8 + k.min(7) + 14) as u16;
        for i in 0..4 {
            for j in 0..4 {
                assert_eq!(d45[i * 4 + j], above(i + j + 1));
            }
        }
        let d203 = predict_intra(p, &e, &mode(7));
        let left = |k: i32| 7 + 2 * (8 + k.min(3)); // no below-left: the column repeats row 3
        let dy = cdf::DR_INTRA_DERIVATIVE[67];
        for i in 0..4i32 {
            for j in 0..4i32 {
                let idx = (j + 1) * dy;
                let base = (idx >> 6) + i;
                let shift = (idx >> 1) & 0x1F;
                let want = (left(base) * (32 - shift) + left(base + 1) * shift + 16) >> 5;
                assert_eq!(i32::from(d203[(i * 4 + j) as usize]), want);
            }
        }
    }

    #[test]
    fn zone_two_falls_back_to_the_left_column_past_the_corner() {
        let samples = plane(32, 32, |x, y| (x + 2 * y) as u16);
        let p = PlaneRef {
            samples: &samples,
            stride: 32,
        };
        let e = edges_at(8, 8, 2, 2);
        // D135 (pAngle 135, dx = dy = 64): (i, j) reads AboveRow[j - i - 1] while that index is at
        // least -1, and LeftCol[i - j - 1] past it.
        let d135 = predict_intra(p, &e, &mode(4));
        let above = |k: i32| if k < 0 { 7 + 14 } else { 8 + k + 14 };
        let left = |k: i32| if k < 0 { 7 + 14 } else { 7 + 2 * (8 + k) };
        for i in 0..4i32 {
            for j in 0..4i32 {
                let want = if j >= i {
                    above(j - i - 1)
                } else {
                    left(i - j - 1)
                };
                assert_eq!(i32::from(d135[(i * 4 + j) as usize]), want, "({i}, {j})");
            }
        }
    }

    #[test]
    fn every_directional_angle_reads_only_prepared_edge_samples() {
        // The bound behind `Edges::above`/`left`'s unchecked index: over a flat 12-bit
        // neighbourhood every kernel (corner, edge filter, upsampling, blend) returns the level it
        // is fed, so a read past the `w + h` samples the edge preparation wrote finds a zero and
        // moves the prediction, and one past the buffer panics. Exhaustive over what a stream can
        // code: AV1's 19 transform shapes, the eight modes at every angle delta, each edge-filter
        // setting, and a block at the frame's far corner or well inside it.
        let level = 4095;
        let samples = plane(256, 256, |_, _| level);
        let p = PlaneRef {
            samples: &samples,
            stride: 256,
        };
        let shapes = (2..=6u32).flat_map(|w| (2..=6u32).map(move |h| (w, h)));
        for (log2w, log2h) in shapes.filter(|(w, h)| w.abs_diff(*h) <= 2) {
            for far in [255, 63 + (1 << log2w.min(log2h))] {
                let e = IntraEdges {
                    have_above_right: true,
                    have_below_left: true,
                    max_x: far,
                    max_y: far,
                    bit_depth: 12,
                    ..edges_at(64, 64, log2w, log2h)
                };
                for (angle, m) in (0..56).map(|k| (k % 7 - 3, V_PRED + (k / 7) as u8)) {
                    for (edge_filter, smooth_neighbour) in
                        [(false, false), (true, false), (true, true)]
                    {
                        let m = IntraMode {
                            angle_delta: angle,
                            edge_filter,
                            smooth_neighbour,
                            ..mode(m)
                        };
                        let pred = predict_intra(p, &e, &m);
                        assert!(
                            pred.iter().all(|&s| s == level),
                            "mode {} delta {angle} at {log2w}x{log2h}, filter {edge_filter} {smooth_neighbour}",
                            m.mode
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn edge_strength_follows_the_spec_table() {
        assert_eq!(edge_strength(4, 4, false, 56), 1);
        assert_eq!(edge_strength(4, 4, false, 55), 0);
        assert_eq!(edge_strength(8, 4, false, 40), 1);
        assert_eq!(edge_strength(8, 8, false, 39), 0);
        assert_eq!(edge_strength(16, 8, false, 7), 0);
        assert_eq!(edge_strength(16, 8, false, 8), 1);
        assert_eq!(edge_strength(16, 8, false, 16), 2);
        assert_eq!(edge_strength(16, 8, false, 32), 3);
        assert_eq!(edge_strength(16, 16, false, 3), 1);
        assert_eq!(edge_strength(16, 16, false, 4), 2);
        assert_eq!(edge_strength(16, 16, false, 32), 3);
        assert_eq!(edge_strength(32, 4, false, 0), 3);
        assert_eq!(edge_strength(4, 4, true, 39), 0);
        assert_eq!(edge_strength(4, 4, true, 40), 1);
        assert_eq!(edge_strength(4, 4, true, 64), 2);
        assert_eq!(edge_strength(8, 8, true, 20), 1);
        assert_eq!(edge_strength(8, 8, true, 48), 2);
        assert_eq!(edge_strength(16, 8, true, 3), 0);
        assert_eq!(edge_strength(16, 8, true, 4), 3);
        assert_eq!(edge_strength(16, 16, true, 0), 3);
    }

    #[test]
    fn upsampling_is_chosen_only_for_small_blocks_and_shallow_angles() {
        assert!(!use_upsample(4, 4, false, 0));
        assert!(use_upsample(4, 4, false, 39));
        assert!(!use_upsample(4, 4, false, -40));
        assert!(use_upsample(8, 8, false, 3));
        assert!(!use_upsample(16, 4, false, 3));
        assert!(use_upsample(4, 4, true, 3));
        assert!(!use_upsample(8, 4, true, 3));
    }

    #[test]
    fn the_edge_filter_smooths_with_the_selected_kernel_and_clamps_at_the_ends() {
        let mut e = Edges {
            above: [0; EDGE_LEN],
            left: [0; EDGE_LEN],
        };
        // edge = AboveRow[-1..4] = [0, 16, 0, 16, 0]
        e.above[EDGE_ORIGIN - 1..EDGE_ORIGIN + 4].copy_from_slice(&[0, 16, 0, 16, 0]);
        e.filter(5, 1, false);
        // i = 1: k = 0,0,1,2,3 -> 0*0 + 4*0 + 8*16 + 4*0 + 0*16 = 128 -> 8.
        // i = 4: k = 2,3,4,4,4 -> 4*16 + 8*0 + 4*0 = 64 -> 4.
        assert_eq!(&e.above[EDGE_ORIGIN..EDGE_ORIGIN + 4], &[8, 8, 8, 4]);
        // The corner is an input, never rewritten.
        assert_eq!(e.above[EDGE_ORIGIN - 1], 0);
        let before = e.left;
        e.filter(5, 0, true);
        assert_eq!(e.left, before, "strength 0 leaves the edge alone");
    }

    #[test]
    fn the_edge_filter_stops_at_the_last_sample_inside_the_frame() {
        // §7.11.2.4: `numPx` counts `Min(w, maxX - x + 1)` samples (`Min(h, maxY - y + 1)` on the
        // left), so where the block overhangs the frame the replicated samples stay unfiltered.
        // 16×16 at (8, 8) with the frame ending at 15 has 8 real samples a side: all 0 but the
        // last. D135 reads edge sample 8, the first replica, whole at (0, 9) and (9, 0). Filtered
        // at strength 3 it would take 2/16 of sample 6 and fall to 140 and 84.
        let samples = plane(32, 32, |x, y| match (x, y) {
            (15, 7) => 160,
            (7, 15) => 96,
            _ => 0,
        });
        let p = PlaneRef {
            samples: &samples,
            stride: 32,
        };
        let mut e = edges_at(8, 8, 4, 4);
        (e.max_x, e.max_y) = (15, 15);
        let mut d135 = mode(4);
        d135.edge_filter = true;
        let pred = predict_intra(p, &e, &d135);
        assert_eq!(pred[9], 160);
        assert_eq!(pred[9 * 16], 96);
    }

    #[test]
    fn upsampling_interleaves_the_half_sample_taps() {
        let mut e = Edges {
            above: [0; EDGE_LEN],
            left: [0; EDGE_LEN],
        };
        e.left[EDGE_ORIGIN - 1..EDGE_ORIGIN + 2].copy_from_slice(&[10, 20, 30]);
        e.upsample(2, true, 8);
        // dup = [10, 10, 20, 30, 30]
        let half0 = (-10 + 9 * 10 + 9 * 20 - 30 + 8) >> 4;
        let half1 = (-10 + 9 * 20 + 9 * 30 - 30 + 8) >> 4;
        assert_eq!(e.left(-2), 10);
        assert_eq!(
            &e.left[EDGE_ORIGIN - 1..EDGE_ORIGIN + 3],
            &[half0, 20, half1, 30]
        );
    }

    #[test]
    fn cfl_adds_the_scaled_luma_ac_around_its_average() {
        // 4:2:0: each chroma sample covers a 2x2 luma quad. Luma rows alternate 0 / 16 per quad
        // column, so L alternates 2*(0+0)<<1 ... and the average sits in the middle.
        let luma = plane(16, 16, |x, _| if (x / 2) % 2 == 0 { 0 } else { 16 });
        let lp = PlaneRef {
            samples: &luma,
            stride: 16,
        };
        let mut pred = vec![100u16; 16];
        let extent = LumaExtent {
            max_w: 16,
            max_h: 16,
        };
        chroma_from_luma(&mut pred, lp, (0, 0), (2, 2), (1, 1), extent, 8, 8);
        // L = 4 * sample << 1 = 0 or 128; avg = 64; scaled = Round2Signed(8 * ±64, 6) = ±8.
        assert_eq!(&pred[..4], &[92, 108, 92, 108]);
        // alpha = 0 is plain DC.
        let mut flat = vec![100u16; 16];
        chroma_from_luma(&mut flat, lp, (0, 0), (2, 2), (1, 1), extent, 0, 8);
        assert!(flat.iter().all(|&s| s == 100));
    }

    #[test]
    fn cfl_clamps_luma_reads_to_the_predicted_extent() {
        // MaxLumaW = 4: chroma column 3 would read luma x = 6, clamped to 4 - 2 = 2.
        let luma = plane(16, 16, |x, _| if x < 4 { 8 * x as u16 } else { 255 });
        let lp = PlaneRef {
            samples: &luma,
            stride: 16,
        };
        let mut pred = vec![128u16; 16];
        let extent = LumaExtent { max_w: 4, max_h: 8 };
        chroma_from_luma(&mut pred, lp, (0, 0), (2, 2), (1, 1), extent, 64, 8);
        // Columns 1..3 all read the luma quad at x = 2..3 (16 + 24): none reads the 255s.
        assert_eq!(pred[1], pred[3]);
        assert!(pred[0] < pred[1]);
    }

    #[test]
    fn mode_classes_match_the_spec_ranges() {
        assert!(!is_directional(DC_PRED));
        assert!(is_directional(V_PRED) && is_directional(D67_PRED));
        assert!(!is_directional(SMOOTH_PRED));
        assert!(is_smooth(SMOOTH_PRED) && is_smooth(SMOOTH_V_PRED) && is_smooth(SMOOTH_H_PRED));
        assert!(!is_smooth(D67_PRED) && !is_smooth(PAETH_PRED));
    }
}

//! The loop restoration process (§7.17): the per-unit parameters `read_lr_unit` (§5.11.58) codes,
//! and the walk that restores `UpscaledCdefFrame` into `LrFrame` with them.
//!
//! The filters themselves (§7.17.2–§7.17.6) are the encoder's, in `crate::filter::restoration`.
//! §7.17 walks 4×4 blocks; this walks each stripe of each restoration unit as one rectangle, which
//! §7.17.1's note makes equivalent: a stripe's rows all share one `unitRow` (the unit sizes are
//! multiples of the 64-row stripe pitch at the plane's scale), and a unit's columns are whole
//! 4×4 columns.

use super::header::{FrameHeader, LrParams, RestorationType};
use crate::filter::restoration::{Rect, StripeSource, Target, lr_stripes, sgr_rect, wiener_rect};
use crate::tile::lr_unit_count;

/// One restoration unit's `LrType`, with its `LrWiener` or its `LrSgrSet` and `LrSgrXqd`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LrUnit {
    /// `RESTORE_NONE`.
    None,
    /// `RESTORE_WIENER`, with `LrWiener[..][pass]`: the vertical taps, then the horizontal.
    Wiener([[i32; 3]; 2]),
    /// `RESTORE_SGRPROJ`, with `LrSgrSet` and `LrSgrXqd`.
    SgrProj { set: usize, xqd: [i32; 2] },
}

/// One plane's restoration units, raster order.
struct LrPlane {
    /// `LoopRestorationSize[plane]`.
    size: usize,
    /// `unitRows`, `unitCols` (§5.11.57).
    rows: usize,
    cols: usize,
    units: Vec<LrUnit>,
}

/// The frame's loop-restoration state: `lr_params()` and every unit `read_lr` has read.
pub(super) struct LrFrame {
    /// `lr_params()` (§5.9.20).
    pub(super) params: LrParams,
    /// `SuperresDenom` when `use_superres`, which rescales `read_lr`'s unit columns.
    pub(super) superres_denom: Option<usize>,
    planes: [LrPlane; 3],
    /// `(subsampling_x, subsampling_y)`.
    ss: (u32, u32),
    /// `UpscaledWidth`, `FrameHeight`.
    size: (usize, usize),
}

/// `Round2(size, sub)`: a luma extent at a plane's subsampling.
pub(super) const fn plane_extent(size: usize, sub: u32) -> usize {
    (size + (1 << sub >> 1)) >> sub
}

impl LrFrame {
    /// The units of a frame `upscaled_width × frame_height`, every one `RESTORE_NONE` until read.
    ///
    /// The extents are at most 2¹⁶ (`frame_*_bits ≤ 16`), and a unit is at least 32 samples, so
    /// the unit counts are at most 2¹¹ a side and their product cannot overflow.
    pub(super) fn new(frame: &FrameHeader, ss: (u32, u32)) -> Self {
        let denom = frame.use_superres.then_some(frame.superres_denom as usize);
        let size = (frame.upscaled_width, frame.frame_height);
        Self::with(frame.lr, denom, ss, size)
    }

    /// [`Self::new`] from the header fields it reads.
    fn with(
        params: LrParams,
        superres_denom: Option<usize>,
        ss: (u32, u32),
        (width, height): (u32, u32),
    ) -> Self {
        let size = (width as usize, height as usize);
        let planes = std::array::from_fn(|plane| {
            let (sx, sy) = if plane == 0 { (0, 0) } else { ss };
            let unit = params.loop_restoration_size[plane] as usize;
            let (rows, cols) = if params.frame_restoration_type[plane] == RestorationType::None {
                (0, 0)
            } else {
                (
                    lr_unit_count(plane_extent(size.1, sy), unit),
                    lr_unit_count(plane_extent(size.0, sx), unit),
                )
            };
            LrPlane {
                size: unit,
                rows,
                cols,
                units: vec![LrUnit::None; rows * cols],
            }
        });
        Self {
            params,
            superres_denom,
            planes,
            ss,
            size,
        }
    }

    /// `unitRows`, `unitCols` of `plane`: zero for a plane whose `FrameRestorationType` is
    /// `RESTORE_NONE`.
    pub(super) fn units(&self, plane: usize) -> (usize, usize) {
        (self.planes[plane].rows, self.planes[plane].cols)
    }

    /// Records the unit at `(row, col)` of `plane`, inside [`Self::units`].
    pub(super) fn set(&mut self, plane: usize, (row, col): (usize, usize), unit: LrUnit) {
        let p = &mut self.planes[plane];
        p.units[row * p.cols + col] = unit;
    }

    /// The loop restoration process (§7.17): `cdef` (`UpscaledCdefFrame`) restored into
    /// `LrFrame`, with the stripe boundaries read from `curr` (`UpscaledCurrFrame`). Both are
    /// strided by `strides`; a plane without restoration is copied through.
    pub(super) fn restore(
        &self,
        curr: &[Vec<u16>; 3],
        cdef: &[Vec<u16>; 3],
        strides: [usize; 3],
        bit_depth: u32,
    ) -> [Vec<u16>; 3] {
        let mut out = cdef.clone();
        for (plane, lr) in self.planes.iter().enumerate() {
            if lr.units.is_empty() {
                continue;
            }
            let (sx, sy) = if plane == 0 { (0, 0) } else { self.ss };
            let end = (
                plane_extent(self.size.0, sx) - 1,
                plane_extent(self.size.1, sy) - 1,
            );
            let mut target = Target {
                plane: &mut out[plane],
                stride: strides[plane],
                bit_depth,
            };
            for (n, stripe) in lr_stripes(self.size.1, sy) {
                // §7.17.1's unitRow, from the stripe's first luma row `64·n − 8` (or 0).
                let unit_row = (((64 * n) >> sy) / lr.size).min(lr.rows - 1);
                let src = StripeSource {
                    cdef: &cdef[plane],
                    curr: &curr[plane],
                    stride: strides[plane],
                    end,
                    stripe,
                };
                // A stripe starts above the plane's last row (`lr_stripes` stops at the frame's
                // height), and a unit left of its last column (`lr_unit_count` rounds to the
                // nearest unit), so neither subtraction below wraps.
                let y = stripe.0.max(0) as usize;
                let h = (stripe.1 as usize).min(end.1) + 1 - y;
                for unit_col in 0..lr.cols {
                    let x = unit_col * lr.size;
                    // The last unit absorbs what lies past it (§7.17.1's `Min(unitCols - 1, ..)`).
                    let x_end = if unit_col + 1 == lr.cols {
                        end.0 + 1
                    } else {
                        x + lr.size
                    };
                    let rect = Rect {
                        x,
                        y,
                        w: x_end - x,
                        h,
                    };
                    match lr.units[unit_row * lr.cols + unit_col] {
                        LrUnit::None => {}
                        LrUnit::Wiener(coeffs) => wiener_rect(&src, &mut target, rect, coeffs),
                        LrUnit::SgrProj { set, xqd } => sgr_rect(&src, &mut target, rect, set, xqd),
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(kind: RestorationType, sizes: [u32; 3]) -> LrParams {
        LrParams {
            frame_restoration_type: [kind; 3],
            loop_restoration_size: sizes,
            uses_lr: true,
        }
    }

    #[test]
    fn plane_extent_rounds_half_up() {
        assert_eq!(plane_extent(37, 0), 37);
        assert_eq!(plane_extent(37, 1), 19);
        assert_eq!(plane_extent(36, 1), 18);
    }

    #[test]
    fn unit_counts_follow_each_planes_extent_and_size() {
        // 4:2:0, 300×100: luma 300 / 64 rounds to 5 columns and 100 / 64 to 2 rows; chroma
        // (150×50 at 32) to 5×2 as well; a plane without restoration has none.
        let mut p = params(RestorationType::Wiener, [64, 32, 32]);
        p.frame_restoration_type[2] = RestorationType::None;
        let lr = LrFrame::with(p, None, (1, 1), (300, 100));
        assert_eq!(lr.units(0), (2, 5));
        assert_eq!(lr.units(1), (2, 5));
        assert_eq!(lr.units(2), (0, 0));
        // A frame smaller than one unit still has one.
        let small = LrFrame::with(
            params(RestorationType::SgrProj, [256; 3]),
            None,
            (0, 0),
            (16, 8),
        );
        assert_eq!(small.units(1), (1, 1));
    }

    #[test]
    fn each_unit_restores_only_its_own_rectangle() {
        // 4:4:4 150×8 with 64-sample units: two columns, the last absorbing 22 extra. Only it is
        // restored, so only columns 64..150 may change.
        let (w, h) = (150usize, 8usize);
        let mut lr = LrFrame::with(
            params(RestorationType::Wiener, [64; 3]),
            None,
            (0, 0),
            (150, 8),
        );
        assert_eq!(lr.units(0), (1, 2));
        lr.set(0, (0, 1), LrUnit::Wiener([[-5, 8, 46], [10, -23, -17]]));
        let noisy: Vec<u16> = (0..w * h).map(|i| (i * 37 % 256) as u16).collect();
        let planes = [noisy.clone(), noisy.clone(), noisy.clone()];
        let out = lr.restore(&planes, &planes, [w; 3], 8);
        assert_eq!(out[1], noisy);
        for y in 0..h {
            let row = &out[0][y * w..(y + 1) * w];
            assert_eq!(row[..64], noisy[y * w..y * w + 64], "row {y}");
            assert_ne!(row[64..], noisy[y * w + 64..(y + 1) * w], "row {y}");
        }
    }

    /// §7.17.4 at 8 bits (`InterRound0 = 3`, `InterRound1 = 11`), written out from the spec: the
    /// horizontal pass over seven samples of a row, clipped to the intermediate range, then the
    /// vertical pass over seven intermediates of a column.
    fn spec_wiener(rows: [[i64; 7]; 7], [v, h]: [[i32; 3]; 2]) -> u16 {
        let taps = |c: [i32; 3]| {
            let [a, b, c] = c.map(i64::from);
            [a, b, c, 128 - 2 * (a + b + c), c, b, a]
        };
        let (v, h) = (taps(v), taps(h));
        let round2 = |x: i64, n: u32| (x + (1 << (n - 1))) >> n;
        // offset = 1 << (8 + 7 - 3 - 1), limit = (1 << (8 + 1 + 7 - 3)) - 1.
        let (offset, limit) = (1i64 << 11, (1i64 << 13) - 1);
        let mid = rows.map(|row| {
            let s: i64 = row.iter().zip(&h).map(|(p, t)| p * t).sum();
            round2(s, 3).clamp(-offset, limit - offset)
        });
        let s: i64 = mid.iter().zip(&v).map(|(m, t)| m * t).sum();
        round2(s, 11).clamp(0, 255) as u16
    }

    #[test]
    fn wiener_runs_the_first_taps_vertically_and_the_second_horizontally() {
        // `LrWiener[..][0]` is the vertical filter and `[1]` the horizontal (§7.17.4). Luma varies
        // only across and chroma only down, with distinct, non-default taps per pass, so a swap
        // (or one pass's taps used for both) moves the interior samples off the spec's values.
        // One 64-sample unit over 16×64; rows 3..=52 read only rows of the first stripe (0..=55).
        let (w, h) = (16usize, 64usize);
        let coeffs = [[-5, 8, 46], [10, -23, -17]];
        let mut lr = LrFrame::with(
            params(RestorationType::Wiener, [64; 3]),
            None,
            (0, 0),
            (16, 64),
        );
        for plane in 0..2 {
            lr.set(plane, (0, 0), LrUnit::Wiener(coeffs));
        }
        let across = |x: usize| (x * 61 % 256) as i64;
        let down = |y: usize| (y * 53 % 256) as i64;
        let luma: Vec<u16> = (0..w * h).map(|i| across(i % w) as u16).collect();
        let chroma: Vec<u16> = (0..w * h).map(|i| down(i / w) as u16).collect();
        let planes = [luma, chroma.clone(), chroma];
        let out = lr.restore(&planes, &planes, [w; 3], 8);
        for y in 3..=52 {
            for x in 3..w - 3 {
                let row = std::array::from_fn(|k| across(x + k - 3));
                let luma = spec_wiener([row; 7], coeffs);
                assert_eq!(out[0][y * w + x], luma, "luma ({x}, {y})");
                let col = std::array::from_fn(|k| [down(y + k - 3); 7]);
                let chroma = spec_wiener(col, coeffs);
                assert_eq!(out[1][y * w + x], chroma, "chroma ({x}, {y})");
            }
        }
        // Plane 2 has no unit set, so it is copied through.
        assert_eq!(out[2], planes[2]);
    }
}

//! The loop-restoration filters (§7.17.2–§7.17.6) over one rectangle of one plane: the Wiener
//! filter and the self-guided (box) filter, each reading its input through §7.17.6's stripe-aware
//! source.
//!
//! Shared by the encoder's luma Wiener pass ([`super::loop_restore_wiener_luma`]) and the
//! decoder's §7.17 walk, which differ only in which rectangles they restore and with what
//! coefficients. A rectangle lies inside one stripe and one restoration unit — §7.17.1 notes the
//! output is the same as the spec's 4×4 walk then — so its source is fixed for the whole of it.
//! The self-guided filter is the decoder's alone, so an encode-only build leaves it unused.
#![cfg_attr(not(feature = "decode"), allow(dead_code))]

use gamut_dsp::math::round2;

use super::{FILTER_BITS, wiener_rounding};

/// The margin, in samples, the filters read past a rectangle on every side: the Wiener filter's
/// seven taps reach 3, and the box filter's `A`/`B` ring (1) plus its radius (at most 2) reach 3.
const MARGIN: usize = 3;

/// `SGRPROJ_MTABLE_BITS`, `SGRPROJ_SGR_BITS`, `SGRPROJ_RECIP_BITS`, `SGRPROJ_RST_BITS` and
/// `SGRPROJ_PRJ_BITS` (§3).
const SGRPROJ_MTABLE_BITS: u32 = 20;
const SGRPROJ_SGR_BITS: u32 = 8;
const SGRPROJ_RECIP_BITS: u32 = 12;
const SGRPROJ_RST_BITS: u32 = 4;
pub(crate) const SGRPROJ_PRJ_BITS: u32 = 7;

/// `Sgr_Params` (§7.17.3): per set, `(r0, eps0, r1, eps1)`.
pub(crate) static SGR_PARAMS: [[u32; 4]; 16] = [
    [2, 12, 1, 4],
    [2, 15, 1, 6],
    [2, 18, 1, 8],
    [2, 21, 1, 9],
    [2, 24, 1, 10],
    [2, 29, 1, 11],
    [2, 36, 1, 12],
    [2, 45, 1, 13],
    [2, 56, 1, 14],
    [2, 68, 1, 15],
    [0, 0, 1, 5],
    [0, 0, 1, 8],
    [0, 0, 1, 11],
    [0, 0, 1, 14],
    [2, 30, 0, 0],
    [2, 75, 0, 0],
];

/// The two frames §7.17.6 reads one plane's stripe from, and the bounds it clamps to.
pub(crate) struct StripeSource<'a> {
    /// `UpscaledCdefFrame[plane]`: the samples inside the stripe.
    pub(crate) cdef: &'a [u16],
    /// `UpscaledCurrFrame[plane]`: the deblocked samples above and below it.
    pub(crate) curr: &'a [u16],
    /// The row stride both frames share.
    pub(crate) stride: usize,
    /// `PlaneEndX`, `PlaneEndY`.
    pub(crate) end: (usize, usize),
    /// `StripeStartY`, `StripeEndY`, which may lie outside the plane.
    pub(crate) stripe: (isize, isize),
}

impl StripeSource<'_> {
    /// The get source sample process (§7.17.6).
    fn sample(&self, x: isize, y: isize) -> i64 {
        let x = x.clamp(0, self.end.0 as isize) as usize;
        let y = y.clamp(0, self.end.1 as isize);
        let (frame, y) = if y < self.stripe.0 {
            (self.curr, y.max(self.stripe.0 - 2))
        } else if y > self.stripe.1 {
            (self.curr, y.min(self.stripe.1 + 2))
        } else {
            (self.cdef, y)
        };
        i64::from(frame[y as usize * self.stride + x])
    }

    /// The source samples of `rect` and [`MARGIN`] around it, fetched once.
    fn window(&self, rect: Rect) -> Window {
        let (w, h) = (rect.w + 2 * MARGIN, rect.h + 2 * MARGIN);
        let (x0, y0) = (
            rect.x as isize - MARGIN as isize,
            rect.y as isize - MARGIN as isize,
        );
        let mut samples = Vec::with_capacity(w * h);
        for y in 0..h as isize {
            for x in 0..w as isize {
                samples.push(self.sample(x0 + x, y0 + y));
            }
        }
        Window { samples, stride: w }
    }
}

/// A rectangle of [`StripeSource`] samples with [`MARGIN`] around it.
struct Window {
    samples: Vec<i64>,
    stride: usize,
}

impl Window {
    /// The sample at `(x, y)` relative to the rectangle's top-left, each in `-3..`.
    fn at(&self, x: isize, y: isize) -> i64 {
        let m = MARGIN as isize;
        self.samples[((y + m) as usize) * self.stride + (x + m) as usize]
    }
}

/// A rectangle of one plane, in samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rect {
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) w: usize,
    pub(crate) h: usize,
}

/// The output plane a filter writes, with its stride and `BitDepth`.
pub(crate) struct Target<'a> {
    pub(crate) plane: &'a mut [u16],
    pub(crate) stride: usize,
    pub(crate) bit_depth: u32,
}

impl Target<'_> {
    /// Writes `Clip1(v)` at `(x, y)`.
    fn put(&mut self, x: usize, y: usize, v: i64) {
        self.plane[y * self.stride + x] = v.clamp(0, (1 << self.bit_depth) - 1) as u16;
    }
}

/// The luma stripes of a frame `frame_height` rows high (§7.17.1), as `StripeStartY` and
/// `StripeEndY` in a plane subsampled vertically by `sub_y`, top to bottom: stripe `n` starts at
/// luma row `64·n − 8`, so the first is eight rows short.
///
/// Bounded by the frame it walks: one stripe per 64 rows.
pub(crate) fn lr_stripes(
    frame_height: usize,
    sub_y: u32,
) -> impl Iterator<Item = (usize, (isize, isize))> {
    (0..(frame_height + 8).div_ceil(64)).map(move |n| {
        let start = (64 * n as isize - 8) >> sub_y;
        (n, (start, start + (64 >> sub_y) - 1))
    })
}

/// The Wiener coefficient process (§7.17.5): the symmetric seven taps, unit DC gain, from the
/// three coded ones.
fn wiener_taps(coeff: [i32; 3]) -> [i64; 7] {
    let c = coeff.map(i64::from);
    let centre = (1 << FILTER_BITS) - 2 * (c[0] + c[1] + c[2]);
    [c[0], c[1], c[2], centre, c[2], c[1], c[0]]
}

/// The Wiener filter process (§7.17.4) over `rect`: `coeffs` are `LrWiener[..][pass]`, the
/// vertical filter's three taps first and the horizontal filter's second.
pub(crate) fn wiener_rect(
    src: &StripeSource<'_>,
    out: &mut Target<'_>,
    rect: Rect,
    coeffs: [[i32; 3]; 2],
) {
    let (round0, round1, offset, limit) = wiener_rounding(out.bit_depth);
    let (offset, limit) = (i64::from(offset), i64::from(limit));
    let vfilter = wiener_taps(coeffs[0]);
    let hfilter = wiener_taps(coeffs[1]);
    let win = src.window(rect);
    let mut intermediate = vec![0i64; (rect.h + 6) * rect.w];
    for r in 0..rect.h + 6 {
        for c in 0..rect.w {
            let s: i64 = (0..7)
                .map(|t| hfilter[t] * win.at((c + t) as isize - 3, r as isize - 3))
                .sum();
            intermediate[r * rect.w + c] = round2(s, round0).clamp(-offset, limit - offset);
        }
    }
    for r in 0..rect.h {
        for c in 0..rect.w {
            let s: i64 = (0..7)
                .map(|t| vfilter[t] * intermediate[(r + t) * rect.w + c])
                .sum();
            out.put(rect.x + c, rect.y + r, round2(s, round1));
        }
    }
}

/// The self guided filter process (§7.17.2) over `rect`, with `Sgr_Params` set `set` and the
/// projection weights `xqd` (`LrSgrXqd[..]`).
pub(crate) fn sgr_rect(
    src: &StripeSource<'_>,
    out: &mut Target<'_>,
    rect: Rect,
    set: usize,
    xqd: [i32; 2],
) {
    let params = SGR_PARAMS[set];
    let win = src.window(rect);
    let flt0 = box_filter(&win, rect, params[0], params[1], true, out.bit_depth);
    let flt1 = box_filter(&win, rect, params[2], params[3], false, out.bit_depth);
    let (w0, w1) = (i64::from(xqd[0]), i64::from(xqd[1]));
    let w2 = (1 << SGRPROJ_PRJ_BITS) - w0 - w1;
    for i in 0..rect.h {
        for j in 0..rect.w {
            let u = win.at(j as isize, i as isize) << SGRPROJ_RST_BITS;
            let at = i * rect.w + j;
            let v = w1 * u
                + w0 * flt0.as_ref().map_or(u, |f| f[at])
                + w2 * flt1.as_ref().map_or(u, |f| f[at]);
            out.put(
                rect.x + j,
                rect.y + i,
                round2(v, SGRPROJ_RST_BITS + SGRPROJ_PRJ_BITS),
            );
        }
    }
}

/// The box filter process (§7.17.3) of radius `r` and scale `eps`: `None` for `r = 0`, which the
/// caller replaces with the unfiltered sample. `first` is `pass == 0`, which uses only the odd
/// rows of `A` and `B`.
fn box_filter(
    win: &Window,
    rect: Rect,
    r: u32,
    eps: u32,
    first: bool,
    bit_depth: u32,
) -> Option<Vec<i64>> {
    if r == 0 {
        return None;
    }
    let r = r as isize;
    let n = (2 * r + 1) * (2 * r + 1);
    let n = n as i64;
    let n2e = n * n * i64::from(eps);
    let s = ((1 << SGRPROJ_MTABLE_BITS) + n2e / 2) / n2e;
    let one_over_n = ((1 << SGRPROJ_RECIP_BITS) + n / 2) / n;
    let (w, h) = (rect.w + 2, rect.h + 2);
    let mut a_arr = vec![0i64; w * h];
    let mut b_arr = vec![0i64; w * h];
    for i in 0..h as isize {
        for j in 0..w as isize {
            let (mut a, mut b) = (0i64, 0i64);
            for dy in -r..=r {
                for dx in -r..=r {
                    let c = win.at(j - 1 + dx, i - 1 + dy);
                    a += c * c;
                    b += c;
                }
            }
            let a = round2(a, 2 * (bit_depth - 8));
            let d = round2(b, bit_depth - 8);
            let p = (a * n - d * d).max(0);
            let z = round2(p * s, SGRPROJ_MTABLE_BITS);
            let a2 = if z >= 255 {
                256
            } else if z == 0 {
                1
            } else {
                ((z << SGRPROJ_SGR_BITS) + z / 2) / (z + 1)
            };
            let b2 = ((1 << SGRPROJ_SGR_BITS) - a2) * b * one_over_n;
            let at = i as usize * w + j as usize;
            a_arr[at] = a2;
            b_arr[at] = round2(b2, SGRPROJ_RECIP_BITS);
        }
    }
    let mut f = vec![0i64; rect.w * rect.h];
    for i in 0..rect.h {
        let shift = if first && i & 1 == 1 { 4 } else { 5 };
        for j in 0..rect.w {
            let (mut a, mut b) = (0i64, 0i64);
            for dy in 0..3 {
                for dx in 0..3 {
                    let weight = box_weight(first, i + dy, dx, dy);
                    let at = (i + dy) * w + j + dx;
                    a += weight * a_arr[at];
                    b += weight * b_arr[at];
                }
            }
            let v = a * win.at(j as isize, i as isize) + b;
            f[i * rect.w + j] = round2(v, SGRPROJ_SGR_BITS + shift - SGRPROJ_RST_BITS);
        }
    }
    Some(f)
}

/// The §7.17.3 weight of the `A`/`B` entry at offset `(dx − 1, dy − 1)` from the output sample,
/// on `A`/`B` row `row − 1` (`i + dy` in the spec). Pass 0 reads only odd rows, centre column 6
/// and sides 5; pass 1 reads all nine, the cross 4 and the corners 3.
fn box_weight(first: bool, row: usize, dx: usize, dy: usize) -> i64 {
    if first {
        // `(i + dy) & 1` in the spec's coordinates, which are one row above `row`.
        match ((row + 1) & 1, dx) {
            (0, _) => 0,
            (_, 1) => 6,
            _ => 5,
        }
    } else if dx == 1 || dy == 1 {
        4
    } else {
        3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `w × h` source with distinct samples, every row from `cdef` inside the stripe and `curr`
    /// (offset by 1000) outside it.
    fn frames(w: usize, h: usize) -> (Vec<u16>, Vec<u16>) {
        let cdef: Vec<u16> = (0..w * h).map(|i| (i % 251) as u16).collect();
        let curr = cdef.iter().map(|&s| s + 1000).collect();
        (cdef, curr)
    }

    #[test]
    fn the_source_sample_clamps_to_the_plane_then_to_two_rows_past_the_stripe() {
        let (w, h) = (8, 20);
        let (cdef, curr) = frames(w, h);
        let src = StripeSource {
            cdef: &cdef,
            curr: &curr,
            stride: w,
            end: (w - 2, h - 1),
            stripe: (6, 12),
        };
        let at = |x: usize, y: usize| i64::from(cdef[y * w + x]);
        // Inside the stripe: CdefFrame, with x clamped to PlaneEndX and to 0.
        assert_eq!(src.sample(3, 6), at(3, 6));
        assert_eq!(src.sample(3, 12), at(3, 12));
        assert_eq!(src.sample(99, 8), at(6, 8));
        assert_eq!(src.sample(-4, 8), at(0, 8));
        // Above and below it: CurrFrame, at most two rows out.
        assert_eq!(src.sample(3, 5), at(3, 5) + 1000);
        assert_eq!(src.sample(3, 4), at(3, 4) + 1000);
        assert_eq!(src.sample(3, 3), at(3, 4) + 1000);
        assert_eq!(src.sample(3, 13), at(3, 13) + 1000);
        assert_eq!(src.sample(3, 15), at(3, 14) + 1000);
        // y clamps to the plane before the stripe test: past PlaneEndY is the last row.
        let low = StripeSource {
            stripe: (16, 40),
            ..src
        };
        assert_eq!(low.sample(1, 99), at(1, 19));
        assert_eq!(low.sample(1, -5), at(1, 14) + 1000);
    }

    #[test]
    fn stripes_start_eight_rows_up_and_cover_the_frame() {
        let luma: Vec<_> = lr_stripes(130, 0).collect();
        assert_eq!(luma, [(0, (-8, 55)), (1, (56, 119)), (2, (120, 183))]);
        // A frame ending inside a stripe's first eight rows still needs that stripe.
        assert_eq!(lr_stripes(57, 0).count(), 2);
        assert_eq!(lr_stripes(56, 0).count(), 1);
        assert_eq!(lr_stripes(64, 0).count(), 2);
        assert_eq!(lr_stripes(120, 0).count(), 2);
        assert_eq!(lr_stripes(121, 0).count(), 3);
        let chroma: Vec<_> = lr_stripes(64, 1).collect();
        assert_eq!(chroma, [(0, (-4, 27)), (1, (28, 59))]);
    }

    #[test]
    fn wiener_taps_are_symmetric_with_unit_gain() {
        assert_eq!(wiener_taps([3, -7, 15]), [3, -7, 15, 106, 15, -7, 3]);
        assert_eq!(wiener_taps([0, 1, 2]), [0, 1, 2, 122, 2, 1, 0]);
    }

    /// A flat source restores to itself under any Wiener filter, whose gain is exactly one. (The
    /// self-guided filter's is not: `oneOverN` rounds, so it is held to the oracles instead.)
    #[test]
    fn a_flat_plane_is_a_fixed_point_of_the_wiener_filter() {
        for bit_depth in [8, 10, 12] {
            let level = 1u16 << (bit_depth - 2);
            let (w, h) = (12, 10);
            let flat = vec![level; w * h];
            let src = StripeSource {
                cdef: &flat,
                curr: &flat,
                stride: w,
                end: (w - 1, h - 1),
                stripe: (-8, 55),
            };
            let rect = Rect { x: 0, y: 0, w, h };
            let mut out = vec![0u16; w * h];
            let mut t = Target {
                plane: &mut out,
                stride: w,
                bit_depth,
            };
            wiener_rect(&src, &mut t, rect, [[-5, 8, 46], [10, -23, -17]]);
            assert!(out.iter().all(|&s| s == level), "{bit_depth}-bit Wiener");
        }
    }

    #[test]
    fn box_weights_follow_the_pass() {
        // Pass 0 on an even output row reads the odd A/B rows above and below it (spec rows
        // i - 1 and i + 1); on an odd output row only its own row (spec row i).
        let even: Vec<i64> = (0..3)
            .flat_map(|dy| (0..3).map(move |dx| box_weight(true, dy, dx, dy)))
            .collect();
        assert_eq!(even, [5, 6, 5, 0, 0, 0, 5, 6, 5]);
        let odd: Vec<i64> = (0..3)
            .flat_map(|dy| (0..3).map(move |dx| box_weight(true, 1 + dy, dx, dy)))
            .collect();
        assert_eq!(odd, [0, 0, 0, 5, 6, 5, 0, 0, 0]);
        let second: Vec<i64> = (0..3)
            .flat_map(|dy| (0..3).map(move |dx| box_weight(false, dy, dx, dy)))
            .collect();
        assert_eq!(second, [3, 4, 3, 4, 4, 4, 3, 4, 3]);
    }
}

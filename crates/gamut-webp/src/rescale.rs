//! Scaled decode: a port of libwebp's in-decoder rescaler, so a [`ScaledSize`] decode is
//! byte-identical to libwebp's `use_scaling` decode at the same size (issue #1212).
//!
//! libwebp shrinks (or enlarges) a picture while it decodes it with one fixed-point area-averaging
//! resampler, `WebPRescaler` (`src/utils/rescaler_utils.c` for the state machine,
//! `src/dsp/rescaler.c` for the row kernels). [`Rescaler`] ports both: a source row is *imported*
//! into a horizontally rescaled accumulator row, and a destination row is *exported* once enough
//! source rows have been accumulated. Shrinking box-averages with exact fractional coverage;
//! enlarging interpolates bilinearly. Every operation keeps libwebp's 32-bit fixed point and its
//! unsigned wrap-around, because the oracle is libwebp's bytes, not the ideal resample.
//!
//! The two codestreams feed it differently, as libwebp does:
//!
//! - **VP8** (`src/dec/io_dec.c`, `InitRGBRescaler` / `EmitRescaledRGB`): Y, U and V are rescaled
//!   as three separate planes — the 4:2:0 chroma straight from its own size to the full output size,
//!   with no chroma upsampling first — and each output pixel is converted with the BT.601 inverse.
//!   An `ALPH` plane is rescaled as a fourth plane. The loop filter is skipped for a large
//!   reduction ([`bypasses_loop_filter`]).
//! - **VP8L** (`src/dec/vp8l_dec.c`, `EmitRescaledRowsRGBA`): the ARGB is premultiplied, rescaled
//!   as four interleaved channels, and unpremultiplied ([`mult_argb`]), so a transparent pixel's
//!   invisible colour does not bleed into its visible neighbours.
//!
//! gamut decodes the whole frame and then rescales it, where libwebp rescales row by row as it
//! decodes; a rescaler's output depends only on the rows it is fed, in order, so the bytes are the
//! same and only the transient memory differs (see `STATUS.md`).

use core::num::NonZeroU32;

use gamut_color::{ColorRange, bt601_ycbcr_to_rgb};
use gamut_core::{Dimensions, Error, Result};

/// libwebp's `WEBP_RESCALER_RFIX`: the fixed-point precision of every multiply.
const RFIX: u32 = 32;
/// libwebp's `WEBP_RESCALER_ONE`: 1.0 in that fixed point.
const ONE: u64 = 1 << RFIX;
/// Half of [`ONE`], the round-to-nearest bias of `MULT_FIX`.
const ROUNDER: u64 = ONE >> 1;

/// The largest output side libwebp's `WebPRescalerGetScaledDimensions` accepts (`INT_MAX / 2`).
const MAX_SCALED_SIDE: u64 = (i32::MAX / 2) as u64;

/// The output size of a scaled decode ([`WebpDecoder::with_scaled_size`](crate::WebpDecoder::with_scaled_size)),
/// libwebp's `scaled_width` / `scaled_height`.
///
/// Either side may be left for the decoder to derive from the image's aspect ratio
/// ([`from_width`](Self::from_width), [`from_height`](Self::from_height)), or both fixed
/// ([`exact`](Self::exact)), which may distort the image. The derived side is rounded **up**, as
/// libwebp's `WebPRescalerGetScaledDimensions` does, so it is never zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScaledSize {
    /// The requested width; `0` derives it from the height and the aspect ratio.
    width: u32,
    /// The requested height; `0` derives it from the width and the aspect ratio.
    height: u32,
}

impl ScaledSize {
    /// Decodes to exactly `dims`, whatever the image's aspect ratio.
    #[must_use]
    pub const fn exact(dims: Dimensions) -> Self {
        Self {
            width: dims.width(),
            height: dims.height(),
        }
    }

    /// Decodes to `width` columns and as many rows as keep the image's aspect ratio,
    /// `ceil(source_height × width / source_width)`.
    #[must_use]
    pub const fn from_width(width: NonZeroU32) -> Self {
        Self {
            width: width.get(),
            height: 0,
        }
    }

    /// Decodes to `height` rows and as many columns as keep the image's aspect ratio,
    /// `ceil(source_width × height / source_height)`.
    #[must_use]
    pub const fn from_height(height: NonZeroU32) -> Self {
        Self {
            width: 0,
            height: height.get(),
        }
    }

    /// The requested width, or `None` when it is derived from the height.
    #[must_use]
    pub const fn width(self) -> Option<NonZeroU32> {
        NonZeroU32::new(self.width)
    }

    /// The requested height, or `None` when it is derived from the width.
    #[must_use]
    pub const fn height(self) -> Option<NonZeroU32> {
        NonZeroU32::new(self.height)
    }

    /// The output dimensions this scaled size gives an image of `source` dimensions — a port of
    /// libwebp's `WebPRescalerGetScaledDimensions`.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error if a side
    /// exceeds `i32::MAX / 2`, the largest libwebp's rescaler accepts.
    pub fn resolve(self, source: Dimensions) -> Result<Dimensions> {
        let (src_w, src_h) = (u64::from(source.width()), u64::from(source.height()));
        // At most one side is zero (every constructor fixes one), and the source sides are not, so
        // the derived side is at least one.
        let width = match self.width {
            0 => (src_w * u64::from(self.height)).div_ceil(src_h),
            w => u64::from(w),
        };
        let height = match self.height {
            0 => (src_h * width).div_ceil(src_w),
            h => u64::from(h),
        };
        if width.max(height) > MAX_SCALED_SIDE {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "WebP: scaled size exceeds the rescaler's range",
            ));
        }
        // Both sides are in `1..=MAX_SCALED_SIDE`, which `u32` holds.
        Dimensions::new(width as u32, height as u32)
    }
}

/// Whether libwebp skips the VP8 loop filter for a decode of a `source`-sized frame to `output`:
/// it does when both sides shrink below three quarters (`WebPIoInitFromOptions`), where the
/// filtering would be averaged away. An unscaled decode (`output == source`) never skips it.
pub(crate) fn bypasses_loop_filter(source: Dimensions, output: Dimensions) -> bool {
    output.width() < source.width() * 3 / 4 && output.height() < source.height() * 3 / 4
}

/// `WEBP_RESCALER_FRAC(x, y)`: `x / y` in 32-bit fixed point, truncated to `u32` as libwebp's cast
/// does (so `frac(1, 1)` is `0`, not `ONE`).
fn frac(x: u64, y: u64) -> u32 {
    ((x << RFIX) / y) as u32
}

/// `MULT_FIX(x, y)`: the rounded fixed-point product.
fn mult_fix(x: u64, y: u64) -> u64 {
    (x * y + ROUNDER) >> RFIX
}

/// The export kernels' `(v > 255) ? 255 : v` store. Every value the kernels produce is a weighted
/// mean of 8-bit samples, so the clamp only ever trims a rounding overshoot.
fn clamp_u8(value: u64) -> u8 {
    value.min(255) as u8
}

/// One libwebp `WebPRescaler`: the fixed-point state that turns a stream of source rows into a
/// stream of destination rows, for `channels` interleaved samples per pixel.
struct Rescaler {
    /// Whether the output is wider than the input (bilinear) rather than narrower (box).
    x_expand: bool,
    /// Whether the output is taller than the input.
    y_expand: bool,
    /// Interleaved samples per pixel.
    channels: usize,
    /// Horizontal increments: source and destination widths, less one each when expanding.
    x_add: u32,
    x_sub: u32,
    /// `1 / x_sub`, the shrink import's carry scale.
    fx_scale: u32,
    /// The vertical export scale: `1 / y_sub` when shrinking, `1 / x_add` when expanding.
    fy_scale: u32,
    /// The shrink export's combined `dst_height / (x_add × y_add)`. libwebp stores it as `u32` and
    /// special-cases the one value that does not fit, `ONE` (a single source column and an unchanged
    /// height); held as `u64` here, the ordinary shrink export computes that case exactly, so the
    /// special case collapses into it.
    fxy_scale: u64,
    /// Vertical increments and the accumulator that schedules imports against exports.
    y_add: i64,
    y_sub: i64,
    y_accum: i64,
    /// The accumulated (shrink) or previous (expand) row, `dst_width × channels` samples.
    irow: Vec<u32>,
    /// The most recently imported row.
    frow: Vec<u32>,
}

impl Rescaler {
    /// `WebPRescalerInit` for a `src` → `dst` (width, height) rescale of `channels` samples per
    /// pixel. Every side is at least one.
    fn new(src: (usize, usize), dst: (usize, usize), channels: usize) -> Self {
        // Every side fits `u32`: the source is a WebP frame (14-bit sides) and the destination a
        // resolved `ScaledSize` (at most `i32::MAX / 2`).
        let [src_w, src_h, dst_w, dst_h] = [src.0, src.1, dst.0, dst.1].map(|v| v as u32);
        let x_expand = src_w < dst_w;
        let y_expand = src_h < dst_h;
        let (x_add, x_sub) = if x_expand {
            (dst_w - 1, src_w - 1)
        } else {
            (src_w, dst_w)
        };
        let (y_add, y_sub) = if y_expand {
            (src_h - 1, dst_h - 1)
        } else {
            (src_h, dst_h)
        };
        let (fy_scale, fxy_scale) = if y_expand {
            (frac(1, u64::from(x_add)), 0)
        } else {
            let fxy = u64::from(dst_h) * ONE / (u64::from(x_add) * u64::from(y_add));
            (frac(1, u64::from(y_sub)), fxy)
        };
        let row = dst.0 * channels;
        Self {
            x_expand,
            y_expand,
            channels,
            x_add,
            x_sub,
            // Only the shrink import reads it, where `x_sub` is the destination width.
            fx_scale: if x_expand {
                0
            } else {
                frac(1, u64::from(x_sub))
            },
            fy_scale,
            fxy_scale,
            y_add: i64::from(y_add),
            y_sub: i64::from(y_sub),
            y_accum: i64::from(if y_expand { y_sub } else { y_add }),
            irow: vec![0; row],
            frow: vec![0; row],
        }
    }

    /// `WebPRescalerImportRow` plus `WebPRescalerImport`'s bookkeeping: rescales one source row
    /// horizontally into `frow` and accumulates it.
    fn import_row(&mut self, src: &[u8]) {
        if self.y_expand {
            core::mem::swap(&mut self.irow, &mut self.frow);
        }
        for channel in 0..self.channels {
            if self.x_expand {
                self.import_expand(channel, src);
            } else {
                let samples = src[channel..].iter().step_by(self.channels).copied();
                self.import_shrink(channel, samples);
            }
        }
        if !self.y_expand {
            for (acc, &f) in self.irow.iter_mut().zip(&self.frow) {
                *acc = acc.wrapping_add(f);
            }
        }
        self.y_accum -= self.y_sub;
    }

    /// `WebPRescalerImportRowExpand_C` for one channel of the interleaved row `src`: bilinear
    /// interpolation between the two source samples straddling each output position.
    ///
    /// libwebp walks the source with an accumulator it advances whenever the accumulator goes
    /// negative. Output `i` sits `i × x_sub` steps of `1 / x_add` into the source, so this computes
    /// each output from that position directly, as `left × (x_add − frac) + right × frac` — libwebp's
    /// `right × x_add + (left − right) × accum` with `accum = x_add − frac`, wrap-around included.
    /// Where libwebp's accumulator lands exactly on zero it weights its right sample fully and this
    /// weights the next left sample fully, which is the same sample. The direct form drops the
    /// advance comparison, whose `<` / `<=` mutants were equivalent for that reason.
    fn import_expand(&mut self, channel: usize, src: &[u8]) {
        let (x_add, x_sub, channels) = (self.x_add, self.x_sub, self.channels);
        // A single-column source (`x_sub == 0`) only ever reads its one sample, at full weight.
        let sample = |k: u64| {
            src.get(k as usize * channels + channel)
                .map_or(0, |&s| u32::from(s))
        };
        let outputs = self.frow[channel..].iter_mut().step_by(channels);
        for (i, out) in (0u64..).zip(outputs) {
            let position = i * u64::from(x_sub);
            let (k, frac) = (
                position / u64::from(x_add),
                (position % u64::from(x_add)) as u32,
            );
            *out = sample(k)
                .wrapping_mul(x_add - frac)
                .wrapping_add(sample(k + 1).wrapping_mul(frac));
        }
    }

    /// `WebPRescalerImportRowShrink_C` for one channel: each output sums the source samples it
    /// covers, the boundary samples weighted by their fractional coverage.
    ///
    /// libwebp consumes samples `while (accum > 0) accum -= x_sub;`; this takes the same
    /// `ceil(accum / x_sub)` samples in one step. The loop's `>` / `>=` mutants were equivalent: one
    /// extra sample at `accum == 0` is subtracted back by the carry, and the carried sum rounds back
    /// to that sample for every `x_sub` below 2²³, which a shrink of a 14-bit WebP side always is.
    fn import_shrink(&mut self, channel: usize, mut samples: impl Iterator<Item = u8>) {
        let (x_add, x_sub) = (u64::from(self.x_add), u64::from(self.x_sub));
        let mut sum = 0u32;
        // The part of the last sample read that the next output still owes, `-accum` in libwebp:
        // in `0..x_sub`, so with `x_add >= x_sub` every output reads at least one sample.
        let mut owed = 0u64;
        let outputs = self.frow[channel..].iter_mut().step_by(self.channels);
        for out in outputs {
            let mut base = 0u32;
            let accum = x_add - owed;
            let take = accum.div_ceil(x_sub);
            owed = take * x_sub - accum;
            for sample in samples.by_ref().take(take as usize) {
                base = u32::from(sample);
                sum = sum.wrapping_add(base);
            }
            let carry = base.wrapping_mul(owed as u32);
            *out = sum.wrapping_mul(self.x_sub).wrapping_sub(carry);
            sum = mult_fix(u64::from(carry), u64::from(self.fx_scale)) as u32;
        }
    }

    /// Whether an output row is ready: `WebPRescalerHasPendingOutput`, less its
    /// `WebPRescalerOutputDone` half, which [`rescale_plane`] keeps by exporting each destination
    /// row once.
    fn has_pending_output(&self) -> bool {
        self.y_accum <= 0
    }

    /// `WebPRescalerExportRow`: emits one destination row into `line`.
    fn export_row(&mut self, line: &mut [u8]) {
        if self.y_expand {
            // `WebPRescalerExportRowExpand_C`. libwebp special-cases `y_accum == 0`, where its
            // `u32` weight `A` would be `ONE`; as `u64` the general blend computes `frow` exactly.
            let b = u64::from(frac((-self.y_accum) as u64, self.y_sub as u64));
            let a = ONE - b;
            for ((px, &f), &i) in line.iter_mut().zip(&self.frow).zip(&self.irow) {
                let j = (a * u64::from(f) + b * u64::from(i) + ROUNDER) >> RFIX;
                *px = clamp_u8(mult_fix(j, u64::from(self.fy_scale)));
            }
        } else {
            // `WebPRescalerExportRowShrink_C`. libwebp branches on `yscale == 0`, whose arm is
            // this one with `carry == 0`.
            let yscale = self.fy_scale.wrapping_mul((-self.y_accum) as u32);
            for ((px, acc), &f) in line.iter_mut().zip(&mut self.irow).zip(&self.frow) {
                let carry = ((u64::from(f) * u64::from(yscale)) >> RFIX) as u32;
                *px = clamp_u8(mult_fix(u64::from(acc.wrapping_sub(carry)), self.fxy_scale));
                *acc = carry;
            }
        }
        self.y_accum += self.y_add;
    }
}

/// Rescales a row-major plane of `channels` interleaved 8-bit samples per pixel from `src` to `dst`
/// dimensions, as libwebp's `WebPRescalerImport` / `WebPRescalerExport` loop does: source rows are
/// imported until an output row is pending, then it is exported.
///
/// Walking the destination rows bounds the loop by its output, where libwebp walks the source and
/// stops exporting at `WebPRescalerOutputDone`: the accumulator schedule pends exactly the
/// destination's rows by the last source row, except that a single source row (`y_add == 0`) keeps
/// one pending forever, which libwebp's bound and this one both cut at the destination height.
pub(crate) fn rescale_plane(
    plane: &[u8],
    src: (usize, usize),
    dst: (usize, usize),
    channels: usize,
) -> Vec<u8> {
    let mut rescaler = Rescaler::new(src, dst, channels);
    let mut rows = plane.chunks_exact(src.0 * channels);
    let mut out = vec![0; dst.0 * channels * dst.1];
    for line in out.chunks_exact_mut(dst.0 * channels) {
        while !rescaler.has_pending_output() {
            let Some(row) = rows.next() else { break };
            rescaler.import_row(row);
        }
        rescaler.export_row(line);
    }
    out
}

/// Rescales a decoded VP8 frame's 4:2:0 `[Y, U, V]` planes to `output` and converts them to
/// interleaved RGB, as libwebp's `EmitRescaledRGB` does: each plane is rescaled on its own, the
/// chroma from its ceiling-halved size straight to the output size, then every output pixel goes
/// through the limited-range BT.601 inverse.
pub(crate) fn rescale_yuv420_to_rgb8(
    planes: [&[u8]; 3],
    source: Dimensions,
    output: Dimensions,
) -> Vec<u8> {
    let src = (source.width() as usize, source.height() as usize);
    let chroma = (src.0.div_ceil(2), src.1.div_ceil(2));
    let dst = (output.width() as usize, output.height() as usize);
    let [y, u, v] = planes;
    let (y, u, v) = (
        rescale_plane(y, src, dst, 1),
        rescale_plane(u, chroma, dst, 1),
        rescale_plane(v, chroma, dst, 1),
    );
    y.iter()
        .zip(&u)
        .zip(&v)
        .flat_map(|((&y, &u), &v)| {
            let (r, g, b) = bt601_ycbcr_to_rgb(y, u, v, ColorRange::Limited);
            [r, g, b]
        })
        .collect()
}

/// libwebp's `WebPMultARGBRow_C` on one pixel (with its default `GetScale`, not the tables):
/// premultiplies the colour by alpha, or with `inverse` divides it back out, in 24-bit fixed point.
/// Opaque pixels are unchanged and fully transparent ones become `0`.
///
/// libwebp skips opaque pixels outright; its scale for alpha `255` is exactly one in both
/// directions (`255 × ⌊2²⁴ / 255⌋ = 2²⁴ − 1` rounds every sample back to itself), so the general
/// arm leaves them unchanged and the shortcut is not ported. Transparent pixels must stay a
/// separate arm: the inverse scale divides by alpha.
fn mult_argb(argb: u32, inverse: bool) -> u32 {
    /// `MFIX`: the fixed-point precision.
    const MFIX: u32 = 24;
    let alpha = argb >> 24;
    match alpha {
        0 => 0,
        _ => {
            let scale = if inverse {
                (255 << MFIX) / alpha
            } else {
                alpha * ((1 << MFIX) / 255)
            };
            // `Mult`: libwebp's `uint32_t` arithmetic, wrap-around included.
            let mult =
                |x: u32| (x & 0xff).wrapping_mul(scale).wrapping_add(1 << (MFIX - 1)) >> MFIX;
            // libwebp ORs the four lanes together; each `Mult` is at most 255, so the lanes are
            // disjoint and a sum is the same value without an equivalent `|` / `^` mutant.
            (argb & 0xff00_0000) + mult(argb) + (mult(argb >> 8) << 8) + (mult(argb >> 16) << 16)
        }
    }
}

/// Rescales a decoded VP8L frame's ARGB pixels from `source` to `output`, as libwebp's
/// `EmitRescaledRowsRGBA` does: premultiplied before the rescale, unpremultiplied after it.
pub(crate) fn rescale_argb(argb: &[u32], source: Dimensions, output: Dimensions) -> Vec<u32> {
    let bytes: Vec<u8> = argb
        .iter()
        .flat_map(|&p| mult_argb(p, false).to_le_bytes())
        .collect();
    let src = (source.width() as usize, source.height() as usize);
    let dst = (output.width() as usize, output.height() as usize);
    rescale_plane(&bytes, src, dst, 4)
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&px| mult_argb(u32::from_le_bytes(px), true))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dims(w: u32, h: u32) -> Dimensions {
        Dimensions::new(w, h).unwrap()
    }

    fn nz(v: u32) -> NonZeroU32 {
        NonZeroU32::new(v).unwrap()
    }

    #[test]
    fn resolve_derives_the_missing_side_rounding_up() {
        // libwebp's `WebPRescalerGetScaledDimensions`: `ceil(other × asked / own)`.
        assert_eq!(
            ScaledSize::from_width(nz(2)).resolve(dims(3, 2)).unwrap(),
            dims(2, 2),
            "ceil(2 × 2 / 3) = 2"
        );
        assert_eq!(
            ScaledSize::from_height(nz(2)).resolve(dims(2, 3)).unwrap(),
            dims(2, 2),
            "ceil(2 × 2 / 3) = 2"
        );
        assert_eq!(
            ScaledSize::from_width(nz(16))
                .resolve(dims(64, 48))
                .unwrap(),
            dims(16, 12)
        );
        assert_eq!(
            ScaledSize::exact(dims(5, 7)).resolve(dims(64, 48)).unwrap(),
            dims(5, 7),
            "an exact size ignores the aspect ratio"
        );
    }

    #[test]
    fn resolve_refuses_a_side_past_libwebps_bound() {
        let max = MAX_SCALED_SIDE as u32;
        assert_eq!(
            ScaledSize::exact(dims(max, 1)).resolve(dims(1, 1)).unwrap(),
            dims(max, 1)
        );
        assert!(
            ScaledSize::exact(dims(max + 1, 1))
                .resolve(dims(1, 1))
                .is_err()
        );
        assert!(
            ScaledSize::exact(dims(1, max + 1))
                .resolve(dims(1, 1))
                .is_err()
        );
        assert!(
            ScaledSize::from_width(nz(max)).resolve(dims(1, 2)).is_err(),
            "the derived side counts too"
        );
    }

    #[test]
    fn accessors_report_the_requested_sides() {
        let from_width = ScaledSize::from_width(nz(9));
        assert_eq!(
            (from_width.width(), from_width.height()),
            (Some(nz(9)), None)
        );
        let from_height = ScaledSize::from_height(nz(4));
        assert_eq!(
            (from_height.width(), from_height.height()),
            (None, Some(nz(4)))
        );
        let exact = ScaledSize::exact(dims(3, 5));
        assert_eq!((exact.width(), exact.height()), (Some(nz(3)), Some(nz(5))));
    }

    #[test]
    fn the_loop_filter_is_bypassed_only_below_three_quarters_on_both_sides() {
        let source = dims(100, 100);
        assert!(bypasses_loop_filter(source, dims(74, 74)));
        assert!(
            !bypasses_loop_filter(source, dims(75, 74)),
            "75 is not below 75"
        );
        assert!(
            !bypasses_loop_filter(source, dims(74, 75)),
            "75 is not below 75"
        );
        assert!(!bypasses_loop_filter(source, source));
    }

    #[test]
    fn mult_argb_premultiplies_and_unpremultiplies_in_libwebps_fixed_point() {
        // Forward: `(x × a × ⌊2²⁴/255⌋ + 2²³) >> 24`; inverse: `(x × ⌊255·2²⁴/a⌋ + 2²³) >> 24`.
        assert_eq!(mult_argb(0x80_ff_40_00, false), 0x80_80_20_00);
        assert_eq!(mult_argb(0x80_80_20_00, true), 0x80_ff_40_00);
        assert_eq!(mult_argb(0x01_ff_ff_ff, false), 0x01_01_01_01);
        assert_eq!(
            mult_argb(0xff_12_34_56, false),
            0xff_12_34_56,
            "opaque is unchanged"
        );
        assert_eq!(
            mult_argb(0xff_12_34_56, true),
            0xff_12_34_56,
            "opaque is unchanged"
        );
        assert_eq!(mult_argb(0x00_12_34_56, false), 0, "transparent is cleared");
        assert_eq!(mult_argb(0x00_12_34_56, true), 0, "transparent is cleared");
    }

    #[test]
    fn rescale_plane_box_averages_a_shrink_and_interpolates_an_expansion() {
        // 4 → 2 columns: each output averages two inputs, rounded.
        assert_eq!(
            rescale_plane(&[10, 20, 31, 41], (4, 1), (2, 1), 1),
            [15, 36]
        );
        // 5 → 3 columns: each output covers 5/3 inputs, so a boundary sample is split between
        // two outputs (the carried part libwebp calls `-accum`). On a ramp the box means are
        // exact: (30 × ⅔) / (5/3), (30 × ⅓ + 60 + 90 × ⅓) / (5/3), (90 × ⅔ + 120) / (5/3).
        assert_eq!(
            rescale_plane(&[0, 30, 60, 90, 120], (5, 1), (3, 1), 1),
            [12, 60, 108]
        );
        // 2 → 3 rows: the vertical blend, whose middle row weights both source rows by half.
        assert_eq!(
            rescale_plane(&[0, 0, 200, 200], (2, 2), (2, 3), 1),
            [0, 0, 100, 100, 200, 200]
        );
        // libwebp's quirk, kept for byte identity: a vertical enlargement whose `x_add` is 1
        // exports zeros, because its `fy_scale = WEBP_RESCALER_FRAC(1, x_add)` truncates
        // `2³² / 1` to `0`. `x_add` is 1 for a one-column source kept at one column, and for one
        // widened to two (`x_add = dst_w − 1`); `tests/scaled.rs` checks libwebp agrees on both,
        // and on the one-column chroma plane of a lossy image one or two pixels wide.
        assert_eq!(rescale_plane(&[0, 200], (1, 2), (1, 3), 1), [0, 0, 0]);
        assert_eq!(rescale_plane(&[0, 200], (1, 2), (2, 3), 1), [0; 6]);
        // 1 → 4 rows: a single source row is repeated.
        assert_eq!(
            rescale_plane(&[7, 9], (2, 1), (2, 4), 1),
            [7, 9, 7, 9, 7, 9, 7, 9]
        );
        // 2 → 3 columns: the ends are the inputs, the middle their mean.
        assert_eq!(rescale_plane(&[0, 200], (2, 1), (3, 1), 1), [0, 100, 200]);
        // Two channels are rescaled independently.
        assert_eq!(rescale_plane(&[0, 100, 50, 0], (2, 1), (1, 1), 2), [25, 50]);
        // The same size passes every sample through.
        let plane: Vec<u8> = (0..12).map(|i| i * 21).collect();
        assert_eq!(rescale_plane(&plane, (4, 3), (4, 3), 1), plane);
    }
}

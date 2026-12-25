//! Near-lossless coding for the VP8L path (issues #261 and #1369).
//!
//! Near-lossless is not a bitstream feature: nothing here changes what VP8L can express. It is a
//! **deliberate, bounded change of the image** that makes it cheaper to code losslessly. How it is
//! made depends on what the coder does next.
//!
//! # With the spatial predictor
//!
//! The predictor's **residual** is quantized ([`ResidualQuantizer`]), as in libwebp's
//! `NearLossless` (`predictor_enc.c`): the difference between a pixel and its prediction is rounded
//! to a multiple of a step, and the next pixel is predicted from the rounded one, as the decoder
//! will. Every residual is then on the grid whatever the prediction was. Rounding the source before
//! prediction does not achieve that: a predictor that averages its neighbours falls between grid
//! points, and the residuals do not shrink.
//!
//! The step is `2^bits`, except where the image is smooth: a pixel within 2 of its four neighbours
//! in every channel stays exact, and at 2 bits one within 3 takes a step of 2. libwebp halves the
//! step until it is under the contrast instead, which costs photographs 11% more bytes at 3 bits for
//! no gain in PSNR (`experiments/1369`).
//!
//! # Without it
//!
//! Every colour channel of the source is rounded to the nearest multiple of `2^bits`
//! ([`apply`]), for the plans that run no predictor and for a pushed backend. Uniformly, not
//! selectively: where only some pixels of a region snap to the grid, fewer of them repeat, and
//! repeats are all such a plan can use. Leaving smooth pixels exact raises the PSNR, but at 4 bits the
//! files are larger than uniform rounding's at 3, and further from the source (`experiments/1369`).
//!
//! The trade this makes is the one near-lossless always makes: a strong setting will band a smooth
//! gradient. That is what the strength knob is for. And because a gentle setting can occasionally
//! cost a few bytes rather than save them, the encoder codes the image both ways and keeps the
//! smaller — so turning the knob on can never inflate a file (see
//! [`WebpEncoder`](crate::WebpEncoder)).
//!
//! # What is guaranteed
//!
//! - **Red, green and blue** move by at most half the quantization step — `1`, `2`, `4`, `8`, `16`
//!   for strengths mapping to 1..=5 bits — whichever way the image is coded.
//! - **Alpha is never modified**, so the crate's promise that alpha round-trips bit-exactly still
//!   holds and masks stay usable. libwebp quantizes all four channels.
//!
//! # Relationship to libwebp
//!
//! The strength **scale** is libwebp's (`near_lossless` `0..=100`, `100` = off, mapping to
//! `5 - strength / 20` bits) so a caller migrating from `cwebp` gets what they expect, and so is
//! the error bound. The rules for where to quantize, and how much, are this crate's own; libwebp
//! also leaves the image's border exact, and its smallest images, which is not done here. Output is
//! therefore **not** byte-identical to libwebp's, so the tests assert the bound rather than the
//! bytes.

use gamut_core::Dimensions;

use crate::vp8l::transform::{alpha, blue, green, make_argb, red};

/// How far each pixel of an image may move, and the image rounded that far.
pub(crate) struct Allowance {
    /// The step of each pixel for a [`ResidualQuantizer`]: a power of two, `1` for none.
    pub steps: Vec<u8>,
    /// The image rounded by [`apply`], for a coder that cannot quantize a residual.
    pub rounded: Vec<u32>,
}

impl Allowance {
    /// The allowance of `argb` at the strength whose [`bits`](crate::NearLossless::bits) are given.
    #[must_use]
    pub(crate) fn new(argb: &[u32], dims: Dimensions, bits: u8) -> Self {
        Self {
            steps: steps(argb, dims.width() as usize, bits),
            rounded: apply(argb, bits),
        }
    }
}

/// Quantizes the residuals of the spatial predictor.
#[derive(Clone, Copy)]
pub(crate) struct ResidualQuantizer<'a> {
    /// The step of each pixel ([`Allowance::steps`]).
    pub steps: &'a [u8],
    /// Whether red and blue hold their difference from green.
    pub subtract_green: bool,
}

impl ResidualQuantizer<'_> {
    /// `value` with its colour moved so that it differs from the prediction `pred` by a multiple of
    /// the step of pixel `index`, or of half that step where [`quantize_sample`] says so.
    ///
    /// Red and blue are quantized as the samples the decoder returns, on top of the green it
    /// returns, so green's error does not add to theirs.
    #[must_use]
    pub(crate) fn quantize(self, index: usize, value: u32, pred: u32) -> u32 {
        let step = self.steps[index];
        let coded_green = quantize_sample(green(value), green(pred), step);
        let (source_base, coded_base) = if self.subtract_green {
            (green(value), coded_green)
        } else {
            (0, 0)
        };
        let quantize = |value: u8, pred: u8| {
            let sample = value.wrapping_add(source_base);
            quantize_sample(sample, pred.wrapping_add(coded_base), step).wrapping_sub(coded_base)
        };
        make_argb(
            alpha(value),
            quantize(red(value), red(pred)),
            coded_green,
            quantize(blue(value), blue(pred)),
        )
    }
}

/// The sample nearest `value` that is a multiple of `step` away from `pred`, a tie going towards
/// `pred`; or, where that is outside `0..=255`, the one half a step back inside. Either is at most
/// half a step from `value`. `step` is a power of two under 128.
fn quantize_sample(value: u8, pred: u8, step: u8) -> u8 {
    let above = value.wrapping_sub(pred) % step;
    let nearest = if 2 * above < step || (2 * above == step && value > pred) {
        value.checked_sub(above)
    } else {
        value.checked_add(step - above)
    };
    // Off either end, `value` is so close to it that the midpoint of the two multiples around it is
    // in range.
    nearest.unwrap_or_else(|| value.wrapping_sub(above).wrapping_add(step / 2))
}

/// The step of every pixel of `argb`, `width` pixels to a row: `2^bits`, or less where the pixel is
/// close to the four around it (see the module docs).
fn steps(argb: &[u32], width: usize, bits: u8) -> Vec<u8> {
    let step = |(index, &pixel): (usize, &u32)| {
        let column = index % width;
        let neighbours = [
            (column > 0).then(|| argb[index - 1]),
            (column + 1 < width).then(|| argb[index + 1]),
            (index >= width).then(|| argb[index - width]),
            argb.get(index + width).copied(),
        ];
        let distances = neighbours.into_iter().flatten().map(|n| distance(pixel, n));
        match distances.max() {
            None | Some(0..=2) => 1,
            Some(3) if bits == 2 => 2,
            Some(_) => 1 << bits,
        }
    };
    argb.iter().enumerate().map(step).collect()
}

/// The largest difference between the red, green or blue of `a` and `b`.
fn distance(a: u32, b: u32) -> u8 {
    red(a)
        .abs_diff(red(b))
        .max(green(a).abs_diff(green(b)))
        .max(blue(a).abs_diff(blue(b)))
}

/// Rounds every colour channel of `argb` to the nearest multiple of `2^bits`, leaving alpha exact.
///
/// `bits` is the quantization depth from [`NearLossless::bits`](crate::NearLossless::bits); `0` is
/// the identity.
#[must_use]
pub(crate) fn apply(argb: &[u32], bits: u8) -> Vec<u32> {
    if bits == 0 {
        return argb.to_vec();
    }
    argb.iter().map(|&p| quantize_pixel(p, bits)).collect()
}

/// Rounds each of a pixel's RGB channels to the nearest multiple of `2^depth`, saturating at 255.
/// Alpha is copied through untouched.
fn quantize_pixel(pixel: u32, depth: u8) -> u32 {
    make_argb(
        alpha(pixel),
        quantize_channel(red(pixel), depth),
        quantize_channel(green(pixel), depth),
        quantize_channel(blue(pixel), depth),
    )
}

/// Rounds `value` to the nearest multiple of `2^depth` (halves up), saturating at 255 so the result
/// stays an 8-bit sample. The deviation is therefore at most `2^(depth - 1)`.
fn quantize_channel(value: u8, depth: u8) -> u8 {
    let step = 1u32 << depth;
    let rounded = ((u32::from(value) + step / 2) >> depth) << depth;
    rounded.min(255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_bits_is_the_identity() {
        // `None` near-lossless must cost nothing and change nothing; this is what lets the encoder
        // call `apply` unconditionally.
        let pixels: Vec<u32> = (0..64)
            .map(|i| make_argb(i as u8, 3, i as u8, 200))
            .collect();
        assert_eq!(apply(&pixels, 0), pixels);
    }

    #[test]
    fn rgb_stays_within_the_bound_and_alpha_is_exact() {
        // The two halves of the public contract.
        let pixels: Vec<u32> = (0..32u32 * 32)
            .map(|i| {
                let (x, y) = (i % 32, i / 32);
                make_argb((i % 256) as u8, (x * 8) as u8, (y * 8) as u8, (x + y) as u8)
            })
            .collect();
        for bits in 1..=5u8 {
            let out = apply(&pixels, bits);
            let bound = 1u16 << (bits - 1);
            for (before, after) in pixels.iter().zip(&out) {
                assert_eq!(alpha(*before), alpha(*after), "alpha must never move");
                for (a, b) in [
                    (red(*before), red(*after)),
                    (green(*before), green(*after)),
                    (blue(*before), blue(*after)),
                ] {
                    assert!(
                        u16::from(a.abs_diff(b)) <= bound,
                        "bits {bits}: channel moved {}, bound {bound}",
                        a.abs_diff(b)
                    );
                }
            }
        }
    }

    #[test]
    fn every_channel_lands_on_the_grid() {
        // The property the whole design rests on: a *uniform* grid, so that every prediction
        // residual within a region is a multiple of the step. A selective rule would leave some
        // pixels off-grid, which is what made it lose to not quantizing at all.
        let pixels: Vec<u32> = (0..40u32 * 30)
            .map(|i| {
                let v = ((i * 37) % 256) as u8;
                make_argb(0x80, v, v.wrapping_add(11), v.wrapping_mul(3))
            })
            .collect();
        for bits in 1..=5u8 {
            let step = 1u16 << bits;
            for pixel in apply(&pixels, bits) {
                for channel in [red(pixel), green(pixel), blue(pixel)] {
                    // 255 is the one off-grid value allowed: saturation, so the result stays 8-bit.
                    assert!(
                        u16::from(channel) % step == 0 || channel == 255,
                        "bits {bits}: {channel} is not on the grid"
                    );
                }
            }
        }
    }

    #[test]
    fn quantization_is_a_pure_pointwise_function() {
        // Each pixel is quantized from its own value alone, so the result cannot depend on scan
        // order, neighbours, or image shape — and re-applying is a no-op.
        let pixels: Vec<u32> = (0..24u32 * 18)
            .map(|i| {
                let v = ((i * 61) % 256) as u8;
                make_argb(0xff, v, v.wrapping_add(17), v.wrapping_mul(5))
            })
            .collect();
        let once = apply(&pixels, 4);
        assert_eq!(apply(&once, 4), once, "re-applying must not drift");
        let reversed: Vec<u32> = pixels.iter().rev().copied().collect();
        let via_reverse: Vec<u32> = apply(&reversed, 4).into_iter().rev().collect();
        assert_eq!(once, via_reverse, "the result depends on order");
        assert_ne!(once, pixels, "the fixture must actually be quantized");
    }

    #[test]
    fn channel_quantization_rounds_to_the_nearest_step() {
        // Pins the rounding rule and the saturation, which the error bound is derived from.
        assert_eq!(quantize_channel(0, 3), 0);
        assert_eq!(quantize_channel(3, 3), 0); // 3 rounds down to 0
        assert_eq!(quantize_channel(4, 3), 8); // halves round up
        assert_eq!(quantize_channel(12, 3), 16);
        assert_eq!(quantize_channel(255, 3), 255); // saturates rather than wrapping to 256
        assert_eq!(quantize_channel(255, 5), 255);
        assert_eq!(quantize_channel(200, 1), 200);
        for depth in 1..=5u8 {
            for value in 0..=255u8 {
                let out = quantize_channel(value, depth);
                assert!(
                    u16::from(value.abs_diff(out)) <= 1 << (depth - 1),
                    "depth {depth} moved {value} to {out}"
                );
            }
        }
    }

    #[test]
    fn degenerate_buffers_are_handled() {
        assert!(apply(&[], 3).is_empty());
        assert_eq!(apply(&[make_argb(0xff, 100, 100, 100)], 3).len(), 1);
    }

    #[test]
    fn a_quantized_sample_is_on_the_predictions_grid_and_within_half_a_step() {
        // Every value, prediction and step. Half a step is the published bound; the residual is a
        // multiple of the step, unless both multiples around it are not samples.
        for step in [1u8, 2, 4, 8, 16, 32] {
            for value in 0..=u8::MAX {
                for pred in 0..=u8::MAX {
                    let got = quantize_sample(value, pred, step);
                    let error = value.abs_diff(got);
                    assert!(error <= step / 2, "{value} {pred} {step} -> {got}");
                    let near_an_end = value < step / 2 || value > u8::MAX - step / 2;
                    let grid = if near_an_end { step.div_ceil(2) } else { step };
                    assert_eq!(got.wrapping_sub(pred) % grid, 0, "{value} {pred} {step}");
                }
            }
        }
    }

    #[test]
    fn a_quantized_sample_rounds_ties_towards_its_prediction() {
        assert_eq!(quantize_sample(104, 100, 8), 100);
        assert_eq!(quantize_sample(96, 100, 8), 100);
        assert_eq!(quantize_sample(105, 100, 8), 108);
        // 254 is nearest 240 + 16, which is no sample; 2 is nearest 12 - 16.
        assert_eq!(quantize_sample(254, 240, 16), 248);
        assert_eq!(quantize_sample(2, 12, 16), 4);
    }

    #[test]
    fn the_step_shrinks_where_a_pixel_is_close_to_its_neighbours() {
        let gray = |v| make_argb(0xff, v, v, v);
        // A 3x3 image whose centre differs from one neighbour by `difference`.
        let centre = |neighbour: usize, difference: u8, bits: u8| {
            let mut px = [gray(100); 9];
            px[neighbour] = gray(100 + difference);
            steps(&px, 3, bits)[4]
        };
        for neighbour in [1, 3, 5, 7] {
            let got = |bits| [2, 3, 4].map(|difference| centre(neighbour, difference, bits));
            assert_eq!(got(1), [1, 2, 2], "neighbour {neighbour}");
            assert_eq!(got(2), [1, 2, 4], "neighbour {neighbour}");
            assert_eq!(got(4), [1, 16, 16], "neighbour {neighbour}");
        }
        assert_eq!(centre(0, 100, 4), 1, "a diagonal does not count");
        // The end of a row is no neighbour of the start of the next.
        let row_end = [gray(0), gray(9), gray(0), gray(0), gray(0), gray(0)];
        assert_eq!(steps(&row_end, 2, 1), [2, 2, 1, 2, 1, 1]);
        assert_eq!(steps(&[gray(0), gray(90)], 1, 1), [2, 2]);
        assert_eq!(steps(&[gray(7)], 1, 5), [1]);
        // Any one colour channel counts, and alpha does not.
        let pair = |other| steps(&[make_argb(9, 50, 50, 50), other], 2, 3)[0];
        assert_eq!(pair(make_argb(9, 60, 50, 50)), 8);
        assert_eq!(pair(make_argb(9, 50, 60, 50)), 8);
        assert_eq!(pair(make_argb(9, 50, 50, 60)), 8);
        assert_eq!(pair(make_argb(200, 50, 50, 50)), 1);
    }

    #[test]
    fn a_quantized_residual_keeps_each_decoded_sample_within_half_a_step() {
        // With subtract-green a pixel holds red and blue less green, so green's rounding would add
        // to theirs if they were quantized as they are held.
        let subtract = |p: u32| {
            let g = green(p);
            make_argb(alpha(p), red(p).wrapping_sub(g), g, blue(p).wrapping_sub(g))
        };
        let add = |p: u32| {
            let g = green(p);
            make_argb(alpha(p), red(p).wrapping_add(g), g, blue(p).wrapping_add(g))
        };
        let mut state = 0x1369u32;
        let mut noise = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state ^ (state >> 16)
        };
        for _ in 0..4096 {
            let (value, pred) = (noise(), noise());
            for step in [1u8, 2, 8, 32] {
                let steps = [1, step];
                let quantizer = |subtract_green| ResidualQuantizer {
                    steps: &steps,
                    subtract_green,
                };
                let plain = quantizer(false).quantize(1, value, pred);
                let green_out = add(quantizer(true).quantize(1, subtract(value), pred));
                for got in [plain, green_out] {
                    assert_eq!(alpha(got), alpha(value));
                    assert!(
                        distance(got, value) <= step / 2,
                        "{value:08x} {pred:08x} {step}"
                    );
                }
            }
        }
    }
}

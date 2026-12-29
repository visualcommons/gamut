//! Chroma from luma: how much of X and B each tile takes from Y (ISO/IEC 18181-1, I.2.3).

use crate::quant::Quantizer;
use crate::shape::Shape;

/// The side of a tile, in blocks.
pub const TILE: usize = 8;
/// A tile's number stands for this fraction of Y, on top of the default.
const DENOMINATOR: f32 = 84.0;
/// The default share of Y, in X and in B.
const DEFAULT: [f32; 2] = [0.0, 1.0];

/// What a tile adds to the default share of Y in X and in B, in 1/84, each -128 to 127.
pub type Shares = [i32; 2];

/// The share of Y in X and in B.
pub fn factors(shares: Shares) -> [f32; 2] {
    core::array::from_fn(|c| DEFAULT[c] + shares[c] as f32 / DENOMINATOR)
}

/// The coefficients of a transform, before they are quantised.
#[derive(Debug, Clone)]
pub struct Spectrum {
    pub shape: Shape,
    /// The multiple of the global scale its quantisers have.
    pub hf: u32,
    /// What a bit costs in it, against the usual.
    pub price: f32,
    /// X, Y and B.
    pub coefficients: [Vec<f32>; 3],
}

/// The best shares for the transforms of one tile.
pub fn fit(quantizer: &Quantizer, spectra: &[Spectrum]) -> Shares {
    let lumas: Vec<Vec<f32>> = spectra
        .iter()
        .map(|s| quantizer.luma(s.shape, s.hf, &s.coefficients[1]).1)
        .collect();
    [0, 1].map(|c| {
        // Of each coefficient, Y as the decoder has it and what the default leaves of the chroma, both
        // in steps of the chroma's quantiser. A share of 1/84 takes one of the first from the second.
        let mut pairs: Vec<(f32, f32)> = Vec::new();
        for (spectrum, luma) in spectra.iter().zip(&lumas) {
            let channel = [0, 2][c];
            let chroma = &spectrum.coefficients[channel];
            let steps = quantizer.steps(spectrum.shape, channel);
            for i in spectrum.shape.coded().filter(|&i| luma[i] != 0.0) {
                let steps = steps[i] * spectrum.hf as f32;
                pairs.push((
                    luma[i] * steps / DENOMINATOR,
                    (chroma[i] - DEFAULT[c] * luma[i]) * steps,
                ));
            }
        }
        search(&pairs)
    })
}

/// The best shares for the LF image: `means` has its samples row by row, `columns` to a row. They are
/// fitted to the differences between neighbours, since that is about what is coded.
pub fn fit_lf(quantizer: &Quantizer, means: &[[f32; 3]], columns: usize) -> Shares {
    let beside = means
        .chunks(columns)
        .flat_map(|row| row.iter().zip(&row[1..]));
    let below = means.iter().zip(&means[columns..]);
    let steps: Vec<[f32; 3]> = beside
        .chain(below)
        .map(|(a, b)| [0, 1, 2].map(|c| b[c] - a[c]))
        .collect();
    [0, 1].map(|c| {
        let channel = [0, 2][c];
        let scale = quantizer.lf_steps(channel);
        let pairs: Vec<(f32, f32)> = steps
            .iter()
            .map(|step| {
                (
                    step[1] * scale / DENOMINATOR,
                    (step[channel] - DEFAULT[c] * step[1]) * scale,
                )
            })
            .collect();
        search(&pairs)
    })
}

/// The share that leaves the least sum of squares.
fn least_squares(pairs: &[(f32, f32)]) -> i32 {
    let (mut yy, mut yc) = (0.0f32, 0.0f32);
    for (y, chroma) in pairs {
        yy += y * y;
        yc += y * chroma;
    }
    // Without any Y this is 0 / 0, which as an integer is 0.
    (yc / yy).round().clamp(-128.0, 127.0) as i32
}

/// The share that leaves the least sum of logarithms, an estimate of the bits, found by halving steps
/// from the better of none and [`least_squares`].
fn search(pairs: &[(f32, f32)]) -> i32 {
    let cost = |share: i32| -> f32 {
        // The logarithm of a product, rather than the sum of many logarithms. One product has too few
        // factors, 16, to overflow: each is far below 2^64.
        let left = |(y, chroma): &(f32, f32)| f64::from((chroma - y * share as f32).abs()) + 1.0;
        let sum: f64 = pairs
            .chunks(64)
            .map(|pairs| {
                let mut products = [1.0f64; 4];
                for four in pairs.chunks(4) {
                    for (product, pair) in products.iter_mut().zip(four) {
                        *product *= left(pair);
                    }
                }
                products.iter().map(|product| product.ln()).sum::<f64>()
            })
            .sum();
        sum as f32
    };
    let mut best = (cost(0), 0);
    let mut consider = |share: i32| {
        let cost = cost(share);
        if cost < best.0 {
            best = (cost, share);
        }
        best.1
    };
    let mut middle = consider(least_squares(pairs));
    for step in [16, 8, 4, 2, 1] {
        for share in [middle - step, middle + step] {
            if (-128..=127).contains(&share) {
                middle = consider(share);
            }
        }
    }
    middle
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quant::Balance;

    /// Two transforms whose X and B are Y as the decoder has it times `x` and `b`, but for the lowest
    /// frequencies, which say something else.
    fn spectra(quantizer: &Quantizer, x: f32, b: f32) -> Vec<Spectrum> {
        [Shape::ONE, Shape::new(1, 0)]
            .map(|shape| {
                let steps = quantizer.steps(shape, 1);
                // Whole numbers of steps from -30 to 30.
                let y: Vec<f32> = (0..shape.area())
                    .map(|i| ((i * 7 % 61) as f32 - 30.0) / (steps[i] * 10.0))
                    .collect();
                let decoded = quantizer.luma(shape, 10, &y).1;
                let of = |share: f32| {
                    let mut chroma: Vec<f32> = decoded.iter().map(|y| y * share).collect();
                    chroma[..shape.long()].fill(-5.0);
                    chroma
                };
                Spectrum {
                    shape,
                    hf: 10,
                    price: 1.0,
                    coefficients: [of(x), y, of(b)],
                }
            })
            .to_vec()
    }

    #[test]
    fn a_tile_takes_the_share_that_is_there() {
        let quantizer = Quantizer::new(1.0, &[1.0], Balance::USUAL).0;
        // B's share is on top of 1, and both are in 1/84.
        for (x, b) in [(0, 0), (21, -42), (-7, 100)] {
            let shares = [x, b].map(|share| share as f32 / 84.0);
            let spectra = spectra(&quantizer, shares[0], 1.0 + shares[1]);
            assert_eq!(fit(&quantizer, &spectra), [x, b]);
            assert_eq!(factors([x, b]), [shares[0], 1.0 + shares[1]]);
        }
    }

    /// Levels do not count, only what changes from one sample to the next, either way.
    #[test]
    fn the_lf_image_takes_the_share_its_differences_have() {
        let quantizer = Quantizer::new(1.0, &[1.0], Balance::USUAL).0;
        for (x, b) in [(0, 0), (6, -42), (-3, 50)] {
            let of = |y: f32| {
                [
                    0.02 + y * x as f32 / 84.0,
                    y,
                    0.3 + y * (1.0 + b as f32 / 84.0),
                ]
            };
            let ys = |f: &dyn Fn(usize) -> f32| (0..32).map(f).map(of).collect::<Vec<_>>();
            // One changes along the rows only, and one down the columns only.
            let along = ys(&|i| (i % 8 * 5 % 8) as f32 * 0.1);
            let down = ys(&|i| (i / 8 * 3 % 4) as f32 * 0.2);
            for means in [along, down] {
                assert_eq!(fit_lf(&quantizer, &means, 8), [x, b]);
            }
        }
    }

    #[test]
    fn a_share_stays_within_what_the_format_has() {
        assert_eq!(search(&[(1.0, 500.0)]), 127);
        assert_eq!(search(&[(1.0, -500.0)]), -128);
        assert_eq!(search(&[]), 0);
    }

    /// Many coefficients of about a step agree on one share, and a few large ones on another. By the sum
    /// of differences the few would win, and by logarithms, in whole steps, the many do.
    #[test]
    fn coefficients_are_weighed_in_steps() {
        let quantizer = Quantizer::new(1.0, &[1.0], Balance::USUAL).0;
        let steps = quantizer
            .steps(Shape::ONE, 1)
            .iter()
            .map(|steps| steps * 10.0);
        let y: Vec<f32> = steps
            .enumerate()
            .map(|(i, steps)| if i >= 59 { 80.0 } else { 1.0 } / steps)
            .collect();
        let taken = quantizer.luma(Shape::ONE, 10, &y).1;
        // A step of Y is about 6 of X, so the share is 1.5 steps there, and 120 for the large ones.
        let x = taken.iter().enumerate();
        let x = x
            .map(|(i, y)| if i >= 59 { 0.0 } else { y * 20.0 / 84.0 })
            .collect();
        let spectrum = Spectrum {
            shape: Shape::ONE,
            hf: 10,
            price: 1.0,
            coefficients: [x, y, taken],
        };
        assert_eq!(fit(&quantizer, &[spectrum]), [20, 0]);
    }

    /// One large outlier moves the least squares, and not the least estimated bits.
    #[test]
    fn the_search_leaves_an_outlier_alone() {
        let mut pairs = vec![(1.0, 10.0); 20];
        pairs.push((4.0, 400.0));
        // (20 × 10 + 4 × 400) / (20 + 16).
        assert_eq!(least_squares(&pairs), 50);
        assert_eq!(search(&pairs), 10);
    }
}

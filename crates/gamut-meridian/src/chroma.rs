//! Chroma from luma: how much of X and B each tile takes from Y (ISO/IEC 18181-1, I.2.3).

use crate::quant::Quantizer;
use crate::shape::Shape;
use crate::tuning::Chroma;
use crate::xyb::BLOCK;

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
    /// X, Y and B.
    pub coefficients: [Vec<f32>; 3],
}

/// The best shares for the transforms of one tile.
pub fn fit(quantizer: &Quantizer, spectra: &[Spectrum], how: Chroma) -> Shares {
    if how == Chroma::Default {
        return [0; 2];
    }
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
            let shape = spectrum.shape;
            let long = shape.long();
            let steps = quantizer.steps(shape, channel);
            let values = luma.iter().zip(&spectrum.coefficients[channel]).zip(steps);
            pairs.extend(
                values
                    .enumerate()
                    // The lowest frequencies are not coded here.
                    .filter(|(i, _)| {
                        i / (long * BLOCK) >= shape.short() || i % (long * BLOCK) >= long
                    })
                    .filter(|(_, ((y, _), _))| **y != 0.0)
                    .map(|(_, ((y, chroma), steps))| {
                        let steps = steps * spectrum.hf as f32;
                        (y * steps / DENOMINATOR, (chroma - DEFAULT[c] * y) * steps)
                    }),
            );
        }
        if how == Chroma::LeastSquares {
            least_squares(&pairs)
        } else {
            search(&pairs)
        }
    })
}

/// The share that leaves the least sum of squares.
fn least_squares(pairs: &[(f32, f32)]) -> i32 {
    let (mut yy, mut yc) = (0.0f32, 0.0f32);
    for (y, chroma) in pairs {
        yy += y * y;
        yc += y * chroma;
    }
    if yy > 0.0 {
        (yc / yy).round().clamp(-128.0, 127.0) as i32
    } else {
        0
    }
}

/// The share that leaves the least sum of logarithms, an estimate of the bits, found by halving steps
/// from the better of none and [`least_squares`].
fn search(pairs: &[(f32, f32)]) -> i32 {
    let cost = |share: i32| -> f32 {
        pairs
            .iter()
            .map(|(y, chroma)| (chroma - y * share as f32).abs().ln_1p())
            .sum()
    };
    let start = [0, least_squares(pairs)].map(|share| (cost(share), share));
    let mut best = if start[1].0 < start[0].0 {
        start[1]
    } else {
        start[0]
    };
    for step in [16, 8, 4, 2, 1] {
        for share in [best.1 - step, best.1 + step] {
            if (-128..=127).contains(&share) {
                let cost = cost(share);
                if cost < best.0 {
                    best = (cost, share);
                }
            }
        }
    }
    best.1
}

//! Which transforms cover the image.
//!
//! Each square of 32 × 32 pixels is divided the cheapest way, by an estimate of the bits and of the
//! error of every transform that fits. Every division into rectangles of one shape is tried, at 32
//! pixels and again in each quarter.

use crate::chroma::{Shares, Spectrum, factors};
use crate::quant::{Quantizer, decoded};
use crate::shape::{SIZES, Shape};
use crate::tuning::Tuning;

/// The side of the largest transform, in blocks.
pub const SQUARE: usize = 4;

/// The estimated bits of a coefficient of one step, its sign and the zeros before it included, and of
/// each doubling.
const BITS_FOR_ONE: f32 = 3.5;
const BITS_FOR_DOUBLE: f32 = 1.5;
/// The estimated bits of a transform with no coefficients: its kind and three counts.
const BITS_FOR_TRANSFORM: f32 = 6.0;

/// A transform in its place, relative to the square.
#[derive(Debug, Clone)]
pub struct Placed {
    pub x: usize,
    pub y: usize,
    pub spectrum: Spectrum,
}

/// Judges transforms.
pub struct Judge<'a> {
    quantizer: &'a Quantizer,
    /// How visible an error of 1 is in each coefficient, for X, Y and B of each size, in steps of the
    /// 8 × 8 transform at the same frequency.
    visible: [[Vec<f32>; 3]; SIZES],
    /// The longest side allowed, in blocks.
    longest: usize,
    bit_price: f32,
    only: Option<(usize, usize)>,
}

impl<'a> Judge<'a> {
    pub fn new(quantizer: &'a Quantizer, tuning: &Tuning) -> Self {
        let mut visible: [[Vec<f32>; 3]; SIZES] = Default::default();
        for shape in Shape::ALL {
            visible[shape.size()] = [0, 1, 2].map(|c| quantizer.like_the_smallest(shape, c));
        }
        Self {
            quantizer,
            visible,
            longest: tuning.longest,
            bit_price: tuning.bit_price,
            only: tuning.only,
        }
    }

    /// The cost of a transform, in squared steps of error over its area.
    fn cost(&self, spectrum: &Spectrum, shares: Shares) -> f32 {
        let Spectrum {
            shape,
            hf,
            coefficients,
        } = spectrum;
        let (luma, luma_decoded) = self.quantizer.luma(*shape, *hf, &coefficients[1]);
        let shares = factors(shares);
        let long = shape.long();
        let side = long * crate::xyb::BLOCK;
        let (mut error, mut bits) = (0.0f32, 0.0f32);
        for (c, values) in coefficients.iter().enumerate() {
            let share = [shares[0], 0.0, shares[1]][c];
            let steps = self.quantizer.steps(*shape, c);
            let visible = &self.visible[shape.size()][c];
            for (line, start) in (0..shape.area()).step_by(side).enumerate() {
                // The lowest frequencies are in the LF image whatever the shape.
                let first = if line < shape.short() { long } else { 0 };
                for i in start + first..start + side {
                    let steps = steps[i] * *hf as f32;
                    let rest = values[i] - share * luma_decoded[i];
                    let quantized = if c == 1 {
                        luma[i] as f32
                    } else {
                        (rest * steps).round()
                    };
                    let missed = (rest - decoded(quantized) / steps) * visible[i] * *hf as f32;
                    error += missed * missed;
                    if quantized != 0.0 {
                        bits += BITS_FOR_ONE + BITS_FOR_DOUBLE * quantized.abs().log2();
                    }
                }
            }
        }
        shape.blocks() as f32 * error + self.bit_price * (bits + BITS_FOR_TRANSFORM)
    }

    /// The cheapest division of a `width` by `height` part of the image, of at most
    /// [`SQUARE`] blocks a side, with its first block at `x` and `y` of the square. `transform` gives
    /// the spectrum of a shape at a place.
    pub fn divide(
        &self,
        (x, y): (usize, usize),
        (width, height): (usize, usize),
        side: usize,
        shares: Shares,
        transform: &impl Fn(Shape, usize, usize) -> Spectrum,
    ) -> (f32, Vec<Placed>) {
        // One shape all over.
        let tiled = |shape: Shape| {
            let mut cost = 0.0;
            let mut placed = Vec::new();
            for y in (y..y + side).step_by(shape.rows()) {
                for x in (x..x + side).step_by(shape.columns()) {
                    if x >= width || y >= height {
                        continue;
                    }
                    let spectrum = transform(shape, x, y);
                    cost += self.cost(&spectrum, shares);
                    placed.push(Placed { x, y, spectrum });
                }
            }
            (cost, placed)
        };
        let mut best = if side == 1 {
            return tiled(Shape::ONE);
        } else {
            let half = side / 2;
            let mut all = (0.0, Vec::new());
            for (x, y) in [(x, y), (x + half, y), (x, y + half), (x + half, y + half)] {
                if x < width && y < height {
                    let (cost, placed) =
                        self.divide((x, y), (width, height), half, shares, transform);
                    all.0 += cost;
                    all.1.extend(placed);
                }
            }
            all
        };
        // A part cut by the image's edge can only be divided further.
        if side <= self.longest && x + side <= width && y + side <= height {
            for shape in Shape::ALL.into_iter().filter(|shape| shape.long() == side) {
                let tiled = tiled(shape);
                let forced = self.only == Some((shape.columns(), shape.rows()));
                if forced || self.only.is_none() && tiled.0 < best.0 {
                    best = tiled;
                }
            }
        }
        best
    }
}

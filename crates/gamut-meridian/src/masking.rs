//! How finely each block has to be quantised, by what the eye can see there.
//!
//! [`libjxl`] is the model of libjxl v0.13.0, `lib/jxl/enc_adaptive_quantization.cc`, without its
//! parts for distances above 2. It describes how visible an error is under Butteraugli.

use crate::tuning::Masking;
use crate::xyb::{BLOCK, Xyb};

/// The side of the cells that local contrast is first averaged over, in pixels.
const CELL: usize = 4;

/// The multiple of the base quantiser for each block, row by row.
pub fn field(image: &Xyb, distance: f32, model: Masking) -> Vec<f32> {
    match model {
        Masking::Flat => vec![1.0; image.columns * image.rows],
        Masking::Libjxl => libjxl(image, distance),
        Masking::Contrast(power) => contrast(image, power),
    }
}

/// How fast Butteraugli's response to light grows, over how fast XYB's cube root does, at an XYB
/// level of `v`.
fn sensitivity(v: f32) -> f32 {
    const EPSILON: f32 = 1e-2;
    const MUL: f32 = 226.772_16;
    const RETURN: f32 = 18.658_094 / 73.377_13 * core::f32::consts::LN_2;
    let v = v.max(0.0);
    let growth = RETURN * 3.0 * MUL * v * v + EPSILON;
    let level =
        core::f32::consts::LN_2 * MUL * v * v * v + 7.782_599 * core::f32::consts::LN_2 + EPSILON;
    growth / level
}

/// For each cell, row by row, the mean of `of` the level of each pixel's Y and its difference from
/// the mean of its four neighbours.
fn cells(image: &Xyb, of: impl Fn(f32, f32) -> f32) -> Vec<f32> {
    let stride = image.columns * BLOCK;
    let height = image.rows * BLOCK;
    let y_plane = &image.planes[1];
    let across = stride / CELL;
    let mut sums = vec![0.0; across * height / CELL];
    for y in 0..height {
        let row = |y: usize| &y_plane[y * stride..][..stride];
        let (above, here, below) = (
            row(y.saturating_sub(1)),
            row(y),
            row((y + 1).min(height - 1)),
        );
        let out = &mut sums[y / CELL * across..][..across];
        for x in 0..stride {
            let sides = here[x.saturating_sub(1)] + here[(x + 1).min(stride - 1)];
            let difference = here[x] - 0.25 * (above[x] + below[x] + sides);
            out[x / CELL] += of(here[x], difference);
        }
    }
    for sum in &mut sums {
        *sum /= (CELL * CELL) as f32;
    }
    sums
}

/// For each block, the sum over its four cells of the weighted least four of the nine cells around
/// each: a block next to a smooth area counts as smooth.
fn erode(cells: &[f32], columns: usize, rows: usize, weights: [f32; 4]) -> Vec<f32> {
    let (across, down) = (columns * 2, rows * 2);
    let mut out = vec![0.0; columns * rows];
    for y in 0..down {
        for x in 0..across {
            let ys = y.saturating_sub(1)..=(y + 1).min(down - 1);
            let xs = [x.saturating_sub(1), x, (x + 1).min(across - 1)];
            // A cell beyond the edge counts as the one at it.
            let mut near = [f32::INFINITY; 9];
            let lines = [*ys.start(), y, *ys.end()];
            for (i, value) in near.iter_mut().enumerate() {
                *value = cells[lines[i / 3] * across + xs[i % 3]];
            }
            near.sort_unstable_by(f32::total_cmp);
            let sum: f32 = near.iter().zip(weights).map(|(v, w)| v * w).sum();
            out[y / 2 * columns + x / 2] += sum;
        }
    }
    out
}

/// libjxl's model.
fn libjxl(image: &Xyb, distance: f32) -> Vec<f32> {
    // Half way between a square root and none: a squared contrast to about its own size.
    let masked = |level: f32, difference: f32| {
        let contrast = sensitivity(level + 0.019).recip() * difference;
        0.25 * ((contrast * contrast).min(0.2) * (211.665_68f32 * 1e8).sqrt() + 27.505_837).sqrt()
    };
    let cells = cells(image, masked);
    // At distance 2 the least four count about alike, and below it the least counts more.
    let near = (2.0 - distance) / 2.0;
    let weights = [
        0.125,
        0.1 * (1.0 - near),
        0.09 * (1.0 - near),
        0.06 * (1.0 - near),
    ];
    let sum: f32 = weights.iter().sum();
    // libjxl's cells are a fourth of the sum of 16 pixels, and these are the mean.
    let weights = weights.map(|w| w * 4.0 * 0.299_597_06 / sum);
    let eroded = erode(&cells, image.columns, image.rows, weights);
    eroded
        .into_iter()
        .enumerate()
        .map(|(i, contrast)| {
            let [x, y, b] = [0, 1, 2].map(|c| image.block(c, i % image.columns, i / image.columns));
            let base = visibility(contrast) + brightness(&x, &y);
            let exponent = (base + texture(&y)).min(base + blue(&x, &y, &b));
            exponent.exp()
        })
        .collect()
}

/// How visible an error is by the contrast around it, as an exponent.
fn visibility(contrast: f32) -> f32 {
    let v = (contrast * 0.800_617_63).max(1e-3);
    -0.7647
        + 9.470_874 / (v * v + 0.25 * 3.717_963_6)
        + 17.350_366 / (v + 302.595_9)
        + 6.794_325 / (v * v + 3.717_963_6)
}

/// The correction for the difference between Butteraugli's response and XYB's.
fn brightness(x: &[[f32; BLOCK]; BLOCK], y: &[[f32; BLOCK]; BLOCK]) -> f32 {
    const BIAS: f32 = 0.16;
    let pairs = x.as_flattened().iter().zip(y.as_flattened());
    let sum: f32 = pairs
        .map(|(x, y)| sensitivity(y + BIAS - x) + sensitivity(y + BIAS + x))
        .sum();
    0.100_561_336 * (sum * 0.5 / 64.0).log2()
}

/// Less for a block full of small differences between neighbours, none counted above a limit.
fn texture(y: &[[f32; BLOCK]; BLOCK]) -> f32 {
    const LIMIT: f32 = 0.0206;
    let difference = |a: &f32, b: &f32| (a - b).abs().min(LIMIT);
    let across: f32 = y
        .iter()
        .flat_map(|row| row.iter().zip(&row[1..]).map(|(a, b)| difference(a, b)))
        .sum();
    let down: f32 = y
        .iter()
        .zip(&y[1..])
        .flat_map(|(a, b)| a.iter().zip(b).map(|(a, b)| difference(a, b)))
        .sum();
    0.42 - 0.38 * (across + down)
}

/// More for a block that is partly blue.
fn blue(x: &[[f32; BLOCK]; BLOCK], y: &[[f32; BLOCK]; BLOCK], b: &[[f32; BLOCK]; BLOCK]) -> f32 {
    const LIMIT: f32 = 0.010_474_085;
    let sum: f32 = x
        .as_flattened()
        .iter()
        .zip(y.as_flattened())
        .zip(b.as_flattened())
        .map(|((x, y), b)| (b - (y + 0.003_199_477 + x.abs())).clamp(0.0, LIMIT))
        .sum();
    // All blue is most likely sky.
    let partly = sum.min(64.0 * LIMIT - sum);
    0.905_908_05 * partly.min(15.463_398 * LIMIT)
}

/// The simple model: coarser by the block's contrast to a power, where contrast is taken from the
/// smoothest surroundings as in [`libjxl`].
fn contrast(image: &Xyb, power: f32) -> Vec<f32> {
    // The contrast that leaves the quantiser as it is.
    const MEDIUM: f32 = 0.004;
    let cells = cells(image, |_, difference| difference.abs());
    erode(&cells, image.columns, image.rows, [0.0625; 4])
        .into_iter()
        .map(|contrast| ((contrast + MEDIUM / 8.0) / MEDIUM).powf(-power))
        .collect()
}

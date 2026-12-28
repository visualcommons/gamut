//! The transforms (ISO/IEC 18181-1, I.2).

use core::f64::consts::{PI, SQRT_2};

use crate::shape::Shape;
use crate::xyb::BLOCK;

/// The transform of one length, a power of two times 8.
#[derive(Debug, Clone)]
struct Line {
    /// The weight of each input for each frequency, input by input.
    by_input: Vec<f32>,
    /// The same, frequency by frequency.
    by_frequency: Vec<f32>,
    /// The weight of each of the lowest frequencies, one to a block, for the mean of each block as a
    /// decoder's LF image has it, block by block.
    means: Vec<f32>,
}

impl Line {
    /// The DCT-II of `blocks` times 8 points, scaled so that the first output is the mean.
    fn new(blocks: usize) -> Self {
        let n = blocks * BLOCK;
        let scale = |frequency: usize| if frequency == 0 { 1.0 } else { SQRT_2 };
        let wave = |frequency: usize, i: usize, n: usize| {
            scale(frequency) * ((2 * i + 1) as f64 * frequency as f64 * PI / (2 * n) as f64).cos()
        };
        let weight = |frequency: usize, i: usize| (wave(frequency, i, n) / n as f64) as f32;
        // What averaging over blocks of 8 leaves of a frequency.
        let shrink = |frequency: usize| -> f64 {
            [2.0, 1.0, 0.5]
                .iter()
                .map(|part| (frequency as f64 * PI / (n as f64 * part)).cos())
                .product()
        };
        let mean = |block: usize, frequency: usize| {
            (wave(frequency, block, blocks) * shrink(frequency)) as f32
        };
        let table = |len: usize, at: &dyn Fn(usize, usize) -> f32| {
            (0..len * len).map(|i| at(i / len, i % len)).collect()
        };
        Self {
            by_input: table(n, &|i, frequency| weight(frequency, i)),
            by_frequency: table(n, &weight),
            means: table(blocks, &mean),
        }
    }
}

/// `sum[i] += factor * line[i]`, which compiles to vector code.
fn add(sum: &mut [f32], line: &[f32], factor: f32) {
    for (sum, v) in sum.iter_mut().zip(line) {
        *sum += factor * v;
    }
}

/// The transforms of every shape.
#[derive(Debug, Clone)]
pub struct Dct {
    /// Of 1, 2 and 4 blocks.
    lines: [Line; 3],
}

impl Dct {
    pub fn new() -> Self {
        Self {
            lines: [1, 2, 4].map(Line::new),
        }
    }

    fn line(&self, blocks: usize) -> &Line {
        &self.lines[blocks.ilog2() as usize]
    }

    /// Transforms the pixels of `plane`, of rows of `stride`, from `start` on. The coefficients are in
    /// the format's layout: lines of the frequencies along the longer side, or the height if equal.
    pub fn forward(&self, shape: Shape, plane: &[f32], start: usize, stride: usize) -> Vec<f32> {
        let (width, height) = (shape.columns() * BLOCK, shape.rows() * BLOCK);
        let across = &self.line(shape.columns()).by_input;
        let down = &self.line(shape.rows()).by_frequency;
        let mut rows = vec![0.0; shape.area()];
        for (y, row) in rows.chunks_exact_mut(width).enumerate() {
            let pixels = &plane[start + y * stride..][..width];
            for (v, weights) in pixels.iter().zip(across.chunks_exact(width)) {
                add(row, weights, *v);
            }
        }
        let mut out = vec![0.0; shape.area()];
        for (line, weights) in out.chunks_exact_mut(width).zip(down.chunks_exact(height)) {
            for (row, weight) in rows.chunks_exact(width).zip(weights) {
                add(line, row, *weight);
            }
        }
        if shape.lies() {
            out
        } else {
            (0..shape.area())
                .map(|i| out[i % height * width + i / height])
                .collect()
        }
    }

    /// The samples of the LF image that make a decoder find the lowest of `coefficients`, one for each
    /// block, row by row.
    pub fn means(&self, shape: Shape, coefficients: &[f32]) -> Vec<f32> {
        let (columns, rows) = (shape.columns(), shape.rows());
        let across = &self.line(columns).means;
        let down = &self.line(rows).means;
        let side = shape.long() * BLOCK;
        (0..shape.blocks())
            .map(|i| {
                let (y, x) = (i / columns, i % columns);
                let mut sum = 0.0;
                for v in 0..rows {
                    for u in 0..columns {
                        let place = if shape.lies() {
                            v * side + u
                        } else {
                            u * side + v
                        };
                        let weight = down[y * rows + v] * across[x * columns + u];
                        sum += weight * coefficients[place];
                    }
                }
                sum
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_added_in_part() {
        let mut sum = [1.0, 2.0];
        add(&mut sum, &[10.0, -20.0], 0.5);
        assert_eq!(sum, [6.0, -8.0]);
    }

    /// A wave of one frequency each way over a block of `shape`, with a border of other pixels.
    fn wave(shape: Shape, u: usize, v: usize) -> Vec<f32> {
        let (width, height) = (shape.columns() * BLOCK, shape.rows() * BLOCK);
        let at = |i: usize, frequency: usize, n: usize| {
            ((2 * i + 1) as f64 * frequency as f64 * PI / (2 * n) as f64).cos()
        };
        (0..(width + 1) * (height + 1))
            .map(|i| match (i % (width + 1), i / (width + 1)) {
                (x, y) if x > 0 && y > 0 => (at(x - 1, u, width) * at(y - 1, v, height)) as f32,
                _ => 9.0,
            })
            .collect()
    }

    #[test]
    fn a_wave_is_one_coefficient_in_its_place() {
        let dct = Dct::new();
        for shape in Shape::ALL {
            let stride = shape.columns() * BLOCK + 1;
            for (u, v, size) in [(0, 0, 1.0), (3, 0, 0.5f32.sqrt()), (2, 5, 0.5)] {
                let out = dct.forward(shape, &wave(shape, u, v), stride + 1, stride);
                let side = shape.long() * BLOCK;
                let expected = if shape.lies() {
                    v * side + u
                } else {
                    u * side + v
                };
                for (place, value) in out.iter().enumerate() {
                    let wanted = if place == expected { size } else { 0.0 };
                    assert!(
                        (value - wanted).abs() < 1e-5,
                        "{shape:?} {u} {v} {place}: {value}"
                    );
                }
            }
        }
    }

    /// A slope's block means are its LF samples. Only the lowest frequencies are kept, so nearly.
    #[test]
    fn the_means_are_those_of_the_blocks() {
        let dct = Dct::new();
        for shape in Shape::ALL {
            let width = shape.columns() * BLOCK;
            let plane: Vec<f32> = (0..shape.area())
                .map(|i| 0.01 * (i % width) as f32 + 0.003 * (i / width) as f32)
                .collect();
            let means = dct.means(shape, &dct.forward(shape, &plane, 0, width));
            for (i, mean) in means.iter().enumerate() {
                let (x, y) = ((i % shape.columns()) as f32, (i / shape.columns()) as f32);
                let wanted = 0.01 * (8.0 * x + 3.5) + 0.003 * (8.0 * y + 3.5);
                assert!(
                    (mean - wanted).abs() < 0.003,
                    "{shape:?} {i}: {mean} {wanted}"
                );
            }
        }
    }
}

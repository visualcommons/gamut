//! The transforms (ISO/IEC 18181-1, I.2).

use core::f64::consts::{PI, SQRT_2};

use crate::shape::{Shape, Split};
use crate::xyb::BLOCK;

/// The transform of one length, a power of two from 4.
#[derive(Debug, Clone)]
struct Line {
    /// The weight of each input for each frequency, input by input.
    by_input: Vec<f32>,
    /// The same, frequency by frequency.
    by_frequency: Vec<f32>,
    /// The weight of each of the lowest frequencies, one to a block, for the mean of each block as a
    /// decoder's LF image has it, block by block. Half a block has none.
    means: Vec<f32>,
}

impl Line {
    /// The DCT-II of `n` points, scaled so that the first output is the mean.
    fn new(n: usize) -> Self {
        let blocks = n / BLOCK;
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

/// The mean of four values of a square, row by row, and how much its top is above its bottom, its left
/// above its right, and one diagonal above the other.
fn differences([a, b, c, d]: [f32; 4]) -> [f32; 4] {
    [
        (a + b + c + d) / 4.0,
        (a + b - c - d) / 4.0,
        (a - b + c - d) / 4.0,
        (a - b - c + d) / 4.0,
    ]
}

/// The transform by averages and differences: those of the pixels, and then of the averages.
fn pairs(plane: &[f32], start: usize, stride: usize) -> Vec<f32> {
    let mut out: Vec<f32> = (0..BLOCK)
        .flat_map(|y| &plane[start + y * stride..][..BLOCK])
        .copied()
        .collect();
    for half in [4, 2, 1] {
        let before = out.clone();
        for i in 0..half * half {
            let (y, x) = (i / half, i % half);
            let at = |dy: usize, dx: usize| before[(2 * y + dy) * BLOCK + 2 * x + dx];
            let [mean, down, across, both] = differences([at(0, 0), at(0, 1), at(1, 0), at(1, 1)]);
            out[y * BLOCK + x] = mean;
            out[y * BLOCK + half + x] = down;
            out[(half + y) * BLOCK + x] = across;
            out[(half + y) * BLOCK + half + x] = both;
        }
    }
    out
}

/// The transforms of every shape.
#[derive(Debug, Clone)]
pub struct Dct {
    /// Of 4, 8, 16, 32 and 64 points.
    lines: [Line; 5],
}

impl Dct {
    pub fn new() -> Self {
        Self {
            lines: [4, 8, 16, 32, 64].map(Line::new),
        }
    }

    fn line(&self, points: usize) -> &Line {
        &self.lines[points.ilog2() as usize - 2]
    }

    /// Transforms the pixels of `plane`, of rows of `stride`, from `start` on. The coefficients are in
    /// the format's layout: lines of the frequencies along the longer side, or the height if equal.
    pub fn forward(&self, shape: Shape, plane: &[f32], start: usize, stride: usize) -> Vec<f32> {
        let (width, height) = (shape.columns() * BLOCK, shape.rows() * BLOCK);
        match shape.division() {
            Split::Whole => self.rectangle((width, height), plane, start, stride),
            Split::Pairs => pairs(plane, start, stride),
            split => self.divided(split, plane, start, stride),
        }
    }

    /// The transforms of the parts of a block, their coefficients interleaved, with the means of the parts
    /// replaced by the mean of all and the differences.
    fn divided(&self, split: Split, plane: &[f32], start: usize, stride: usize) -> Vec<f32> {
        // How wide and high the parts are, and how many there are in a line of coefficients.
        let (width, height, in_line) = match split {
            Split::Above => (BLOCK, BLOCK / 2, 1),
            Split::Beside => (BLOCK / 2, BLOCK, 1),
            _ => (BLOCK / 2, BLOCK / 2, 2),
        };
        let mut out = vec![0.0; BLOCK * BLOCK];
        for y in 0..BLOCK / height {
            for x in 0..BLOCK / width {
                let part = self.rectangle(
                    (width, height),
                    plane,
                    start + y * height * stride + x * width,
                    stride,
                );
                // Of two parts, the second takes the odd lines. Of four, those below do.
                let (line, at) = if in_line == 2 { (y, x) } else { (y + x, 0) };
                for (i, v) in part.into_iter().enumerate() {
                    let side = BLOCK / in_line;
                    out[(i / side * 2 + line) * BLOCK + i % side * in_line + at] = v;
                }
            }
        }
        if in_line == 2 {
            let means = [out[0], out[1], out[BLOCK], out[BLOCK + 1]];
            [out[0], out[1], out[BLOCK], out[BLOCK + 1]] = differences(means);
        } else {
            let (first, second) = (out[0], out[BLOCK]);
            out[0] = (first + second) / 2.0;
            out[BLOCK] = (first - second) / 2.0;
        }
        out
    }

    /// The DCT of `width` by `height` pixels.
    fn rectangle(
        &self,
        (width, height): (usize, usize),
        plane: &[f32],
        start: usize,
        stride: usize,
    ) -> Vec<f32> {
        let across = &self.line(width).by_input;
        let down = &self.line(height).by_frequency;
        let mut rows = vec![0.0; width * height];
        for (y, row) in rows.chunks_exact_mut(width).enumerate() {
            let pixels = &plane[start + y * stride..][..width];
            for (v, weights) in pixels.iter().zip(across.chunks_exact(width)) {
                add(row, weights, *v);
            }
        }
        let mut out = vec![0.0; width * height];
        for (line, weights) in out.chunks_exact_mut(width).zip(down.chunks_exact(height)) {
            for (row, weight) in rows.chunks_exact(width).zip(weights) {
                add(line, row, *weight);
            }
        }
        if width > height {
            out
        } else {
            (0..width * height)
                .map(|i| out[i % height * width + i / height])
                .collect()
        }
    }

    /// The samples of the LF image that make a decoder find the lowest of `coefficients`, one for each
    /// block, row by row.
    pub fn means(&self, shape: Shape, coefficients: &[f32]) -> Vec<f32> {
        let (columns, rows) = (shape.columns(), shape.rows());
        let across = &self.line(columns * BLOCK).means;
        let down = &self.line(rows * BLOCK).means;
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
        let whole = |shape: &Shape| shape.division() == Split::Whole;
        for shape in Shape::ALL.into_iter().filter(whole) {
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

    /// The coefficients of a block with 64 in the second pixel of the first row, and nothing else.
    #[test]
    fn averages_and_differences_are_taken_three_times() {
        let mut block = [0.0; 64];
        block[1] = 64.0;
        let out = Dct::new().forward(Shape::split(Split::Pairs), &block, 0, BLOCK);
        let mut expected = [0.0; 64];
        // It is above, on the right and off the diagonal among its first neighbours, and then the first.
        for (places, values) in [
            ([4, 32, 36], [16.0, -16.0, -16.0]),
            ([2, 16, 18], [4.0; 3]),
            ([1, 8, 9], [1.0; 3]),
        ] {
            for (place, value) in places.into_iter().zip(values) {
                expected[place] = value;
            }
        }
        expected[0] = 1.0;
        assert_eq!(out, expected);
    }

    /// Each part has a mean of its own, and a wave of one frequency each way.
    #[test]
    fn the_parts_of_a_block_are_interleaved() {
        let dct = Dct::new();
        for (split, (width, height), means, places) in [
            // 1, 3, 5 and 11: the mean is 5, and the top is 3 below it, the left 2, and the diagonal 1 above.
            (
                Split::Quarters,
                (4, 4),
                [5.0, -3.0, -2.0, 1.0],
                [0, 1, 8, 9],
            ),
            // The parts count 1 and 5, or 1 and 3.
            (Split::Above, (8, 4), [3.0, -2.0, 0.0, 0.0], [0, 8, 1, 9]),
            (Split::Beside, (4, 8), [2.0, -1.0, 0.0, 0.0], [0, 8, 1, 9]),
        ] {
            let at = |i: usize, n: usize, frequency: usize| {
                ((2 * i + 1) as f32 * frequency as f32 * core::f32::consts::PI / (2 * n) as f32)
                    .cos()
            };
            // Only the last part has the wave: 1 across and 2 down.
            let block: Vec<f32> = (0..64)
                .map(|i| {
                    let (x, y) = (i % 8, i / 8);
                    let part = (x / width, y / height);
                    let mean = [[1.0, 3.0], [5.0, 11.0]][part.1][part.0];
                    let last = (x + width, y + height) == (x % width + 8, y % height + 8);
                    let wave = at(x % width, width, 1) * at(y % height, height, 2);
                    mean + if last { wave } else { 0.0 }
                })
                .collect();
            let mut expected = [0.0; 64];
            for (place, mean) in places.into_iter().zip(means) {
                expected[place] = mean;
            }
            // Its amplitude is a half. The lines are of the frequencies down, but those of the wide parts.
            let place = match split {
                Split::Quarters => (2 + 1) * 8 + 4 + 1,
                Split::Above => (4 + 1) * 8 + 1,
                _ => (2 + 1) * 8 + 2,
            };
            expected[place] = 0.5;
            let out = dct.forward(Shape::split(split), &block, 0, BLOCK);
            for (i, (value, wanted)) in out.iter().zip(expected).enumerate() {
                assert!(
                    (value - wanted).abs() < 1e-5,
                    "{split:?} {i}: {value} {wanted}"
                );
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

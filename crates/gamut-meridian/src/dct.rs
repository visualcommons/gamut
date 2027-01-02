//! The transforms (ISO/IEC 18181-1, I.2).

use core::f64::consts::{PI, SQRT_2};

use crate::shape::{Shape, Split};
use crate::xyb::BLOCK;

/// What one length of transform needs, a power of two times 8.
#[derive(Debug, Clone)]
struct Line {
    /// The weight of each of the lowest frequencies, one to a block, for the mean of each block as a
    /// decoder's LF image has it, block by block.
    means: Vec<f32>,
}

/// The value at point `i` of `n` of the wave of a frequency. All but the mean are √2 times as high, so that
/// each has the same power.
fn wave(frequency: usize, i: usize, n: usize) -> f64 {
    let height = if frequency == 0 { 1.0 } else { SQRT_2 };
    height * ((2 * i + 1) as f64 * frequency as f64 * PI / (2 * n) as f64).cos()
}

impl Line {
    fn new(blocks: usize) -> Self {
        let n = blocks * BLOCK;
        // What averaging over blocks of 8 leaves of a frequency.
        let shrink = |frequency: usize| -> f64 {
            [2.0, 1.0, 0.5]
                .iter()
                .map(|part| (frequency as f64 * PI / (n as f64 * part)).cos())
                .product()
        };
        Self {
            means: (0..blocks * blocks)
                .map(|i| {
                    let (block, frequency) = (i / blocks, i % blocks);
                    (wave(frequency, block, blocks) * shrink(frequency)) as f32
                })
                .collect(),
        }
    }
}

/// The transforms of every shape.
#[derive(Debug, Clone)]
pub struct Dct {
    /// Of 1, 2, 4 and 8 blocks.
    lines: [Line; 4],
    /// For 2, 4, 8, 16, 32 and 64 points, the weights of the differences between the points and their mirror
    /// images for each odd frequency, frequency by frequency.
    odd: [Vec<f32>; 6],
}

/// `rows` turned over: columns of `W` become rows of `H`.
fn turned<const W: usize, const H: usize>(rows: &[[f32; W]; H]) -> [[f32; H]; W] {
    let mut out = [[0.0; H]; W];
    for (y, row) in rows.iter().enumerate() {
        for (x, v) in row.iter().enumerate() {
            out[x][y] = *v;
        }
    }
    out
}

/// The coefficients of both halves of a block line by line in turn, with the means replaced by the mean of
/// both and half of what the first has more.
fn halves(first: &[f32], second: &[f32]) -> Vec<f32> {
    let lines = first.chunks(BLOCK).zip(second.chunks(BLOCK));
    let mut out: Vec<f32> = lines.flat_map(|(a, b)| [a, b].concat()).collect();
    let (a, b) = (out[0], out[BLOCK]);
    out[0] = (a + b) / 2.0;
    out[BLOCK] = (a - b) / 2.0;
    out
}

impl Dct {
    pub fn new() -> Self {
        let odd = |half: usize| {
            let n = 2 * half;
            (0..half * half)
                .map(|i| (wave(2 * (i / half) + 1, i % half, n) / n as f64) as f32)
                .collect()
        };
        Self {
            lines: [1, 2, 4, 8].map(Line::new),
            odd: [1, 2, 4, 8, 16, 32].map(odd),
        }
    }

    fn line(&self, blocks: usize) -> &Line {
        &self.lines[blocks.ilog2() as usize]
    }

    /// The DCT-II of each column, scaled so that the first output is the mean.
    ///
    /// Even waves are the same from both ends and odd ones are opposite, so the sums of the points and
    /// their mirror images hold the even frequencies, which are all those of half the length, and the
    /// differences the odd ones.
    fn columns<const W: usize, const H: usize>(&self, mut rows: [[f32; W]; H]) -> [[f32; W]; H] {
        let mut out = [[0.0; W]; H];
        let mut differences = [[0.0; W]; H];
        let mut n = H;
        let mut step = 1;
        while n > 1 {
            let half = n / 2;
            for i in 0..half {
                for x in 0..W {
                    let (a, b) = (rows[i][x], rows[n - 1 - i][x]);
                    rows[i][x] = (a + b) / 2.0;
                    differences[i][x] = a - b;
                }
            }
            let weights = &self.odd[half.ilog2() as usize];
            for (k, weights) in weights.chunks_exact(half).enumerate() {
                let sum = &mut out[(2 * k + 1) * step];
                for (weight, row) in weights.iter().zip(&differences) {
                    for (sum, v) in sum.iter_mut().zip(row) {
                        *sum += weight * v;
                    }
                }
            }
            n = half;
            step *= 2;
        }
        out[0] = rows[0];
        out
    }

    /// Transforms the pixels of `plane`, of rows of `stride`, from `start` on. The coefficients are in
    /// the format's layout: lines of the frequencies along the longer side, or the height if equal.
    pub fn forward(&self, shape: Shape, plane: &[f32], start: usize, stride: usize) -> Vec<f32> {
        let pixels = &plane[start..];
        match shape.division() {
            Split::Whole => {}
            Split::Above => {
                return halves(
                    &self.rectangle::<8, 4>(pixels, stride),
                    &self.rectangle::<8, 4>(&pixels[4 * stride..], stride),
                );
            }
            Split::Beside => {
                return halves(
                    &self.rectangle::<4, 8>(pixels, stride),
                    &self.rectangle::<4, 8>(&pixels[4..], stride),
                );
            }
        }
        match (shape.columns(), shape.rows()) {
            (1, 1) => self.rectangle::<8, 8>(pixels, stride),
            (1, 2) => self.rectangle::<8, 16>(pixels, stride),
            (2, 1) => self.rectangle::<16, 8>(pixels, stride),
            (2, 2) => self.rectangle::<16, 16>(pixels, stride),
            (1, _) => self.rectangle::<8, 32>(pixels, stride),
            (_, 1) => self.rectangle::<32, 8>(pixels, stride),
            (2, _) => self.rectangle::<16, 32>(pixels, stride),
            (_, 2) => self.rectangle::<32, 16>(pixels, stride),
            (4, 4) => self.rectangle::<32, 32>(pixels, stride),
            (4, _) => self.rectangle::<32, 64>(pixels, stride),
            (_, 4) => self.rectangle::<64, 32>(pixels, stride),
            _ => self.rectangle::<64, 64>(pixels, stride),
        }
    }

    fn rectangle<const W: usize, const H: usize>(&self, pixels: &[f32], stride: usize) -> Vec<f32> {
        let mut rows = [[0.0; W]; H];
        for (row, pixels) in rows.iter_mut().zip(pixels.chunks(stride)) {
            row.copy_from_slice(&pixels[..W]);
        }
        if W > H {
            let across = self.columns(turned(&rows));
            self.columns(turned(&across)).as_flattened().to_vec()
        } else {
            let down = self.columns(rows);
            self.columns(turned(&down)).as_flattened().to_vec()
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

    /// The halves of a block have means of 1 and 5, and the second a wave too: 1 across and 2 down.
    #[test]
    fn the_halves_of_a_block_take_turns() {
        let dct = Dct::new();
        // Along the lines go the frequencies of the longer side, and the second half has the odd lines.
        for (split, (width, height), place) in [
            (Split::Above, (8, 4), (2 * 2 + 1) * 8 + 1),
            (Split::Beside, (4, 8), (2 + 1) * 8 + 2),
        ] {
            let at = |i: usize, n: usize, frequency: usize| {
                ((2 * (i % n) + 1) as f64 * frequency as f64 * PI / (2 * n) as f64).cos() as f32
            };
            let block: Vec<f32> = (0..64)
                .map(|i| match (i % 8, i / 8) {
                    (x, y) if x < width && y < height => 1.0,
                    (x, y) => 5.0 + at(x, width, 1) * at(y, height, 2),
                })
                .collect();
            let mut expected = [0.0; 64];
            expected[0] = 3.0;
            expected[8] = -2.0;
            expected[place] = 0.5;
            let out = dct.forward(Shape::split(split), &block, 0, BLOCK);
            for (i, (value, wanted)) in out.iter().zip(expected).enumerate() {
                assert!((value - wanted).abs() < 1e-5, "{split:?} {i}: {value}");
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

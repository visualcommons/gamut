//! The 8 × 8 transform (ISO/IEC 18181-1, I.2).

use core::f64::consts::{PI, SQRT_2};

use crate::xyb::BLOCK;

/// The coefficients of a block. The index is the horizontal frequency times 8 plus the vertical one,
/// which is how the format lays out a square transform.
pub type Coefficients = [f32; BLOCK * BLOCK];

/// The DCT-II of 8 points, scaled so that the first output is the mean.
#[derive(Debug, Clone)]
pub struct Dct {
    /// The weight of each input, for each output.
    basis: [[f32; BLOCK]; BLOCK],
}

impl Dct {
    pub fn new() -> Self {
        let n = BLOCK as f64;
        let basis = |frequency: usize, i: usize| {
            let scale = if frequency == 0 { 1.0 } else { SQRT_2 };
            let angle = (2 * i + 1) as f64 * frequency as f64 * PI / (2.0 * n);
            (scale * angle.cos() / n) as f32
        };
        Self {
            basis: core::array::from_fn(|k| core::array::from_fn(|i| basis(k, i))),
        }
    }

    /// Transforms the lines of `block`: row `k` of the result is output `k` of every line.
    fn lines(&self, block: &[[f32; BLOCK]; BLOCK]) -> [[f32; BLOCK]; BLOCK] {
        self.basis
            .map(|weights| block.map(|line| line.iter().zip(weights).map(|(v, w)| v * w).sum()))
    }

    pub fn forward(&self, pixels: &[[f32; BLOCK]; BLOCK]) -> Coefficients {
        // One row per horizontal frequency, holding what is left of each line. Those rows are the
        // lines of the second pass, whose output is transposed again.
        let vertical = self.lines(&self.lines(pixels));
        core::array::from_fn(|i| vertical[i % BLOCK][i / BLOCK])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_coefficient_is_the_mean() {
        let pixels = core::array::from_fn(|y| core::array::from_fn(|x| (y * 8 + x) as f32));
        assert!((Dct::new().forward(&pixels)[0] - 31.5).abs() < 1e-4);
        let flat = Dct::new().forward(&[[0.25; 8]; 8]);
        assert!((flat[0] - 0.25).abs() < 1e-7);
        assert!(flat[1..].iter().all(|c| c.abs() < 1e-7));
    }

    /// A wave along the lines at frequency 3 is the coefficient in row 3, and its amplitude there is
    /// 1 over the square root of 2.
    #[test]
    fn a_horizontal_wave_is_in_the_row_of_its_frequency() {
        let wave = |i: usize| ((2 * i + 1) as f32 * 3.0 * PI as f32 / 16.0).cos();
        let horizontal = core::array::from_fn(|_| core::array::from_fn(wave));
        let vertical = core::array::from_fn(|y| [wave(y); 8]);
        for (pixels, at) in [(horizontal, 3 * 8), (vertical, 3)] {
            let coefficients = Dct::new().forward(&pixels);
            for (i, c) in coefficients.iter().enumerate() {
                let expected = if i == at { 0.5f32.sqrt() } else { 0.0 };
                assert!((c - expected).abs() < 1e-6, "{i} {c}");
            }
        }
    }
}

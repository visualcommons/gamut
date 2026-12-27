//! Quantisation with the format's default tables (ISO/IEC 18181-1, I.2.4 and L.4).
//!
//! The tables and the numbers a decoder uses are from libjxl v0.13.0: `lib/jxl/quant_weights.cc` and
//! `lib/jxl/quantizer.h`.

use core::f64::consts::SQRT_2;

use gamut_bitstream::jxl::BitWriter;

use crate::dct::Coefficients;
use crate::xyb::BLOCK;

/// The first band and the fall from each band to the next, for X, Y and B, of the 8 × 8 table. A band
/// is the one before it divided by one more than the fall; the format writes a fall as a negative
/// number.
const BANDS: [[f64; 6]; 3] = [
    [3150.0, 0.0, 0.4, 0.4, 0.4, 2.0],
    [560.0, 0.0, 0.3, 0.3, 0.3, 0.3],
    [512.0, 2.0, 1.0, 0.0, 1.0, 2.0],
];
/// Steps per unit of the LF image, for X, Y and B.
const LF_WEIGHTS: [f32; 3] = [4096.0, 512.0, 256.0];
/// What a decoder takes a coefficient of 1 for, and what it takes off a larger one times its size.
const Y_ONE: f32 = 0.929_945_5;
const BIAS_NUMERATOR: f32 = 0.145;

/// The factor on X's table is 1.25 to the power of this less 2, and on B's likewise.
pub const X_SCALE: u32 = 3;
pub const B_SCALE: u32 = 2;

/// The denominator of the global scale.
const SCALE_ONE: f32 = 65536.0;
/// The classes of the global scale.
const GLOBAL_SCALE: [(u32, u32); 4] = [(11, 1), (11, 2049), (12, 4097), (16, 8193)];

/// The multiple of the global scale that the middle one of the blocks gets, as in libjxl.
const MEDIAN: f32 = 5.0;

/// How finely each part is quantised at a distance. The HF number is libjxl's own starting point, and
/// the LF one its formula (`lib/jxl/enc_adaptive_quantization.cc`), so that a distance means about the
/// same here.
const HF_AT_ONE: f32 = 0.765;
const LF_AT_ONE: f32 = 1.095_924;
const LF_KNEE: f32 = 0.3;
const LF_POWER: f32 = 0.83;

/// The quantisers of one image.
#[derive(Debug, Clone)]
pub struct Quantizer {
    /// What every step is a multiple of, in 1/65536.
    global_scale: u32,
    /// The LF image's multiple of it.
    lf: u32,
    /// Steps per unit of each coefficient, for X, Y and B, at this scale and a multiple of 1.
    weights: [Coefficients; 3],
}

/// The steps per unit of the 8 × 8 table: geometric between bands at equal distances from the lowest
/// frequency.
fn weights([first, falls @ ..]: [f64; 6]) -> Coefficients {
    let mut bands = [first; 6];
    for (i, fall) in falls.into_iter().enumerate() {
        bands[i + 1] = bands[i] / (1.0 + fall);
    }
    core::array::from_fn(|i| {
        let (y, x) = ((i / BLOCK) as f64, (i % BLOCK) as f64);
        // The last band is at the highest frequency, a hair beyond so that there is one above.
        let position = 5.0 * x.hypot(y) / (7.0 * (SQRT_2 + 1e-6));
        let band = position as usize;
        let next = bands[band + 1] / bands[band];
        (bands[band] * next.powf(position - band as f64)) as f32
    })
}

impl Quantizer {
    /// The quantisers for a Butteraugli distance, and each block's multiple of the global scale, where
    /// `field` has how much finer than the usual each is to be.
    pub fn new(distance: f32, field: &[f32]) -> (Self, Vec<u32>) {
        let mut sorted = field.to_vec();
        let (_, median, _) = sorted.select_nth_unstable_by(field.len() / 2, f32::total_cmp);
        let hf_scale = HF_AT_ONE / distance;
        let global_scale = (SCALE_ONE * hf_scale * *median / MEDIAN).round();
        let multiples = field
            .iter()
            .map(|f| {
                (f * hf_scale * SCALE_ONE / global_scale)
                    .round()
                    .clamp(1.0, 256.0) as u32
            })
            .collect();
        let knee = LF_KNEE * (distance / LF_KNEE).powf(LF_POWER);
        let lf_scale = LF_AT_ONE / knee.min(distance).max(distance / 2.0);
        let lf = (lf_scale * SCALE_ONE / global_scale).round();
        let scale = global_scale / SCALE_ONE;
        let factors = [
            1.25f32.powi(X_SCALE as i32 - 2),
            1.0,
            1.25f32.powi(B_SCALE as i32 - 2),
        ];
        let mut tables = BANDS.map(weights);
        for (table, factor) in tables.iter_mut().zip(factors) {
            for weight in table {
                *weight *= scale * factor;
            }
        }
        let quantizer = Self {
            global_scale: global_scale as u32,
            lf: lf as u32,
            weights: tables,
        };
        (quantizer, multiples)
    }

    /// Writes the global scale and the LF multiplier.
    pub fn write(&self, w: &mut BitWriter) {
        w.put_u32(self.global_scale, GLOBAL_SCALE);
        // The class of 16 bits, which holds every multiplier, rather than the shorter ones.
        w.put(3, 2);
        w.put(self.lf - 1, 16);
    }

    /// Steps per unit of the LF image of channel `c`.
    fn lf_steps(&self, c: usize) -> f32 {
        LF_WEIGHTS[c] * self.global_scale as f32 / SCALE_ONE * self.lf as f32
    }

    /// Quantises the X, Y and B coefficients of a block, the first of each being the LF image's.
    ///
    /// `hf` is the block's multiple of the global scale. X and B are coded as what is left of them
    /// after their `shares` of Y, as the decoder will have Y; the LF image's are always 0 and 1.
    pub fn block(
        &self,
        block: &[Coefficients; 3],
        hf: u32,
        shares: [f32; 2],
    ) -> [[i32; BLOCK * BLOCK]; 3] {
        let y: [i32; BLOCK * BLOCK] =
            core::array::from_fn(|i| self.quantize(1, i, hf, block[1][i]));
        let rest = |c: usize, share: f32, lf: f32| {
            core::array::from_fn(|i| {
                let share = if i == 0 { lf } else { share };
                let luma = share * self.decoded_y(i, y[i], hf);
                self.quantize(c, i, hf, block[c][i] - luma)
            })
        };
        [rest(0, shares[0], 0.0), y, rest(2, shares[1], 1.0)]
    }

    /// The number of steps nearest to `value`.
    pub fn quantize(&self, c: usize, i: usize, hf: u32, value: f32) -> i32 {
        (value * self.steps(c, i, hf)).round() as i32
    }

    /// Steps per unit of coefficient `i` of channel `c` in a block of multiple `hf`.
    pub fn steps(&self, c: usize, i: usize, hf: u32) -> f32 {
        if i == 0 {
            self.lf_steps(c)
        } else {
            self.weights[c][i] * hf as f32
        }
    }

    /// What a decoder takes `steps` steps of Y's coefficient `i` for.
    pub fn decoded_y(&self, i: usize, steps: i32, hf: u32) -> f32 {
        let value = match (i, steps) {
            (0, _) | (_, 0) => steps as f32,
            (_, 1 | -1) => steps as f32 * Y_ONE,
            _ => steps as f32 - BIAS_NUMERATOR / steps as f32,
        };
        value / self.steps(1, i, hf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The corners by hand: the first band at the lowest frequency, and the last at the highest,
    /// where Y's four factors of 1/1.3 meet.
    #[test]
    fn the_table_runs_from_the_first_band_to_the_last() {
        let y = weights(BANDS[1]);
        assert_eq!(y[0], 560.0);
        let last = 560.0 / 1.3f32.powi(4);
        assert!((y[63] - last).abs() < 0.01, "{}", y[63]);
        // Symmetric, and flat up to the second band at 7 √2 / 5, which is 1.98.
        assert_eq!(y[1], y[8]);
        assert_eq!(y[1], 560.0);
        // Frequency (2, 0) lies 2 / 1.98 bands out: a hundredth of the way into the second fall.
        let position = 10.0 / (7.0 * SQRT_2);
        let expected = 560.0 * (1.0f64 / 1.3).powf(position - 1.0);
        assert!(
            (f64::from(y[2]) - expected).abs() < 0.01,
            "{} {expected}",
            y[2]
        );
    }

    #[test]
    fn a_smaller_distance_takes_smaller_steps() {
        let [near, one, far] = [0.5, 1.0, 2.0].map(|distance| Quantizer::new(distance, &[1.0]).0);
        for c in 0..3 {
            for i in 0..64 {
                assert!(near.steps(c, i, 5) > one.steps(c, i, 5));
                assert!(one.steps(c, i, 5) > far.steps(c, i, 5));
            }
        }
        // 0.765 of the table's 560 steps, to within the rounding of the global scale.
        assert!(
            (one.steps(1, 1, 5) - 428.4).abs() < 0.05,
            "{}",
            one.steps(1, 1, 5)
        );
        // LF at 1: 1.0959 over 0.3 (1/0.3)^0.83, times 512.
        let expected = 512.0 * 1.095_924 / (0.3 * (1.0f32 / 0.3).powf(0.83));
        assert!((one.steps(1, 0, 5) - expected).abs() < expected * 0.03);
    }

    /// B is what is left after the decoder's Y, bias included.
    #[test]
    fn b_is_coded_against_the_decoded_y() {
        let q = Quantizer::new(1.0, &[1.0]).0;
        let mut block = [[0.0; 64]; 3];
        for (i, steps) in [(0, 3.0), (1, 1.0), (2, -1.0), (3, 4.0)] {
            block[1][i] = steps / q.steps(1, i, 5);
        }
        let decoded = [
            (0, 3.0),
            (1, 0.929_945_5),
            (2, -0.929_945_5),
            (3, 4.0 - 0.145 / 4.0),
        ];
        for (i, value) in decoded {
            let steps = block[1][i] * q.steps(1, i, 5);
            let decoded = q.decoded_y(i, steps.round() as i32, 5) * q.steps(1, i, 5);
            assert!((decoded - value).abs() < 1e-5, "{i}: {decoded} {value}");
            block[2][i] = value / q.steps(1, i, 5) + 7.0 / q.steps(2, i, 5);
        }
        let [x, y, b] = q.block(&block, 5, [0.0, 1.0]);
        assert_eq!(x, [0; 64]);
        assert_eq!(y[..5], [3, 1, -1, 4, 0]);
        assert_eq!(b[..5], [7, 7, 7, 7, 0]);
    }
}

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
    /// Every block's multiple of it.
    pub hf: u32,
    /// Steps per unit of each coefficient, for X, Y and B, at this scale.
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
    /// The quantisers for a Butteraugli distance: the same for every block.
    pub fn new(distance: f32) -> Self {
        let hf = 5;
        let hf_scale = HF_AT_ONE / distance;
        let global_scale = (SCALE_ONE * hf_scale / hf as f32).round();
        let knee = LF_KNEE * (distance / LF_KNEE).powf(LF_POWER);
        let lf_scale = LF_AT_ONE / knee.min(distance).max(distance / 2.0);
        let lf = (lf_scale * SCALE_ONE / global_scale).round();
        let scale = global_scale / SCALE_ONE * hf as f32;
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
        Self {
            global_scale: global_scale as u32,
            lf: lf as u32,
            hf,
            weights: tables,
        }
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
    /// B is coded as what is left of it after Y, as the decoder will have Y: the default chroma from
    /// luma. X is coded as it is.
    pub fn block(&self, [x, y, b]: &[Coefficients; 3]) -> [[i32; BLOCK * BLOCK]; 3] {
        let quantized = |c: usize, i: usize, value: f32| (value * self.steps(c, i)).round() as i32;
        let y_steps: [i32; BLOCK * BLOCK] = core::array::from_fn(|i| quantized(1, i, y[i]));
        [
            core::array::from_fn(|i| quantized(0, i, x[i])),
            y_steps,
            core::array::from_fn(|i| quantized(2, i, b[i] - self.decoded_y(i, y_steps[i]))),
        ]
    }

    /// Steps per unit of coefficient `i` of channel `c`.
    fn steps(&self, c: usize, i: usize) -> f32 {
        if i == 0 {
            self.lf_steps(c)
        } else {
            self.weights[c][i]
        }
    }

    /// What a decoder takes `steps` steps of Y's coefficient `i` for.
    fn decoded_y(&self, i: usize, steps: i32) -> f32 {
        let value = match (i, steps) {
            (0, _) | (_, 0) => steps as f32,
            (_, 1 | -1) => steps as f32 * Y_ONE,
            _ => steps as f32 - BIAS_NUMERATOR / steps as f32,
        };
        value / self.steps(1, i)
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
        let [near, one, far] = [0.5, 1.0, 2.0].map(Quantizer::new);
        for c in 0..3 {
            for i in 0..64 {
                assert!(near.steps(c, i) > one.steps(c, i));
                assert!(one.steps(c, i) > far.steps(c, i));
            }
        }
        // 0.765 of the table's 560 steps, to within the rounding of the global scale.
        assert!(
            (one.steps(1, 1) - 428.4).abs() < 0.05,
            "{}",
            one.steps(1, 1)
        );
        // LF at 1: 1.0959 over 0.3 (1/0.3)^0.83, times 512.
        let expected = 512.0 * 1.095_924 / (0.3 * (1.0f32 / 0.3).powf(0.83));
        assert!((one.steps(1, 0) - expected).abs() < expected * 0.03);
    }

    /// B is what is left after the decoder's Y, bias included.
    #[test]
    fn b_is_coded_against_the_decoded_y() {
        let q = Quantizer::new(1.0);
        let mut block = [[0.0; 64]; 3];
        for (i, steps) in [(0, 3.0), (1, 1.0), (2, -1.0), (3, 4.0)] {
            block[1][i] = steps / q.steps(1, i);
        }
        let decoded = [
            (0, 3.0),
            (1, 0.929_945_5),
            (2, -0.929_945_5),
            (3, 4.0 - 0.145 / 4.0),
        ];
        for (i, value) in decoded {
            let steps = block[1][i] * q.steps(1, i);
            let decoded = q.decoded_y(i, steps.round() as i32) * q.steps(1, i);
            assert!((decoded - value).abs() < 1e-5, "{i}: {decoded} {value}");
            block[2][i] = value / q.steps(1, i) + 7.0 / q.steps(2, i);
        }
        let [x, y, b] = q.block(&block);
        assert_eq!(x, [0; 64]);
        assert_eq!(y[..5], [3, 1, -1, 4, 0]);
        assert_eq!(b[..5], [7, 7, 7, 7, 0]);
    }
}

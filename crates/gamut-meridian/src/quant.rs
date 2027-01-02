//! Quantisation, with the format's default tables or others (ISO/IEC 18181-1, I.2.4 and L.4).
//!
//! The tables and the numbers a decoder uses are from libjxl v0.13.0: `lib/jxl/quant_weights.cc` and
//! `lib/jxl/quantizer.h`.

use core::f32::consts::LN_2;
use core::f64::consts::SQRT_2;

use gamut_bitstream::jxl::BitWriter;

use crate::shape::{SIZES, Shape, Split};
use crate::xyb::BLOCK;

/// The first band and the fall from each band to the next, for X, Y and B, of the table of each size. A
/// band is the one before it divided by one more than the fall; the format writes a fall as a negative
/// number.
const BANDS: [[&[f64]; 3]; SIZES] = [
    // 8 × 8.
    [
        &[3150.0, 0.0, 0.4, 0.4, 0.4, 2.0],
        &[560.0, 0.0, 0.3, 0.3, 0.3, 0.3],
        &[512.0, 2.0, 1.0, 0.0, 1.0, 2.0],
    ],
    // 16 × 16.
    [
        &[
            8996.873,
            1.300_078,
            0.494_245_3,
            0.439_093_8,
            0.635_010_2,
            0.901_772_6,
            1.616_21,
        ],
        &[
            3191.484,
            0.674_245_8,
            0.807_458_1,
            0.449_258_4,
            0.358_654_4,
            0.313_223_9,
            0.376_150_3,
        ],
        &[
            1157.504,
            2.053_142,
            1.4,
            0.506_871_3,
            0.427_087_3,
            1.485_683,
            4.920_914,
        ],
    ],
    // 32 × 32.
    [
        &[
            15_718.41, 1.025, 0.98, 0.901_2, 0.4, 0.488_194, 0.421_064, 0.27,
        ],
        &[
            7305.764,
            0.804_195_8,
            0.763_303_6,
            0.556_603_8,
            0.497_853,
            0.436_995_9,
            0.401_808_7,
            0.273_216_8,
        ],
        &[
            3803.532, 3.060_734, 2.041_327, 2.023_565, 0.549_539, 0.4, 0.4, 0.3,
        ],
    ],
    // 16 × 8.
    [
        &[7240.773, 0.7, 0.7, 0.2, 0.2, 0.2, 0.5],
        &[1448.155, 0.5, 0.5, 0.5, 0.2, 0.2, 0.2],
        &[506.854_1, 1.4, 0.2, 0.5, 0.5, 1.5, 3.6],
    ],
    // 32 × 8.
    [
        &[
            16_283.25, 1.781_285, 1.630_906, 1.038_218, 0.85, 0.7, 0.9, 1.236_064,
        ],
        &[
            5089.158,
            0.320_049_4,
            0.353_628_5,
            0.303_4,
            0.61,
            0.5,
            0.5,
            0.6,
        ],
        &[
            3397.776,
            0.321_327_4,
            0.345_076_2,
            0.703_4,
            0.9,
            1.0,
            1.0,
            1.175_461,
        ],
    ],
    // 32 × 16.
    [
        &[
            13_844.97, 0.971_138, 0.658, 0.420_26, 0.227_12, 0.220_6, 0.226, 0.6,
        ],
        &[
            4798.964,
            0.611_253_1,
            0.837_707_9,
            0.790_148_6,
            0.269_272_7,
            0.382_727_7,
            0.229_242_2,
            0.207_191,
        ],
        &[1807.237, 1.2, 1.2, 0.7, 0.7, 0.7, 0.4, 0.5],
    ],
    // 64 × 64.
    [
        &[
            0.9 * 26_629.073_922,
            1.025,
            0.78,
            0.650_12,
            0.190_415_7,
            0.208_194,
            0.421_064,
            0.327_338_5,
        ],
        &[
            0.9 * 9_311.323_871,
            0.304_195_8,
            0.363_303_6,
            0.356_603_8,
            0.344_307_4,
            0.336_995_9,
            0.301_808_7,
            0.273_216_8,
        ],
        &[0.9 * 4_992.248_645, 1.2, 1.2, 0.8, 0.7, 0.7, 0.4, 0.5],
    ],
    // 64 × 32.
    [
        &[
            0.65 * 23_629.073_922,
            1.025,
            0.78,
            0.650_12,
            0.190_415_7,
            0.208_194,
            0.421_064,
            0.327_338_5,
        ],
        &[
            0.65 * 8_611.323_871,
            0.304_195_8,
            0.363_303_6,
            0.356_603_8,
            0.344_307_4,
            0.336_995_9,
            0.301_808_7,
            0.273_216_8,
        ],
        &[0.65 * 4_492.248_645, 1.2, 1.2, 0.8, 0.7, 0.7, 0.4, 0.5],
    ],
    // 8 × 4.
    [
        &[2_198.050_6, 0.962_696_2, 0.761_942_5, 0.655_114_1],
        &[764.365_52, 0.926_302, 0.967_523, 0.278_452_9],
        &[527.107_57, 1.459_438_6, 1.450_082_1, 1.584_372_3],
    ],
];
/// Steps per unit of the LF image, for X, Y and B.
const LF_WEIGHTS: [f32; 3] = [4096.0, 512.0, 256.0];
/// What a decoder takes a coefficient of 1 for, and what it takes off a larger one times its size.
const Y_ONE: f32 = 0.929_945_5;
const BIAS_NUMERATOR: f32 = 0.145;

/// The most bands that a table of [`BANDS`] has.
pub const MOST_BANDS: usize = 8;
/// The format's place for the table of each size among its 17.
const PLACES: [usize; SIZES] = [0, 4, 5, 6, 7, 8, 11, 12, OF_HALVES];
/// The place of the table for the halves of a block.
const OF_HALVES: usize = 9;

/// How finely the parts of the image are quantised against each other. Each gain is a base-2 logarithm,
/// 0 for what is usual.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Balance {
    /// How much finer the steps are at each band of `BANDS`, for X, Y and B of each size.
    pub steps: [[[f32; MOST_BANDS]; 3]; SIZES],
    /// How much finer the LF image of X, Y and B is, on top of `lf`.
    pub lf_steps: [f32; 3],
    /// How much more an error counts at each band of the 8 × 8 transform, for X, Y and B. This guides
    /// choices, and is not coded.
    pub weights: [[f32; MOST_BANDS]; 3],
    /// How much more an error counts in a transform of each size.
    pub sizes: [f32; SIZES],
    /// How many times finer everything is than the distance asks for by itself. It makes up for coarser
    /// tables, so that a distance still gives the quality it does in libjxl.
    pub all: f32,
    /// How much finer than usual the LF image is.
    pub lf: f32,
    /// The factor on X's table is 1.25 to the power of this less 2, 0 to 7.
    pub x: u32,
    /// The same for B.
    pub b: u32,
}

impl Balance {
    /// What a joint search over all constants found on squares of the tuning photographs (issue #1479):
    /// the least bytes at equal score, by a mean of three metrics.
    pub const FITTED: Self = Self {
        steps: [
            [
                [-0.279, -0.729, -0.924, -0.864, -0.548, 0.022, 0.0, 0.0],
                [0.825, 0.141, -0.242, -0.324, -0.106, 0.414, 0.0, 0.0],
                [-0.531, -0.262, -0.117, -0.096, -0.198, -0.424, 0.0, 0.0],
            ],
            [
                [-0.737, -0.562, -0.392, -0.226, -0.065, 0.091, 0.242, 0.0],
                [-1.22, -1.049, -0.874, -0.693, -0.507, -0.316, -0.12, 0.0],
                [-1.115, -0.715, -0.374, -0.093, 0.129, 0.292, 0.395, 0.0],
            ],
            [
                [0.475, -0.059, -0.471, -0.759, -0.924, -0.966, -0.885, -0.68],
                [-0.221, -0.526, -0.684, -0.695, -0.56, -0.28, 0.148, 0.722],
                [0.489, -0.04, -0.383, -0.541, -0.513, -0.299, 0.1, 0.684],
            ],
            [
                [-0.431, -0.519, -0.539, -0.489, -0.371, -0.185, 0.071, 0.0],
                [-0.2, -0.18, -0.144, -0.091, -0.022, 0.063, 0.165, 0.0],
                [-0.228, -0.113, -0.033, 0.01, 0.017, -0.012, -0.077, 0.0],
            ],
            [
                [
                    -0.619, -0.54, -0.462, -0.384, -0.306, -0.228, -0.149, -0.071,
                ],
                [
                    -0.298, -0.28, -0.266, -0.258, -0.255, -0.257, -0.264, -0.276,
                ],
                [-1.042, -0.472, -0.062, 0.191, 0.284, 0.22, -0.004, -0.386],
            ],
            [
                [-0.883, -0.408, -0.09, 0.07, 0.072, -0.083, -0.397, -0.868],
                [-0.586, -0.446, -0.32, -0.202, -0.098, -0.006, 0.074, 0.141],
                [-1.545, -1.2, -0.927, -0.726, -0.596, -0.539, -0.553, -0.64],
            ],
            [
                [0.775, 0.153, -0.287, -0.545, -0.621, -0.514, -0.225, 0.246],
                [
                    -0.021, -0.233, -0.375, -0.447, -0.45, -0.382, -0.245, -0.038,
                ],
                [-1.139, -0.725, -0.399, -0.16, -0.008, 0.056, 0.032, -0.08],
            ],
            [
                [
                    -0.947, -0.958, -0.919, -0.829, -0.688, -0.497, -0.254, 0.039,
                ],
                [0.924, 0.232, -0.231, -0.464, -0.466, -0.239, 0.217, 0.904],
                [0.355, 0.024, -0.239, -0.435, -0.562, -0.622, -0.614, -0.538],
            ],
            [
                [0.3, 0.3, 0.3, 0.3, 0.0, 0.0, 0.0, 0.0],
                [-0.325, -0.547, -0.547, -0.325, 0.0, 0.0, 0.0, 0.0],
                [-1.15, -1.15, -1.15, -1.15, 0.0, 0.0, 0.0, 0.0],
            ],
        ],
        lf_steps: [-0.99, 0.158, 0.084],
        weights: [
            [0.087, -0.441, -0.672, -0.606, -0.243, 0.417, 0.0, 0.0],
            [0.853, 0.211, -0.173, -0.299, -0.169, 0.22, 0.0, 0.0],
            [-0.492, -0.126, 0.062, 0.072, -0.096, -0.442, 0.0, 0.0],
        ],
        sizes: [0.0, 0.333, 0.237, 0.027, 0.173, 0.123, 0.132, 0.164, 0.0],
        // As good as libjxl's effort 7 at distance 1 by SSIMULACRA 2, on the tuning photographs.
        all: 1.12,
        lf: 1.4,
        ..Self::USUAL
    };

    /// What libjxl does at these distances.
    pub const USUAL: Self = Self {
        steps: [[[0.0; MOST_BANDS]; 3]; SIZES],
        lf_steps: [0.0; 3],
        weights: [[0.0; MOST_BANDS]; 3],
        sizes: [0.0; SIZES],
        all: 1.0,
        lf: 1.0,
        x: 3,
        b: 2,
    };
}

/// The denominator of the global scale.
const SCALE_ONE: f32 = 65536.0;
/// The classes of the global scale.
const GLOBAL_SCALE: [(u32, u32); 4] = [(11, 1), (11, 2049), (12, 4097), (16, 8193)];

/// The multiple of the global scale that a block of the usual quantiser gets. The most the format has
/// is 256, so a block can be 25 times finer, and 10 times coarser.
const USUAL: f32 = 10.0;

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
    /// Steps per unit of each coefficient, for X, Y and B of each size, at this scale and a multiple
    /// of 1.
    weights: [[Vec<f32>; 3]; SIZES],
    /// The bands of each size's table that is not the format's default, as they are coded.
    tables: [Option<[Vec<u16>; 3]>; SIZES],
    /// The factors of the LF image as they are coded, unless they are the default.
    lf_factors: Option<[u16; 3]>,
    /// Steps per unit of the LF image at this scale and a multiple of 1.
    lf_weights: [f32; 3],
    /// What the default table of 8 × 8 has to be multiplied by for each channel.
    scales: [f32; 3],
    balance: Balance,
}

/// The 16-bit float nearest to `value`, which is below the largest there is. 0 stands for those too small to
/// have full precision.
pub fn to_half(value: f32) -> u16 {
    if value.abs() < 1.0 / 16_384.0 {
        return 0;
    }
    let bits = value.to_bits();
    let sign = (bits >> 16) as u16 & 0x8000;
    // The exponent's bias goes from 127 to 15, and the last 13 bits go. A carry moves into the exponent.
    let rest = (bits & 0x7FFF_FFFF) - (112 << 23) + (1 << 12);
    sign | (rest >> 13) as u16
}

/// What a decoder takes such a number for.
fn from_half(half: u16) -> f32 {
    if half & 0x7FFF == 0 {
        return 0.0;
    }
    let sign = u32::from(half & 0x8000) << 16;
    f32::from_bits(sign | ((u32::from(half & 0x7FFF) << 13) + (112 << 23)))
}

/// The bands of a table with `gains` on top of the default `bands`, as they are coded: the first over 64,
/// and what each adds to the one before it, or, if negative, takes from it.
fn coded_bands(bands: &[f64], gains: &[f32]) -> Vec<u16> {
    let gain = |i: usize| f64::from(gains[i]).exp2();
    let falls = bands[1..].iter().enumerate().map(|(i, fall)| {
        let up = gain(i + 1) / gain(i) / (1.0 + fall);
        if up > 1.0 { up - 1.0 } else { 1.0 - 1.0 / up }
    });
    let first = bands[0] * gain(0) / 64.0;
    let coded = core::iter::once(first).chain(falls);
    coded.map(|band| to_half(band as f32)).collect()
}

/// Those bands in the form of [`BANDS`], as a decoder has them.
fn decoded_bands(coded: &[u16]) -> Vec<f64> {
    let mut bands: Vec<f64> = coded
        .iter()
        .map(|band| {
            let up = f64::from(from_half(*band));
            if up > 0.0 {
                1.0 / (1.0 + up) - 1.0
            } else {
                -up
            }
        })
        .collect();
    bands[0] = f64::from(from_half(coded[0])) * 64.0;
    bands
}

/// A table at a distance of `position` from the lowest frequency, where 1 is that of the highest along
/// both sides: geometric between bands.
fn weight(bands: &[f64], position: f64) -> f64 {
    let [first, falls @ ..] = bands else {
        return 1.0;
    };
    let mut position = position * falls.len() as f64;
    let mut weight = *first;
    for fall in falls {
        // All of each fall before the position, and the part of the one it is in.
        weight /= (1.0 + fall).powf(position.clamp(0.0, 1.0));
        position -= 1.0;
    }
    weight
}

/// `bands` with `gains` on top.
fn weighted_bands(bands: &[f64], gains: &[f32]) -> Vec<f64> {
    let gain = |i: usize| f64::from(gains[i]).exp2();
    let mut weighted = vec![bands[0] * gain(0)];
    let falls = bands[1..].iter().enumerate();
    weighted.extend(falls.map(|(i, fall)| (1.0 + fall) * gain(i) / gain(i + 1) - 1.0));
    weighted
}

/// Where the last band is: √2, the highest frequency along both sides, and 1e-6, so that there is always
/// a band above.
const LAST_BAND: f64 = 1.414_214_562_373_095;

/// The table of a size, in the format's layout.
fn weights(shape: Shape, bands: &[f64]) -> Vec<f64> {
    let (long, short) = (shape.long() * BLOCK, shape.short() * BLOCK);
    // The lines of the two halves of a divided block take turns.
    let halves = 1 + usize::from(shape.division() != Split::Whole);
    (0..shape.area())
        .map(|i| {
            let line = (i / long / halves) as f64 / (short / halves - 1) as f64;
            let at = (i % long) as f64 / (long - 1) as f64;
            weight(bands, line.hypot(at) / LAST_BAND)
        })
        .collect()
}

impl Quantizer {
    /// The quantisers for a Butteraugli distance, and each block's multiple of the global scale, where
    /// `field` has how much finer than the usual each is to be.
    pub fn new(distance: f32, field: &[f32], balance: Balance) -> (Self, Vec<u32>) {
        let distance = distance / balance.all;
        let hf_scale = HF_AT_ONE / distance;
        let global_scale = (SCALE_ONE * hf_scale / USUAL).round();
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
        let lf = (balance.lf * lf_scale * SCALE_ONE / global_scale).round();
        let scale = global_scale / SCALE_ONE;
        let factors = [
            1.25f32.powi(balance.x as i32 - 2),
            1.0,
            1.25f32.powi(balance.b as i32 - 2),
        ];
        let tables: [Option<[Vec<u16>; 3]>; SIZES] = core::array::from_fn(|size| {
            let gains = &balance.steps[size];
            let changed = *gains != Balance::USUAL.steps[size];
            changed.then(|| [0, 1, 2].map(|c| coded_bands(BANDS[size][c], &gains[c])))
        });
        let mut all: [[Vec<f32>; 3]; SIZES] = Default::default();
        for shape in Shape::ALL {
            let size = shape.size();
            for (c, factor) in factors.into_iter().enumerate() {
                let table = match &tables[size] {
                    Some(coded) => weights(shape, &decoded_bands(&coded[c])),
                    None => weights(shape, BANDS[size][c]),
                };
                let steps = table.into_iter().map(|w| w as f32 * scale * factor);
                all[size][c] = steps.collect();
            }
        }
        let changed = balance.lf_steps != Balance::USUAL.lf_steps;
        // A unit of what is coded is 1/128.
        let lf_factors = changed.then(|| {
            [0, 1, 2].map(|c| to_half(128.0 / (LF_WEIGHTS[c] * balance.lf_steps[c].exp2())))
        });
        let lf_weights = lf_factors.map_or(LF_WEIGHTS, |coded| coded.map(|f| 128.0 / from_half(f)));
        let quantizer = Self {
            global_scale: global_scale as u32,
            lf: lf as u32,
            weights: all,
            tables,
            lf_factors,
            lf_weights,
            scales: factors.map(|factor| scale * factor),
            balance,
        };
        (quantizer, multiples)
    }

    /// Writes the tables, of the sizes that are `used`: decoders never read the others.
    pub fn write_tables(&self, w: &mut BitWriter, used: [bool; SIZES]) {
        let table = |size: usize| self.tables[size].as_ref().filter(|_| used[size]);
        if (0..SIZES).all(|size| table(size).is_none()) {
            w.put(1, 1);
            return;
        }
        w.put(0, 1);
        for place in 0..17 {
            let size = PLACES.iter().position(|p| *p == place);
            let Some(table) = size.and_then(table) else {
                // The default.
                w.put(0, 3);
                continue;
            };
            if place == OF_HALVES {
                // Bands by distance in each half, and no step of its own for how much the halves differ.
                w.put(4, 3);
                for _ in 0..3 {
                    w.put(u32::from(to_half(1.0)), 16);
                }
            } else {
                // Bands by distance, the same number for each channel.
                w.put(6, 3);
            }
            w.put(table[0].len() as u32 - 1, 4);
            for band in table.iter().flatten() {
                w.put(u32::from(*band), 16);
            }
        }
    }

    /// Writes the factors of the LF image, the global scale and the LF multiplier.
    pub fn write(&self, w: &mut BitWriter) {
        w.put(u32::from(self.lf_factors.is_none()), 1);
        for factor in self.lf_factors.iter().flatten() {
            w.put(u32::from(*factor), 16);
        }
        w.put_u32(self.global_scale, GLOBAL_SCALE);
        // The class of 16 bits, which holds every multiplier, rather than the shorter ones.
        w.put(3, 2);
        w.put(self.lf - 1, 16);
    }

    /// Steps per unit of the LF image of channel `c`.
    pub fn lf_steps(&self, c: usize) -> f32 {
        self.lf_weights[c] * self.global_scale as f32 / SCALE_ONE * self.lf as f32
    }

    /// Quantises the LF image, whose samples of X, Y and B are `means`, `columns` to a row. X and B are
    /// coded as what is left of them after their `shares` of Y.
    ///
    /// Of the two steps a sample lies between, it gets the one that costs less: its squared error, and
    /// `bit_price` for each bit. The bits are those of a Laplace distribution around the clamped gradient
    /// of the neighbours, as wide as their own residuals were.
    pub fn lf(
        &self,
        means: &[[f32; 3]],
        columns: usize,
        shares: [f32; 2],
        bit_price: f32,
    ) -> Vec<[i32; 3]> {
        let mut coded = vec![[0; 3]; means.len()];
        for c in [1, 0, 2] {
            let share = [shares[0], 0.0, shares[1]][c] / self.lf_steps(1);
            let mut residuals = vec![0u32; means.len()];
            for (i, mean) in means.iter().enumerate() {
                let exact = (mean[c] - share * coded[i][1] as f32) * self.lf_steps(c);
                let (west, north) = (i % columns > 0, i >= columns);
                let around = [
                    west.then(|| i - 1),
                    north.then(|| i - columns),
                    (west && north).then(|| i - columns - 1),
                ];
                let [west, north, north_west] = around.map(|at| at.map(|at| coded[at][c]));
                let predicted = match (west, north, north_west) {
                    (Some(w), Some(n), Some(nw)) => (w + n - nw).clamp(w.min(n), w.max(n)),
                    _ => west.or(north).unwrap_or(0),
                };
                let known = around.iter().flatten().map(|at| residuals[*at] as f32);
                let width =
                    0.5 + known.sum::<f32>() / around.iter().flatten().count().max(1) as f32;
                let cost = |steps: i32| {
                    let missed = exact - steps as f32;
                    let bits = steps.abs_diff(predicted) as f32 / (width * LN_2);
                    missed * missed + bit_price * bits
                };
                let (nearest, below) = (nearest(exact), exact.floor() as i32);
                let other = if nearest == below { below + 1 } else { below };
                let steps = if cost(other) < cost(nearest) {
                    other
                } else {
                    nearest
                };
                coded[i][c] = steps;
                residuals[i] = steps.abs_diff(predicted);
            }
        }
        coded
    }

    /// Steps per unit of each coefficient of channel `c`, in a transform of multiple 1.
    pub fn steps(&self, shape: Shape, c: usize) -> &[f32] {
        &self.weights[shape.size()][c]
    }

    /// The steps the 8 × 8 transform has at the frequency of each coefficient of `shape`, at a multiple
    /// of 1: a measure of how visible an error is that does not depend on the shape, but for the gains of
    /// [`Balance`] and the area the error covers.
    pub fn like_the_smallest(&self, shape: Shape, c: usize) -> Vec<f32> {
        let scale = self.scales[c] * self.balance.sizes[shape.size()].exp2();
        let bands = weighted_bands(BANDS[0][c], &self.balance.weights[c]);
        let (long, short) = (shape.long(), shape.short());
        (0..shape.area())
            .map(|i| {
                let (line, at) = (i / (long * BLOCK), i % (long * BLOCK));
                // A wave of half a block is as fine as one of a block with twice the number, and an error in it
                // covers half the area. How much the halves differ is a wave of the whole block.
                let halved = shape.division() != Split::Whole && i != BLOCK;
                let (line, area) = if halved {
                    (line / 2 * 2, 0.5)
                } else {
                    (line, 1.0)
                };
                let line = line as f64 / (short * (BLOCK - 1)) as f64;
                let at = at as f64 / (long * (BLOCK - 1)) as f64;
                weight(&bands, line.hypot(at) / SQRT_2) as f32 * scale * f32::sqrt(area)
            })
            .collect()
    }

    /// How many steps of visibility a step is, for each coefficient of X, Y and B of each size: the
    /// steps of [`Self::like_the_smallest`] over the transform's own.
    pub fn visibilities(&self) -> [[Vec<f32>; 3]; SIZES] {
        let mut all: [[Vec<f32>; 3]; SIZES] = Default::default();
        for shape in Shape::ALL {
            all[shape.size()] = [0, 1, 2].map(|c| {
                let like = self.like_the_smallest(shape, c);
                like.iter()
                    .zip(self.steps(shape, c))
                    .map(|(like, own)| like / own)
                    .collect()
            });
        }
        all
    }

    /// `coefficients` of channel `c` in steps, at a multiple of `hf`.
    pub fn in_steps(&self, shape: Shape, c: usize, hf: u32, coefficients: &[f32]) -> Vec<f32> {
        coefficients
            .iter()
            .zip(self.steps(shape, c))
            .map(|(v, steps)| v * steps * hf as f32)
            .collect()
    }

    /// What a decoder takes the numbers of steps of Y's coefficients for.
    pub fn taken(&self, shape: Shape, hf: u32, luma: &[i32]) -> Vec<f32> {
        luma.iter()
            .zip(self.steps(shape, 1))
            .map(|(quantized, steps)| decoded(*quantized as f32) / (steps * hf as f32))
            .collect()
    }

    /// Y's coefficients in numbers of steps, rounded to the nearest, and what a decoder takes them for.
    pub fn luma(&self, shape: Shape, hf: u32, y: &[f32]) -> (Vec<i32>, Vec<f32>) {
        let exact = self.in_steps(shape, 1, hf, y);
        let luma: Vec<i32> = exact.into_iter().map(nearest).collect();
        let taken = self.taken(shape, hf, &luma);
        (luma, taken)
    }
}

/// The nearest whole number, away from zero from halfway. Unlike `f32::round` this compiles to vector
/// code.
pub fn nearest(steps: f32) -> i32 {
    (steps + 0.5f32.copysign(steps)) as i32
}

/// How much more some errors count than others, each a base-2 logarithm. A coefficient that shrinks takes
/// texture away; one that grows by as much adds some, which is seen less.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loss {
    /// An error that makes a coefficient smaller.
    pub shrunk: f32,
    /// An error that leaves nothing of it, on top of that.
    pub zeroed: f32,
}

/// The factors that a [`Loss`] stands for.
#[derive(Debug, Clone, Copy)]
pub struct Factors {
    shrunk: f32,
    zeroed: f32,
}

impl From<Loss> for Factors {
    fn from(loss: Loss) -> Self {
        Self {
            shrunk: loss.shrunk.exp2(),
            zeroed: (loss.shrunk + loss.zeroed).exp2(),
        }
    }
}

impl Factors {
    /// The squared error of taking `exact` as `steps`, times how `visible` it is.
    pub fn missed(self, exact: f32, steps: i32, visible: f32) -> f32 {
        let taken = decoded(steps as f32);
        let missed = (exact - taken) * visible;
        let shrunk = if taken.abs() < exact.abs() {
            self.shrunk
        } else {
            1.0
        };
        missed * missed * if steps == 0 { self.zeroed } else { shrunk }
    }
}

/// The sum of the squared errors of taking `exact` as `steps`, each times how `visible` it is and what
/// `factors` say, at the coded places of `shape`. Eight are summed side by side, always in the same order.
pub fn error(shape: Shape, exact: &[f32], steps: &[i32], visible: &[f32], factors: Factors) -> f32 {
    let missed = |exact, steps, visible| factors.missed(exact, steps, visible);
    let mut sums = [0.0f32; 8];
    for line in shape.coded_lines() {
        let (exact, exact_rest) = exact[line.clone()].as_chunks::<8>();
        let (steps, steps_rest) = steps[line.clone()].as_chunks::<8>();
        let (visible, visible_rest) = visible[line].as_chunks::<8>();
        for ((exact, steps), visible) in exact.iter().zip(steps).zip(visible) {
            for lane in 0..8 {
                sums[lane] += missed(exact[lane], steps[lane], visible[lane]);
            }
        }
        let rest = exact_rest.iter().zip(steps_rest).zip(visible_rest);
        for (sum, ((exact, steps), visible)) in sums.iter_mut().zip(rest) {
            *sum += missed(*exact, *steps, *visible);
        }
    }
    sums.iter().sum()
}

/// What a decoder takes a number of steps for.
pub fn decoded(steps: f32) -> f32 {
    if steps.abs() > 1.0 {
        steps - BIAS_NUMERATOR / steps
    } else {
        steps * Y_ONE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_keep_eleven_bits_and_drop_what_is_tiny() {
        for (value, half) in [(0.0, 0), (1.0, 0x3C00), (-2.0, 0xC000), (65_504.0, 0x7BFF)] {
            assert_eq!((to_half(value), from_half(half)), (half, value));
        }
        // The smallest with full precision, and just below it.
        assert_eq!(to_half(1.0 / 16_384.0), 0x0400);
        assert_eq!(to_half(-1.0 / 16_385.0), 0);
        // To the nearest, with a carry into the exponent.
        assert_eq!(to_half(2047.6 / 1024.0), 0x4000);
    }

    /// Each band is the default's times 2 to the power of its gain, as a decoder takes the table and by
    /// the exact one, whether the next is lower or higher.
    #[test]
    fn a_gain_moves_its_own_band() {
        let gains = [0.5, -0.7, 1.3, 0.0, -0.2, 0.9];
        for bands in BANDS[0] {
            let at = |bands: &[f64], i: usize| weight(bands, i as f64 / 5.0);
            let taken = decoded_bands(&coded_bands(bands, &gains));
            let exact = weighted_bands(bands, &gains);
            for (i, gain) in gains.into_iter().enumerate() {
                let expected = at(bands, i) * f64::from(gain).exp2();
                assert!((at(&exact, i) / expected - 1.0).abs() < 1e-6, "{i}");
                // Each of the numbers up to here is rounded to 11 bits.
                let error = (at(&taken, i) / expected - 1.0).abs();
                assert!(error < (i + 1) as f64 / 2048.0, "{i}: {error}");
            }
        }
    }

    /// 1 more bit for what shrinks, and 2 on top for what is gone.
    #[test]
    fn an_error_counts_by_what_it_does_to_the_coefficient() {
        let factors = Factors::from(Loss {
            shrunk: 1.0,
            zeroed: 2.0,
        });
        // 2 is taken for 2 - 0.145 / 2, and 3 for 3 - 0.145 / 3.
        for (steps, expected) in [
            (2, 2.0 * 0.4725f32.powi(2)),
            (3, 0.551_667f32.powi(2)),
            (0, 8.0 * 2.4f32.powi(2)),
        ] {
            for sign in [1, -1] {
                let missed = factors.missed(2.4 * sign as f32, steps * sign, 3.0);
                assert!((missed / (9.0 * expected) - 1.0).abs() < 1e-4, "{steps}");
            }
        }
    }

    /// A flag and 17 modes of 3 bits, and for a table that is written the number of its bands in 4 bits
    /// and 16 for each band: 6 bands of 3 channels in the one of 8 by 8.
    #[test]
    fn only_the_tables_in_use_are_written() {
        let (quantizer, _) = Quantizer::new(1.0, &[1.0], Balance::FITTED);
        let bits = |used: [bool; SIZES]| {
            let mut w = BitWriter::default();
            quantizer.write_tables(&mut w, used);
            w.bit_len()
        };
        assert_eq!(bits([false; SIZES]), 1);
        let first = core::array::from_fn(|size| size == 0);
        assert_eq!(bits(first), 1 + 17 * 3 + 4 + 3 * 6 * 16);
        // 4 bands in the one of the halves of a block, and another number of 16 bits for each channel.
        let halves = core::array::from_fn(|size| size == Shape::split(Split::Above).size());
        assert_eq!(bits(halves), 1 + 17 * 3 + 3 * 16 + 4 + 3 * 4 * 16);
    }

    /// The corners by hand: the first band at the lowest frequency, and the last at the highest, where
    /// the factors of all the falls meet.
    #[test]
    fn each_table_runs_from_its_first_band_to_its_last() {
        for shape in Shape::ALL {
            for bands in BANDS[shape.size()] {
                let table = weights(shape, bands);
                assert_eq!(table[0], bands[0]);
                let last = bands[0] / bands[1..].iter().map(|fall| 1.0 + fall).product::<f64>();
                let corner = table[shape.area() - 1];
                assert!(
                    (corner / last - 1.0).abs() < 1e-4,
                    "{shape:?}: {corner} {last}"
                );
            }
        }
    }

    #[test]
    fn a_table_is_geometric_between_bands() {
        let y = weights(Shape::ONE, BANDS[0][1]);
        // Symmetric, and flat up to the second band at 7 √2 / 5, which is 1.98.
        assert_eq!(y[1], y[8]);
        assert_eq!(y[1], 560.0);
        // Frequency (2, 0) lies 2 / 1.98 bands out: a hundredth of the way into the second fall.
        let position = 10.0 / (7.0 * SQRT_2);
        let expected = 560.0 * (1.0f64 / 1.3).powf(position - 1.0);
        assert!((y[2] - expected).abs() < 0.01, "{} {expected}", y[2]);
        // The highest frequency along the longer side alone, 1 / √2 of the way: 4.24 of 6 falls.
        let long = weights(Shape::new(1, 0), BANDS[3][1]);
        let expected = 1448.155 / 1.5f64.powi(3) / 1.2f64.powf(6.0 / SQRT_2 - 3.0);
        assert!(
            (long[15] - expected).abs() < 0.01,
            "{} {expected}",
            long[15]
        );
        assert!(
            (long[7 * 16] - expected).abs() < 0.01,
            "{} {expected}",
            long[7 * 16]
        );
    }

    /// At the frequencies the shapes share, the steps are the same.
    #[test]
    fn visibility_goes_by_frequency() {
        let q = Quantizer::new(1.0, &[1.0], Balance::USUAL).0;
        let (one, four) = (
            q.like_the_smallest(Shape::ONE, 1),
            q.like_the_smallest(Shape::new(2, 2), 1),
        );
        for (i, (steps, like)) in q.steps(Shape::ONE, 1).iter().zip(&one).enumerate() {
            assert!((like / steps - 1.0).abs() < 1e-4, "{i}: {like} {steps}");
            let like = four[i / 8 * 4 * 32 + i % 8 * 4];
            assert!((like / steps - 1.0).abs() < 1e-4, "{i}: {like} {steps}");
        }
    }

    /// The lines of the halves take turns, each with every other frequency of the block, over half its area.
    #[test]
    fn an_error_in_half_a_block_is_half_as_visible() {
        let q = Quantizer::new(1.0, &[1.0], Balance::USUAL).0;
        let whole = q.like_the_smallest(Shape::ONE, 1);
        for split in [Split::Above, Split::Beside] {
            let halves = q.like_the_smallest(Shape::split(split), 1);
            for (i, like) in halves.iter().enumerate().skip(1) {
                let (place, area) = match i {
                    // How much the halves differ.
                    8 => (8, 1.0),
                    _ => (i / 16 * 16 + i % 8, 0.5f32),
                };
                let squares = (like / whole[place]).powi(2);
                assert!((squares / area - 1.0).abs() < 1e-4, "{split:?} {i}");
            }
        }
    }

    #[test]
    fn a_smaller_distance_takes_smaller_steps() {
        let [near, one, far] =
            [0.5, 1.0, 2.0].map(|distance| Quantizer::new(distance, &[1.0], Balance::USUAL).0);
        for c in 0..3 {
            assert!(near.lf_steps(c) > one.lf_steps(c) && one.lf_steps(c) > far.lf_steps(c));
            for i in 0..64 {
                let [near, one, far] = [&near, &one, &far].map(|q| q.steps(Shape::ONE, c)[i]);
                assert!(near > one && one > far);
            }
        }
        // 0.765 of the table's 560 steps, to within the rounding of the global scale.
        let steps = one.steps(Shape::ONE, 1)[1] * 10.0;
        assert!((steps - 428.4).abs() < 0.05, "{steps}");
        // LF at 1: 1.0959 over 0.3 (1/0.3)^0.83, times 512.
        let expected = 512.0 * 1.095_924 / (0.3 * (1.0f32 / 0.3).powf(0.83));
        assert!((one.lf_steps(1) - expected).abs() < expected * 0.03);
    }

    /// The usual block gets 10, a finer one more, and all stay within what the format has.
    #[test]
    fn each_block_has_a_multiple_of_the_scale() {
        let (_, multiples) = Quantizer::new(0.7, &[1.0, 2.0, 0.5, 0.0, 1000.0], Balance::USUAL);
        assert_eq!(multiples, [10, 20, 5, 1, 256]);
    }

    #[test]
    fn halfway_is_rounded_away_from_zero() {
        let values = [0.0, 0.49, 0.5, -0.49, -0.5, 2.5, -2.5, 1000.4];
        assert_eq!(values.map(nearest), [0, 0, 1, 0, -1, 3, -3, 1000]);
    }

    /// The lowest frequencies, in the LF image, do not count.
    #[test]
    fn an_error_is_summed_over_the_coded_places() {
        for shape in Shape::ALL {
            let exact: Vec<f32> = (0..shape.area())
                .map(|i| (i % 23) as f32 * 0.3 - 3.0)
                .collect();
            let steps: Vec<i32> = exact.iter().map(|v| *v as i32).collect();
            let visible: Vec<f32> = (0..shape.area()).map(|i| 1.0 + (i % 5) as f32).collect();
            let expected: f32 = shape
                .coded()
                .map(|i| ((exact[i] - decoded(steps[i] as f32)) * visible[i]).powi(2))
                .sum();
            let none = Loss {
                shrunk: 0.0,
                zeroed: 0.0,
            };
            let sum = error(shape, &exact, &steps, &visible, none.into());
            assert!(
                (sum / expected - 1.0).abs() < 1e-5,
                "{shape:?}: {sum} {expected}"
            );
        }
    }

    /// Chroma is what is left after its share of the decoder's Y, bias included.
    #[test]
    fn chroma_is_coded_against_the_decoded_y() {
        let q = Quantizer::new(1.0, &[1.0], Balance::USUAL).0;
        let (y_steps, b_steps) = (q.steps(Shape::ONE, 1), q.steps(Shape::ONE, 2));
        let wanted = [
            (1, 0.929_945_5),
            (-1, -0.929_945_5),
            (4, 4.0 - 0.145 / 4.0),
            (0, 0.0),
        ];
        let (mut y, mut b) = (vec![0.0; 64], vec![0.0; 64]);
        for (i, (steps, decoded)) in wanted.into_iter().enumerate() {
            y[i] = steps as f32 / (y_steps[i] * 10.0);
            b[i] = 0.5 * decoded / (y_steps[i] * 10.0) + 7.0 / (b_steps[i] * 10.0);
        }
        let (coded, luma) = q.luma(Shape::ONE, 10, &y);
        assert_eq!(coded[..5], [1, -1, 4, 0, 0]);
        for (i, (_, decoded)) in wanted.into_iter().enumerate() {
            assert!((luma[i] * y_steps[i] * 10.0 - decoded).abs() < 1e-5, "{i}");
        }
        let rest: Vec<f32> = b.iter().zip(&luma).map(|(b, y)| b - 0.5 * y).collect();
        for v in &q.in_steps(Shape::ONE, 2, 10, &rest)[..4] {
            assert!((v - 7.0).abs() < 1e-4, "{v}");
        }
    }

    /// By hand. The last sample lies at 7.6 steps, and its neighbours at 4, 6 and 7, so 9 is predicted, and
    /// clamped 7. They were 4, 2 and 3 from their own predictions, so a step takes 1 / (3.5 ln 2) bits, or
    /// 0.41. Going to 7 adds 0.2 to the squared error, so it pays from a price of 0.485.
    #[test]
    fn a_step_of_the_lf_image_goes_to_the_prediction_if_that_pays() {
        let q = Quantizer::new(1.0, &[1.0], Balance::USUAL).0;
        let means = [4.1, 6.1, 7.1, 7.6].map(|steps| [0.0, steps / q.lf_steps(1), 0.0]);
        let last = |price: f32| -> Vec<i32> {
            let coded = q.lf(&means, 2, [0.0; 2], price);
            coded.iter().map(|sample| sample[1]).collect()
        };
        assert_eq!(last(0.45), [4, 6, 7, 8]);
        assert_eq!(last(0.52), [4, 6, 7, 7]);
    }

    #[test]
    fn the_lf_image_codes_b_against_y() {
        let q = Quantizer::new(1.0, &[1.0], Balance::USUAL).0;
        let [x_steps, y_steps, b_steps] = [0, 1, 2].map(|c| q.lf_steps(c));
        let sample = [-2.0 / x_steps, 3.2 / y_steps, 3.0 / y_steps + 5.0 / b_steps];
        assert_eq!(q.lf(&[sample], 1, [0.0, 1.0], 0.0), [[-2, 3, 5]]);
    }
}

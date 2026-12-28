//! Quantisation with the format's default tables (ISO/IEC 18181-1, I.2.4 and L.4).
//!
//! The tables and the numbers a decoder uses are from libjxl v0.13.0: `lib/jxl/quant_weights.cc` and
//! `lib/jxl/quantizer.h`.

use core::f64::consts::SQRT_2;

use gamut_bitstream::jxl::BitWriter;

use crate::shape::{Shape, Split, TABLES};
use crate::xyb::BLOCK;

/// The first band and the fall from each band to the next, for X, Y and B, of each table but the last. A
/// band is the one before it divided by one more than the fall; the format writes a fall as a negative
/// number.
const BANDS: [[&[f64]; 3]; TABLES - 1] = [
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
            23_966.167,
            1.025,
            0.78,
            0.650_12,
            0.190_415_7,
            0.208_194,
            0.421_064,
            0.327_338_5,
        ],
        &[
            8_380.191_5,
            0.304_195_8,
            0.363_303_6,
            0.356_603_8,
            0.344_307_4,
            0.336_995_9,
            0.301_808_7,
            0.273_216_8,
        ],
        &[4_493.023_8, 1.2, 1.2, 0.8, 0.7, 0.7, 0.4, 0.5],
    ],
    // 64 × 32.
    [
        &[
            15_358.898,
            1.025,
            0.78,
            0.650_12,
            0.190_415_7,
            0.208_194,
            0.421_064,
            0.327_338_5,
        ],
        &[
            5_597.360_5,
            0.304_195_8,
            0.363_303_6,
            0.356_603_8,
            0.344_307_4,
            0.336_995_9,
            0.301_808_7,
            0.273_216_8,
        ],
        &[2_919.961_6, 1.2, 1.2, 0.8, 0.7, 0.7, 0.4, 0.5],
    ],
    // 4 × 4.
    [
        &[2200.0, 0.0, 0.0, 0.0],
        &[392.0, 0.0, 0.0, 0.0],
        &[112.0, 0.25, 0.25, 0.5],
    ],
    // 8 × 4.
    [
        &[2_198.050_6, 0.962_696_2, 0.761_942_5, 0.655_114_1],
        &[764.365_52, 0.926_302, 0.967_523, 0.278_452_9],
        &[527.107_57, 1.459_438_6, 1.450_082_1, 1.584_372_3],
    ],
];
/// The table of the transform by averages and differences, for X, Y and B: for the differences of 4
/// pixels a side along one side and along both, and the same for 2 and for 1.
const PAIRS: [[f64; 6]; 3] = [
    [3840.0, 2560.0, 1280.0, 640.0, 480.0, 300.0],
    [960.0, 640.0, 320.0, 180.0, 140.0, 120.0],
    [640.0, 320.0, 128.0, 64.0, 32.0, 16.0],
];
/// Steps per unit of the LF image, for X, Y and B.
const LF_WEIGHTS: [f32; 3] = [4096.0, 512.0, 256.0];
/// What a decoder takes a coefficient of 1 for, and what it takes off a larger one times its size.
const Y_ONE: f32 = 0.929_945_5;
const BIAS_NUMERATOR: f32 = 0.145;

/// How finely the parts of the image are quantised against each other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Balance {
    /// How much finer than usual the LF image is.
    pub lf: f32,
    /// The factor on X's table is 1.25 to the power of this less 2, 0 to 7.
    pub x: u32,
    /// The same for B.
    pub b: u32,
}

impl Balance {
    /// What libjxl does at these distances.
    pub const USUAL: Self = Self {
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
    /// Steps per unit of each coefficient, for X, Y and B of each table, at this scale and a multiple
    /// of 1.
    weights: [[Vec<f32>; 3]; TABLES],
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

/// Where the last band is: √2, the highest frequency along both sides, and 1e-6, so that there is always
/// a band above.
const LAST_BAND: f64 = 1.414_214_562_373_095;

/// The table of channel `c`, in the format's layout.
fn weights(shape: Shape, c: usize) -> Vec<f64> {
    if shape.division() == Split::Pairs {
        return (0..BLOCK * BLOCK)
            .map(|i| {
                let (half, line, at) = pair(i);
                // The mean of all is in the LF image, and its place is not used.
                let both = usize::from(line == at);
                PAIRS[c][2 * half.ilog2() as usize + both]
            })
            .collect();
    }
    let bands = BANDS[shape.table()][c];
    // How many of a part's coefficients share a step, for the interleaved ones.
    let (lines, ats) = match shape.division() {
        Split::Quarters => (2, 2),
        Split::Above | Split::Beside => (2, 1),
        _ => (1, 1),
    };
    let (long, short) = (shape.long() * BLOCK, shape.short() * BLOCK);
    (0..shape.area())
        .map(|i| {
            let line = (i / long / lines) as f64 / (short / lines - 1) as f64;
            let at = (i % long / ats) as f64 / (long / ats - 1) as f64;
            weight(bands, line.hypot(at) / LAST_BAND)
        })
        .collect()
}

/// Of the coefficient at `i` of the transform by averages and differences: how many there are of its
/// kind a side, and whether it is a difference along each side, 0 or 1.
fn pair(i: usize) -> (usize, usize, usize) {
    let (line, at) = (i / BLOCK, i % BLOCK);
    let half = match line.max(at) {
        0 | 1 => 1,
        2 | 3 => 2,
        _ => 4,
    };
    (half, line / half, at / half)
}

/// The frequency of the coefficient at `i` of `shape`, in half waves to a block, and the part of the
/// transform's area that it covers.
fn reach(shape: Shape, i: usize) -> ([f64; 2], f64) {
    let (line, at) = (i / (shape.long() * BLOCK), i % (shape.long() * BLOCK));
    // Of the interleaved ones, that of a part. The first few are the differences between the parts.
    let even = |v: usize| (v / 2 * 2) as f64;
    match shape.division() {
        Split::Whole => (
            [
                line as f64 / shape.short() as f64,
                at as f64 / shape.long() as f64,
            ],
            1.0,
        ),
        Split::Pairs => {
            let (half, line, at) = pair(i);
            (
                [line * half, at * half].map(|v| v as f64),
                1.0 / (half * half) as f64,
            )
        }
        Split::Quarters if line > 1 || at > 1 => ([even(line), even(at)], 0.25),
        Split::Above | Split::Beside if line > 1 || at > 0 => ([even(line), at as f64], 0.5),
        _ => ([line as f64, at as f64], 1.0),
    }
}

impl Quantizer {
    /// The quantisers for a Butteraugli distance, and each block's multiple of the global scale, where
    /// `field` has how much finer than the usual each is to be.
    pub fn new(distance: f32, field: &[f32], balance: Balance) -> (Self, Vec<u32>) {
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
        let mut tables: [[Vec<f32>; 3]; TABLES] = Default::default();
        for shape in Shape::ALL {
            for (c, factor) in factors.into_iter().enumerate() {
                tables[shape.table()][c] = weights(shape, c)
                    .into_iter()
                    .map(|w| w as f32 * scale * factor)
                    .collect();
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

    /// Quantises one sample of the LF image, X, Y and B. B is coded as what is left of it after Y.
    pub fn lf(&self, [x, y, b]: [f32; 3]) -> [i32; 3] {
        let quantized = |c: usize, value: f32| (value * self.lf_steps(c)).round() as i32;
        let y = quantized(1, y);
        [
            quantized(0, x),
            y,
            quantized(2, b - y as f32 / self.lf_steps(1)),
        ]
    }

    /// Steps per unit of each coefficient of channel `c`, in a transform of multiple 1.
    pub fn steps(&self, shape: Shape, c: usize) -> &[f32] {
        &self.weights[shape.table()][c]
    }

    /// The steps the 8 × 8 transform has at the frequency of each coefficient of `shape`, at a multiple
    /// of 1: a measure of how visible an error is that does not depend on the shape. An error that covers
    /// only a part of the area counts for as much less.
    pub fn like_the_smallest(&self, shape: Shape, c: usize) -> Vec<f32> {
        let scale = self.weights[0][c][0] / BANDS[0][c][0] as f32;
        (0..shape.area())
            .map(|i| {
                let ([line, at], part) = reach(shape, i);
                let position = line.hypot(at) / (BLOCK - 1) as f64 / SQRT_2;
                (weight(BANDS[0][c], position) * part.sqrt()) as f32 * scale
            })
            .collect()
    }

    /// How many steps of visibility a step is, for each coefficient of X, Y and B of each table: the
    /// steps of [`Self::like_the_smallest`] over the transform's own.
    pub fn visibilities(&self) -> [[Vec<f32>; 3]; TABLES] {
        let mut all: [[Vec<f32>; 3]; TABLES] = Default::default();
        for shape in Shape::ALL {
            all[shape.table()] = [0, 1, 2].map(|c| {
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
        let luma: Vec<i32> = exact.into_iter().map(|v| v.round() as i32).collect();
        let taken = self.taken(shape, hf, &luma);
        (luma, taken)
    }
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

    /// The corners by hand: the first band at the lowest frequency, and the last at the highest, where
    /// the factors of all the falls meet.
    #[test]
    fn each_table_runs_from_its_first_band_to_its_last() {
        for shape in Shape::ALL {
            if shape.division() == Split::Pairs {
                continue;
            }
            for (c, bands) in BANDS[shape.table()].into_iter().enumerate() {
                let table = weights(shape, c);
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
        let y = weights(Shape::ONE, 1);
        // Symmetric, and flat up to the second band at 7 √2 / 5, which is 1.98.
        assert_eq!(y[1], y[8]);
        assert_eq!(y[1], 560.0);
        // Frequency (2, 0) lies 2 / 1.98 bands out: a hundredth of the way into the second fall.
        let position = 10.0 / (7.0 * SQRT_2);
        let expected = 560.0 * (1.0f64 / 1.3).powf(position - 1.0);
        assert!((y[2] - expected).abs() < 0.01, "{} {expected}", y[2]);
        // The highest frequency along the longer side alone, 1 / √2 of the way: 4.24 of 6 falls.
        let long = weights(Shape::new(1, 0), 1);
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

    /// The first 8 of the lines given, by hand from libjxl's loops.
    #[test]
    fn the_parts_of_a_block_have_interleaved_tables() {
        let line = |split, c, line: usize| -> Vec<f64> {
            weights(Shape::split(split), c)[line * 8..][..8].to_vec()
        };
        // The differences of whole quarters, and then of smaller squares.
        let pairs = |at| line(Split::Pairs, 1, at);
        assert_eq!(
            pairs(0)[1..],
            [960.0, 320.0, 320.0, 140.0, 140.0, 140.0, 140.0]
        );
        assert_eq!(pairs(1)[..3], [960.0, 640.0, 320.0]);
        assert_eq!(pairs(2)[..5], [320.0, 320.0, 180.0, 180.0, 140.0]);
        assert_eq!(pairs(7)[3..5], [140.0, 120.0]);
        // Two of the same frequency beside each other, and below each other.
        let quarters = [0, 1, 6, 7].map(|at| line(Split::Quarters, 2, at));
        assert_eq!(quarters[0], quarters[1]);
        assert_eq!(quarters[2], quarters[3]);
        assert!(
            quarters
                .iter()
                .all(|line| line[..2] == [line[0]; 2] && line[2] < line[1])
        );
        // Lines of 8 frequencies, each twice.
        let above = [0, 1, 2].map(|at| line(Split::Above, 1, at));
        assert_eq!(above[0], above[1]);
        assert!(above[0].is_sorted_by(|a, b| a > b) && above[2][0] < above[0][0]);
        assert_eq!(line(Split::Beside, 1, 4), line(Split::Above, 1, 4));
    }

    /// The frequencies of a part count from its own size, and its error by its own area.
    #[test]
    fn a_part_of_a_block_reaches_as_far_as_it_covers() {
        let of = |split, line: usize, at: usize| reach(Shape::split(split), line * 8 + at);
        assert_eq!(of(Split::Quarters, 1, 1), ([1.0, 1.0], 1.0));
        assert_eq!(of(Split::Quarters, 0, 2), ([0.0, 2.0], 0.25));
        assert_eq!(of(Split::Quarters, 5, 1), ([4.0, 0.0], 0.25));
        assert_eq!(of(Split::Above, 1, 0), ([1.0, 0.0], 1.0));
        assert_eq!(of(Split::Beside, 1, 1), ([0.0, 1.0], 0.5));
        assert_eq!(of(Split::Above, 2, 0), ([2.0, 0.0], 0.5));
        assert_eq!(of(Split::Pairs, 0, 1), ([0.0, 1.0], 1.0));
        assert_eq!(of(Split::Pairs, 3, 1), ([2.0, 0.0], 0.25));
        assert_eq!(of(Split::Pairs, 7, 4), ([4.0, 4.0], 0.0625));
        // 16 pixels high: line 3 of 16 along the longer side.
        assert_eq!(reach(Shape::new(0, 1), 2 * 16 + 3), ([2.0, 1.5], 1.0));
        // A quarter of the area counts for half the steps.
        let q = Quantizer::new(1.0, &[1.0], Balance::USUAL).0;
        let whole = q.like_the_smallest(Shape::ONE, 1)[2];
        let part = q.like_the_smallest(Shape::split(Split::Quarters), 1)[2];
        assert!((part / whole - 0.5).abs() < 1e-5, "{part} {whole}");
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

    #[test]
    fn the_lf_image_codes_b_against_y() {
        let q = Quantizer::new(1.0, &[1.0], Balance::USUAL).0;
        let [x_steps, y_steps, b_steps] = [0, 1, 2].map(|c| q.lf_steps(c));
        let sample = [-2.0 / x_steps, 3.2 / y_steps, 3.0 / y_steps + 5.0 / b_steps];
        assert_eq!(q.lf(sample), [-2, 3, 5]);
    }
}

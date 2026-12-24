//! jpegli's coefficient pipeline (issue #1307), the stage
//! [`JpegliConfig::with_adaptive_quantization`](super::JpegliConfig::with_adaptive_quantization)
//! substitutes for gamut's integer one: `float` colour conversion, padding and box downsampling,
//! jpegli's `float` DCT, and quantization against a per-coefficient zero-bias threshold scaled per
//! block by the adaptive-quantization field jpegli computes from the luma plane.
//!
//! Transcribed from libjxl v0.11.2 `lib/jpegli` (`references/jpegli/` vendors and hashes every
//! file read here): `color_transform.cc` (`ExtRGBToYCbCr`), `encode.cc` (`PadInputBuffer`),
//! `downsample.cc` (`Downsample2x1`/`1x2`/`2x2`), `dct-inl.h` (`TransformFromPixels`,
//! `QuantizeBlock`, `ComputeCoefficientBlock`), `encode_streaming.cc` (`ProcessiMCURow`'s
//! per-block `aq_strength`) and `adaptive_quantization.cc` (`ComputeAdaptiveQuantField` and the
//! kernels it dispatches).
//!
//! jpegli evaluates these kernels in Highway vectors of eight `float` lanes. Each lane is an
//! independent scalar computation, so this module evaluates it as one: highway's `MulAdd` is a
//! fused multiply-add (`f32::mul_add`), every other operation is a separately rounded IEEE `f32`
//! one, `Round` rounds half to even and `std::round` half away from zero. That is jpegli's source
//! semantics, not every build of it: a compiler may contract a separate multiply and add into an
//! FMA, and the x86-64 AVX2 jpegli object `tooling/jpegli-oracle` links does so in the luma
//! conversion, the DCT's odd half, the zero-bias threshold and `FastPow2f(..) * mul + add`. Those
//! sites round once there and twice here; the coefficients still agree with that oracle's (on a
//! 512×384 fixture, none of 1.77 million differs), so this module follows the source. The two
//! horizontal reductions (`SumOfLanes`) are evaluated in Highway's 256-bit order
//! ([`sum_of_lanes`]). Literals jpegli writes as `double` and narrows to `float` are written as
//! `f64` here and narrowed with `as f32` where they are used, so each rounds as jpegli's does;
//! those it writes as `float` (`kSGmul2`'s quotient among them) are `f32` throughout.
//!
//! Every edge rule jpegli applies — the right and bottom padding to whole iMCUs (`PadInputBuffer`),
//! the one-sample border the adaptive-quantization field reads around the luma plane, and the
//! borders of its pre-erosion grid (`PadRow`, `CopyRow`) — repeats the nearest sample, so a
//! [`FloatPlane`] clamps its coordinates instead of materializing the borders.
#![expect(
    clippy::excessive_precision,
    clippy::approx_constant,
    reason = "jpegli's float literals verbatim (its own ln 2, log2 e and √2 among them), so each \
              constant rounds as jpegli's does and compares with its citation as text"
)]

use crate::quant::{ZeroBias, quant_vals_to_distance};

/// jpegli's `kInputScaling`: the adaptive-quantization constants are tuned for samples in `[0, 1]`
/// while the input planes hold `[0, 255]`.
const INPUT_SCALING: f32 = 1.0 / 255.0;

/// A `float` sample plane at one component's resolution, read with edge replication.
pub(super) struct FloatPlane {
    data: Vec<f32>,
    width: usize,
    height: usize,
}

impl FloatPlane {
    /// The sample at `(x, y)`, each coordinate clamped into the plane.
    fn at(&self, x: isize, y: isize) -> f32 {
        let cx = x.clamp(0, self.width as isize - 1) as usize;
        let cy = y.clamp(0, self.height as isize - 1) as usize;
        self.data[cy * self.width + cx]
    }

    /// `ExtRGBToYCbCr` with the replication `PadInputBuffer` applies: interleaved 8-bit RGB
    /// (`width × height`) as three full-range BT.601 planes (T.871 §7 in jpegli's `float`
    /// evaluation, Cb and Cr offset by 128), each padded to `padded_width × padded_height`.
    fn ycbcr(
        rgb: &[u8],
        (width, height): (usize, usize),
        (padded_width, padded_height): (usize, usize),
    ) -> [Self; 3] {
        const KR: f32 = 0.299;
        const KG: f32 = 0.587;
        const KB: f32 = 0.114;
        const AMP_R: f32 = 0.701;
        const AMP_B: f32 = 0.886;
        // jpegli scales B and R by `kDiffB = kAmpB + kB` and `kDiffR = kAmpR + kR` first; both
        // sums are exactly `1.0f`, so the multiplications are the identity and are left out (a
        // `* 1.0` no input can tell from `/ 1.0`). The assertions pin the premise.
        const _: () = assert!(AMP_B + KB == 1.0 && AMP_R + KR == 1.0);
        let norm_r = 1.0 / (AMP_R + (KG + KB));
        let norm_b = 1.0 / (KR + (KG + AMP_B));
        let mut planes = [(); 3].map(|()| Vec::with_capacity(padded_width * padded_height));
        for y in 0..padded_height {
            let row = y.min(height - 1) * width;
            for x in 0..padded_width {
                let i = (row + x.min(width - 1)) * 3;
                let (r, g, b) = (
                    f32::from(rgb[i]),
                    f32::from(rgb[i + 1]),
                    f32::from(rgb[i + 2]),
                );
                let luma = r * KR + (g * KG + b * KB);
                planes[0].push(luma);
                planes[1].push((b - luma).mul_add(norm_b, 128.0));
                planes[2].push((r - luma).mul_add(norm_r, 128.0));
            }
        }
        planes.map(|data| Self {
            data,
            width: padded_width,
            height: padded_height,
        })
    }

    /// One 8-bit grayscale plane as `float`, padded as [`Self::ycbcr`] pads.
    fn gray(
        samples: &[u8],
        (width, height): (usize, usize),
        (padded_width, padded_height): (usize, usize),
    ) -> Self {
        let mut data = Vec::with_capacity(padded_width * padded_height);
        for y in 0..padded_height {
            let row = y.min(height - 1) * width;
            for x in 0..padded_width {
                data.push(f32::from(samples[row + x.min(width - 1)]));
            }
        }
        Self {
            data,
            width: padded_width,
            height: padded_height,
        }
    }

    /// jpegli's box downsampling by `(hf, vf)` (each 1 or 2, the ratios gamut's frames use):
    /// `0.5·(a + b)` for 2×1 and 1×2, `0.25·((a + b) + (c + d))` for 2×2, and a copy for 1×1.
    fn downsample(self, hf: usize, vf: usize) -> Self {
        let (width, height) = (self.width / hf, self.height / vf);
        let data = match (hf, vf) {
            (1, 1) => return self,
            (2, 1) => (0..width * height)
                .map(|i| {
                    let (x, y) = (i % width, i / width);
                    let row = &self.data[y * self.width..];
                    0.5 * (row[2 * x] + row[2 * x + 1])
                })
                .collect(),
            (1, 2) => (0..width * height)
                .map(|i| {
                    let (x, y) = (i % width, i / width);
                    0.5 * (self.data[2 * y * self.width + x]
                        + self.data[(2 * y + 1) * self.width + x])
                })
                .collect(),
            _ => (0..width * height)
                .map(|i| {
                    let (x, y) = (i % width, i / width);
                    let r0 = &self.data[2 * y * self.width..];
                    let r1 = &self.data[(2 * y + 1) * self.width..];
                    0.25 * ((r0[2 * x] + r0[2 * x + 1]) + (r1[2 * x] + r1[2 * x + 1]))
                })
                .collect(),
        };
        Self {
            data,
            width,
            height,
        }
    }

    /// The 8×8 block at block coordinates `(bx, by)`, row-major.
    fn block(&self, bx: usize, by: usize) -> [f32; 64] {
        std::array::from_fn(|i| self.data[(by * 8 + i / 8) * self.width + bx * 8 + i % 8])
    }
}

/// Highway's `SumOfLanes` over eight `float` lanes on a 256-bit target: the two 128-bit halves
/// added lane by lane, then each half reduced as `(l0 + l3) + (l1 + l2)`.
fn sum_of_lanes(v: [f32; 8]) -> f32 {
    let h: [f32; 4] = std::array::from_fn(|i| v[i] + v[i + 4]);
    (h[0] + h[3]) + (h[1] + h[2])
}

/// `FastLog2f`: jpegli's rational-polynomial `log2` (L1 error about 3.9e-6), for positive `x`.
fn fast_log2f(x: f32) -> f32 {
    const P: [f32; 3] = [
        -1.850_383_340_051_831_0e-6,
        1.428_716_047_008_375_5,
        7.424_587_332_782_056_6e-1,
    ];
    const Q: [f32; 3] = [
        9.903_281_427_759_071_9e-1,
        1.009_671_857_224_114_8,
        1.740_934_300_336_685_3e-1,
    ];
    let bits = x.to_bits() as i32;
    // Range reduction to [-1/3, 1/3]: the shifted exponent is the integer log2.
    let exp_shifted = bits.wrapping_sub(0x3f2a_aaab) >> 23;
    let mantissa = f32::from_bits(bits.wrapping_sub(exp_shifted << 23) as u32);
    let m = mantissa - 1.0;
    let yp = P[2].mul_add(m, P[1]).mul_add(m, P[0]);
    let yq = Q[2].mul_add(m, Q[1]).mul_add(m, Q[0]);
    yp / yq + exp_shifted as f32
}

/// `FastPow2f`: jpegli's rational-polynomial `2^x` (relative error about 3e-7).
fn fast_pow2f(x: f32) -> f32 {
    let floor = x.floor();
    let exp = f32::from_bits(((floor as i32 + 127) << 23) as u32);
    let frac = x - floor;
    let num = (frac + 1.017_490_63e1_f64 as f32)
        .mul_add(frac, 4.886_877_98e1_f64 as f32)
        .mul_add(frac, 9.855_065_91e1_f64 as f32)
        * exp;
    let den = frac
        .mul_add(2.102_429_58e-1_f64 as f32, -2.223_288_56e-2_f64 as f32)
        .mul_add(frac, -1.944_149_90e1_f64 as f32)
        .mul_add(frac, 9.855_066_33e1_f64 as f32);
    num / den
}

/// `kSGmul`: the butteraugli-to-jxl scale of `SimpleGamma`'s argument.
const SG_MUL: f32 = 226.048_044_670_588_3;
/// `kLog2`, jpegli's `0.693147181f`.
const LOG2: f32 = 0.693_147_181;
/// `kSGmul2`, jpegli's `1.0f / 73.377132366608819f`: an `f32` division of the narrowed literal,
/// one ulp from the narrowed `double` quotient.
const SG_MUL2: f32 = 1.0 / 73.377_132_366_608_819;
/// `kSGRetMul`, `kSGmul2 · 18.6580932135f · kLog2`.
const SG_RET_MUL: f32 = SG_MUL2 * 18.658_093_213_5 * LOG2;
/// `kSGVOffset`.
const SG_V_OFFSET: f32 = 7.146_724_700_03;
/// `RatioOfDerivativesOfCubicRootToSimpleGamma`'s `kEpsilon` (`1e-2`, a `double` narrowed).
const EPSILON: f32 = 1e-2_f64 as f32;

/// `RatioOfDerivativesOfCubicRootToSimpleGamma`: the derivative of jpegli's cube-root opsin
/// response over that of butteraugli's log gamma at `v` (negative `v` clamped to zero), or its
/// reciprocal when `invert`.
fn ratio_of_derivatives(v: f32, invert: bool) -> f32 {
    const NUM_OFFSET: f32 = EPSILON / INPUT_SCALING / INPUT_SCALING;
    const NUM_MUL: f32 = SG_RET_MUL * 3.0 * SG_MUL;
    const V_OFFSET: f32 = (SG_V_OFFSET * LOG2 + EPSILON) / INPUT_SCALING;
    const DEN_MUL: f32 = LOG2 * SG_MUL * INPUT_SCALING * INPUT_SCALING;
    let v = v.max(0.0);
    let v2 = v * v;
    let num = NUM_MUL.mul_add(v2, NUM_OFFSET);
    let den = (DEN_MUL * v).mul_add(v2, V_OFFSET);
    if invert { num / den } else { den / num }
}

/// `MaskingSqrt`: `0.25 · √(v · √(211.50759899638012 · 10⁸) + 28)`.
fn masking_sqrt(v: f32) -> f32 {
    let mul = (f64::from(211.507_598_996_380_12_f32) * 1e8) as f32;
    0.25 * v.mul_add(mul.sqrt(), 28.0).sqrt()
}

/// `ComputePreErosion` over the whole luma plane: the squared, gamma-weighted Laplacian of every
/// sample of the first `xsize` columns, capped at 0.2 and passed through [`masking_sqrt`], then
/// averaged over 4×4 cells. Returns the `xsize/4 × rows/4` grid, row-major.
fn pre_erosion(luma: &FloatPlane, xsize: usize) -> Vec<f32> {
    let match_gamma_offset = (0.019 / f64::from(INPUT_SCALING)) as f32;
    let rows = luma.height;
    // No capacity hint: its size arithmetic would be a mutation site no output can observe.
    let mut out = Vec::new();
    let mut acc = vec![0.0f32; xsize];
    for y in 0..rows as isize {
        for (x, sum) in (0..xsize as isize).zip(acc.iter_mut()) {
            let v = luma.at(x, y);
            let base = 0.25
                * ((luma.at(x + 1, y) + luma.at(x - 1, y))
                    + (luma.at(x, y - 1) + luma.at(x, y + 1)));
            let gammacv = ratio_of_derivatives(v + match_gamma_offset, false);
            let diff = gammacv * (v - base);
            let diff = masking_sqrt((diff * diff).min(0.2));
            // Four rows accumulate into one before the 4×4 cell is averaged.
            *sum = if y % 4 == 0 { diff } else { diff + *sum };
        }
        if y % 4 == 3 {
            out.extend(
                acc.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|q| (q[0] + q[1] + q[2] + q[3]) * 0.25),
            );
        }
    }
    out
}

/// `FuzzyErosion`: for every cell of the pre-erosion grid, `0.125·m0 + 0.075·m1 + 0.06·m2 +
/// 0.05·m3` over the four smallest values `m0 ≤ m1 ≤ m2 ≤ m3` of its 3×3 neighbourhood; then each
/// 2×2 group of cells summed into one block, `(t[1][0] + t[1][1]) + t[0][0] + t[0][1]` left to
/// right as jpegli adds them. Returns `width/2 × height/2` values, row-major.
fn fuzzy_erosion(pre: &FloatPlane) -> Vec<f32> {
    let eroded: Vec<f32> = (0..pre.height as isize)
        .flat_map(|y| (0..pre.width as isize).map(move |x| (x, y)))
        .map(|(x, y)| {
            let mut m = [
                pre.at(x, y),
                pre.at(x - 1, y),
                pre.at(x + 1, y),
                pre.at(x - 1, y - 1),
                pre.at(x, y - 1),
                pre.at(x + 1, y - 1),
                pre.at(x - 1, y + 1),
                pre.at(x, y + 1),
                pre.at(x + 1, y + 1),
            ];
            // `Sort4` and `UpdateMin4` keep the four smallest in order; so does a sort.
            m.sort_by(f32::total_cmp);
            (0.125 * m[0] + 0.075 * m[1]) + (0.06 * m[2] + 0.05 * m[3])
        })
        .collect();
    let (w, bw) = (pre.width, pre.width / 2);
    (0..bw * (pre.height / 2))
        .map(|i| {
            let (bx, by) = (i % bw, i / bw);
            let top = &eroded[2 * by * w + 2 * bx..];
            let bottom = &eroded[(2 * by + 1) * w + 2 * bx..];
            bottom[0] + bottom[1] + top[0] + top[1]
        })
        .collect()
}

/// `ComputeMask`: the masking exponent of a block whose fuzzy-erosion value is `v`.
fn compute_mask(v: f32) -> f32 {
    const BASE: f32 = -0.741_749_93;
    const MUL4: f32 = 3.235_325_732_094_040_1;
    const MUL2: f32 = 12.906_028_311_180_409;
    const OFFSET2: f32 = 305.040_357_283_114_36;
    const MUL3: f32 = 5.022_031_310_317_123_2;
    const OFFSET3: f32 = 2.192_573_970_529_840_4;
    const OFFSET4: f32 = 0.25 * OFFSET3;
    const MUL0: f32 = 0.747_604_222_337_067_47;
    let v1 = (v * MUL0).max(1e-3);
    let v2 = 1.0 / (v1 + OFFSET2);
    let v3 = 1.0 / v1.mul_add(v1, OFFSET3);
    let v4 = 1.0 / v1.mul_add(v1, OFFSET4);
    BASE + MUL4.mul_add(v4, MUL2.mul_add(v2, MUL3 * v3))
}

/// `HfModulation`: lowers the exponent by the block's summed absolute differences to the right
/// and below (none across the block's right and bottom edges), lane by lane as jpegli adds them.
fn hf_modulation(luma: &FloatPlane, x: isize, y: isize, exponent: f32) -> f32 {
    let coeff = (f64::from(-2.005_219_323_368_888_4_f32 * INPUT_SCALING) / 112.0) as f32;
    let lanes = std::array::from_fn(|l| {
        let x = x + l as isize;
        (0..8).fold(0.0f32, |sum, dy| {
            let p = luma.at(x, y + dy);
            let right = if l < 7 {
                (p - luma.at(x + 1, y + dy)).abs()
            } else {
                0.0
            };
            let below = if dy < 7 {
                (p - luma.at(x, y + dy + 1)).abs()
            } else {
                0.0
            };
            sum + right + below
        })
    });
    sum_of_lanes(lanes).mul_add(coeff, exponent)
}

/// `GammaModulation`: shifts the exponent by the log of the block's mean inverse gamma ratio.
fn gamma_modulation(luma: &FloatPlane, x: isize, y: isize, exponent: f32) -> f32 {
    let bias = 0.16 / INPUT_SCALING;
    let scale = INPUT_SCALING / 64.0;
    // `ln 2` folded in, as jpegli's `-0.15526878023684174f * 0.693147180559945` is.
    let gamma = (f64::from(-0.155_268_780_236_841_74_f32) * 0.693_147_180_559_945) as f32;
    let lanes = std::array::from_fn(|l| {
        (0..8).fold(0.0f32, |sum, dy| {
            sum + ratio_of_derivatives(luma.at(x + l as isize, y + dy) + bias, true)
        })
    });
    gamma.mul_add(fast_log2f(sum_of_lanes(lanes) * scale), exponent)
}

/// `ComputeAdaptiveQuantField` over the whole frame: each luma block's adaptive-quantization
/// strength, `width_in_blocks` per row over every block row of the padded `luma` plane. A
/// strength `s` raises each coefficient's zero-bias threshold by `s · mul[k]`
/// ([`quantize`]). `y_quant_01` is the luma table's entry at natural position 1, whose growth
/// past 9 dampens the modulation toward a constant.
fn quant_field(luma: &FloatPlane, width_in_blocks: usize, y_quant_01: u16) -> Vec<f32> {
    const AC_QUANT: f32 = 0.841;
    const DAMPEN_START: f32 = 9.0;
    const DAMPEN_END: f32 = 65.0;
    let pre = pre_erosion(luma, width_in_blocks * 8);
    let pre = FloatPlane {
        data: pre,
        width: width_in_blocks * 2,
        height: luma.height / 4,
    };
    let eroded = fuzzy_erosion(&pre);
    let q01 = f32::from(y_quant_01);
    // jpegli's `q01 >= kDampenRampStart ? max(0, 1 - (q01 - start) / (end - start)) : 1`, clamped
    // instead of branched: below the start the ramp exceeds 1 and the clamp returns exactly 1.0,
    // and at the start both forms give exactly 1.0, so the branch's comparison had an equivalent
    // `>` twin no input could tell apart (its killable siblings go with it).
    let dampen = (1.0 - (q01 - DAMPEN_START) / (DAMPEN_END - DAMPEN_START)).clamp(0.0, 1.0);
    let mul = AC_QUANT * dampen;
    let add = (1.0 - dampen) * (0.48 * AC_QUANT);
    eroded
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let (x, y) = (
                (i % width_in_blocks * 8) as isize,
                (i / width_in_blocks * 8) as isize,
            );
            let exponent = gamma_modulation(luma, x, y, hf_modulation(luma, x, y, compute_mask(v)));
            // Everything so far modulated an exponent; the field itself is multiplicative.
            let field = fast_pow2f(exponent * 1.442_695_041) * mul + add;
            (0.6 / field - 1.0).max(0.0)
        })
        .collect()
}

/// `TransformFromPixels`' one-dimensional pass: jpegli's recursive 8-point DCT (even/odd split,
/// `WcMultipliers` on the odd half, the `B` butterfly with `√2`), unscaled.
fn dct8(m: [f32; 8]) -> [f32; 8] {
    /// `WcMultipliers<8>`, `1 / (2·cos((i + ½)·π/8))`, `double` literals narrowed.
    const WC8: [f64; 4] = [
        0.509_795_579_104_159_2,
        0.601_344_886_935_045_3,
        0.899_976_223_136_415_6,
        2.562_915_447_741_505_5,
    ];
    let even = dct4([m[0] + m[7], m[1] + m[6], m[2] + m[5], m[3] + m[4]]);
    let odd = dct4(std::array::from_fn(|i| (m[i] - m[7 - i]) * WC8[i] as f32));
    let odd = butterfly(odd);
    [
        even[0], odd[0], even[1], odd[1], even[2], odd[2], even[3], odd[3],
    ]
}

/// `DCT1DImpl<4>`, the half-size DCT [`dct8`] recurses into.
fn dct4(m: [f32; 4]) -> [f32; 4] {
    /// `WcMultipliers<4>`, `double` literals narrowed.
    const WC4: [f64; 2] = [0.541_196_100_146_197, 1.306_562_964_876_376_4];
    let (a, b) = (m[0] + m[3], m[1] + m[2]);
    let (c, d) = ((m[0] - m[3]) * WC4[0] as f32, (m[1] - m[2]) * WC4[1] as f32);
    let odd = butterfly([c + d, c - d]);
    [a + b, odd[0], a - b, odd[1]]
}

/// jpegli's `B<N>` step: `x[0] = x[0]·√2 + x[1]` (fused), then `x[i] += x[i + 1]` upward.
fn butterfly<const N: usize>(mut x: [f32; N]) -> [f32; N] {
    const SQRT2: f32 = 1.414_213_562_37;
    x[0] = x[0].mul_add(SQRT2, x[1]);
    for i in 1..N - 1 {
        x[i] += x[i + 1];
    }
    x
}

/// `TransformFromPixels`: the 2-D DCT of a row-major block of samples, each pass scaled by ⅛,
/// columns first; the result is natural order, its DC the block mean.
fn dct8x8(pixels: &[f32; 64]) -> [f32; 64] {
    let mut columns = [[0.0f32; 8]; 8]; // columns[v][x]
    for x in 0..8 {
        let d = dct8(std::array::from_fn(|y| pixels[y * 8 + x]));
        for (row, &value) in columns.iter_mut().zip(&d) {
            row[x] = value * 0.125;
        }
    }
    let mut out = [0.0f32; 64];
    for (v, row) in columns.iter().enumerate() {
        for (u, value) in dct8(*row).into_iter().enumerate() {
            out[v * 8 + u] = value * 0.125;
        }
    }
    out
}

/// `ComputeCoefficientBlock`: quantizes a block's `dct` with the multipliers `qmc` (`8 / Q`),
/// zeroing an AC coefficient whose quantized magnitude is below the zero-bias threshold
/// `offset[k] + mul[k] · aq` and rounding the rest half to even; DC is centred by 128 and rounded
/// half away from zero. jpegli's DC also has a threshold against the previous block's DC, but its
/// offset and multiplier are zero in every table, so it never fires and is not reproduced.
fn quantize(dct: &[f32; 64], qmc: &[f32; 64], aq: f32, zero_bias: &ZeroBias) -> [i32; 64] {
    std::array::from_fn(|k| {
        if k == 0 {
            return ((dct[0] - 128.0) * qmc[0]).round() as i32;
        }
        let q = dct[k] * qmc[k];
        let threshold = zero_bias.offset[k] + zero_bias.mul[k] * aq;
        if q.abs() >= threshold {
            q.round_ties_even() as i32
        } else {
            0
        }
    })
}

/// One component of a jpegli-quantized frame: its sampling factors and the table it reads.
#[derive(Debug, Clone, Copy)]
pub(super) struct ComponentSpec<'a> {
    /// `(Hi, Vi)`.
    pub(super) sampling: (usize, usize),
    /// The DQT destination it reads.
    pub(super) tq: usize,
    /// Its quantization table, natural order.
    pub(super) table: &'a [u16; 64],
}

/// The quantized coefficients of every block of one component's MCU-padded block grid: `stride`
/// blocks per row, row-major, natural order. Blocks past the component's own extent (the MCU
/// padding, which the decoded image never shows) are quantized from the replicated edge at the
/// strength of the nearest luma block the image covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockCoefficients {
    /// Blocks per row.
    pub(crate) stride: usize,
    /// The blocks.
    pub(crate) blocks: Vec<[i32; 64]>,
}

/// A frame's geometry as jpegli lays it out: the image size, the largest sampling factors (the
/// luma component's), and the MCU grid that pads it.
#[derive(Debug, Clone, Copy)]
struct Geometry {
    width: usize,
    max_h: usize,
    max_v: usize,
    mcus_x: usize,
    mcus_y: usize,
}

impl Geometry {
    fn new((width, height): (usize, usize), (max_h, max_v): (usize, usize)) -> Self {
        Self {
            width,
            max_h,
            max_v,
            mcus_x: width.div_ceil(8 * max_h),
            mcus_y: height.div_ceil(8 * max_v),
        }
    }

    /// The full-resolution planes' padded size, whole iMCUs (`xsize_blocks · 8` by
    /// `ysize_blocks · 8`).
    fn padded(self) -> (usize, usize) {
        (self.mcus_x * self.max_h * 8, self.mcus_y * self.max_v * 8)
    }

    /// The luma component's own blocks per row (`width_in_blocks`), the quant field's width.
    fn luma_blocks(self) -> usize {
        self.width.div_ceil(8)
    }
}

/// Quantizes every block of one component's MCU grid: its full-resolution `plane` downsampled
/// to `spec`'s sampling, each block thresholded by `zero_bias` at the strength `field` gives it.
fn component(
    geometry: Geometry,
    plane: FloatPlane,
    spec: &ComponentSpec<'_>,
    field: &[f32],
    zero_bias: &ZeroBias,
) -> BlockCoefficients {
    let (h, v) = spec.sampling;
    let hf = geometry.max_h / h;
    let plane = plane.downsample(hf, geometry.max_v / v);
    let qmc: [f32; 64] = std::array::from_fn(|k| 8.0 / f32::from(spec.table[k]));
    let stride = geometry.mcus_x * h;
    let luma_blocks = geometry.luma_blocks();
    let blocks = (0..stride * geometry.mcus_y * v)
        .map(|i| {
            let (bx, by) = (i % stride, i / stride);
            // `ProcessiMCURow` reads the field at the iMCU's own row of luma blocks (`iy` into
            // it) and at luma column `bx · h_factor`. The field has a row for every block row of
            // the padded frame but a column only for each luma block the image covers, so the
            // column is clamped: only a luma MCU-padding block lies past it, and it takes its
            // row's last strength (a padding block's coding is the encoder's free choice, and
            // jpegli codes none from the field).
            let row = by / v * geometry.max_v + by % v;
            let aq = field[row * luma_blocks + (bx * hf).min(luma_blocks - 1)];
            quantize(&dct8x8(&plane.block(bx, by)), &qmc, aq, zero_bias)
        })
        .collect();
    BlockCoefficients { stride, blocks }
}

/// jpegli's adaptive-quantization pipeline over a `width × height` grayscale frame quantized by
/// `spec`: the [`BlockCoefficients`] of its one component.
pub(super) fn gray_coefficients(
    samples: &[u8],
    dims: (usize, usize),
    spec: ComponentSpec<'_>,
) -> BlockCoefficients {
    let geometry = Geometry::new(dims, spec.sampling);
    let plane = FloatPlane::gray(samples, dims, geometry.padded());
    let field = quant_field(&plane, geometry.luma_blocks(), spec.table[1]);
    component(geometry, plane, &spec, &field, &ZeroBias::gray())
}

/// jpegli's adaptive-quantization pipeline over a `width × height` RGB frame coded as YCbCr whose
/// components are `specs` (Y first, at the largest sampling factors): each component's
/// [`BlockCoefficients`]. `tables` are the DQT tables (by destination) the zero-bias distance is
/// inferred from, and `transfer` the input transfer that scaled them.
pub(super) fn ycbcr_coefficients(
    rgb: &[u8],
    dims: (usize, usize),
    specs: [ComponentSpec<'_>; 3],
    tables: &[[u16; 64]],
    transfer: gamut_color::TransferCharacteristics,
) -> [BlockCoefficients; 3] {
    let geometry = Geometry::new(dims, specs[0].sampling);
    let distance = quant_vals_to_distance(tables, &specs.map(|s| s.tq), transfer);
    let [y, cb, cr] = FloatPlane::ycbcr(rgb, dims, geometry.padded());
    let field = quant_field(&y, geometry.luma_blocks(), specs[0].table[1]);
    let code = |c: usize, plane| {
        component(
            geometry,
            plane,
            &specs[c],
            &field,
            &ZeroBias::ycbcr(c, distance),
        )
    };
    [code(0, y), code(1, cb), code(2, cr)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_log2f_reduces_by_the_exponent_and_is_its_rational_at_one() {
        // At 1 the reduced argument is 0, so the value is the constant terms' quotient P0/Q0.
        assert_eq!(
            fast_log2f(1.0),
            -1.850_383_340_051_831e-6 / 9.903_281_427_759_072e-1
        );
        // Powers of two outside [2/3, 4/3) go through the range reduction; jpegli's L1 error
        // bound is about 3.9e-6.
        for (x, log) in [(8.0, 3.0), (0.25, -2.0), (1024.0, 10.0)] {
            assert!((fast_log2f(x) - log).abs() < 1e-5, "{x}");
        }
    }

    #[test]
    fn ratio_of_derivatives_at_zero_is_jpeglis_offset_quotient() {
        // `kVOffset / kNumOffset` from adaptive_quantization.cc's literals, in f64: at v = 0
        // both cubic terms vanish.
        let scaling = 255.0f64;
        let v_offset = (7.146_724_700_03 * 0.693_147_181 + 0.01) * scaling;
        let num_offset = 0.01 * scaling * scaling;
        let ratio = f64::from(ratio_of_derivatives(0.0, false));
        assert!(
            (ratio / (v_offset / num_offset) - 1.0).abs() < 1e-6,
            "{ratio}"
        );
    }

    #[test]
    fn quantize_keeps_a_coefficient_at_its_threshold_and_rounds_as_jpegli() {
        // Unit multipliers, so each quantized value is the DCT value itself.
        let qmc = [1.0f32; 64];
        let zero_bias = ZeroBias {
            offset: [0.75; 64],
            mul: [0.25; 64],
        };
        let mut dct = [0.0f32; 64];
        dct[0] = 128.0 + 2.5; // DC: centred by 128, rounded half away from zero.
        dct[1] = 1.0; // exactly the threshold 0.75 + 0.25 · 1: kept.
        dct[2] = -0.99; // just under it: zeroed.
        dct[3] = 2.5; // an AC tie rounds to even.
        dct[4] = -3.5;
        let q = quantize(&dct, &qmc, 1.0, &zero_bias);
        assert_eq!(q[..5], [3, 1, 0, 2, -4]);
        // A zero strength leaves the offset alone as the threshold.
        assert_eq!(quantize(&dct, &qmc, 0.0, &zero_bias)[2], -1);
    }
}

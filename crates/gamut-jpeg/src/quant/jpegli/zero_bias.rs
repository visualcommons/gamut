//! jpegli's per-coefficient zero-bias thresholds (issue #1307): what `InitQuantizer` stores in
//! `zero_bias_offset` and `zero_bias_mul` when adaptive quantization is on, and the distance
//! `QuantValsToDistance` infers from the written tables to choose them.
//!
//! Transcribed from libjxl v0.11.2 `lib/jpegli/quant.cc` (`kZeroBiasMulYCbCrLQ`,
//! `kZeroBiasMulYCbCrHQ`, `kZeroBiasOffsetYCbCrDC`, `kZeroBiasOffsetYCbCrAC`, `ScaleToDistance`,
//! `QuantValsToDistance`, `InitQuantizer`), vendored and hashed in `references/jpegli/`. Every
//! literal here carries jpegli's `f` suffix, so each is an `f32` written verbatim.

use gamut_color::TransferCharacteristics;

use super::{
    JPEGLI_BASE_YCBCR, JPEGLI_DIST0, JPEGLI_EXPONENT, JPEGLI_GLOBAL_SCALE_YCBCR,
    jpegli_transfer_scale,
};

/// `kZeroBiasMulYCbCrLQ`: the Y, Cb and Cr zero-bias multipliers at distance 3 and above, natural
/// order.
#[rustfmt::skip]
const ZERO_BIAS_MUL_LQ: [[f32; 64]; 3] = [
    [
        0.0000, 0.0568, 0.3880, 0.6190, 0.6190, 0.4490, 0.4490, 0.6187,
        0.0568, 0.5829, 0.6189, 0.6190, 0.6190, 0.7190, 0.6190, 0.6189,
        0.3880, 0.6189, 0.6190, 0.6190, 0.6190, 0.6190, 0.6187, 0.6100,
        0.6190, 0.6190, 0.6190, 0.6190, 0.5890, 0.3839, 0.7160, 0.6190,
        0.6190, 0.6190, 0.6190, 0.5890, 0.6190, 0.3880, 0.5860, 0.4790,
        0.4490, 0.7190, 0.6190, 0.3839, 0.3880, 0.6190, 0.6190, 0.6190,
        0.4490, 0.6190, 0.6187, 0.7160, 0.5860, 0.6190, 0.6204, 0.6190,
        0.6187, 0.6189, 0.6100, 0.6190, 0.4790, 0.6190, 0.6190, 0.3480,
    ],
    [
        0.0000, 1.1640, 0.9373, 1.1319, 0.8016, 0.9136, 1.1530, 0.9430,
        1.1640, 0.9188, 0.9160, 1.1980, 1.1830, 0.9758, 0.9430, 0.9430,
        0.9373, 0.9160, 0.8430, 1.1720, 0.7083, 0.9430, 0.9430, 0.9430,
        1.1319, 1.1980, 1.1720, 1.1490, 0.8547, 0.9430, 0.9430, 0.9430,
        0.8016, 1.1830, 0.7083, 0.8547, 0.9430, 0.9430, 0.9430, 0.9430,
        0.9136, 0.9758, 0.9430, 0.9430, 0.9430, 0.9430, 0.9430, 0.9430,
        1.1530, 0.9430, 0.9430, 0.9430, 0.9430, 0.9430, 0.9430, 0.9480,
        0.9430, 0.9430, 0.9430, 0.9430, 0.9430, 0.9430, 0.9480, 0.9430,
    ],
    [
        0.0000, 1.3190, 0.4308, 0.4460, 0.0661, 0.0660, 0.2660, 0.2960,
        1.3190, 0.3280, 0.3093, 0.0750, 0.0505, 0.1594, 0.3060, 0.2113,
        0.4308, 0.3093, 0.3060, 0.1182, 0.0500, 0.3060, 0.3915, 0.2426,
        0.4460, 0.0750, 0.1182, 0.0512, 0.0500, 0.2130, 0.3930, 0.1590,
        0.0661, 0.0505, 0.0500, 0.0500, 0.3055, 0.3360, 0.5148, 0.5403,
        0.0660, 0.1594, 0.3060, 0.2130, 0.3360, 0.5060, 0.5874, 0.3060,
        0.2660, 0.3060, 0.3915, 0.3930, 0.5148, 0.5874, 0.3060, 0.3060,
        0.2960, 0.2113, 0.2426, 0.1590, 0.5403, 0.3060, 0.3060, 0.3060,
    ],
];

/// `kZeroBiasMulYCbCrHQ`: the Y, Cb and Cr zero-bias multipliers at distance 1 and below, natural
/// order.
#[rustfmt::skip]
const ZERO_BIAS_MUL_HQ: [[f32; 64]; 3] = [
    [
        0.0000, 0.0044, 0.2521, 0.6547, 0.8161, 0.6130, 0.8841, 0.8155,
        0.0044, 0.6831, 0.6553, 0.6295, 0.7848, 0.7843, 0.8474, 0.7836,
        0.2521, 0.6553, 0.7834, 0.7829, 0.8161, 0.8072, 0.7743, 0.9242,
        0.6547, 0.6295, 0.7829, 0.8654, 0.7829, 0.6986, 0.7818, 0.7726,
        0.8161, 0.7848, 0.8161, 0.7829, 0.7471, 0.7827, 0.7843, 0.7653,
        0.6130, 0.7843, 0.8072, 0.6986, 0.7827, 0.7848, 0.9508, 0.7653,
        0.8841, 0.8474, 0.7743, 0.7818, 0.7843, 0.9508, 0.7839, 0.8437,
        0.8155, 0.7836, 0.9242, 0.7726, 0.7653, 0.7653, 0.8437, 0.7819,
    ],
    [
        0.0000, 1.0816, 1.0556, 1.2876, 1.1554, 1.1567, 1.8851, 0.5488,
        1.0816, 1.1537, 1.1850, 1.0712, 1.1671, 2.0719, 1.0544, 1.4764,
        1.0556, 1.1850, 1.2870, 1.1981, 1.8181, 1.2618, 1.0564, 1.1191,
        1.2876, 1.0712, 1.1981, 1.4753, 2.0609, 1.0564, 1.2645, 1.0564,
        1.1554, 1.1671, 1.8181, 2.0609, 0.7324, 1.1163, 0.8464, 1.0564,
        1.1567, 2.0719, 1.2618, 1.0564, 1.1163, 1.0040, 1.0564, 1.0564,
        1.8851, 1.0544, 1.0564, 1.2645, 0.8464, 1.0564, 1.0564, 1.0564,
        0.5488, 1.4764, 1.1191, 1.0564, 1.0564, 1.0564, 1.0564, 1.0564,
    ],
    [
        0.0000, 0.5392, 0.6659, 0.8968, 0.6829, 0.6328, 0.5802, 0.4836,
        0.5392, 0.6746, 0.6760, 0.6102, 0.6015, 0.6958, 0.7327, 0.4897,
        0.6659, 0.6760, 0.6957, 0.6543, 0.4396, 0.6330, 0.7081, 0.2583,
        0.8968, 0.6102, 0.6543, 0.5913, 0.6457, 0.5828, 0.5139, 0.3565,
        0.6829, 0.6015, 0.4396, 0.6457, 0.5633, 0.4263, 0.6371, 0.5949,
        0.6328, 0.6958, 0.6330, 0.5828, 0.4263, 0.2847, 0.2909, 0.6629,
        0.5802, 0.7327, 0.7081, 0.5139, 0.6371, 0.2909, 0.6644, 0.6644,
        0.4836, 0.4897, 0.2583, 0.3565, 0.5949, 0.6629, 0.6644, 0.6644,
    ],
];

/// `kZeroBiasOffsetYCbCrAC`: the Y, Cb and Cr zero-bias offset of every AC coefficient. The DC
/// offset (`kZeroBiasOffsetYCbCrDC`) is `0.0f` for all three, as is every DC multiplier above.
const ZERO_BIAS_OFFSET_AC: [f32; 3] = [0.59082, 0.58146, 0.57988];

/// The multiplier and offset `InitQuantizer` gives every AC coefficient of a frame that is not
/// YCbCr (grayscale here): `0.5f` each, `0.0f` at DC.
const ZERO_BIAS_DEFAULT: f32 = 0.5;

/// The distance below which `InitQuantizer` takes the HQ multipliers alone (`kDistHQ`).
const DIST_HQ: f32 = 1.0;

/// The distance from which `InitQuantizer` takes the LQ multipliers alone (`kDistLQ`).
const DIST_LQ: f32 = 3.0;

/// `QuantValsToDistance`'s `kDistMax`: the bound standing for "unconstrained".
const DIST_MAX: f32 = 10000.0;

/// One component's zero-bias threshold: a coefficient whose quantized magnitude `|c / q|` is
/// below `offset[k] + aq · mul[k]` is coded as zero, `aq` being the block's adaptive-quantization
/// strength.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ZeroBias {
    /// `zero_bias_offset[c]`, natural order.
    pub(crate) offset: [f32; 64],
    /// `zero_bias_mul[c]`, natural order.
    pub(crate) mul: [f32; 64],
}

impl ZeroBias {
    /// A grayscale frame's thresholds (`InitQuantizer`'s default for every frame that is not
    /// YCbCr): `0.5 + 0.5 · aq` for every AC coefficient, zero at DC.
    pub(crate) fn gray() -> Self {
        let ac = std::array::from_fn(|k| if k == 0 { 0.0 } else { ZERO_BIAS_DEFAULT });
        Self {
            offset: ac,
            mul: ac,
        }
    }

    /// The YCbCr component `c`'s thresholds at the frame's inferred `distance`: the LQ and HQ
    /// multipliers mixed linearly between distances 1 and 3 (`mix0 · LQ + mix1 · HQ`, evaluated
    /// as jpegli's scalar `float` expression), and the component's AC offset.
    pub(crate) fn ycbcr(c: usize, distance: f32) -> Self {
        let mix0 = ((distance - DIST_HQ) / (DIST_LQ - DIST_HQ)).clamp(0.0, 1.0);
        let mix1 = 1.0 - mix0;
        Self {
            offset: std::array::from_fn(|k| if k == 0 { 0.0 } else { ZERO_BIAS_OFFSET_AC[c] }),
            mul: std::array::from_fn(|k| {
                mix0 * ZERO_BIAS_MUL_LQ[c][k] + mix1 * ZERO_BIAS_MUL_HQ[c][k]
            }),
        }
    }
}

/// `ScaleToDistance`: the inverse of `DistanceToScale` at natural position `k` — linear below
/// [`JPEGLI_DIST0`], above it the smaller of `2 · scale` and `1.5^(1 − 1/e) · scale^(1/e)`.
/// `1/e` and `1.5^(1 − 1/e)` are evaluated in `f64` and narrowed, as jpegli's `1.0 / kExponent[k]`
/// and `std::pow(kDist0, 1.0 - exp)` are; `scale^(1/e)` is `float` `std::pow`.
fn scale_to_distance(scale: f32, k: usize) -> f32 {
    if scale < JPEGLI_DIST0 {
        return scale;
    }
    let exp = (1.0 / f64::from(JPEGLI_EXPONENT[k])) as f32;
    let mul = f64::from(JPEGLI_DIST0).powf(1.0 - f64::from(exp)) as f32;
    (2.0 * scale).min(mul * scale.powf(exp))
}

/// `QuantValsToDistance` for a baseline (`force_baseline`, entries capped at 255) YCbCr frame:
/// the distance jpegli infers from the tables its components read, `tables[tq[c]]` for component
/// `c`, against `kBaseQuantMatrixYCbCr[tq[c]]` and the YCbCr global scale with the `transfer`
/// factor (not the 4:2:0 factor, which `QuantValsToDistance` omits).
///
/// Every entry narrows the interval of distances that would round to it; the result is the
/// interval's midpoint, or its one finite end when the other is unconstrained.
pub(crate) fn quant_vals_to_distance(
    tables: &[[u16; 64]],
    tq: &[usize],
    transfer: TransferCharacteristics,
) -> f32 {
    let global_scale = JPEGLI_GLOBAL_SCALE_YCBCR * jpegli_transfer_scale(transfer);
    let (mut dist_min, mut dist_max) = (0.0f32, DIST_MAX);
    for &t in tq {
        for k in 0..64 {
            let invq = 1.0 / JPEGLI_BASE_YCBCR[t][k] as f32 / global_scale;
            let qval = tables[t][k];
            let dmin = if qval > 1 {
                scale_to_distance((f32::from(qval) - 0.5) * invq, k)
            } else {
                0.0
            };
            let dmax = if qval < 255 {
                scale_to_distance((f32::from(qval) + 0.5) * invq, k)
            } else {
                DIST_MAX
            };
            if dmin <= dist_max {
                dist_min = dist_min.max(dmin);
            }
            if dmax >= dist_min {
                dist_max = dist_max.min(dmax);
            }
        }
    }
    if dist_min == 0.0 {
        dist_max
    } else if dist_max == DIST_MAX {
        dist_min
    } else {
        0.5 * (dist_min + dist_max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_to_distance_is_linear_to_the_knee_and_capped_at_twice_the_scale() {
        for k in 0..64 {
            assert_eq!(scale_to_distance(1.0, k), 1.0, "{k}");
        }
        // The knee itself takes the power law (`scale < kDist0` is false there), whose f32
        // evaluation at k = 11 (exponent 0.87) lands one step below 1.5.
        assert_eq!(scale_to_distance(1.5, 11), 1.5f32.next_down());
        // At k = 1 (exponent 0.51) the power law outgrows the scale; `2 · scale` caps it.
        assert_eq!(scale_to_distance(100.0, 1), 200.0);
    }

    /// The upper (`qval + 0.5`) or lower (`qval - 0.5`) distance one table entry allows.
    fn entry_bound(qval: f32, k: usize) -> f32 {
        let invq = 1.0 / JPEGLI_BASE_YCBCR[0][k] as f32 / JPEGLI_GLOBAL_SCALE_YCBCR;
        scale_to_distance(qval * invq, k)
    }

    #[test]
    fn quant_vals_to_distance_leaves_the_end_a_saturated_entry_cannot_bound_open() {
        let sdr = TransferCharacteristics::Srgb;
        // An entry of 1 bounds the distance only from above: the result is the tightest upper end.
        let ones = quant_vals_to_distance(&[[1; 64]], &[0], sdr);
        let upper = (0..64)
            .map(|k| entry_bound(1.5, k))
            .fold(DIST_MAX, f32::min);
        assert_eq!(ones, upper);
        // An entry of 255 (the baseline cap) bounds it only from below: the tightest lower end.
        let capped = quant_vals_to_distance(&[[255; 64]], &[0], sdr);
        let lower = (0..64).map(|k| entry_bound(254.5, k)).fold(0.0, f32::max);
        assert_eq!(capped, lower);
    }
}

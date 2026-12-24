//! VP8 dequantization (RFC 6386 §9.6, §14.1).
//!
//! The frame header carries a base quantizer index plus per-plane deltas
//! ([`QuantIndices`](super::header::QuantIndices)); this module maps those indices through the fixed
//! DC/AC lookup tables to the six per-plane dequant factors (Y1 DC/AC, Y2 DC/AC, UV DC/AC) used
//! during reconstruction, and provides the matching forward quantization for the encoder.
//!
//! The lookup tables are RFC 6386 §14.1 (`dc_qlookup` / `ac_qlookup`); the factor scaling and
//! clamping (Y2 DC ×2, Y2 AC ×155/100 floored at 8, UV DC capped at 132, every index clamped to
//! `0..=127`) is the dixie `dequant_init` reference (§20.4). Dequant products are stored as 16-bit
//! signed integers, as the spec mandates. Tracked in `../STATUS.md` section L.

use gamut_dsp::math::round_div_nearest;

use super::header::QuantIndices;

/// `QINDEX_RANGE`: the number of quantizer indices (RFC 6386 §14.1).
const QINDEX_RANGE: usize = 128;

/// DC dequantization factors indexed by quantizer index (RFC 6386 §14.1 `dc_qlookup`).
#[rustfmt::skip]
const DC_QLOOKUP: [i16; QINDEX_RANGE] = [
      4,   5,   6,   7,   8,   9,  10,  10,  11,  12,  13,  14,  15,
     16,  17,  17,  18,  19,  20,  20,  21,  21,  22,  22,  23,  23,
     24,  25,  25,  26,  27,  28,  29,  30,  31,  32,  33,  34,  35,
     36,  37,  37,  38,  39,  40,  41,  42,  43,  44,  45,  46,  46,
     47,  48,  49,  50,  51,  52,  53,  54,  55,  56,  57,  58,  59,
     60,  61,  62,  63,  64,  65,  66,  67,  68,  69,  70,  71,  72,
     73,  74,  75,  76,  76,  77,  78,  79,  80,  81,  82,  83,  84,
     85,  86,  87,  88,  89,  91,  93,  95,  96,  98, 100, 101, 102,
    104, 106, 108, 110, 112, 114, 116, 118, 122, 124, 126, 128, 130,
    132, 134, 136, 138, 140, 143, 145, 148, 151, 154, 157,
];

/// AC dequantization factors indexed by quantizer index (RFC 6386 §14.1 `ac_qlookup`).
#[rustfmt::skip]
const AC_QLOOKUP: [i16; QINDEX_RANGE] = [
      4,   5,   6,   7,   8,   9,  10,  11,  12,  13,  14,  15,  16,
     17,  18,  19,  20,  21,  22,  23,  24,  25,  26,  27,  28,  29,
     30,  31,  32,  33,  34,  35,  36,  37,  38,  39,  40,  41,  42,
     43,  44,  45,  46,  47,  48,  49,  50,  51,  52,  53,  54,  55,
     56,  57,  58,  60,  62,  64,  66,  68,  70,  72,  74,  76,  78,
     80,  82,  84,  86,  88,  90,  92,  94,  96,  98, 100, 102, 104,
    106, 108, 110, 112, 114, 116, 119, 122, 125, 128, 131, 134, 137,
    140, 143, 146, 149, 152, 155, 158, 161, 164, 167, 170, 173, 177,
    181, 185, 189, 193, 197, 201, 205, 209, 213, 217, 221, 225, 229,
    234, 239, 245, 249, 254, 259, 264, 269, 274, 279, 284,
];

/// Clamps a quantizer index to the valid range `0..=127` (dixie `clamp_q`).
fn clamp_q(q: i32) -> usize {
    q.clamp(0, (QINDEX_RANGE - 1) as i32) as usize
}

/// DC dequant factor for quantizer index `q` (after clamping).
fn dc_q(q: i32) -> i16 {
    DC_QLOOKUP[clamp_q(q)]
}

/// AC dequant factor for quantizer index `q` (after clamping).
fn ac_q(q: i32) -> i16 {
    AC_QLOOKUP[clamp_q(q)]
}

/// The six dequantization factors for one quantizer state (RFC 6386 §14.1): DC and AC for each of the
/// Y1 (luma), Y2 (luma-DC WHT), and UV (chroma) planes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuantFactors {
    /// Y1 (luma) DC factor.
    pub y1_dc: i16,
    /// Y1 (luma) AC factor.
    pub y1_ac: i16,
    /// Y2 (luma-DC WHT) DC factor (`dc_q ×2`).
    pub y2_dc: i16,
    /// Y2 (luma-DC WHT) AC factor (`ac_q ×155/100`, floored at 8).
    pub y2_ac: i16,
    /// UV (chroma) DC factor (`dc_q`, capped at 132).
    pub uv_dc: i16,
    /// UV (chroma) AC factor.
    pub uv_ac: i16,
}

impl QuantFactors {
    /// Derives the six factors from a base quantizer index `base_q` (the segment-adjusted `q_index`;
    /// pass `i32::from(indices.y_ac)` when segmentation is disabled) and the per-plane deltas in
    /// `indices`, following the dixie `dequant_init` scaling and clamping rules (RFC 6386 §14.1).
    #[must_use]
    pub fn new(base_q: i32, indices: &QuantIndices) -> Self {
        let y2_ac = (i32::from(ac_q(base_q + i32::from(indices.y2_ac_delta))) * 155 / 100).max(8);
        let uv_dc = dc_q(base_q + i32::from(indices.uv_dc_delta)).min(132);
        Self {
            y1_dc: dc_q(base_q + i32::from(indices.y_dc_delta)),
            y1_ac: ac_q(base_q),
            y2_dc: dc_q(base_q + i32::from(indices.y2_dc_delta)) * 2,
            y2_ac: y2_ac as i16,
            uv_dc,
            uv_ac: ac_q(base_q + i32::from(indices.uv_ac_delta)),
        }
    }

    /// Derives the factors for a frame with segmentation disabled, using `indices.y_ac` as the base
    /// quantizer index.
    #[cfg(test)]
    #[must_use]
    pub fn for_frame(indices: &QuantIndices) -> Self {
        Self::new(i32::from(indices.y_ac), indices)
    }
}

/// Computed loop-filter levels below this are coded as `0` (libwebp's `FSTRENGTH_CUTOFF`): so weak
/// a filter has close to no visible effect, and skipping it saves the decoder the pass.
const FILTER_LEVEL_CUTOFF: i32 = 2;

/// The loop-filter level libwebp's `SetupFilterStrength` (`src/enc/quant_enc.c`) gives a segment
/// coded at `quant_index` with complexity `beta` (`0..=255`, the segment's place between the
/// frame's least and most textured, `SetSegmentAlphas`) at filter `strength` (`0..=100`,
/// saturating; libwebp's `filter_strength`, default `60`).
///
/// The quantizer's AC step, quartered, is the edge step the filter must at least smooth; it is
/// scaled by `5·strength` and divided by `256 + beta`, so flatter segments filter more gently, then
/// clipped to the 6-bit level with anything under [`FILTER_LEVEL_CUTOFF`] turned off.
///
/// libwebp maps that step through `VP8FilterStrengthFromDelta(sharpness, step)`, but it does so
/// while the encoder's filter header still holds `ResetFilterHeader`'s sharpness `0` — the
/// configured `filter_sharpness` is installed only afterwards, and a single-pass encode never runs
/// this again — and the sharpness-`0` row of that table is the identity clipped to `63`. So the
/// level is `min(step, 63)` scaled, and sharpness reaches only the frame header, where it moves the
/// decoder's interior-edge limits (RFC 6386 §15.4), never the level.
#[must_use]
pub fn filter_level(quant_index: u8, beta: u8, strength: u8) -> u8 {
    let step = (i32::from(ac_q(i32::from(quant_index))) >> 2).min(63);
    let f = step * 5 * i32::from(strength.min(100)) / (256 + i32::from(beta));
    if f < FILTER_LEVEL_CUTOFF {
        0
    } else {
        f.min(63) as u8
    }
}

/// Dequantizes a coefficient `level` by a dequant `factor`, stored as a 16-bit signed integer
/// (RFC 6386 §14.1): the product wraps to 16 bits exactly as the reference does.
#[must_use]
pub fn dequantize(level: i16, factor: i16) -> i16 {
    (i32::from(level) * i32::from(factor)) as i16
}

/// Forward-quantizes a transform `coeff` by a dequant `factor`, rounding to the nearest level (ties
/// away from zero). Reconstruction re-derives residue through [`dequantize`], so any rounding yields
/// bit-exact recon; nearest minimizes the reconstruction error.
#[must_use]
pub fn quantize(coeff: i16, factor: i16) -> i16 {
    debug_assert!(factor > 0, "dequant factor is always >= 4");
    round_div_nearest(i32::from(coeff), i32::from(factor)) as i16
}

/// libwebp's sharpening weights (`kFreqSharpening`, `src/enc/quant_enc.c`), raster order: the
/// share of the quantizer step, in 2048ths, added to a luma AC magnitude before it is quantized, so
/// that high frequencies survive slightly longer.
const FREQ_SHARPENING: [u32; 16] = [
    0, 30, 60, 90, 30, 60, 90, 90, 60, 90, 90, 90, 90, 90, 90, 90,
];

/// Which block kind a [`QuantMatrix`] quantizes (libwebp's `ExpandMatrix` type): it fixes the
/// rounding bias and whether magnitudes are sharpened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatrixKind {
    /// Luma blocks, with or without their DC.
    Luma,
    /// The luma-DC (Y2) block.
    LumaDc,
    /// Chroma blocks.
    Chroma,
}

impl MatrixKind {
    /// The `[dc, ac]` rounding biases in 256ths of a level (`kBiasMatrices`). All are below 128, a
    /// **dead zone**: a coefficient just above the halfway mark rounds down, which costs a little
    /// distortion and often saves its token. The rate–distortion search these feed can veto the
    /// choices where that hurts.
    const fn bias(self) -> [u32; 2] {
        match self {
            Self::Luma => [96, 110],
            Self::LumaDc => [96, 108],
            Self::Chroma => [110, 115],
        }
    }
}

/// The forward quantizer of one block kind at one quantizer index (libwebp's `VP8Matrix`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuantMatrix {
    /// Dequantization factor per raster position.
    pub factor: [i16; 16],
    /// `2^17 / factor` per raster position (`iq_`), so quantizing multiplies instead of dividing.
    reciprocal: [u32; 16],
    /// Rounding bias per raster position, in 256ths of a level.
    bias: [u32; 16],
    /// Magnitude added per raster position before quantizing.
    pub sharpen: [u16; 16],
}

impl QuantMatrix {
    /// The matrix with the given DC and AC dequantization factors.
    #[must_use]
    pub fn new(dc: i16, ac: i16, kind: MatrixKind) -> Self {
        let [bias_dc, bias_ac] = kind.bias();
        let sharpen = |k: usize| match kind {
            MatrixKind::Luma => (FREQ_SHARPENING[k] * u32::from(ac.unsigned_abs()) / 2048) as u16,
            MatrixKind::LumaDc | MatrixKind::Chroma => 0,
        };
        let mut factor = [ac; 16];
        factor[0] = dc;
        let mut bias = [bias_ac; 16];
        bias[0] = bias_dc;
        Self {
            reciprocal: factor.map(|q| (1 << 17) / u32::from(q.unsigned_abs())),
            factor,
            bias,
            sharpen: core::array::from_fn(sharpen),
        }
    }

    /// The rounded mean factor over the sixteen positions, which the search derives its Lagrange
    /// multipliers from (`ExpandMatrix`'s return value).
    #[must_use]
    pub fn average(&self) -> i64 {
        (self.factor.iter().copied().map(i64::from).sum::<i64>() + 8) / 16
    }

    /// Quantizes the raster-order `coeffs` from position `first` on; earlier levels stay `0`.
    #[must_use]
    pub fn quantize(&self, coeffs: &[i16; 16], first: usize) -> [i16; 16] {
        let mut levels = [0; 16];
        for k in first..16 {
            // The spec defines only dequantization, so the rounding is the encoder's own choice:
            // `floor(magnitude / factor + bias / 256)` in 17-bit fixed point (`QUANTDIV`). A
            // magnitude is under `2^14` (the largest is a Y2 DC of 16320: sixteen luma DCs of 2040,
            // halved by `fwht4x4`) and a reciprocal at most `2^15`, so the product fits. Sharpening
            // alone, under a twentieth of a step, never lifts a zero coefficient.
            let magnitude = u32::from(coeffs[k].unsigned_abs() + self.sharpen[k]);
            let level = (magnitude * self.reciprocal[k] + self.bias[k] * 512) >> 17;
            levels[k] = level as i16 * coeffs[k].signum();
        }
        levels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each kind's matrix at quantizer factors 40/50, against values worked by hand from
    /// `kBiasMatrices` and `kFreqSharpening`.
    #[test]
    fn quant_matrices_carry_libwebps_biases_and_sharpening() {
        let luma = QuantMatrix::new(40, 50, MatrixKind::Luma);
        assert_eq!(
            (luma.factor[0], luma.factor[1], luma.factor[15]),
            (40, 50, 50)
        );
        assert_eq!((luma.bias[0], luma.bias[1], luma.bias[15]), (96, 110, 110));
        assert_eq!(
            luma.sharpen,
            [0, 0, 1, 2, 0, 1, 2, 2, 1, 2, 2, 2, 2, 2, 2, 2]
        );
        // (40 + 15 * 50 + 8) / 16.
        assert_eq!(luma.average(), 49);
        for (kind, bias) in [
            (MatrixKind::LumaDc, [96, 108]),
            (MatrixKind::Chroma, [110, 115]),
        ] {
            let m = QuantMatrix::new(40, 50, kind);
            assert_eq!([m.bias[0], m.bias[1]], bias);
            assert_eq!(m.sharpen, [0; 16]);
        }
    }

    /// The first magnitude that survives at each position, per sign, and `first` leaving the DC
    /// alone.
    #[test]
    fn a_matrix_quantizes_with_a_dead_zone_and_sharpening() {
        let m = QuantMatrix::new(40, 50, MatrixKind::Luma);
        // DC: 1 needs |c| > 40 * 160 / 256 = 25. AC 1 (no sharpening): 50 * 146 / 256 = 28.5.
        // AC 3 (sharpened by 2): |c| + 2 >= 28.5.
        let mut coeffs = [0; 16];
        (coeffs[0], coeffs[1], coeffs[3], coeffs[7]) = (25, 28, 26, -26);
        assert_eq!(m.quantize(&coeffs, 0), [0; 16]);
        (coeffs[0], coeffs[1], coeffs[3], coeffs[7]) = (26, 29, 27, -27);
        let mut want = [0; 16];
        (want[0], want[1], want[3], want[7]) = (1, 1, 1, -1);
        assert_eq!(m.quantize(&coeffs, 0), want);
        want[0] = 0;
        assert_eq!(m.quantize(&coeffs, 1), want);
    }

    fn indices(y_ac: u8) -> QuantIndices {
        QuantIndices {
            y_ac,
            y_dc_delta: 0,
            y2_dc_delta: 0,
            y2_ac_delta: 0,
            uv_dc_delta: 0,
            uv_ac_delta: 0,
        }
    }

    #[test]
    fn lookup_tables_have_expected_shape() {
        assert_eq!(DC_QLOOKUP.len(), 128);
        assert_eq!(AC_QLOOKUP.len(), 128);
        // Boundary values from RFC 6386 §14.1.
        assert_eq!((DC_QLOOKUP[0], DC_QLOOKUP[127]), (4, 157));
        assert_eq!((AC_QLOOKUP[0], AC_QLOOKUP[127]), (4, 284));
        // Both tables are monotonically non-decreasing — a structural check against transcription
        // errors.
        assert!(DC_QLOOKUP.windows(2).all(|w| w[0] <= w[1]));
        assert!(AC_QLOOKUP.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn factors_at_q0_apply_floors() {
        // q=0: dc=4, ac=4. Y2 DC = 4*2 = 8; Y2 AC = max(4*155/100=6, 8) = 8; UV DC = min(4,132) = 4.
        let f = QuantFactors::for_frame(&indices(0));
        assert_eq!(
            f,
            QuantFactors {
                y1_dc: 4,
                y1_ac: 4,
                y2_dc: 8,
                y2_ac: 8,
                uv_dc: 4,
                uv_ac: 4,
            }
        );
    }

    #[test]
    fn factors_at_q127_apply_caps() {
        // q=127: dc=157, ac=284. Y2 DC = 314; Y2 AC = 284*155/100 = 440; UV DC = min(157,132) = 132.
        let f = QuantFactors::for_frame(&indices(127));
        assert_eq!(
            f,
            QuantFactors {
                y1_dc: 157,
                y1_ac: 284,
                y2_dc: 314,
                y2_ac: 440,
                uv_dc: 132,
                uv_ac: 284,
            }
        );
    }

    #[test]
    fn uv_dc_cap_engages_at_high_q() {
        // dc_qlookup first reaches 132 at index 117; for any q >= 117 the UV DC factor is capped.
        for q in [117u8, 120, 127] {
            assert_eq!(QuantFactors::for_frame(&indices(q)).uv_dc, 132);
        }
        // Just below the cap it tracks the table (dc_qlookup[116] = 130).
        assert_eq!(QuantFactors::for_frame(&indices(116)).uv_dc, 130);
    }

    #[test]
    fn y2_ac_floor_engages_at_low_q() {
        // ac_q*155/100 < 8 for q in {0,1}; q=2 gives 6*155/100 = 9.
        assert_eq!(QuantFactors::for_frame(&indices(0)).y2_ac, 8);
        assert_eq!(QuantFactors::for_frame(&indices(1)).y2_ac, 8);
        assert_eq!(QuantFactors::for_frame(&indices(2)).y2_ac, 9);
    }

    #[test]
    fn deltas_are_added_then_clamped() {
        // A positive delta past 127 saturates to the top of the table; a negative delta past 0 to the
        // bottom. Base q=125, +10 -> clamp(135)=127 -> dc[127]=157.
        let mut idx = indices(125);
        idx.y_dc_delta = 10;
        assert_eq!(QuantFactors::new(i32::from(idx.y_ac), &idx).y1_dc, 157);
        let mut idx2 = indices(3);
        idx2.uv_ac_delta = -50;
        assert_eq!(
            QuantFactors::new(i32::from(idx2.y_ac), &idx2).uv_ac,
            AC_QLOOKUP[0]
        );
    }

    /// `SetupFilterStrength` hand-evaluated at its boundaries: the step's `63` cap (q 127's step is
    /// 71) where the level stays under the clip, the level's own `63` clip, the cutoff on both
    /// sides of `2`, the `256 + beta` divisor, and strength saturating at `100`. The encoder's
    /// oracle tests check the same function against libwebp's frame headers.
    #[test]
    fn filter_level_follows_setup_filter_strength() {
        assert_eq!(filter_level(26, 0, 60), 8, "q 26: step 30 >> 2 = 7");
        assert_eq!(filter_level(127, 0, 40), 49, "step capped at 63, not 71");
        assert_eq!(filter_level(127, 0, 100), 63, "level clipped to 63");
        assert_eq!(filter_level(4, 0, 60), 2, "exactly the cutoff is kept");
        assert_eq!(filter_level(4, 0, 50), 0, "under the cutoff is off");
        assert_eq!(
            filter_level(26, 255, 60),
            4,
            "complex segments divide by 511"
        );
        assert_eq!(filter_level(26, 0, 0), 0, "strength 0 turns the filter off");
        assert_eq!(filter_level(26, 0, 255), filter_level(26, 0, 100));
        assert_eq!(filter_level(26, 0, 100), 13);
    }

    #[test]
    fn quantize_dequantize_round_trip_is_near() {
        // Nearest quantization keeps |coeff - dequantize(quantize(coeff))| < factor.
        for &factor in &[4i16, 8, 26, 157, 284, 440] {
            for coeff in [-2000i16, -301, -1, 0, 1, 17, 255, 2000] {
                let level = quantize(coeff, factor);
                let back = dequantize(level, factor);
                assert!(
                    (i32::from(coeff) - i32::from(back)).abs() < i32::from(factor),
                    "coeff={coeff} factor={factor} back={back}"
                );
            }
        }
        assert_eq!(quantize(0, 26), 0);
        assert_eq!(dequantize(0, 26), 0);
    }
}

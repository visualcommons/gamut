//! OKLab transforms and the per-gamut linear-RGB → LMS (`M1`) matrices.
//!
//! OKLab (Björn Ottosson) is reached by `linear_rgb → M1 → cube-root → M2`. The
//! `M2` / `M2⁻¹` cone-response constants and `M1[sRGB]` / `M1⁻¹[sRGB]` are
//! Ottosson's published values; the per-gamut `M1` tables fold each gamut's
//! primaries (and, for ProPhoto, Bradford D50→D65) into the LMS projection — see
//! [`crate::matrix`] for the derivation that verifies them, and
//! `references/color/README.md` for provenance. The way back is
//! `M2⁻¹ → cube → M1⁻¹`, where every `M1⁻¹` but sRGB's published one is the
//! computed inverse of its `M1` table.
//!
//! Tier-1 determinism: the cube root is `std` `f64::cbrt` (signed, correctly
//! rounded), not chromahash's `cbrt_halley`, so results match chromahash's
//! vectors within a small tolerance rather than bit-for-bit.

use crate::linalg::matvec3;
use crate::primaries::RgbGamut;

/// `M2`: cube-root LMS → OKLab `[L, a, b]` (Ottosson).
pub const M2: [[f64; 3]; 3] = [
    [0.2104542553, 0.7936177850, -0.0040720468],
    [1.9779984951, -2.4285922050, 0.4505937099],
    [0.0259040371, 0.7827717662, -0.8086757660],
];

/// `M2⁻¹`: OKLab `[L, a, b]` → cube-root LMS (Ottosson).
pub const M2_INV: [[f64; 3]; 3] = [
    [1.0000000000, 0.3963377774, 0.2158037573],
    [1.0000000000, -0.1055613458, -0.0638541728],
    [1.0000000000, -0.0894841775, -1.2914855480],
];

/// `M1[sRGB]`: linear sRGB → LMS (Ottosson published).
pub const M1_SRGB: [[f64; 3]; 3] = [
    [0.4122214708, 0.5363325363, 0.0514459929],
    [0.2119034982, 0.6806995451, 0.1073969566],
    [0.0883024619, 0.2817188376, 0.6299787005],
];

/// `M1[Display P3]`: linear Display P3 → LMS.
pub const M1_DISPLAY_P3: [[f64; 3]; 3] = [
    [0.4813798544, 0.4621183697, 0.0565017758],
    [0.2288319449, 0.6532168128, 0.1179512422],
    [0.0839457557, 0.2241652689, 0.6918889754],
];

/// `M1[Adobe RGB]`: linear Adobe RGB → LMS.
pub const M1_ADOBE_RGB: [[f64; 3]; 3] = [
    [0.5764322615, 0.3699132211, 0.0536545174],
    [0.2963164739, 0.5916761266, 0.1120073994],
    [0.1234782548, 0.2194986958, 0.6570230494],
];

/// `M1[BT.2020]`: linear BT.2020 → LMS.
pub const M1_BT2020: [[f64; 3]; 3] = [
    [0.6167557872, 0.3601983994, 0.0230458134],
    [0.2651330640, 0.6358393641, 0.0990275718],
    [0.1001026342, 0.2039065194, 0.6959908464],
];

/// `M1[ProPhoto RGB]`: linear ProPhoto RGB → LMS (includes Bradford D50→D65).
pub const M1_PROPHOTO_RGB: [[f64; 3]; 3] = [
    [0.7154484635, 0.3527915480, -0.0682400115],
    [0.2744116551, 0.6677976408, 0.0577907040],
    [0.1097844385, 0.1861982875, 0.7040172740],
];

/// `M1⁻¹[sRGB]`: LMS → linear sRGB (Ottosson published).
pub const M1_INV_SRGB: [[f64; 3]; 3] = [
    [4.0767416621, -3.3077115913, 0.2309699292],
    [-1.2684380046, 2.6097574011, -0.3413193965],
    [-0.0041960863, -0.7034186147, 1.7076147010],
];

// The four tables below are `mat_inv_3x3` of the `M1` table of the same gamut, printed in full
// `f64` precision so that they are that inverse exactly (`inverse_matrices_invert_m1`).

/// `M1⁻¹[Display P3]`: LMS → linear Display P3, the inverse of [`M1_DISPLAY_P3`].
pub const M1_INV_DISPLAY_P3: [[f64; 3]; 3] = [
    [3.1277689868641585, -2.257135795683399, 0.1293668089063044],
    [-1.0910090475240122, 2.4133317585051843, -0.3223227108489401],
    [
        -0.02601081298683476,
        -0.5080413259957557,
        1.5340521389291852,
    ],
];

/// `M1⁻¹[Adobe RGB]`: LMS → linear Adobe RGB, the inverse of [`M1_ADOBE_RGB`].
pub const M1_INV_ADOBE_RGB: [[f64; 3]; 3] = [
    [2.5540368477832156, -1.6219762023850763, 0.06793935443966295],
    [-1.2684380042141277, 2.6097574007409783, -0.3413193962658755],
    [
        -0.056234747113894465,
        -0.5670418341633935,
        1.6232765812205836,
    ],
];

/// `M1⁻¹[BT.2020]`: LMS → linear BT.2020, the inverse of [`M1_BT2020`].
pub const M1_INV_BT2020: [[f64; 3]; 3] = [
    [2.139906735734078, -1.2463895087696895, 0.10648277291097209],
    [-0.8847358625201225, 2.1632309820327533, -0.2784951192963077],
    [
        -0.048573757901177704,
        -0.45450314292733024,
        1.5030769007830576,
    ],
];

/// `M1⁻¹[ProPhoto RGB]`: LMS → linear ProPhoto RGB, the inverse of [`M1_PROPHOTO_RGB`]
/// (so it includes Bradford D65→D50).
pub const M1_INV_PROPHOTO_RGB: [[f64; 3]; 3] = [
    [1.7383551498788175, -0.9879509524808221, 0.2495958025032096],
    [
        -0.7070494262924166,
        1.9343700844722262,
        -0.22732065798637255,
    ],
    [
        -0.08407883424963217,
        -0.3575405971307341,
        1.4416194313446125,
    ],
];

// `RgbGamut` lives in `crate::primaries`; its OKLab projection is defined here, beside the
// matrices it selects.
impl RgbGamut {
    /// The OKLab linear-RGB → LMS (`M1`) matrix for this gamut.
    #[must_use]
    pub fn m1_matrix(self) -> &'static [[f64; 3]; 3] {
        match self {
            RgbGamut::Srgb => &M1_SRGB,
            RgbGamut::DisplayP3 => &M1_DISPLAY_P3,
            RgbGamut::AdobeRgb => &M1_ADOBE_RGB,
            RgbGamut::Bt2020 => &M1_BT2020,
            RgbGamut::ProPhotoRgb => &M1_PROPHOTO_RGB,
        }
    }

    /// The OKLab LMS → linear-RGB (`M1⁻¹`) matrix for this gamut, the inverse of
    /// [`m1_matrix`](Self::m1_matrix).
    #[must_use]
    pub fn m1_inv_matrix(self) -> &'static [[f64; 3]; 3] {
        match self {
            RgbGamut::Srgb => &M1_INV_SRGB,
            RgbGamut::DisplayP3 => &M1_INV_DISPLAY_P3,
            RgbGamut::AdobeRgb => &M1_INV_ADOBE_RGB,
            RgbGamut::Bt2020 => &M1_INV_BT2020,
            RgbGamut::ProPhotoRgb => &M1_INV_PROPHOTO_RGB,
        }
    }
}

/// Convert linear RGB to OKLab using the source `gamut`'s `M1` matrix.
///
/// # Examples
///
/// ```
/// use gamut_color::RgbGamut;
/// use gamut_color::oklab::linear_rgb_to_oklab;
/// // White maps to L≈1 with near-zero chroma.
/// let lab = linear_rgb_to_oklab([1.0, 1.0, 1.0], RgbGamut::Srgb);
/// assert!((lab[0] - 1.0).abs() < 1e-6);
/// assert!(lab[1].abs() < 1e-6 && lab[2].abs() < 1e-6);
/// ```
#[must_use]
pub fn linear_rgb_to_oklab(rgb: [f64; 3], gamut: RgbGamut) -> [f64; 3] {
    let lms = matvec3(gamut.m1_matrix(), rgb);
    // `f64::cbrt` is signed, so slightly-negative LMS (out-of-gamut) is handled.
    let lms_cbrt = [lms[0].cbrt(), lms[1].cbrt(), lms[2].cbrt()];
    matvec3(&M2, lms_cbrt)
}

/// Convert OKLab to linear RGB in `gamut`, the inverse of [`linear_rgb_to_oklab`].
///
/// The result is not clamped: a colour outside `gamut` has components below 0 or above 1. Bring
/// them into `[0, 1]` before applying an encoding curve from [`crate::transfer`]. ProPhoto RGB
/// comes out relative to its own D50 white.
///
/// # Examples
///
/// ```
/// use gamut_color::RgbGamut;
/// use gamut_color::oklab::{linear_rgb_to_oklab, oklab_to_linear_rgb};
/// // The sRGB red primary lies inside BT.2020, so every component is in range there.
/// let lab = linear_rgb_to_oklab([1.0, 0.0, 0.0], RgbGamut::Srgb);
/// let bt2020 = oklab_to_linear_rgb(lab, RgbGamut::Bt2020);
/// for (got, want) in bt2020.iter().zip([0.6274, 0.0691, 0.0164]) {
///     assert!((got - want).abs() < 1e-4);
/// }
/// ```
#[must_use]
pub fn oklab_to_linear_rgb(lab: [f64; 3], gamut: RgbGamut) -> [f64; 3] {
    let c = matvec3(&M2_INV, lab);
    let lms = [c[0] * c[0] * c[0], c[1] * c[1] * c[1], c[2] * c[2] * c[2]];
    matvec3(gamut.m1_inv_matrix(), lms)
}

/// Convert OKLab to **linear sRGB**: [`oklab_to_linear_rgb`] for [`RgbGamut::Srgb`].
///
/// This is the inverse [`gamut_map`](crate::gamut_map) uses to test sRGB gamut membership.
#[must_use]
pub fn oklab_to_linear_srgb(lab: [f64; 3]) -> [f64; 3] {
    oklab_to_linear_rgb(lab, RgbGamut::Srgb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linalg::mat_inv_3x3;

    // The published matrix literals need no relationship tests of their own:
    // `derived_matrices_match_literals` (matrix.rs) re-derives every `M1_*` table element-wise to
    // 1e-7, and the golden vectors below run dense values through `M2` / `M2_INV` / `M1_INV_SRGB`
    // (forward and round-trip) at 1e-9. The other `M1_INV_*` tables are computed here, so they
    // are held to the computation.

    /// Each computed `M1⁻¹` literal is exactly the inverse of its gamut's `M1`: the cofactor
    /// formula is only `+ − × ÷`, which IEEE 754 rounds the same way on every platform.
    #[test]
    fn inverse_matrices_invert_m1() {
        for gamut in [
            RgbGamut::DisplayP3,
            RgbGamut::AdobeRgb,
            RgbGamut::Bt2020,
            RgbGamut::ProPhotoRgb,
        ] {
            let inverse = mat_inv_3x3(gamut.m1_matrix()).expect("M1 is invertible");
            assert_eq!(*gamut.m1_inv_matrix(), inverse, "{gamut:?}");
        }
    }

    /// External oracle: Rec. ITU-R BT.2087 publishes the linear BT.709 → BT.2020 matrix to
    /// four places. Going from sRGB through OKLab into BT.2020 must reproduce its columns.
    #[test]
    fn oklab_to_linear_rgb_reproduces_bt2087() {
        const BT2087_COLUMNS: [[f64; 3]; 3] = [
            [0.6274, 0.0691, 0.0164],
            [0.3293, 0.9195, 0.0880],
            [0.0433, 0.0114, 0.8956],
        ];
        for (channel, want) in BT2087_COLUMNS.iter().enumerate() {
            let mut rgb = [0.0; 3];
            rgb[channel] = 1.0;
            let lab = linear_rgb_to_oklab(rgb, RgbGamut::Srgb);
            let got = oklab_to_linear_rgb(lab, RgbGamut::Bt2020);
            for (g, w) in got.iter().zip(want) {
                assert!((g - w).abs() < 1e-4, "{rgb:?}: got {got:?}, want {want:?}");
            }
        }
    }

    /// Golden vectors transcribed from chromahash `spec/test-vectors/unit-color.json`
    /// (MIT OR Apache-2.0). Tier-1 `std` math agrees with chromahash's `cbrt_halley`
    /// outputs to well within this tolerance (cross-implementation check).
    #[test]
    fn matches_chromahash_color_vectors() {
        struct Case {
            linear_rgb: [f64; 3],
            gamut: RgbGamut,
            oklab: [f64; 3],
            roundtrip_srgb: [f64; 3],
        }
        let cases = [
            Case {
                linear_rgb: [1.0, 1.0, 1.0],
                gamut: RgbGamut::Srgb,
                oklab: [
                    0.9999999934735462,
                    0.00000000008095285553011422,
                    0.00000003727390762708893,
                ],
                roundtrip_srgb: [1.000000069533121, 0.9999999802873053, 0.9999997387154016],
            },
            Case {
                linear_rgb: [0.0, 0.0, 0.0],
                gamut: RgbGamut::Srgb,
                oklab: [0.0, 0.0, 0.0],
                roundtrip_srgb: [0.0, 0.0, 0.0],
            },
            Case {
                linear_rgb: [1.0, 0.0, 0.0],
                gamut: RgbGamut::Srgb,
                oklab: [0.6279553606145517, 0.224863061065974, 0.12584629853073515],
                roundtrip_srgb: [
                    1.000000000403837,
                    -0.000000004965820570718149,
                    -0.00000003046650384752603,
                ],
            },
            Case {
                linear_rgb: [0.0, 1.0, 0.0],
                gamut: RgbGamut::Srgb,
                oklab: [0.8664396115356695, -0.2338875741879084, 0.17949847989672996],
                roundtrip_srgb: [
                    0.0000000727249208493097,
                    0.9999999708281623,
                    -0.00000010005049988492942,
                ],
            },
            Case {
                linear_rgb: [0.0, 0.0, 1.0],
                gamut: RgbGamut::Srgb,
                oklab: [
                    0.4520137183853429,
                    -0.03245698416876397,
                    -0.3115281476783752,
                ],
                roundtrip_srgb: [
                    0.00000000170972649926604,
                    0.000000007498798221261538,
                    0.9999999204714658,
                ],
            },
            Case {
                linear_rgb: [0.5, 0.5, 0.5],
                gamut: RgbGamut::Srgb,
                oklab: [
                    0.7937005208040498,
                    0.00000000006425243670449277,
                    0.00000002958431999378064,
                ],
                roundtrip_srgb: [0.500000034766561, 0.49999999014365226, 0.4999998693577007],
            },
            Case {
                linear_rgb: [1.0, 0.0, 0.0],
                gamut: RgbGamut::DisplayP3,
                oklab: [0.6485740719370451, 0.262041750679711, 0.1450019283152177],
                roundtrip_srgb: [
                    1.2249401729722074,
                    -0.04205695956623478,
                    -0.01963758459561718,
                ],
            },
            Case {
                linear_rgb: [1.0, 0.0, 0.0],
                gamut: RgbGamut::AdobeRgb,
                oklab: [0.7022115941248748, 0.251453301384477, 0.14072772598002087],
                roundtrip_srgb: [
                    1.3983557445296744,
                    -0.000000006902159496724458,
                    -0.0000000426282422139046,
                ],
            },
        ];
        for c in &cases {
            let lab = linear_rgb_to_oklab(c.linear_rgb, c.gamut);
            for (i, (&got, &want)) in lab.iter().zip(c.oklab.iter()).enumerate() {
                assert!(
                    (got - want).abs() < 1e-9,
                    "oklab[{i}] for {:?} {:?}: got {got}, want {want}",
                    c.linear_rgb,
                    c.gamut,
                );
            }
            let rt = oklab_to_linear_srgb(lab);
            for (i, (&got, &want)) in rt.iter().zip(c.roundtrip_srgb.iter()).enumerate() {
                assert!(
                    (got - want).abs() < 1e-9,
                    "roundtrip[{i}] for {:?} {:?}: got {got}, want {want}",
                    c.linear_rgb,
                    c.gamut,
                );
            }
        }
    }
}

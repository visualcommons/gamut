//! ITU-R BT.2446 Method A ([`Bt2446a`]): HDR-to-SDR tone mapping of the luma in a perceptually
//! linearized domain, with a luma-dependent correction of the colour-difference signals, as
//! Report ITU-R BT.2446-1 §4.1 states it (Tables 2 and 3).

use gamut_color::transfer::{BT1886_GAMMA, bt1886_eotf};
use gamut_core::luminance::PQ_PEAK_NITS;
use gamut_core::{Error, Result};

use crate::ToneMapper;

/// Table 2's luma weights, `Y′ = 0.2627R′ + 0.6780G′ + 0.0593B′` (BT.2020's non-constant
/// luminance `Y′`), as the Report prints them.
const LUMA: [f64; 3] = [0.2627, 0.6780, 0.0593];

/// Table 3's `C′r` divisor, `C′r = (R′ − Y′) / 1.4746` (BT.2020's `2·(1 − 0.2627)`).
const CR_DIVISOR: f64 = 1.4746;

/// The gain of Table 2's `ρ = 1 + 32·(L / 10 000)^(1/2.4)`.
const RHO_GAIN: f64 = 32.0;

/// ITU-R BT.2446 Method A: the HDR-to-SDR conversion of Report ITU-R BT.2446-1 §4.1, as a
/// [`ToneMapper`] from BT.2100 (BT.2020-primaries) linear RGB in cd/m² to SDR linear RGB in cd/m².
///
/// Unlike a [`ToneCurve`](crate::ToneCurve) in a mode, Method A needs the whole pixel: it tone maps
/// the *luma* of the gamma-encoded signal and then rescales the colour-difference signals by how
/// much the luma moved. For a pixel `[R, G, B]` in cd/m², with `L_HDR` the
/// [`source_peak`](Self::source_peak) and `L_SDR` the [`target_peak`](Self::target_peak):
///
/// ```text
/// Table 2   R′ = (R / L_HDR)^(1/2.4),  likewise G′, B′
///           Y′ = 0.2627R′ + 0.6780G′ + 0.0593B′
///   step 1  Y′p = log(1 + (ρHDR − 1)·Y′) / log(ρHDR),         ρ = 1 + 32·(L / 10 000)^(1/2.4)
///   step 2  Y′c = 1.0770·Y′p                                  0 ≤ Y′p ≤ 0.7399
///               = −1.1510·Y′p² + 2.7811·Y′p − 0.6302          0.7399 < Y′p < 0.9909
///               = 0.5000·Y′p + 0.5000                         0.9909 ≤ Y′p ≤ 1
///   step 3  Y′SDR = (ρSDR^Y′c − 1) / (ρSDR − 1)
/// Table 3   f = Y′SDR / (1.1·Y′),  C′b,TMO = f·(B′ − Y′)/1.8814,  C′r,TMO = f·(R′ − Y′)/1.4746
///           Y′TMO = Y′SDR − max(0.1·C′r,TMO, 0)
///           R′G′B′TMO from Y′TMO C′b,TMO C′r,TMO by BT.2020
/// output    L_SDR · max(R′TMO, 0)^2.4,  likewise G, B            (BT.1886, zero black)
/// ```
///
/// The Report states the method for `L_HDR = 1000` and `L_SDR = 100` cd/m² (the [`Default`]);
/// its `ρ` formula takes any peak, and this type admits any in `(0, 10 000]`. The formulas and
/// the clauses they come from are transcribed in `references/tonemap/README.md`.
///
/// # Domain choices the Report leaves open
///
/// - **Input above the source peak.** The Report's input is a *normalized* signal, so each
///   channel divided by `L_HDR` is clamped to `[0, 1]`: a channel brighter than the mastering
///   peak maps as the peak does.
/// - **Output.** The Report's output is an SDR `Y′C′bC′r` (or `R′G′B′`) signal; this type returns
///   it as linear light through the BT.1886 EOTF with zero black, scaled to `L_SDR`, so input and
///   output are both linear like every other [`ToneMapper`]. The colour correction can push a
///   saturated colour's `R′G′B′` outside `[0, 1]`: below `0` the EOTF's own `max(V, 0)` clamps it,
///   and above `1` it is passed through, so a saturated primary can exceed `L_SDR` (a BT.2020 blue
///   at `L_HDR` maps to about `3.07·L_SDR`). Gamut mapping is the caller's.
/// - **Black.** `f` divides by `Y′`, which is `0` only for a black pixel, whose colour
///   differences are `0` too: there `f` is taken as `0`.
///
/// A grey pixel stays grey (its colour differences are all the same), and a grey at the source
/// peak maps to the target peak.
///
/// # Precision
///
/// Every step runs in `f64` on `gamut_color`'s BT.1886 exponent and EOTF, so the one `f32`
/// rounding is the final narrowing of each output channel. The conversion back from
/// `Y′C′bC′r` is evaluated as its exact algebraic inverse, `X′TMO = Y′TMO + f·(X′ − Y′)` per
/// channel, in which the `1.8814` and `1.4746` divisors cancel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bt2446a {
    source_peak: f32,
    target_peak: f32,
    /// `ρHDR − 1`.
    hdr_rho_m1: f64,
    /// `log(ρHDR)`, strictly positive for every admitted peak.
    hdr_log_rho: f64,
    /// `ρSDR − 1`.
    sdr_rho_m1: f64,
    /// `log(ρSDR)`.
    sdr_log_rho: f64,
}

/// `ρ − 1 = 32·(L / 10 000)^(1/2.4)` for a peak `L` in cd/m².
fn rho_minus_one(peak: f32) -> f64 {
    RHO_GAIN * (f64::from(peak) / PQ_PEAK_NITS).powf(1.0 / BT1886_GAMMA)
}

/// Table 2's step 2, the knee in the perceptually linear domain, exactly as printed.
fn knee(yp: f64) -> f64 {
    if yp <= 0.7399 {
        1.0770 * yp
    } else if yp < 0.9909 {
        (-1.1510 * yp + 2.7811) * yp - 0.6302
    } else {
        0.5 * yp + 0.5
    }
}

impl Default for Bt2446a {
    /// The Report's assumed peaks: a 1000 cd/m² mastering display onto a 100 cd/m² SDR display.
    fn default() -> Self {
        Self::build(1000.0, 100.0)
    }
}

impl Bt2446a {
    /// Create Method A from a source mastered up to `source_peak` (`L_HDR`) onto a display that
    /// reaches `target_peak` (`L_SDR`), both in cd/m².
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// either peak is not in `(0, 10 000]` cd/m² (NaN included): `ρ` normalizes by the PQ peak,
    /// and a zero peak leaves `log(ρ) = 0` to divide by.
    pub fn new(source_peak: f32, target_peak: f32) -> Result<Self> {
        for peak in [source_peak, target_peak] {
            if !(peak > 0.0 && f64::from(peak) <= PQ_PEAK_NITS) {
                return Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "BT.2446 Method A peaks must be within (0, 10000] cd/m²",
                ));
            }
        }
        Ok(Self::build(source_peak, target_peak))
    }

    /// Derives `ρ` for both peaks; `log(ρ)` as `ln_1p(ρ − 1)`, which stays positive for every
    /// positive `f32` peak where `ln(ρ)` would round to `0` for a subnormal one.
    fn build(source_peak: f32, target_peak: f32) -> Self {
        let hdr_rho_m1 = rho_minus_one(source_peak);
        let sdr_rho_m1 = rho_minus_one(target_peak);
        Self {
            source_peak,
            target_peak,
            hdr_rho_m1,
            hdr_log_rho: hdr_rho_m1.ln_1p(),
            sdr_rho_m1,
            sdr_log_rho: sdr_rho_m1.ln_1p(),
        }
    }

    /// The mastering display's peak, `L_HDR`, in cd/m².
    #[must_use]
    pub fn source_peak(self) -> f32 {
        self.source_peak
    }

    /// The target display's peak, `L_SDR`, in cd/m².
    #[must_use]
    pub fn target_peak(self) -> f32 {
        self.target_peak
    }

    /// Table 2's steps 1–3: HDR luma `Y′` to SDR luma `Y′SDR`.
    fn luma(&self, y: f64) -> f64 {
        let yp = (self.hdr_rho_m1 * y).ln_1p() / self.hdr_log_rho;
        (knee(yp) * self.sdr_log_rho).exp_m1() / self.sdr_rho_m1
    }
}

impl ToneMapper for Bt2446a {
    fn map_rgb(&self, rgb: [f32; 3]) -> [f32; 3] {
        // Table 2's non-linear transfer function, on the signal normalized to `L_HDR`.
        let peak = f64::from(self.source_peak);
        let encoded = rgb.map(|c| {
            (f64::from(c) / peak)
                .clamp(0.0, 1.0)
                .powf(1.0 / BT1886_GAMMA)
        });
        let y = LUMA[0] * encoded[0] + LUMA[1] * encoded[1] + LUMA[2] * encoded[2];
        let y_sdr = self.luma(y);
        // Table 3. `max` makes `f = 0` at black, where every colour difference is 0 as well.
        let f = y_sdr / (1.1 * y).max(f64::MIN_POSITIVE);
        let cr = f * (encoded[0] - y) / CR_DIVISOR;
        let y_tmo = y_sdr - (0.1 * cr).max(0.0);
        let target = f64::from(self.target_peak);
        encoded.map(|c| (target * bt1886_eotf(y_tmo + f * (c - y))) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Report ITU-R BT.2446-1 §4.1, Tables 2 and 3, written out again literally: `log`/`powf`
    /// rather than `ln_1p`/`exp_m1`, `C′b` and `C′r` formed with their printed divisors, and
    /// `R′G′B′` recovered by solving BT.2020's `Y′C′bC′r` derivation for each channel in turn.
    fn oracle(rgb: [f32; 3], l_hdr: f64, l_sdr: f64) -> [f64; 3] {
        let [r, g, b] = rgb.map(|c| (f64::from(c) / l_hdr).clamp(0.0, 1.0).powf(1.0 / 2.4));
        let y = 0.2627 * r + 0.6780 * g + 0.0593 * b;
        let rho_hdr = 1.0 + 32.0 * (l_hdr / 10_000.0).powf(1.0 / 2.4);
        let yp = (1.0 + (rho_hdr - 1.0) * y).ln() / rho_hdr.ln();
        let yc = if yp <= 0.7399 {
            1.0770 * yp
        } else if yp < 0.9909 {
            -1.1510 * yp * yp + 2.7811 * yp - 0.6302
        } else {
            0.5000 * yp + 0.5000
        };
        let rho_sdr = 1.0 + 32.0 * (l_sdr / 10_000.0).powf(1.0 / 2.4);
        let y_sdr = (rho_sdr.powf(yc) - 1.0) / (rho_sdr - 1.0);
        let f = if y > 0.0 { y_sdr / (1.1 * y) } else { 0.0 };
        let cb = f * (b - y) / 1.8814;
        let cr = f * (r - y) / 1.4746;
        let y_tmo = y_sdr - (0.1 * cr).max(0.0);
        let r_tmo = y_tmo + 1.4746 * cr;
        let b_tmo = y_tmo + 1.8814 * cb;
        let g_tmo = (y_tmo - 0.2627 * r_tmo - 0.0593 * b_tmo) / 0.6780;
        [r_tmo, g_tmo, b_tmo].map(|v| l_sdr * v.max(0.0).powf(2.4))
    }

    /// Asserts each channel is within 8 `f32` ULPs of `want`, plus `floor` absolute.
    fn assert_close(got: [f32; 3], want: [f64; 3], floor: f64, what: &str) {
        for (g, w) in got.iter().zip(want) {
            let g = f64::from(*g);
            assert!(
                (g - w).abs() <= w * 8.0 * f64::from(f32::EPSILON) + floor,
                "{what}: got {got:?}, want {want:?}"
            );
        }
    }

    #[test]
    fn bt2446a_grey_matches_golden_values() {
        // Computed from the Report's Tables 2 and 3 in f64 by a script independent of the crate
        // (references/tonemap/README.md). A grey's colour differences vanish, so these are
        // Table 2's luma curve alone, through BT.1886.
        let m = Bt2446a::default();
        for (x, golden) in [
            (1000.0, 100.0),
            (203.0, 40.595_343_493_3),
            (100.0, 22.663_415_539_7),
            (10.0, 3.131_190_348_88),
            (1.0, 0.383_702_296_106),
            (0.01, 0.004_474_961_490_81),
        ] {
            assert_close(m.map_rgb([x; 3]), [golden; 3], 0.0, &format!("grey {x}"));
        }
        assert_eq!(m.map_rgb([0.0; 3]), [0.0; 3]);
    }

    #[test]
    fn bt2446a_colour_matches_golden_values() {
        let m = Bt2446a::default();
        for (rgb, golden) in [
            // Saturated primaries: red and blue overshoot the target peak, and the other
            // channels' signals go below zero, where BT.1886 clamps them.
            ([1000.0, 0.0, 0.0], [196.065_904_503, 0.0, 0.0]),
            (
                [0.0, 1000.0, 0.0],
                [0.202_150_905_318, 151.042_868_553, 0.202_150_905_318],
            ),
            (
                [0.0, 0.0, 1000.0],
                [0.001_368_823_795_16, 0.001_368_823_795_16, 307.028_652_839],
            ),
            (
                [500.0, 200.0, 50.0],
                [86.322_550_425_5, 36.670_018_999_6, 10.566_969_481_1],
            ),
            (
                [20.0, 100.0, 300.0],
                [5.544_268_703_97, 23.078_140_132_2, 64.271_851_885_3],
            ),
            (
                [5.0, 0.5, 0.05],
                [1.595_986_986_4, 0.172_778_428_685, 0.021_009_227_023_3],
            ),
        ] {
            assert_close(m.map_rgb(rgb), golden, 0.0, &format!("{rgb:?}"));
        }
        let other = Bt2446a::new(4000.0, 200.0).expect("valid peaks");
        assert_close(
            other.map_rgb([4000.0, 1000.0, 10.0]),
            [312.250_830_41, 83.948_673_135, 1.867_171_853_48],
            0.0,
            "4000 → 200",
        );
        assert_close(
            other.map_rgb([50.0; 3]),
            [10.017_521_283_7; 3],
            0.0,
            "grey 4000 → 200",
        );
    }

    #[test]
    fn bt2446a_tracks_f64_oracle() {
        let levels = [
            0.0_f32, 1e-3, 0.05, 0.3, 1.0, 7.0, 40.0, 150.0, 400.0, 600.0,
        ];
        for (l_hdr, l_sdr) in [
            (1000.0_f32, 100.0_f32),
            (4000.0, 200.0),
            (10_000.0, 100.0),
            (100.0, 400.0),
            (1e-3, 1e-3),
        ] {
            let m = Bt2446a::new(l_hdr, l_sdr).expect("valid peaks");
            for &r in &levels {
                for &g in &levels {
                    for &b in &levels {
                        // Levels are 400ths of the source peak, so every configuration sees the
                        // same normalized signals: the peak itself (400) and above it (600).
                        let rgb = [r, g, b].map(|c| c * l_hdr / 400.0);
                        let want = oracle(rgb, f64::from(l_hdr), f64::from(l_sdr));
                        let floor = f64::from(l_sdr) * 1e-12;
                        assert_close(m.map_rgb(rgb), want, floor, &format!("{l_hdr}→{l_sdr}"));
                    }
                }
            }
        }
    }

    #[test]
    fn bt2446a_knee_takes_each_printed_branch_at_its_boundary() {
        // The Report closes the first interval at 0.7399 and opens the last at 0.9909; the
        // printed pieces do not meet exactly there, so the boundary value names the branch.
        assert_eq!(knee(0.7399), 1.0770 * 0.7399);
        assert_eq!(knee(0.9909), 0.5 * 0.9909 + 0.5);
        assert_eq!(knee(0.8), (-1.1510 * 0.8 + 2.7811) * 0.8 - 0.6302);
        assert_eq!(knee(0.0), 0.0);
        assert_eq!(knee(1.0), 1.0);
    }

    #[test]
    fn bt2446a_source_peak_grey_maps_to_target_peak_and_clamps_above_it() {
        for (l_hdr, l_sdr) in [(1000.0, 100.0), (4000.0, 200.0), (10_000.0, 10_000.0)] {
            let m = Bt2446a::new(l_hdr, l_sdr).expect("valid peaks");
            let at_peak = m.map_rgb([l_hdr; 3]);
            assert_close(at_peak, [f64::from(l_sdr); 3], 0.0, "grey at the peak");
            assert_eq!(m.map_rgb([l_hdr * 2.0; 3]), at_peak);
            assert_eq!(m.map_rgb([f32::MAX; 3]), at_peak);
        }
    }

    #[test]
    fn bt2446a_default_is_the_reports_peaks() {
        let m = Bt2446a::default();
        assert_eq!((m.source_peak(), m.target_peak()), (1000.0, 100.0));
        assert_eq!(m, Bt2446a::new(1000.0, 100.0).expect("valid peaks"));
    }

    #[test]
    fn bt2446a_rejects_invalid_peaks() {
        for bad in [0.0, -1.0, 10_000.5, f32::NAN, f32::INFINITY] {
            assert!(Bt2446a::new(bad, 100.0).is_err(), "source peak {bad}");
            assert!(Bt2446a::new(1000.0, bad).is_err(), "target peak {bad}");
        }
        // Both ends of the admitted range, the smallest positive f32 included.
        let tiny = f32::from_bits(1);
        let m = Bt2446a::new(tiny, 10_000.0).expect("valid peaks");
        assert!(m.hdr_log_rho > 0.0);
        assert!(Bt2446a::new(10_000.0, tiny).is_ok());
    }
}

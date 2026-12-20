//! The ITU-R BT.2390 EETF ([`Bt2390`]): PQ-domain display mapping with a Hermite-spline knee and
//! a tapered black-level lift, as Report ITU-R BT.2408-8 Annex 5 states it.

use gamut_color::transfer::{pq_eotf, pq_oetf};
use gamut_core::luminance::{BT2020_LUMA_WEIGHTS, PQ_PEAK_NITS};
use gamut_core::{Error, Result};

use crate::{ApplyMode, CurveToneMapper, ToneCurve};

/// The BT.2390 EETF (electrical-electrical transfer function): the reference mapping of PQ
/// content mastered between a source black and white onto a display with a narrower luminance
/// range, which libplacebo (`bt.2390`) and mpv apply by default.
///
/// The curve is defined on **PQ-encoded** values normalized to the mastering range; this type
/// wraps it in the ST 2084 round trip so it is a [`ToneCurve`] like the others, over **absolute
/// linear luminance in cd/m²** — `map(x) = EOTF(EETF(EOTF⁻¹(x)))`, the form the Report's YRGB and
/// maxRGB options apply. Every parameter is a luminance in cd/m² on PQ's `[0, 10 000]` range.
///
/// With `E1` the PQ value normalized to the mastering black and white, and `minLum` / `maxLum`
/// the target black and white normalized the same way (Report ITU-R BT.2408-8 Annex 5, Steps 1–5):
///
/// ```text
/// KS = 1.5·maxLum − 0.5,   b = minLum
/// E2 = E1 for E1 < KS,   P[E1] for KS ≤ E1 ≤ 1       (Hermite knee from KS to maxLum)
/// E3 = E2 + b·(1 − E2)⁴                               (black lift, tapered toward white)
/// ```
///
/// Inputs at or above the source white map to the same value as the source white, and inputs at
/// or below the source black to the same value as the source black: the Report defines `E1` on
/// `[0, 1]` only. A target white at or above the source white leaves no knee (`E2 = E1`). With the
/// target black at the source black there is no lift, `map(0) = 0` (for a zero source black) and
/// `map(source_white) = target_white`; a lift raises both ends, the white end only by
/// `b·(1 − maxLum)⁴`. The formulas and the clause they come from are transcribed in
/// `references/tonemap/README.md`.
///
/// # Domain choices the Report leaves open
///
/// When the target is very much dimmer than the source (`maxLum < 1/3`) the knee starts below
/// zero and the spline dips under `0` at the bottom of the range; this type clamps `E2` there to
/// `0`, the bottom of the domain the Report states Step 3's lift over (`0 ≤ E2 ≤ 1`), so the
/// darkest shadows go to the target black instead of an undefined negative PQ value.
///
/// # Monotonicity is conditional
///
/// The lift's slope at black is `1 − 4b`, so a target black more than a quarter of the way up the
/// normalized PQ range bends the curve backwards just above black. That is a property of the
/// published formula, not of this transcription; [`Bt2390::is_monotonic`] answers it for a given
/// curve. Every configuration is non-negative and never NaN regardless.
///
/// # Precision
///
/// The PQ round trip uses `gamut_color`'s `f64` ST 2084 transfer functions and the EETF runs in
/// `f64` between them, so the one `f32` rounding is the final narrowing of the output.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bt2390 {
    source_black: f32,
    source_white: f32,
    target_black: f32,
    target_white: f32,
    /// `EOTF⁻¹[LB]`, the PQ value of the source black.
    pq_black: f64,
    /// `EOTF⁻¹[LW] − EOTF⁻¹[LB]`, validated strictly positive at construction.
    range: f64,
    /// `minLum`, which is also the lift `b`.
    min_lum: f64,
    /// `maxLum`.
    max_lum: f64,
    /// `KS`, present only when `maxLum < 1`: a target at least as bright as the source has no
    /// knee, and the spline's `T = (E1 − KS) / (1 − KS)` would be `0 / 0` at `KS = 1`.
    knee: Option<f64>,
}

/// `nits` as `f64` if it is a luminance PQ encodes, `[0, 10 000]` cd/m² (NaN and infinities
/// fail the range test), else an invalid-input error naming `what`.
fn pq_luminance(nits: f32, what: &'static str) -> Result<f64> {
    let nits = f64::from(nits);
    if !(0.0..=PQ_PEAK_NITS).contains(&nits) {
        return Err(Error::invalid_input(env!("CARGO_PKG_NAME"), what));
    }
    Ok(nits)
}

impl Bt2390 {
    /// Create the EETF from a source mastered up to `source_white` onto a display that reaches
    /// `target_white`, both in cd/m², with both blacks at `0`. Set the blacks with
    /// [`with_source_black`](Self::with_source_black) and
    /// [`with_target_black`](Self::with_target_black).
    ///
    /// Where the mastering display is unknown, the Report's own fallback is a source white of
    /// `10 000` ([`PQ_PEAK_NITS`]) over a black of `0`.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error under the
    /// same conditions as [`with_target_black`](Self::with_target_black), for blacks of `0`.
    pub fn new(source_white: f32, target_white: f32) -> Result<Self> {
        Self::build(0.0, source_white, 0.0, target_white)
    }

    /// Set the mastering display's black, `LB` in cd/m².
    ///
    /// # Errors
    ///
    /// As [`with_target_black`](Self::with_target_black).
    pub fn with_source_black(self, source_black: f32) -> Result<Self> {
        Self::build(
            source_black,
            self.source_white,
            self.target_black,
            self.target_white,
        )
    }

    /// Set the target display's black, `Lmin` in cd/m² — including ambient, as the Report
    /// specifies, and typically found with a BT.814 PLUGE adjustment. It is the lift `b`; it may
    /// lie below the source black, which lowers black instead of lifting it.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if any
    /// luminance is outside `[0, 10 000]` cd/m² or not finite, or if a white does not encode to a
    /// PQ value strictly above its black's — the normalization divides by the source's PQ range,
    /// and a target with no range has no knee to end at.
    pub fn with_target_black(self, target_black: f32) -> Result<Self> {
        Self::build(
            self.source_black,
            self.source_white,
            target_black,
            self.target_white,
        )
    }

    /// Validates the four luminances and derives the normalized PQ quantities of Steps 1 and 2.
    fn build(
        source_black: f32,
        source_white: f32,
        target_black: f32,
        target_white: f32,
    ) -> Result<Self> {
        let range_error = "BT.2390 luminances must be finite and within [0, 10000] cd/m²";
        let pq_black = pq_oetf(pq_luminance(source_black, range_error)?);
        let pq_white = pq_oetf(pq_luminance(source_white, range_error)?);
        let pq_min = pq_oetf(pq_luminance(target_black, range_error)?);
        let pq_max = pq_oetf(pq_luminance(target_white, range_error)?);
        // Compared in the PQ domain, which is what the normalization divides by: one test is both
        // the ordering of the luminances and the non-zero divisor.
        if pq_white <= pq_black {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "BT.2390 source white must encode above the source black",
            ));
        }
        if pq_max <= pq_min {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "BT.2390 target white must encode above the target black",
            ));
        }
        let range = pq_white - pq_black;
        let max_lum = (pq_max - pq_black) / range;
        Ok(Self {
            source_black,
            source_white,
            target_black,
            target_white,
            pq_black,
            range,
            min_lum: (pq_min - pq_black) / range,
            max_lum,
            knee: (max_lum < 1.0).then_some(1.5 * max_lum - 0.5),
        })
    }

    /// The mastering display's black, `LB`, in cd/m².
    #[must_use]
    pub fn source_black(self) -> f32 {
        self.source_black
    }

    /// The mastering display's white, `LW`, in cd/m².
    #[must_use]
    pub fn source_white(self) -> f32 {
        self.source_white
    }

    /// The target display's black, `Lmin`, in cd/m².
    #[must_use]
    pub fn target_black(self) -> f32 {
        self.target_black
    }

    /// The target display's white, `Lmax`, in cd/m².
    #[must_use]
    pub fn target_white(self) -> f32 {
        self.target_white
    }

    /// Whether [`map`](ToneCurve::map) is monotonic non-decreasing over the whole input range.
    ///
    /// The knee is monotonic (Fritsch–Carlson's `α = 3, β = 0`, the boundary of the monotone
    /// region), so are the clamps, and the lift `E3 = E2 + b·(1 − E2)⁴` has slope `1 − 4b·(1 − E2)³`, least at
    /// `E2 = 0`, which every curve reaches. So the curve is monotonic exactly when
    /// `b = minLum ≤ 1/4`: a target black no more than a quarter of the way up the source's
    /// normalized PQ range. A source mastered to 1000 cd/m² over a black of 0 crosses that at a
    /// target black of about 2 cd/m².
    #[must_use]
    pub fn is_monotonic(self) -> bool {
        self.min_lum <= 0.25
    }

    /// A [`CurveToneMapper`] applying this EETF to whole pixels as Report ITU-R BT.2408-8 Annex 5
    /// lists its options: [`ApplyMode::PerChannel`] is the R′G′B′ option (the EETF per PQ
    /// component), [`ApplyMode::Luminance`] the YRGB option (BT.2020 luma weights) and
    /// [`ApplyMode::MaxRgb`] the maxRGB option. Channels are linear light in cd/m².
    ///
    /// The mapper adds nothing the Report does not: desaturation is off, and its peaks are the
    /// source white and this curve's own value there, so its normalization is exactly `1` and
    /// every mode applies `map` unscaled. The mapper's `1e-6` floor on the driving signal (in
    /// cd/m² here) is the one addition, and it only keeps a black pixel black.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the
    /// curve's value at the source white is not a positive `f32` — only a target white far below
    /// any display, near the bottom of the subnormal range, rounds it to zero.
    pub fn mapper(self, mode: ApplyMode) -> Result<CurveToneMapper<Self>> {
        self.report_mapper(self, mode)
    }

    /// [`mapper`](Self::mapper)'s settings around `curve`, which must map as this EETF does: the
    /// one statement of the Report options, shared with the `ToneParams` selection, which wraps
    /// the curve in [`BuiltinCurve`](crate::BuiltinCurve).
    pub(crate) fn report_mapper<C: ToneCurve>(
        self,
        curve: C,
        mode: ApplyMode,
    ) -> Result<CurveToneMapper<C>> {
        let target = self.map(self.source_white);
        Ok(CurveToneMapper::new(curve, self.source_white)?
            .with_target_peak(target)?
            .with_desat(0.0)?
            .with_luma_weights(BT2020_LUMA_WEIGHTS)?
            .with_mode(mode))
    }

    /// Step 3's `E2`: `E` below the knee, then Step 4's Hermite spline `P[E]` from `(KS, KS)`
    /// with slope 1 to `(1, maxLum)` with slope 0.
    ///
    /// With `KS = 1.5·maxLum − 0.5` fixed by Step 2, the printed polynomial collapses to
    /// `P[E] = E + ½·(1 − maxLum)·T²·(T − 3)`: the identity plus a correction that vanishes with
    /// slope 0 at `T = 0`. So `T` floored at `0` gives `E` below the knee and `P[E]` from it on —
    /// Step 3's two branches as one expression, with no comparison at their continuous join.
    /// `references/tonemap/README.md` has the expansion; `bt2390_tracks_f64_oracle` holds it to
    /// the printed polynomial.
    fn spline(&self, e: f64, ks: f64) -> f64 {
        let t = (e - ks).max(0.0) / (1.0 - ks);
        e + 0.5 * (1.0 - self.max_lum) * t * t * (t - 3.0)
    }
}

impl ToneCurve for Bt2390 {
    fn map(&self, x: f32) -> f32 {
        // Step 1, with `E1` held to the domain the Report defines it on.
        let e1 = ((pq_oetf(f64::from(x)) - self.pq_black) / self.range).clamp(0.0, 1.0);
        // Step 3's knee; the clamp at 0 is the domain choice the type docs record.
        let e2 = match self.knee {
            Some(ks) => self.spline(e1, ks).max(0.0),
            None => e1,
        };
        // Step 3's black lift, then Step 5's denormalization and the EOTF back to cd/m².
        let e3 = e2 + self.min_lum * (1.0 - e2).powi(4);
        pq_eotf(e3 * self.range + self.pq_black) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToneMapper;
    use crate::operators::test_support::{ORACLE_SUBNORMAL, assert_tracks_f64};

    /// Asserts `map(x)` is within 8 f32 ULPs of a golden value computed independently from the
    /// Report's formula (see references/tonemap/README.md).
    fn assert_golden(curve: &Bt2390, x: f32, golden: f64) {
        let y = f64::from(curve.map(x));
        assert!(
            (y - golden).abs() <= golden * 8.0 * f64::from(f32::EPSILON),
            "map({x}) = {y}, golden {golden}"
        );
    }

    #[test]
    fn bt2390_hdr10_into_sdr_matches_golden_values() {
        // 1000 cd/m² master into a 100 cd/m² display, no lift: identity below the knee, the
        // spline above it, and the source white onto the target white.
        let c = Bt2390::new(1000.0, 100.0).expect("valid luminances");
        for (x, golden) in [
            (0.1, 0.1),
            (10.0, 10.0),
            (100.0, 69.454_403_035_7),
            (203.0, 88.243_640_538_6),
            (500.0, 98.946_871_318_2),
            (1000.0, 100.0),
        ] {
            assert_golden(&c, x, golden);
        }
        assert_eq!(c.map(0.0), 0.0);
        // Above the source white, E1 is held at 1.
        assert_eq!(c.map(2000.0), c.map(1000.0));
    }

    #[test]
    fn bt2390_black_lift_matches_golden_values() {
        let c = Bt2390::new(4000.0, 600.0)
            .and_then(|c| c.with_source_black(0.005))
            .and_then(|c| c.with_target_black(0.1))
            .expect("valid luminances");
        assert_eq!(
            (
                c.source_black(),
                c.source_white(),
                c.target_black(),
                c.target_white()
            ),
            (0.005, 4000.0, 0.1, 600.0)
        );
        for (x, golden) in [
            (0.005, 0.1),
            (0.1, 0.327_189_832_804),
            (1.0, 1.575_909_099_1),
            (10.0, 11.348_269_742_4),
            (203.0, 204.594_175_036),
            (1000.0, 538.228_891_502),
            (4000.0, 600.764_591_285),
        ] {
            assert_golden(&c, x, golden);
        }
        // Below the source black, E1 is held at 0.
        assert_eq!(c.map(0.001), c.map(0.005));
    }

    #[test]
    fn bt2390_knee_below_zero_clamps_the_spline_at_black() {
        // A 10 cd/m² target from the full PQ range puts KS below 0, where P[0] < 0: unclamped,
        // the EOTF of a negative PQ value is NaN.
        let c = Bt2390::new(10_000.0, 10.0).expect("valid luminances");
        assert_eq!(c.map(0.0), 0.0);
        for (x, golden) in [
            (1e-3, 3.201_233_242_79e-4),
            (1.0, 0.462_406_674_474),
            (100.0, 6.234_604_264_49),
            (10_000.0, 10.0),
        ] {
            assert_golden(&c, x, golden);
        }
    }

    #[test]
    fn bt2390_without_compression_is_the_identity() {
        // A target white at the source white is exactly maxLum = 1, where the spline would divide
        // by 1 − KS = 0; one above it is maxLum > 1. Neither has a knee.
        for target_white in [1000.0, 4000.0] {
            let c = Bt2390::new(1000.0, target_white).expect("valid luminances");
            for x in [0.0, 1.0, 500.0, 1000.0] {
                assert_golden(&c, x, f64::from(x));
            }
        }
    }

    #[test]
    fn bt2390_tracks_f64_oracle() {
        // Report ITU-R BT.2408-8 Annex 5, Steps 1–5, around an ST 2084 pair written out again here
        // rather than taken from gamut-color.
        fn inverse_eotf(nits: f64) -> f64 {
            let y = (nits / 10_000.0).clamp(0.0, 1.0).powf(2610.0 / 16384.0);
            ((3424.0 / 4096.0 + 2413.0 / 128.0 * y) / (1.0 + 2392.0 / 128.0 * y))
                .powf(2523.0 / 32.0)
        }
        fn eotf(e: f64) -> f64 {
            let n = e.powf(32.0 / 2523.0);
            let num = (n - 3424.0 / 4096.0).max(0.0);
            10_000.0 * (num / (2413.0 / 128.0 - 2392.0 / 128.0 * n)).powf(16384.0 / 2610.0)
        }
        for (lb, lw, lmin, lmax) in [
            (0.0_f32, 1000.0_f32, 0.0_f32, 100.0_f32),
            (0.005, 4000.0, 0.1, 600.0),
            (0.0, 10_000.0, 0.0, 10.0),
            (0.0, 1000.0, 0.0, 4000.0),
            (1.0, 1000.0, 0.0, 300.0),
        ] {
            let c = Bt2390::new(lw, lmax)
                .and_then(|c| c.with_source_black(lb))
                .and_then(|c| c.with_target_black(lmin))
                .expect("valid luminances");
            let pb = inverse_eotf(f64::from(lb));
            let r = inverse_eotf(f64::from(lw)) - pb;
            let b = (inverse_eotf(f64::from(lmin)) - pb) / r;
            let m = (inverse_eotf(f64::from(lmax)) - pb) / r;
            let ks = 1.5 * m - 0.5;
            assert_tracks_f64(&c, ORACLE_SUBNORMAL, |x| {
                let e1 = ((inverse_eotf(x) - pb) / r).clamp(0.0, 1.0);
                let e2 = if m >= 1.0 || e1 < ks {
                    e1
                } else {
                    let t = (e1 - ks) / (1.0 - ks);
                    let p = (2.0 * t.powi(3) - 3.0 * t.powi(2) + 1.0) * ks
                        + (t.powi(3) - 2.0 * t.powi(2) + t) * (1.0 - ks)
                        + (-2.0 * t.powi(3) + 3.0 * t.powi(2)) * m;
                    p.max(0.0)
                };
                eotf((e2 + b * (1.0 - e2).powi(4)) * r + pb)
            });
        }
    }

    #[test]
    fn bt2390_monotonicity_turns_on_the_lift() {
        // Over the full PQ range the normalized black is all but the PQ value itself: 4 cd/m²
        // normalizes to about 0.232, 6 cd/m² to about 0.261, either side of b = 1/4.
        let lifted = |lmin| {
            Bt2390::new(10_000.0, 1000.0)
                .and_then(|c| c.with_target_black(lmin))
                .expect("valid luminances")
        };
        assert!(lifted(4.0).is_monotonic());
        let steep = lifted(6.0);
        assert!(!steep.is_monotonic());
        // And the decrease is really there: the lift's slope at black is 1 − 4b < 0.
        assert!(steep.map(0.01) < steep.map(0.0));
        // A target black below the source black lowers black, which keeps the slope above 1.
        let lowered = Bt2390::new(1000.0, 100.0)
            .and_then(|c| c.with_source_black(1.0))
            .expect("valid luminances");
        assert!(lowered.is_monotonic());
        assert_golden(&lowered, 1.0, 0.0);
    }

    #[test]
    fn bt2390_rejects_invalid_luminances() {
        for bad in [-1.0, 10_000.5, f32::NAN, f32::INFINITY] {
            assert!(Bt2390::new(bad, 100.0).is_err(), "source white {bad}");
            assert!(Bt2390::new(1000.0, bad).is_err(), "target white {bad}");
        }
        let c = Bt2390::new(1000.0, 100.0).expect("valid luminances");
        assert!(c.with_source_black(-0.5).is_err());
        assert!(c.with_target_black(f32::NAN).is_err());
        // A white at or below its black has no PQ range to normalize by.
        assert!(c.with_source_black(1000.0).is_err());
        assert!(c.with_source_black(2000.0).is_err());
        assert!(c.with_target_black(100.0).is_err());
        assert!(c.with_target_black(200.0).is_err());
        assert!(Bt2390::new(0.0, 100.0).is_err());
        assert!(Bt2390::new(1000.0, 0.0).is_err());
        // Both ends of the PQ range are admitted.
        assert!(Bt2390::new(PQ_PEAK_NITS as f32, 100.0).is_ok());
        assert!(c.with_target_black(0.0).is_ok());
    }

    #[test]
    fn bt2390_mapper_applies_the_annex_options_unscaled() {
        let c = Bt2390::new(1000.0, 100.0).expect("valid luminances");
        let per_channel = c.mapper(ApplyMode::PerChannel).expect("valid mapper");
        assert_eq!(
            (
                per_channel.desat(),
                per_channel.luma_weights(),
                per_channel.source_peak(),
            ),
            (0.0, BT2020_LUMA_WEIGHTS, 1000.0)
        );
        let pixel = [500.0, 20.0, 1000.0];
        assert_eq!(per_channel.map_rgb(pixel), pixel.map(|v| c.map(v)));

        // maxRGB: every channel scaled by EETF(M1) / M1 — with no desaturation, a saturated
        // pixel keeps its ratios.
        let max_rgb = c.mapper(ApplyMode::MaxRgb).expect("valid mapper");
        let gain = c.map(1000.0) / 1000.0;
        assert_eq!(max_rgb.map_rgb(pixel), pixel.map(|v| v * gain));

        // YRGB: the gain is driven by BT.2020 luma.
        let luminance = c.mapper(ApplyMode::Luminance).expect("valid mapper");
        let w = BT2020_LUMA_WEIGHTS.map(|w| w as f32 / 65_536.0);
        let y = w[0] * pixel[0] + w[1] * pixel[1] + w[2] * pixel[2];
        let gain = c.map(y) / y;
        assert_eq!(luminance.map_rgb(pixel), pixel.map(|v| v * gain));
    }
}

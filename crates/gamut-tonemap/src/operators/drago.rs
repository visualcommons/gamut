//! The [`Drago`] et al. (2003) adaptive logarithmic operator and its monotonicity predicate.

use gamut_core::{Error, Result};

use crate::{DEFAULT_DRAGO_BIAS, ToneCurve};

// Drago et al. 2003 reference display max (cd/m²); `Ldmax · 0.01 = 1` normalizes output to [0, 1].
const DRAGO_LDMAX_NITS: f32 = 100.0;

/// Drago et al. (2003) adaptive logarithmic operator, mapping scene luminance to display-relative
/// `[0, 1]` (`Ldmax` normalized to 100 cd/m²).
///
/// Needs the scene's maximum luminance, so there is no `Default`. `map(0) == 0` and
/// `map(world_max) == 1`. For `bias < 0.7` the output may exceed `1.0` (the display clamps to
/// `Ldmax`); `map` is a faithful, clamp-free transcription of the paper's Eq. (4). Inputs are
/// meaningful on the paper's domain `[0, world_max]` — far beyond it the output stays finite,
/// non-negative, and non-NaN, but the curve no longer tracks the model.
///
/// # Monotonicity is conditional
///
/// Eq. (4) is **not** monotonic non-decreasing for every `(world_max, bias)` pair the
/// constructors accept, not even across `[0, world_max]`. That is a property of the published
/// formula, not of this transcription, and it is [`Drago::is_monotonic`] that answers it for a
/// given curve. Ask before relying on the ordering; the ceiling rises steeply with `bias`:
///
/// | `bias` | monotonic for `world_max` up to |
/// |---|---|
/// | 0.50 | 13.6 |
/// | 0.70 | 262 |
/// | 0.80 | 7.6 × 10³ |
/// | 0.85 ([`DEFAULT_DRAGO_BIAS`]) | 2.1 × 10⁵ |
/// | 0.90 | 1.7 × 10⁸ |
/// | 0.95 | 7.8 × 10¹⁶ |
///
/// The paper's own worked example is `Lwmax = 230 cd/m²`, so the default configuration is
/// monotonic with three orders of magnitude to spare. See `references/tonemap/README.md` for the
/// derivation, and issue #439 for how this was found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drago {
    world_max: f32,
    bias: f32,
    /// The Eq. (3) bias exponent `ln(bias) / ln(0.5)` — recomputed whenever `bias` changes.
    exponent: f32,
    /// The Eq. (4) prefactor `(Ldmax · 0.01) / log10(world_max + 1)` — validated finite and
    /// positive at construction (a too-small `world_max` makes the `log10` collapse to zero).
    scale: f32,
}

impl Drago {
    /// Create a Drago curve for a scene whose maximum luminance is `world_max`, with the default
    /// bias ([`DEFAULT_DRAGO_BIAS`]). Tune it with [`Drago::with_bias`].
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `world_max` is not finite or is not strictly positive,
    /// or if it is so small (≲ 6e-8) that `world_max + 1` rounds to `1.0` in f32, collapsing the
    /// curve's `log10(world_max + 1)` normalizer to zero.
    pub fn new(world_max: f32) -> Result<Self> {
        if !world_max.is_finite() || world_max <= 0.0 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "Drago world_max must be finite and greater than zero",
            ));
        }
        let scale = (DRAGO_LDMAX_NITS * 0.01) / (world_max + 1.0).log10();
        if !scale.is_finite() || scale <= 0.0 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "Drago world_max must be large enough that log10(world_max + 1) is positive in f32",
            ));
        }
        Ok(Self {
            world_max,
            bias: DEFAULT_DRAGO_BIAS,
            exponent: Self::bias_exponent(DEFAULT_DRAGO_BIAS),
            scale,
        })
    }

    /// Set the bias, which steers contrast in dark vs. bright regions; any value in the open
    /// interval `(0, 1)` is accepted, the paper's useful range is `[0.5, 1.0]`, default `0.85`.
    ///
    /// Bias also decides how much of the domain stays monotonic — see [`Drago::is_monotonic`],
    /// which is worth re-asking after changing it.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if `bias`
    /// is not finite or is not in the open interval `(0, 1)`.
    pub fn with_bias(self, bias: f32) -> Result<Self> {
        if !bias.is_finite() || bias <= 0.0 || bias >= 1.0 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "Drago bias must be finite and in the open interval (0, 1)",
            ));
        }
        Ok(Self {
            bias,
            exponent: Self::bias_exponent(bias),
            ..self
        })
    }

    /// The Eq. (3) bias exponent `ln(bias) / ln(0.5)` (see `references/tonemap/README.md`).
    fn bias_exponent(bias: f32) -> f32 {
        bias.ln() / 0.5_f32.ln()
    }

    /// The scene's maximum luminance.
    #[must_use]
    pub fn world_max(self) -> f32 {
        self.world_max
    }

    /// The bias parameter.
    #[must_use]
    pub fn bias(self) -> f32 {
        self.bias
    }

    /// Whether [`map`](ToneCurve::map) is monotonic non-decreasing across the whole of this
    /// curve's documented domain `[0, world_max]`.
    ///
    /// Eq. (4)'s numerator grows like `ln(x + 1)` while its denominator grows like
    /// `ln(2 + 8·(x/world_max)^k)`, with `k = ln(bias) / ln(0.5)`. For a large enough domain the
    /// denominator outruns the numerator over a band of `x` and the quotient falls. Differentiating
    /// and collecting terms, `map` is non-decreasing at `x` exactly when
    ///
    /// ```text
    /// x · (2 + w) · ln(2 + w)  ≥  (x + 1) · ln(x + 1) · k · w,     w = 8·(x/world_max)^k
    /// ```
    ///
    /// and the tightest point of that is the top of the domain, `x = world_max`, where `w = 8`:
    ///
    /// ```text
    /// world_max · 10 · ln(10)  ≥  8 · k · (world_max + 1) · ln(world_max + 1)
    /// ```
    ///
    /// which is what this evaluates. See the table on [`Drago`] for what it means in practice, and
    /// `references/tonemap/README.md` for the derivation and the numerical corroboration.
    ///
    /// Computed in `f64` from `bias` rather than from the stored `f32` exponent, so the answer
    /// does not flip on rounding for parameters sitting right at the boundary.
    #[must_use]
    pub fn is_monotonic(self) -> bool {
        let world_max = f64::from(self.world_max);
        let k = f64::from(self.bias).ln() / 0.5_f64.ln();
        8.0 * k * (world_max + 1.0) * (world_max + 1.0).ln() <= world_max * 10.0 * 10.0_f64.ln()
    }
}

impl ToneCurve for Drago {
    #[inline]
    fn map(&self, x: f32) -> f32 {
        // Drago et al. 2003 Eq. (4) with the Eq. (3) bias (see references/tonemap/README.md).
        // `exponent` and `scale` are hoisted to construction — same expressions, identical values.
        let ratio = (x / self.world_max).powf(self.exponent);
        let denom = (2.0 + ratio * 8.0).ln();
        self.scale * (x + 1.0).ln() / denom
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operators::test_support::*;

    #[test]
    fn drago_fixed_points_and_reference() {
        let c = Drago::new(100.0).expect("positive world max");
        assert_eq!(c.world_max(), 100.0);
        assert_eq!(c.bias(), DEFAULT_DRAGO_BIAS);
        assert_eq!(c.map(0.0), 0.0);
        assert!(close_eps(c.map(c.world_max()), 1.0, 1e-5));
        // Independent golden value at world_max = 100, bias = 0.85 (see references/tonemap/README.md).
        assert!(close_eps(c.map(10.0), 0.630_858, 1e-4));
        assert_monotonic_increasing(&c, 0.1, 0.1, 500);
        // bias = 0.5 makes the bias exponent exactly 1; the world-max fixed point still holds.
        let c2 = c.with_bias(0.5).expect("bias in (0,1)");
        assert_eq!(c2.bias(), 0.5);
        assert!(close_eps(c2.map(c2.world_max()), 1.0, 1e-5));
        // Interior golden through with_bias: map(10) = ln(11)/ln(2.8)/log10(101) ≈ 1.161946 (see
        // references/tonemap/README.md; > 1 is expected for bias < 0.7). The fixed points above
        // are bias-exponent-insensitive (1^e = 1, and map(0) = 0 for any exponent), so only this
        // value catches with_bias failing to recompute the hoisted exponent.
        assert!(close_eps(c2.map(10.0), 1.161_946, 1e-4));
    }

    /// The published monotonicity ceilings, straddled from both sides.
    ///
    /// These are the numbers the `Drago` rustdoc and `references/tonemap/README.md` print, so
    /// they are pinned where a reader can check them rather than asserted in prose. Each bias is
    /// tested just inside and just outside its ceiling, which is what makes the pair sensitive to
    /// the constants in `is_monotonic` -- a one-sided assertion passes for a predicate that always
    /// returns `true`.
    #[test]
    fn drago_monotonicity_ceilings() {
        // (bias, largest monotonic world_max) -- from the derivation in references/tonemap.
        let ceilings = [
            (0.5_f32, 13.6_f32),
            (0.7, 262.0),
            (0.8, 7_625.0),
            (DEFAULT_DRAGO_BIAS, 214_400.0),
            (0.9, 1.673e8),
            (0.95, 7.79e16),
        ];
        for (bias, ceiling) in ceilings {
            let inside = Drago::new(ceiling * 0.99)
                .expect("positive world max")
                .with_bias(bias)
                .expect("bias in (0,1)");
            assert!(
                inside.is_monotonic(),
                "bias {bias} should be monotonic just below its ceiling {ceiling:e}"
            );

            let outside = Drago::new(ceiling * 1.01)
                .expect("positive world max")
                .with_bias(bias)
                .expect("bias in (0,1)");
            assert!(
                !outside.is_monotonic(),
                "bias {bias} should not be monotonic just above its ceiling {ceiling:e}"
            );
        }
    }

    /// The paper's own worked example sits well inside the default configuration's ceiling.
    ///
    /// Drago et al. Figure 5 uses `Lwmax = 230 cd/m²`; `Drago::new` defaults to bias 0.85, whose
    /// ceiling is ~2.1e5. This is the case that matters to a caller who never touches `with_bias`,
    /// and it is why #439 is a documentation defect rather than a numerical one.
    #[test]
    fn drago_default_configuration_is_monotonic_for_a_real_scene() {
        assert!(
            Drago::new(230.0)
                .expect("positive world max")
                .is_monotonic()
        );
        assert!(Drago::new(1e5).expect("positive world max").is_monotonic());
        // And it does run out, which is the whole point of the predicate existing.
        assert!(!Drago::new(1e6).expect("positive world max").is_monotonic());
    }

    #[test]
    fn drago_tracks_f64_oracle() {
        // Drago et al. 2003, Eq (4) with the Eq (3) bias exponent, Ldmax = 100 cd/m².
        for (world_max, bias) in [
            (100.0, DEFAULT_DRAGO_BIAS),
            (230.0, DEFAULT_DRAGO_BIAS),
            (100.0, 0.5),
            (1e4, 0.95),
            (1.0, 0.7),
        ] {
            let c = Drago::new(world_max)
                .and_then(|c| c.with_bias(bias))
                .expect("valid parameters");
            let (wm, k) = (f64::from(world_max), f64::from(bias).ln() / 0.5_f64.ln());
            assert_tracks_f64(&c, ORACLE_CANCEL, |x| {
                (1.0 / (wm + 1.0).log10()) * (x + 1.0).ln() / (2.0 + 8.0 * (x / wm).powf(k)).ln()
            });
        }
    }

    #[test]
    fn drago_rejects_invalid_params() {
        assert!(Drago::new(0.0).is_err());
        assert!(Drago::new(-1.0).is_err());
        assert!(Drago::new(f32::NAN).is_err());
        assert!(Drago::new(f32::INFINITY).is_err());
        // world_max so small that (world_max + 1) rounds to 1.0 in f32, collapsing the log10
        // normalizer to zero (map(0) would be inf · 0 = NaN); f32::MAX stays constructible.
        assert!(Drago::new(1e-8).is_err());
        assert!(Drago::new(f32::MAX).is_ok());
        let c = Drago::new(100.0).expect("valid world max");
        assert!(c.with_bias(0.0).is_err());
        assert!(c.with_bias(1.0).is_err());
        assert!(c.with_bias(-0.1).is_err());
        assert!(c.with_bias(1.5).is_err());
        assert!(c.with_bias(f32::NAN).is_err());
    }
}

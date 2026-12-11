//! The closed-form operators: [`Linear`], [`Clamp`], [`Reinhard`], [`ReinhardExtended`],
//! [`Exposure`] and [`Aces`] — each a single expression with at most one validated parameter.

use gamut_core::{Error, Result};

use crate::{DEFAULT_REINHARD_WHITE, SDR_WHITE_NORMALIZED, ToneCurve};

/// Identity passthrough: `map(x) == x`.
///
/// Useful as a no-op default in a generic pipeline parameterized over a [`ToneCurve`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Linear;

impl ToneCurve for Linear {
    #[inline]
    fn map(&self, x: f32) -> f32 {
        x
    }
}

/// Hard-clamp curve: `map(x) == x.clamp(0.0, max)`.
///
/// The simplest way to fit an out-of-range signal into `[0, max]`; unlike the Reinhard operators
/// it preserves values below `max` exactly and flatly discards everything above.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clamp {
    max: f32,
}

impl Clamp {
    /// Create a clamp curve with upper bound `max`.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if `max`
    /// is not finite or is not strictly positive.
    pub fn new(max: f32) -> Result<Self> {
        if !max.is_finite() || max <= 0.0 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "Clamp max must be finite and greater than zero",
            ));
        }
        Ok(Self { max })
    }

    /// The upper bound this curve clamps to.
    #[must_use]
    pub fn max(self) -> f32 {
        self.max
    }
}

impl Default for Clamp {
    fn default() -> Self {
        Self {
            max: SDR_WHITE_NORMALIZED,
        }
    }
}

impl ToneCurve for Clamp {
    #[inline]
    fn map(&self, x: f32) -> f32 {
        x.clamp(0.0, self.max)
    }
}

/// Reinhard tone mapping: `map(x) == x / (1 + x)`.
///
/// The canonical parameterless global operator; maps `[0, ∞)` into `[0, 1)`. Highlights roll off
/// smoothly but never quite reach `1.0`, so very bright detail is compressed rather than clipped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reinhard;

impl ToneCurve for Reinhard {
    #[inline]
    fn map(&self, x: f32) -> f32 {
        x / (1.0 + x)
    }
}

/// Extended Reinhard with a white point: `map(x) == x * (1 + x / white²) / (1 + x)`.
///
/// `white` is the smallest linear input that maps exactly to `1.0`; inputs above it are pushed
/// past `1.0`, so callers typically pick `white` at or above the brightest sample. As
/// `white → ∞` the operator reduces to plain [`Reinhard`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReinhardExtended {
    white: f32,
    /// `white * white`, the divisor `map` uses — validated normal at construction.
    white_sq: f32,
}

impl ReinhardExtended {
    /// Create an extended-Reinhard curve whose white point is `white`.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `white` is not finite, is not strictly positive, or if `white * white` is not a normal f32 — squares that underflow (white ≲ 1.1e-19) would make
    /// `map` divide by zero or a subnormal, and squares that overflow (white ≳ 1.8e19) would break
    /// the `map(white) == 1` fixed point.
    pub fn new(white: f32) -> Result<Self> {
        if !white.is_finite() || white <= 0.0 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "Reinhard white point must be finite and greater than zero",
            ));
        }
        let white_sq = white * white;
        if !white_sq.is_normal() {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "Reinhard white point squared must be a normal f32 (white roughly within [1.1e-19, 1.8e19])",
            ));
        }
        Ok(Self { white, white_sq })
    }

    /// The white point: the linear input that maps to display white (`1.0`).
    #[must_use]
    pub fn white(self) -> f32 {
        self.white
    }
}

impl Default for ReinhardExtended {
    fn default() -> Self {
        Self {
            white: DEFAULT_REINHARD_WHITE,
            white_sq: DEFAULT_REINHARD_WHITE * DEFAULT_REINHARD_WHITE,
        }
    }
}

impl ToneCurve for ReinhardExtended {
    #[inline]
    fn map(&self, x: f32) -> f32 {
        // Factored form of Eq (4), associated so that nothing overflows ahead of the result.
        //
        // `t = x / (1 + x)` is bounded by 1, and the algebra
        //
        //     x · (1 + x/white²) / (1 + x)  =  t + x · (t / white²)
        //
        // never forms `x / white²` on its own. That matters at the bottom of the admitted white
        // range, where that quotient reaches +inf for white just above the `white_sq.is_normal()`
        // threshold even when the whole expression is comfortably inside f32 (#471): `t / white²`
        // is at most `1 / f32::MIN_POSITIVE`, which is finite. Dividing before multiplying also
        // keeps the `x²/white²` term from underflowing: the intermediate form `(x·t) / white²`
        // rounded `x·t ≈ x²` to zero for `x` near `f32::MIN_POSITIVE` while the quotient it would
        // have produced was still 40% of the exact value at white 1.7141993e-19 (#1253).
        //
        // What remains is only the contract's permitted saturation: this form overflows just when
        // the exact value does. See references/tonemap/README.md.
        let t = x / (1.0 + x);
        t + x * (t / self.white_sq)
    }
}

/// Exposure pre-scaling: `map(x) == x * scale`.
///
/// A composable linear gain applied before another curve — the explicit form of the exposure /
/// key-value step several operators fold in (Reinhard's key scaling, the ACES `×0.6` input,
/// Hable's `×2.0` bias). There is no `Default`: there is no canonical exposure — use [`Linear`] for
/// a no-op. See `references/tonemap/README.md`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Exposure {
    scale: f32,
}

impl Exposure {
    /// Create an exposure curve with linear gain `scale`.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `scale` is not finite or is not strictly positive.
    pub fn new(scale: f32) -> Result<Self> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "Exposure scale must be finite and greater than zero",
            ));
        }
        Ok(Self { scale })
    }

    /// Create an exposure curve from a photographic stop count: `scale == 2^stops` (one stop
    /// doubles exposure).
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `2^stops` is not a finite, strictly positive gain: when
    /// `stops` is NaN, large enough that the gain overflows to infinity (≥ 128), or negative
    /// enough that it underflows to zero (≲ −150).
    pub fn from_stops(stops: f32) -> Result<Self> {
        Self::new(stops.exp2())
    }

    /// The linear gain this curve multiplies by.
    #[must_use]
    pub fn scale(self) -> f32 {
        self.scale
    }
}

impl ToneCurve for Exposure {
    #[inline]
    fn map(&self, x: f32) -> f32 {
        x * self.scale
    }
}

/// ACES filmic tone-mapping curve — the Narkowicz (2016) approximation:
/// `saturate((x·(2.51x + 0.03)) / (x·(2.43x + 0.59) + 0.14))`.
///
/// A luminance-only rational fit to the ACES `ODT(RRT(x))` for Rec.709/D65 output; **not** the full
/// ACES transform (which is colour-space-coupled and out of scope for a scalar curve). Maps
/// `[0, ∞) → [0, 1]`. The input is taken as pre-exposed (so `1 → ≈0.8`); apply
/// [`Exposure::new`]`(0.6)` first to match the original ACES curve. See
/// `references/tonemap/README.md`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Aces;

impl ToneCurve for Aces {
    #[inline]
    fn map(&self, x: f32) -> f32 {
        // Narkowicz 2016 coefficients (see references/tonemap/README.md).
        const A: f32 = 2.51;
        const B: f32 = 0.03;
        const C: f32 = 2.43;
        const D: f32 = 0.59;
        const E: f32 = 0.14;
        // The unclamped rational is >= 1 for every x >= 7.2417 (see references/tonemap/README.md
        // for the derivation), so under the saturate, evaluating at min(x, 8) is exact — and it
        // keeps the quadratics from overflowing to inf/inf = NaN for x beyond ~1e19. An argument
        // clamp rather than an early return so the hot loop stays branchless.
        let x = x.min(8.0);
        ((x * (A * x + B)) / (x * (C * x + D) + E)).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operators::test_support::*;

    #[test]
    fn linear_is_identity() {
        let c = Linear;
        for x in [0.0, 0.5, 1.0, 42.0, 1e6] {
            assert_eq!(c.map(x), x);
        }
    }

    #[test]
    fn clamp_bounds_input() {
        let c = Clamp::new(1.0).expect("1.0 is a valid bound");
        assert_eq!(c.map(-1.0), 0.0);
        assert_eq!(c.map(0.5), 0.5);
        assert_eq!(c.map(2.0), 1.0);
        assert_eq!(c.max(), 1.0);
        assert_eq!(Clamp::default().max(), SDR_WHITE_NORMALIZED);
        // A non-1.0 bound pins `max()`: the cases above all equal 1.0, which a constant-1.0 mutant
        // also returns.
        let c2 = Clamp::new(2.5).expect("valid bound");
        assert_eq!(c2.max(), 2.5);
        assert_eq!(c2.map(3.0), 2.5);
    }

    #[test]
    fn clamp_rejects_invalid_max() {
        assert!(Clamp::new(0.0).is_err());
        assert!(Clamp::new(-1.0).is_err());
        assert!(Clamp::new(f32::NAN).is_err());
        assert!(Clamp::new(f32::INFINITY).is_err());
    }

    #[test]
    fn reinhard_fixed_points_and_monotonic() {
        let c = Reinhard;
        assert_eq!(c.map(0.0), 0.0);
        assert_eq!(c.map(1.0), 0.5);
        // Independent interior values pin x/(1+x) beyond the 0 and 1 fixed points.
        assert!(close(c.map(3.0), 0.75));
        assert!(close(c.map(0.25), 0.2));
        assert_monotonic_increasing(&c, 0.0, 0.1, 1000);
        // Asymptotically approaches 1 from below.
        assert!(c.map(1e7) < 1.0);
        assert!(close(c.map(1e7), 1.0));
    }

    #[test]
    fn reinhard_extended_white_point_and_convergence() {
        let white = 4.0;
        let c = ReinhardExtended::new(white).expect("positive white point");
        assert_eq!(c.map(0.0), 0.0);
        assert!(close(c.map(white), 1.0));
        assert_eq!(c.white(), white);
        // An interior value pins the white² term beyond the 0 and white fixed points.
        assert!(close(c.map(2.0), 0.75));
        assert_monotonic_increasing(&c, 0.0, 0.01, 1000);

        // As white → ∞ it converges to plain Reinhard.
        let wide = ReinhardExtended::new(1e6).expect("positive white point");
        let plain = Reinhard;
        for x in [0.1, 1.0, 5.0, 50.0] {
            assert!(close(wide.map(x), plain.map(x)), "mismatch at {x}");
        }

        // The default white point is the documented HDR/SDR reference ratio; pin the literal value
        // (203 / 100 = 2.03) so an accidental edit is observable.
        assert_eq!(ReinhardExtended::default().white(), DEFAULT_REINHARD_WHITE);
        assert!(close(DEFAULT_REINHARD_WHITE, 2.03));
    }

    #[test]
    fn reinhard_extended_rejects_invalid_white() {
        assert!(ReinhardExtended::new(0.0).is_err());
        assert!(ReinhardExtended::new(-2.0).is_err());
        assert!(ReinhardExtended::new(f32::NAN).is_err());
        assert!(ReinhardExtended::new(f32::INFINITY).is_err());
        // Degenerate whites whose square leaves the normal f32 range: underflow to zero (map
        // would divide by 0), subnormal (map overflows at moderate x), and overflow to infinity
        // (map(white) would no longer be 1).
        assert!(ReinhardExtended::new(1e-25).is_err());
        assert!(ReinhardExtended::new(1e-20).is_err());
        assert!(ReinhardExtended::new(1e30).is_err());
    }

    #[test]
    fn reinhard_extended_holds_at_the_bottom_of_its_admitted_range() {
        // #471. The guard admits any white whose square is a normal f32, which reaches down to
        // about 1.1e-19 -- but the evaluation order used to compute `x / white^2` on its own, and
        // that quotient overflows to +inf just above the threshold even where the whole
        // expression fits f32 with room to spare.
        //
        // 1.7141993e-19 is the measured worst case: the largest admitted white that used to
        // return +inf. At x = 10 the exact value is about 3.09e38, inside f32's range.
        let c = ReinhardExtended::new(1.7141993e-19).expect("white^2 is normal, so it is admitted");
        let y = c.map(10.0);
        assert!(y.is_finite(), "map(10.0) must not overflow, got {y}");
        assert!(y > 3.0e38, "and it must be the real value, got {y}");

        // The white point still maps to display white, which is the property the guard exists to
        // protect in the first place.
        assert!(close_eps(c.map(c.white()), 1.0, 1e-5));

        // Genuine saturation is still allowed: at a white this small the exact value at x = 100
        // really does exceed f32, and +inf is the contract's answer, not a defect.
        assert!(c.map(100.0).is_infinite());
    }

    #[test]
    fn exposure_scales_by_gain() {
        let c = Exposure::new(2.0).expect("positive gain");
        assert_eq!(c.map(0.0), 0.0);
        assert_eq!(c.map(3.0), 6.0);
        assert_eq!(c.scale(), 2.0);
        // from_stops: one stop doubles, zero stops is unity, minus one stop halves.
        assert_eq!(Exposure::from_stops(1.0).expect("finite").scale(), 2.0);
        assert_eq!(Exposure::from_stops(0.0).expect("finite").scale(), 1.0);
        assert_eq!(Exposure::from_stops(-1.0).expect("finite").scale(), 0.5);
    }

    #[test]
    fn exposure_rejects_invalid() {
        assert!(Exposure::new(0.0).is_err());
        assert!(Exposure::new(-1.0).is_err());
        assert!(Exposure::new(f32::NAN).is_err());
        assert!(Exposure::new(f32::INFINITY).is_err());
        assert!(Exposure::from_stops(f32::NAN).is_err());
        assert!(Exposure::from_stops(f32::INFINITY).is_err()); // 2^inf = inf
    }

    #[test]
    fn aces_fixed_points_and_reference() {
        let c = Aces;
        assert_eq!(c.map(0.0), 0.0);
        // Independent golden values for the Narkowicz curve (see references/tonemap/README.md).
        assert!(close_eps(c.map(0.5), 0.616_307, 1e-5));
        assert!(close_eps(c.map(1.0), 0.803_797, 1e-5));
        // Saturates to 1 for large inputs (unclamped limit a/c ≈ 1.033).
        assert_eq!(c.map(1e6), 1.0);
        // Strictly increasing below saturation (the curve reaches 1.0 near x ≈ 7.24).
        assert_monotonic_increasing(&c, 0.01, 0.01, 200);
    }

    #[test]
    fn linear_tracks_f64_oracle() {
        assert_tracks_f64(&Linear, ORACLE_SUBNORMAL, |x| x);
    }

    #[test]
    fn clamp_tracks_f64_oracle() {
        for max in [SDR_WHITE_NORMALIZED, 2.5, 1e30] {
            let c = Clamp::new(max).expect("valid bound");
            assert_tracks_f64(&c, ORACLE_SUBNORMAL, |x| x.min(f64::from(max)));
        }
    }

    #[test]
    fn exposure_tracks_f64_oracle() {
        for scale in [0.6, 2.0, 1e-30, 1e30] {
            let c = Exposure::new(scale).expect("valid gain");
            assert_tracks_f64(&c, ORACLE_SUBNORMAL, |x| x * f64::from(scale));
        }
    }

    #[test]
    fn reinhard_tracks_f64_oracle() {
        // Reinhard et al. 2002, Eq (3).
        assert_tracks_f64(&Reinhard, ORACLE_SUBNORMAL, |x| x / (1.0 + x));
    }

    #[test]
    fn reinhard_extended_tracks_f64_oracle() {
        // Reinhard et al. 2002, Eq (4), in its published (unfactored) association.
        //
        // `1.0842022e-19` is the smallest admitted white (its square is the first normal f32) and
        // `1.7141993e-19` is #471's worst case. Near there an
        // association that forms `x·t ≈ x²` before dividing by white² underflows for tiny `x`
        // while `x²/white²` is still 40% of the exact value at `x = f32::MIN_POSITIVE` (#1253).
        for white in [
            1.0842022e-19,
            1.7141993e-19,
            1e-8,
            1e-4,
            DEFAULT_REINHARD_WHITE,
            4.0,
            1e6,
            1.8e19,
        ] {
            let c = ReinhardExtended::new(white).expect("valid white point");
            let w = f64::from(white);
            assert_tracks_f64(&c, ORACLE_SUBNORMAL, |x| {
                x * (1.0 + x / (w * w)) / (1.0 + x)
            });
        }
    }

    #[test]
    fn aces_tracks_f64_oracle() {
        // Narkowicz 2016, saturate included, no `min(x, 8)` argument clamp.
        assert_tracks_f64(&Aces, ORACLE_SUBNORMAL, |x| {
            ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0)
        });
    }
}

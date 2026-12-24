//! The [`Hable`] / Uncharted 2 filmic operator, its published constants and the overflow-guarded
//! partial curve it normalizes by.

use gamut_core::{Error, Result};

use crate::{DEFAULT_HABLE_WHITE, ToneCurve};

// Hable / Uncharted 2 filmic constants (John Hable, 2010; see references/tonemap/README.md).
const HABLE_A: f32 = 0.15; // shoulder strength
const HABLE_B: f32 = 0.50; // linear strength
const HABLE_C: f32 = 0.10; // linear angle
const HABLE_D: f32 = 0.20; // toe strength
const HABLE_E: f32 = 0.02; // toe numerator
const HABLE_F: f32 = 0.30; // toe denominator

/// Largest argument `hable_partial` evaluates directly. Beyond it the curve sits within one f32
/// ULP of its horizontal asymptote (see references/tonemap/README.md), while the unguarded
/// quadratics would overflow to inf/inf = NaN near ~1.5e19 — so clamping is sub-ULP-exact.
const HABLE_EVAL_MAX: f32 = 1e18;

/// The un-normalized Uncharted 2 partial curve `partial(x)` (see [`Hable`]).
fn hable_partial(x: f32) -> f32 {
    let x = x.min(HABLE_EVAL_MAX);
    ((x * (HABLE_A * x + HABLE_C * HABLE_B) + HABLE_D * HABLE_E)
        / (x * (HABLE_A * x + HABLE_B) + HABLE_D * HABLE_F))
        - HABLE_E / HABLE_F
}

/// Hable / Uncharted 2 filmic operator (John Hable, 2010), white-point normalized so
/// `map(white) == 1` and `map(0) == 0`.
///
/// `map(x) = partial(x) / partial(white)` with the published shoulder/toe constants. The original
/// presentation additionally applied a `×2.0` exposure bias (compose
/// [`Exposure::new`](crate::Exposure::new)`(2.0)`) and a final `pow(·, 1/2.2)` display encode (the
/// target transfer function's job, e.g. via `gamut-color`) — both excluded here. See `references/tonemap/README.md`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hable {
    white: f32,
    /// `hable_partial(white)`, the normalizing divisor `map` uses. Always positive: `partial` is
    /// increasing and its value at 0 is a positive f32 residual (see `references/tonemap`).
    partial_white: f32,
}

impl Hable {
    /// Create a Hable curve whose linear white point is `white` (`map(white) == 1`).
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `white` is not finite, is not strictly positive, or if the derived divisor `hable_partial(white)` is not a normal f32. That last case is not a
    /// range: `hable_partial` ends in a subtraction that cancels, and at isolated white points the
    /// cancellation lands on exactly zero, which would make every `map` call divide by it —
    /// `map(white)` returning `0 / 0 = NaN` and every other input `+∞`. Found by the fuzz tier
    /// (#264) at `white = 3.738137e-9`; the guard mirrors the one
    /// [`ReinhardExtended::new`](crate::ReinhardExtended::new) already applies to `white²` and
    /// [`Drago::new`](crate::Drago::new) to its prefactor.
    pub fn new(white: f32) -> Result<Self> {
        if !white.is_finite() || white <= 0.0 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "Hable white point must be finite and greater than zero",
            ));
        }
        let partial_white = hable_partial(white);
        if !partial_white.is_normal() || partial_white <= 0.0 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "Hable white point must yield a normal, positive curve divisor",
            ));
        }
        Ok(Self {
            white,
            partial_white,
        })
    }

    /// The linear white point: the input that maps to display white (`1.0`).
    #[must_use]
    pub fn white(self) -> f32 {
        self.white
    }
}

impl Default for Hable {
    fn default() -> Self {
        Self {
            white: DEFAULT_HABLE_WHITE,
            partial_white: hable_partial(DEFAULT_HABLE_WHITE),
        }
    }
}

impl ToneCurve for Hable {
    #[inline]
    fn map(&self, x: f32) -> f32 {
        // `map(white) == 1.0` stays exact: `hable_partial(white)` here reproduces the stored
        // divisor bit-for-bit, and t / t == 1.0.
        hable_partial(x) / self.partial_white
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operators::test_support::*;

    #[test]
    fn hable_fixed_points_and_reference() {
        let c = Hable::default();
        assert_eq!(c.white(), DEFAULT_HABLE_WHITE);
        // partial(0) cancels to ~0 in exact math; f32 leaves a sub-ULP residual.
        assert!(close_eps(c.map(0.0), 0.0, 1e-6));
        assert_eq!(c.map(c.white()), 1.0); // partial(W)/partial(W) is exactly 1
        // Independent golden values at W = 11.2 (see references/tonemap/README.md).
        assert!(close_eps(c.map(1.0), 0.304_300, 1e-4));
        assert!(close_eps(c.map(4.0), 0.713_240, 1e-4));
        assert_monotonic_increasing(&c, 0.05, 0.05, 220);
        // A custom white point pins white() and the unit-output input.
        let c2 = Hable::new(6.0).expect("positive white");
        assert_eq!(c2.white(), 6.0);
        assert_eq!(c2.map(6.0), 1.0);
    }

    #[test]
    fn hable_rejects_invalid_white() {
        assert!(Hable::new(0.0).is_err());
        assert!(Hable::new(-1.0).is_err());
        assert!(Hable::new(f32::NAN).is_err());
        assert!(Hable::new(f32::INFINITY).is_err());
    }

    /// A white point whose derived divisor cancels to zero is refused, not accepted and broken.
    ///
    /// The named, deterministic form of the second thing the fuzz tier found (#264). At
    /// `white = 3.738137e-9` the subtraction ending `hable_partial` lands on exactly zero, so
    /// every `map` call divided by it: `map(white)` was `0 / 0 = NaN` and every other input
    /// `+∞`. `Hable::new` accepted it, because it was the one parameterised constructor checking
    /// only its argument and not the value the hot loop actually divides by --
    /// `ReinhardExtended::new` has always checked `white²`, and `Drago::new` its prefactor.
    ///
    /// This is not a range, which is why a boundary test would have missed it: the offending
    /// whites are isolated points where f32 rounding happens to cancel exactly. Swept one ULP at
    /// a time across all 55.4 million f32 values in `[1e-9, 1e-7)`, the guard rejects 2 097 151 of
    /// them, leaves no accepted-but-degenerate curve behind, and rejects none whose divisor is
    /// sound.
    #[test]
    fn hable_rejects_a_white_whose_divisor_cancels_to_zero() {
        assert!(Hable::new(3.738137e-9).is_err());

        // The neighbours are fine, so the guard is not a blanket ban on small white points --
        // `Hable::new(1e-30)` is still accepted and still maps `white` to 1.
        let tiny = Hable::new(1e-30).expect("a tiny white with a sound divisor is still valid");
        assert!(close_eps(tiny.map(tiny.white()), 1.0, 1e-5));
        assert!(tiny.map(1.0).is_finite());
    }

    #[test]
    fn hable_tracks_f64_oracle() {
        // Hable 2010: partial(x) = ((x(Ax + CB) + DE) / (x(Ax + B) + DF)) - E/F, no argument clamp.
        fn partial(x: f64) -> f64 {
            let (a, b, c, d, e, f) = (0.15, 0.50, 0.10, 0.20, 0.02, 0.30);
            ((x * (a * x + c * b) + d * e) / (x * (a * x + b) + d * f)) - e / f
        }
        for white in [DEFAULT_HABLE_WHITE, 1.0, 4.0, 100.0] {
            let c = Hable::new(white).expect("valid white point");
            let w = f64::from(white);
            assert_tracks_f64(&c, ORACLE_CANCEL, |x| partial(x) / partial(w));
        }
    }
}

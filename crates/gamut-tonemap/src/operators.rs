//! Built-in tone-mapping operators implementing [`ToneCurve`](crate::ToneCurve).
//!
//! Every operator maps non-negative linear-light input to a tone-mapped output. Parameterless
//! operators ([`Linear`], [`Reinhard`], [`Aces`]) are zero-sized; parameterized operators
//! ([`Clamp`], [`Exposure`], [`ReinhardExtended`], [`Hable`], [`Drago`]) validate their parameters
//! at construction so an out-of-range value can never reach
//! [`map`](crate::ToneCurve::map). Each operator's exact formula and primary source are
//! recorded in `references/tonemap/README.md`.
//!
//! Split by concern: [`Hable`], [`Drago`] and [`Bt2390`] each have their own submodule (their
//! constants, guards and derivations are operator-specific); the remaining six closed-form
//! operators share `simple`. Every operator's tests sit beside it; the helpers and f64-oracle
//! bounds they share live in `test_support`, and only the cross-operator never-NaN sweep stays
//! here.
//!
//! [`Bt2390`] is the one curve over absolute luminance (cd/m²) rather than a relative scale,
//! because the EETF it wraps is defined on PQ values.
//!
//! [`Bt2446a`], BT.2446 Method A, is not a curve: it tone maps the luma of the gamma-encoded pixel
//! and corrects its colour differences, so it implements [`ToneMapper`](crate::ToneMapper)
//! directly, over cd/m² like [`Bt2390`]. It lives here, in its own submodule, as an operator.

mod bt2390;
mod bt2446a;
mod drago;
mod hable;
mod simple;
#[cfg(test)]
mod test_support;

pub use bt2390::Bt2390;
pub use bt2446a::Bt2446a;
pub use drago::Drago;
pub use hable::Hable;
pub use simple::{Aces, Clamp, Exposure, Linear, Reinhard, ReinhardExtended};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToneCurve;

    #[test]
    fn operators_never_return_nan_at_f32_extremes() {
        // The trait contract's never-NaN clause, probed where the naive math would overflow to
        // inf/inf = NaN (Aces and Hable near 1e19+ without their guards). Outputs may legitimately
        // saturate to +inf where the exact value exceeds f32 range (e.g. Exposure), but never NaN,
        // never negative. Drago at 1e20 is deliberately far beyond world_max — out-of-domain, so
        // only the never-NaN/non-negative clauses apply there.
        let curves: [&dyn ToneCurve; 9] = [
            &Linear,
            &Clamp::default(),
            &Exposure::new(2.0).expect("valid gain"),
            &Reinhard,
            &ReinhardExtended::default(),
            &Aces,
            &Hable::default(),
            &Drago::new(100.0).expect("valid world max"),
            &Bt2390::new(1000.0, 100.0).expect("valid luminances"),
        ];
        for (i, curve) in curves.iter().enumerate() {
            for x in [0.0, 1e20, f32::MAX] {
                let y = curve.map(x);
                assert!(!y.is_nan(), "curve {i} returned NaN at {x}");
                assert!(y >= 0.0, "curve {i} returned {y} at {x}");
            }
        }
        // Exact values pin the guards themselves — a deleted or boundary-shifted guard survives
        // the NaN checks alone: the unclamped Aces rational is >= 1 for every x >= 7.2417, and
        // Hable evaluates at its clamp bound for any larger input.
        assert_eq!(Aces.map(1e20), 1.0);
        let h = Hable::default();
        assert_eq!(h.map(f32::MAX), h.map(1e18));
    }
}

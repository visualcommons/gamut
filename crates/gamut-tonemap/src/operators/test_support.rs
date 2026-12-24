//! Test helpers shared by every operator submodule's tests: float comparisons, the sampled
//! monotonicity check, and the f64 oracle harness with its error bounds.

use crate::ToneCurve;

/// Absolute tolerance for f32 comparisons of derived (non-exact) values.
const EPS: f32 = 1e-6;

pub(super) fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= EPS
}

pub(super) fn close_eps(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}

/// Assert `curve` is strictly increasing across a sampled grid (kills sign/operator mutants).
pub(super) fn assert_monotonic_increasing(
    curve: &impl ToneCurve,
    start: f32,
    step: f32,
    samples: u32,
) {
    let mut prev = curve.map(start);
    for i in 1..=samples {
        let y = curve.map(start + i as f32 * step);
        assert!(y > prev, "not increasing at sample {i}");
        prev = y;
    }
}

// -- f64 oracle ------------------------------------------------------------------------------
//
// The crate computes in f32 by decision (#1102; STATUS.md, "Settled design decisions"). These
// tests are what that decision answers to: each built-in `map` is compared with an independent
// f64 evaluation of the same published formula -- written out again here from
// references/tonemap/README.md, not by calling the f32 code, and without any of the f32
// overflow guards -- at every sample `oracle_inputs` yields.
//
// The bound is `|map(x) - f(x)| <= ORACLE_REL * |f(x)| + floor`. The relative term is the
// precision claim. The floor is per operator. For Linear, Clamp, Exposure, Reinhard,
// ReinhardExtended and Aces it is `ORACLE_SUBNORMAL`, the f32 subnormal grid: below
// `f32::MIN_POSITIVE` f32 has a fixed absolute spacing of 2⁻¹⁴⁹ and no relative precision, so
// that is the one place a relative bound cannot hold. For Hable and Drago it is
// `ORACLE_CANCEL`, because near zero those two lose every relative digit to f32 and no f32
// evaluation could do better: Hable's `partial` ends in a cancelling subtraction
// (`partial(0)` is a sub-ULP residual, not 0), and Drago's `ln(x + 1)` rounds `x + 1` to 1
// for `x ≤ 2⁻²⁴`. Where the exact value exceeds f32 the contract's saturation applies
// instead, and the f32 output must be `+inf`.

/// Relative-error bound of the f64 oracle: 8 f32 ULPs (`8 · f32::EPSILON` ≈ 9.5e-7). The
/// measured worst case across every operator and parameter set below stays under 2 ULPs
/// beside each operator's absolute floor (1.8 for `ReinhardExtended` at white `1e-4`, 1.5 for
/// `Aces`); the rest is headroom for other platforms' `powf`/`ln`/`log10`.
const ORACLE_REL: f64 = 8.0 * f32::EPSILON as f64;
/// Absolute floor for the operators that keep their relative digits down to the subnormal
/// range: 4 subnormal ULPs (`4 · 2⁻¹⁴⁹` ≈ 5.6e-45). A subnormal result carries up to half a
/// grid step from its own rounding plus whatever its subnormal operands carried in; four
/// steps covers each operator's chain with headroom. Above `f32::MIN_POSITIVE` it is
/// negligible beside the relative term, so it never loosens a normal output.
pub(super) const ORACLE_SUBNORMAL: f64 = 4.0 * 1.401_298_464_324_817e-45;
/// Absolute floor for Hable and Drago only, whose outputs near zero have no relative digits
/// left in f32: 4 ULPs of `1.0` (≈ 4.8e-7). The binding case is Drago: for `x ≤ 2⁻²⁴`,
/// `x + 1` rounds to 1 and `map` returns exactly 0 while the exact value there already
/// exceeds one ULP (`1.2e-7` at `x = 2.5e-8`, `world_max = 1`), so a one-ULP floor fails;
/// four covers the rest of that band.
pub(super) const ORACLE_CANCEL: f64 = 4.0 * f32::EPSILON as f64;

/// Every input the f64 oracle probes: zero, the smallest subnormal and normal f32, five
/// mantissas in every decade from `1e-45` to `1e38`, a dense grid over `[0, 16]` where every
/// curve bends, and `f32::MAX`.
fn oracle_inputs() -> Vec<f32> {
    let mut xs = vec![0.0, f32::from_bits(1), f32::MIN_POSITIVE, f32::MAX];
    for decade in -45..=38 {
        for mantissa in [1.0, 1.5, 2.5, 5.0, 7.5] {
            let x = (mantissa * 10.0_f64.powi(decade)) as f32;
            if x.is_finite() {
                xs.push(x);
            }
        }
    }
    xs.extend((0..=1024).map(|i| i as f32 / 64.0));
    xs
}

/// Assert `curve` tracks the f64 `oracle` within `ORACLE_REL` relative error plus the absolute
/// `floor` at every oracle input.
pub(super) fn assert_tracks_f64(curve: &impl ToneCurve, floor: f64, oracle: impl Fn(f64) -> f64) {
    for x in oracle_inputs() {
        let y = curve.map(x);
        let exact = oracle(f64::from(x));
        if exact > f64::from(f32::MAX) {
            assert_eq!(
                y,
                f32::INFINITY,
                "map({x:e}) must saturate: exact {exact:e}"
            );
            continue;
        }
        let err = (f64::from(y) - exact).abs();
        assert!(
            err <= ORACLE_REL * exact.abs() + floor,
            "map({x:e}) = {y:e}, f64 oracle {exact:e}, error {err:e}"
        );
    }
}

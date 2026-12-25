//! Tone-mapping math primitives for the gamut image-encoding workspace.
//!
//! Tone mapping compresses a high-dynamic-range (HDR) signal into a range a target display or
//! encoder can represent, trading absolute luminance for preserved relative contrast. This crate
//! provides the *math primitives* to do that — a small set of built-in tone curves plus an
//! extensible [`ToneCurve`] trait so consumers can supply their own — and [`HdrToSdr`], which joins
//! them to `gamut_color`'s transfer functions. It deliberately stops there: it performs no
//! colour-space conversion, gamut mapping, or pixel I/O.
//!
//! # Items
//!
//! Every item lives at the crate root, its one public path.
//!
//! - [`ToneCurve`] — the trait every operator implements, with an in-place slice helper and a
//!   blanket impl so a plain `Fn(f32) -> f32` closure is itself a curve.
//! - The built-in curves: [`Reinhard`] / [`ReinhardExtended`], the filmic [`Aces`] and [`Hable`],
//!   [`Drago`] logarithmic mapping, [`Exposure`] pre-scaling, the [`Linear`] passthrough,
//!   [`Clamp`], and the BT.2390 EETF, [`Bt2390`] — the reference PQ display mapping, over
//!   absolute luminance in cd/m², with [`Bt2390::mapper`] applying it to whole pixels as the
//!   Report's R′G′B′, YRGB or maxRGB option.
//! - [`ToneMapper`] — the RGB-aware counterpart: a map from a whole linear-light pixel, and
//!   [`CurveToneMapper`], which applies any [`ToneCurve`] to a pixel per channel, from its
//!   luminance, or from its brightest channel ([`ApplyMode`]), between explicit source and target
//!   peaks and with ffmpeg `tonemap`'s desaturation ([`DEFAULT_DESAT`]).
//! - [`Bt2446a`] — ITU-R BT.2446 Method A, a [`ToneMapper`] that is not a curve in a mode: it tone
//!   maps the luma of the gamma-encoded BT.2020 pixel in a perceptually linearized domain and
//!   rescales the colour differences by how far the luma moved, from linear cd/m² to linear cd/m².
//! - [`ToneOperator`] / [`ToneParams`] — the plain-data route to the same operators for a caller
//!   that selects one at run time (a C caller, a config file): a fieldless `#[repr(u8)]` selector
//!   plus a `Copy` record of every operator's parameters and the [`CurveToneMapper`] settings,
//!   built by [`ToneParams::mapper`] into a mapper over [`BuiltinCurve`], which maps exactly as the
//!   direct construction does ([`Bt2390::mapper`]'s Report options, for the EETF).
//! - [`HdrToSdr`] — the assembled conversion of an encoded pixel: linearize a PQ or HLG signal, run
//!   any [`ToneMapper`], re-encode for SDR, with the reference white and peaks stated explicitly.
//!   The transfer functions are named by [`TransferCharacteristics`], re-exported from
//!   `gamut_color`.
//! - Per-operator parameter defaults: [`SDR_WHITE_NORMALIZED`], [`DEFAULT_REINHARD_WHITE`],
//!   [`DEFAULT_HABLE_WHITE`] and [`DEFAULT_DRAGO_BIAS`]. (Absolute reference luminances in nits
//!   live in [`gamut_core::luminance`].)
//!
//! # Inputs and the HDR-to-SDR pipeline
//!
//! Curves take a single non-negative *linear-light* value — a per-channel RGB component or a
//! luminance. A full HDR-to-SDR conversion is three steps, of which a curve is the middle one:
//!
//! 1. Linearize the source signal, identified by its transfer function (e.g. `Pq` or `Hlg` from
//!    [`TransferCharacteristics`]).
//! 2. Apply a [`ToneCurve`] from this crate to the linear values.
//! 3. Re-encode through the target SDR transfer function (e.g. `Srgb`).
//!
//! Keeping the boundary there means a curve is just `f32 -> f32` and reusable outside any colour
//! pipeline. Where hue matters more than that simplicity, step 2 is a [`ToneMapper`] instead, which
//! sees the whole RGB pixel.
//!
//! [`HdrToSdr`] runs the three steps over a `ToneMapper`, calling `gamut_color` for steps 1 and 3;
//! its documentation states the units each step hands to the next.
//!
//! # Precision
//!
//! Curves compute in **`f32`**, and that is the one precision this crate offers. `gamut_color`'s
//! transfer functions in steps 1 and 3 work in `f64`, so a caller composing the steps (as
//! [`HdrToSdr`] does) narrows each linear value to `f32` (`value as f32`) on the way into
//! [`ToneCurve::map`] and widens the result (`f64::from(mapped)`) on the way out. Narrowing costs at most half an `f32` ULP of the linear
//! value — about 6e-8 relative, far below any display or 16-bit code step — and every built-in
//! curve is tested against an independent `f64` evaluation of its published formula to within
//! `8 · f32::EPSILON` relative error across the whole `f32` input range at representative
//! parameters. The only absolute allowance is a floor where f32 has no relative digits to give:
//! four subnormal steps (`4 · 2⁻¹⁴⁹`) for every curve, and for `Hable` and `Drago` alone, whose
//! near-zero outputs cancel or round away in f32, `4 · f32::EPSILON`. Degenerate parameters the
//! constructors still admit (a Hable white of `1e-30`, say) keep only the never-NaN contract. Where `f64` end to end matters more than throughput — an
//! encoder-exact reference path — evaluate the published formula in `f64` directly, as
//! `gamut_color` does for its own PQ-to-SDR conversion.
//!
//! # Example
//!
//! ```
//! use gamut_tonemap::{ReinhardExtended, ToneCurve};
//!
//! let curve = ReinhardExtended::new(4.0)?; // linear white point = 4.0
//! let display = curve.map(2.5);
//! assert!(display > 0.0 && display < 1.0);
//!
//! // Any closure is also a curve:
//! let gamma = |x: f32| x.powf(1.0 / 2.2);
//! let mut linear = [0.2_f32, 0.8, 3.0];
//! gamma.map_slice(&mut linear);
//! # Ok::<(), gamut_core::Error>(())
//! ```
#![forbid(unsafe_code)]

// Compiles README.md's code blocks as doctests; exists only while rustdoc collects them.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

mod constants;
mod curve;
mod mapper;
mod operators;
mod pipeline;
mod selector;

// Executable laws for the `ToneCurve` contract, shared by this crate's property tests and the
// out-of-tree fuzz tier (`test-support`). Not part of the stable API; see `docs/testing.md`.
// A plain comment, not `///`: outer docs here would make rustdoc resolve the module's own `//!`
// intra-doc links from the crate root, where its items are not in scope.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod invariants;

pub use constants::{
    DEFAULT_DRAGO_BIAS, DEFAULT_HABLE_WHITE, DEFAULT_REINHARD_WHITE, SDR_WHITE_NORMALIZED,
};
pub use curve::ToneCurve;
// The foreign type `HdrToSdr`'s signatures name, so a caller needs no direct dependency on
// gamut-color to spell it.
pub use gamut_color::TransferCharacteristics;
pub use mapper::{ApplyMode, CurveToneMapper, DEFAULT_DESAT, ToneMapper};
pub use operators::{
    Aces, Bt2390, Bt2446a, Clamp, Drago, Exposure, Hable, Linear, Reinhard, ReinhardExtended,
};
pub use pipeline::HdrToSdr;
pub use selector::{BuiltinCurve, ToneOperator, ToneParams};

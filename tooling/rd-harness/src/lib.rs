//! Dev-only **rate–distortion toolkit** for gamut's codec experiments (issue #1215).
//!
//! One crate owns how an experiment turns encodes into a verdict, so two harnesses cannot report
//! numbers computed by different definitions:
//!
//! - [`RdPoint`] and [`RdCurve`]: a rate (any positive unit — bytes, bits per pixel — as long as
//!   both curves of a comparison use the same one) and a quality score where higher is better.
//! - [`bd_rate`]: the **one** Bjøntegaard-delta rate definition, documented on the function. It
//!   always reports the overlapping score interval it averaged over, and a pair of curves that do
//!   not overlap is [`NotComparable`], never a number: outside the overlap a BD-rate is
//!   extrapolation.
//! - [`convex_hull`]: the efficient upper convex hull of a set of points over (rate, score).
//! - Metric adapters: [`psnr_planes`] and [`psnr_from_sse`] over sample planes, and
//!   [`ssimulacra2_srgb8`] (SSIMULACRA 2 through `tooling/perceptual-oracle`).
//!
//! The crate is codec-agnostic: it takes byte counts and pixel buffers, and depends on no gamut
//! crate. That also means it does not decide *where* a score is measured. The same encoder scored
//! on its coded planes (an AV1 encode's YCbCr reconstruction against its YCbCr input) and on the
//! presented image (an AVIF decoded to sRGB against the sRGB source, which also charges the
//! RGB → YCbCr conversion and chroma subsampling) gives different numbers. Both are measurable
//! here; every reported number names its level.
//!
//! These are measurements, not the tests that kill a codec's mutants: an RD harness built on this
//! crate does not count toward any crate's mutation gate.

mod bd;
mod curve;
mod hull;
mod metric;

pub use bd::{BdRate, NotComparable, bd_rate};
pub use curve::{RdCurve, RdPoint};
pub use hull::convex_hull;
pub use metric::{GeometryError, psnr_from_sse, psnr_planes, ssimulacra2_srgb8};
pub use perceptual_oracle::Error as Ssimulacra2Error;

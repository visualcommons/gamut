//! `gamut` — the umbrella crate for a collection of space-efficient image encoding libraries.
//!
//! This crate re-exports the high-level APIs of the format-specific crates behind Cargo
//! features, so a consumer compiles only the codecs they need:
//!
//! ```sh
//! cargo add gamut -F avif,jxl
//! ```
//!
//! [`core`] (re-exported from [`gamut-core`](https://crates.io/crates/gamut-core)) is always
//! available and provides the shared [`core::EncodeImage`] / [`core::DecodeImage`] traits, the
//! branded [`core::ImageRef`] / [`core::ImageBuf`] buffers, and the common [`core::Error`] type.
//! Every other module appears only when its Cargo feature is enabled. A container primitive
//! (`ifd`, `riff`, `isobmff`, `heif`) is re-exported only under the feature of its own name: a
//! format feature compiles the container its crate builds on without exposing it, and the types a
//! format crate's own signatures reach (such as `gamut-tiff`'s and `gamut-dng`'s IFD subset) are
//! re-exported from that format's module. Which feature re-exports
//! which crate is kept in one place, the
//! [feature table of this crate's README](https://github.com/visualcommons/gamut/blob/master/crates/gamut/README.md#features).
#![forbid(unsafe_code)]

// Compiles README.md's code blocks as doctests; exists only while rustdoc collects them. The
// README's example encodes AVIF, so it compiles only with that feature.
#[cfg(all(doctest, feature = "avif"))]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

// The same for the workspace README, whose example needs these three formats. It is outside this
// package, which is safe because a published crate is never built with `doctest`.
#[cfg(all(doctest, feature = "avif", feature = "png", feature = "webp"))]
#[doc = include_str!("../../../README.md")]
struct WorkspaceReadmeDoctests;

/// `cmm` alone names the transform's inputs: `gamut::icc` comes with it, not only with
/// `metadata`. Built under `cargo test -p gamut --no-default-features --features cmm --doc`.
///
/// ```
/// use gamut::cmm::{IccTransform, TransformOptions, transform_in_place};
/// use gamut::core::{Dimensions, ImageBuf, Rgb8};
/// use gamut::icc::{BuiltinProfile, IccProfile, RenderingIntent};
///
/// let srgb = IccProfile::builtin(BuiltinProfile::Srgb).expect("sRGB is built in");
/// let options =
///     TransformOptions::default().with_intent(RenderingIntent::MediaRelativeColorimetric);
/// let transform = IccTransform::between(&srgb, &srgb, options)?;
/// let mut image = ImageBuf::<Rgb8>::new(vec![12, 128, 250], Dimensions::new(1, 1)?)?;
/// transform_in_place(&transform, &mut image)?;
/// assert_eq!(image.as_samples(), [12, 128, 250]);
/// # Ok::<(), gamut::core::Error>(())
/// ```
#[cfg(all(doctest, feature = "cmm"))]
struct CmmDoctests;

/// The version of this `gamut` library crate, taken from its `Cargo.toml` at compile time.
///
/// Exposed so tooling (e.g. the `gamut` CLI's `-V` output) can report the resolved library
/// version without hardcoding it. Because each workspace crate is versioned independently, this
/// can differ from the version of the binary or consumer that links it.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// Which metadata carrier each gamut format crate can locate or write (its docs are the module's
// own). Here rather than in `gamut-metadata` because it is a table over the format crates, and the
// umbrella is the crate that holds that list; behind `metadata` because it speaks the facade's
// `Carrier`.
#[cfg(feature = "metadata")]
pub mod capability;

#[cfg(feature = "av1")]
pub use gamut_av1 as av1;
#[cfg(feature = "av2")]
pub use gamut_av2 as av2;
#[cfg(feature = "avif")]
pub use gamut_avif as avif;
#[cfg(feature = "primitives")]
pub use gamut_bitstream as bitstream;
#[cfg(feature = "cmm")]
pub use gamut_cmm as cmm;
#[cfg(feature = "codec-abi")]
pub use gamut_codec_abi as codec_abi;
#[cfg(feature = "primitives")]
pub use gamut_color as color;
pub use gamut_core as core;
#[cfg(feature = "dng")]
pub use gamut_dng as dng;
#[cfg(feature = "primitives")]
pub use gamut_dsp as dsp;
#[cfg(feature = "metadata")]
pub use gamut_exif as exif;
#[cfg(feature = "heic")]
pub use gamut_heic as heic;
#[cfg(feature = "heif")]
pub use gamut_heif as heif;
// Also under `cmm`: every gamut-cmm constructor takes gamut-icc's profile types, which gamut-cmm
// does not re-export.
#[cfg(any(feature = "metadata", feature = "cmm"))]
pub use gamut_icc as icc;
#[cfg(feature = "ifd")]
pub use gamut_ifd as ifd;
#[cfg(feature = "metadata")]
pub use gamut_iptc as iptc;
#[cfg(feature = "isobmff")]
pub use gamut_isobmff as isobmff;
#[cfg(feature = "jpeg")]
pub use gamut_jpeg as jpeg;
#[cfg(any(feature = "jxl", feature = "jxl-encode-pure"))]
pub use gamut_jxl as jxl;
#[cfg(feature = "metadata")]
pub use gamut_metadata as metadata;
#[cfg(feature = "png")]
pub use gamut_png as png;
#[cfg(feature = "riff")]
pub use gamut_riff as riff;
#[cfg(feature = "tiff")]
pub use gamut_tiff as tiff;
#[cfg(feature = "tonemap")]
pub use gamut_tonemap as tonemap;
#[cfg(feature = "vvc")]
pub use gamut_vvc as vvc;
#[cfg(feature = "webp")]
pub use gamut_webp as webp;
#[cfg(feature = "metadata")]
pub use gamut_xmp as xmp;

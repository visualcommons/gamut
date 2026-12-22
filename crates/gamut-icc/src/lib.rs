//! `gamut-icc` — ICC color profile parsing and serialization.
//!
//! An ICC profile is the self-describing colour-characterization blob embedded in images (the WebP
//! `ICCP` chunk, the AVIF/HEIF `colr` box of type `prof`, a JPEG `APP2` segment): a 128-byte header,
//! a tag table, then the tag element data the table points at. It is a flat, offset-indexed binary
//! format that needs neither the TIFF/IFD machinery nor XML.
//!
//! Layouts follow **ICC.1:2022** (profile version 4.4, equivalent to ISO 15076-1; see
//! `references/icc`). Profile **v2** — still the most common version in real images — is supported,
//! including its legacy `textDescriptionType`.
//!
//! # Reading and writing
//!
//! [`IccProfile::parse`] decodes a profile and [`IccProfile::to_bytes`] re-serializes it; look tags
//! up with [`IccProfile::get`], optionally via the [`KnownTag`] catalogue. [`IccReader`] and
//! [`IccWriter`] carry options (strict parsing; profile-ID recomputation).
//! [`IccProfile::validate`] reports any ICC.1:2022 §8 required tags missing for the profile's
//! device class, and a `cicp` tag whose `MatrixCoefficients` breaks §10.3 for the header's data
//! colour space.
//!
//! # Built-in profiles
//!
//! [`IccProfile::builtin`] constructs a spec-valid v4 matrix/TRC profile for a named
//! [`BuiltinProfile`] space, [`IccProfile::gray_with_gamma`] the monochrome equivalent, and
//! [`IccProfile::from_cicp`] / [`IccProfile::from_source_profile`] the same from what a codec
//! actually signals — an H.273 code-point triple, or a [`gamut_color::SourceProfile`].
//! [`IccProfile::from_cicp_with`] takes a [`CicpTransferReading`] as well, for the BT.1886
//! display reading of the BT.709-family transfers in place of the literal inverse OETF. Each
//! returns `None` for signalling no matrix/TRC profile can describe. The colorimetry behind them
//! is [`gamut_color`]'s, never restated here; see `src/builtin/`. [`IccProfile::lab_v4`],
//! [`IccProfile::lab_v2`] and [`IccProfile::xyz`] are the PCS identity profiles a transform
//! chain ends on to get colorimetry out — Little-CMS's built-in Lab and XYZ profiles, tag for
//! tag.
//!
//! ```no_run
//! use gamut_icc::{IccProfile, KnownTag, TagData};
//!
//! # fn demo(bytes: &[u8]) -> Result<(), gamut_icc::IccError> {
//! let profile = IccProfile::parse(bytes)?;
//! if let Some(TagData::Xyz(white)) = profile.get(KnownTag::MediaWhitePoint) {
//!     println!("media white point: {:?}", white[0].to_f64());
//! }
//! let serialized = profile.to_bytes()?; // spec-valid bytes, ready to re-embed
//! # let _ = serialized;
//! # Ok(())
//! # }
//! ```
//!
//! # Scope
//!
//! Every ICC.1:2022 §10 element type is decoded semantically (see [`TagData`]). Any element type not
//! defined in §10 — iccMAX's `multiProcessElementsType`, or private/unregistered types — is
//! preserved verbatim as [`TagData::Raw`], so every profile round-trips losslessly regardless of
//! what it carries. Applying a profile's transform (a CMM), and building transforms from
//! [`gamut_color`], are out of scope — the `to_f64`/`eval` accessors are the seam for that — as is
//! **iccMAX** (`ICC.2`), a separate next-generation profile format. Note the distinction from the
//! built-in constructors above: this crate reads `gamut-color`'s colorimetry to *describe* a
//! colour space, and still applies nothing.
//!
//! # Stability
//!
//! The current major's surface follows a few deliberate policies:
//!
//! - **Plain-data model.** The tag structs expose public fields and are *not* `#[non_exhaustive]`:
//!   they mirror layouts ICC.1:2022 froze, so they will not grow fields. The three open sets —
//!   [`TagData`] (new semantic decoders), [`KnownTag`] (catalogue entries) and [`ColorSpace`]
//!   (§7.2.6, whose Table 19 ICC revisions have grown before) — are `#[non_exhaustive]` and grow
//!   additively.
//! - **Exhaustive enums mirror closed spec registries**: [`DeviceClass`] (§7.2.5),
//!   [`RenderingIntent`] (§7.2.15), [`ClutPrecision`], [`Curve`] (the three count-selected §10.6
//!   encodings), [`CurveOrParametric`] and [`EmbeddedDescription`] (the only element types those
//!   slots admit).
//! - **Header enums are C-portable.** [`DeviceClass`], [`ColorSpace`] and [`RenderingIntent`] are
//!   fieldless `#[repr(u32)]` enums whose discriminants are the header words themselves — a class
//!   or colour-space signature as a big-endian `u32`, an intent's number — so `as u32` is the
//!   value on disk. The `nCLR` family is one variant per colorant count.
//! - **The `tags` vec is the model.** [`IccProfile::tags`] keeps file order (the byte-fidelity
//!   contract for re-serialization); duplicate signatures are rejected at parse *and* write;
//!   [`IccProfile::get`] is a linear first-match scan, sized for the dozens of tags real profiles
//!   carry.
//! - **Writes are validated.** Serialization returns `Err` for hand-built data that violates an
//!   invariant the decoder establishes, instead of emitting a corrupt profile; a parsed profile
//!   always serializes. The format's `u32` sizes and offsets cap a serialized profile at 4 GiB.
#![forbid(unsafe_code)]

// Compiles README.md's code blocks as doctests; exists only while rustdoc collects them.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

mod budget;
mod builtin;
mod bytes;
mod cicp;
mod colorant;
mod curve;
mod data;
mod dict;
mod error;
mod header;
mod lut;
mod measurement;
mod mluc;
mod named_color;
mod primitives;
mod profile;
mod reader;
mod sequence;
mod tag_types;
mod tags;
mod validate;
mod writer;

pub use builtin::{BuiltinProfile, CicpTransferReading};
pub use colorant::{Colorant, ColorantOrder, ColorantTable};
pub use curve::{Curve, CurveOrParametric, ParametricCurve};
pub use data::DataElement;
pub use dict::{Dict, DictEntry};
pub use error::{IccError, Result};
pub use header::{
    ColorSpace, DeviceClass, ProfileHeader, ProfileId, ProfileVersion, RenderingIntent,
};
pub use lut::{Clut, ClutPrecision, Lut8, Lut16, LutAToB, LutBToA, Matrix3x3, Matrix3x4};
pub use measurement::{Chromaticity, Measurement, ViewingConditions};
pub use mluc::{Mluc, MlucRecord, TextDescription};
pub use named_color::{NamedColor, NamedColor2};
pub use primitives::{DateTime, S15Fixed16, Signature, U8Fixed8, U16Fixed16, XyzNumber};
pub use profile::{IccProfile, Tag};
pub use reader::IccReader;
pub use sequence::{
    EmbeddedDescription, ProfileDescription, ProfileIdentifier, ProfileSequenceDesc,
    ProfileSequenceIdentifier, Response16, ResponseCurve, ResponseCurveSet16,
};
pub use tag_types::TagData;
pub use tags::KnownTag;
pub use validate::ConformanceIssue;
pub use writer::IccWriter;

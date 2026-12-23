//! `gamut-exif` — EXIF image metadata parsing and serialization.
//!
//! An EXIF blob is an optional `Exif\0\0` marker followed by a TIFF stream (the JPEG `APP1`
//! payload, the WebP `EXIF` chunk, the PNG `eXIf` chunk, the AVIF/HEIF `Exif` item). Its structure
//! is a chain of IFDs — the 0th (primary image) and 1st (thumbnail) directories, plus the Exif,
//! GPS, and Interoperability sub-IFDs reached through pointer tags — so this crate builds on the
//! shared [`gamut_ifd`](https://crates.io/crates/gamut-ifd) TIFF/IFD core and adds the EXIF tag
//! dictionary, typed value access, GPS/thumbnail models, and the sub-IFD layout on top.
//!
//! Because EXIF *is* a constrained profile of TIFF, the value model is [`gamut_ifd::Value`] itself
//! — re-exported here rather than duplicated — and the directories are [`gamut_ifd::Ifd`]s reached
//! through [`Exif`]'s accessors. Tags and semantics follow **Exif 3.0** (CIPA DC-008;
//! `references/exif`), with Exif 2.32 retained for legacy tag compatibility.
//!
//! [`Exif::parse`] reads a blob and [`Exif::to_bytes`] re-serialises it (preserving the byte order);
//! read tags with the typed accessors or the [`ExifTag`] catalogue.
//!
//! Two further read entry points sit on [`ExifReader`]:
//! [`parse_from`](ExifReader::parse_from) reads through [`gamut_ifd::ReadAt`] rather than a slice,
//! so EXIF can be pulled out of a large raw file without loading it, and
//! [`parse_with_report`](ExifReader::parse_with_report) returns a [`ReadReport`] naming the
//! sub-IFDs, thumbnail ranges and trailing directories the lenient reader discarded — see
//! [`ReadReport`] for what that covers and what it deliberately does not. `parse` is the `&[u8]` case
//! of `parse_from` and stays silent.
//!
//! A 1st IFD carrying `JPEGInterchangeFormat` with no `JPEGInterchangeFormatLength` is named in
//! the report and rejected in [`strict`](ExifReader::with_strict) mode as the unreadable range it is —
//! an offset with nothing to size it addresses bytes that cannot be read. That rule is structural,
//! not a support level: Exif 3.0 §4.6.9.2 Table 21 states the pair's level only *per
//! thumbnail-format column*, an axis that is not the two-valued `Compression` tag — which this
//! reader does not consult, though [`Thumbnail::compression`]
//! exposes it to callers; why it stays unconditional is recorded on
//! [`DropReason::ThumbnailLengthMissing`]. It refuses no conformant input: the table gives both tags
//! the same level in all four columns — `M` under **Compressed**, `N` (not allowed to record) under
//! the three uncompressed ones — so an offset with no length is non-conformant under every one of
//! them. An error message's offset is a position in the buffer the caller handed in (so it counts
//! an `Exif\0\0` marker), while a [`Dropped::offset`] is relative to the TIFF stream.
//!
//! Writing has one extra door. Every tag in the five CIPA DC-008 tables that define one — Table 6,
//! Tables 8 and 9, Table 14 and Table 16 — carries the field type and component count that table
//! mandates for it ([`ExifTag::field_types`], [`ExifTag::component_count`]), and
//! [`set_tag_checked`] refuses a value that contradicts them. The three IFD-pointer tags DC-008
//! defines in their own sections outside those tables are deliberately not catalogued — see
//! [`ExifTag`] for why.
//! A handful of catalogued tags come from other specifications and are carried only for
//! compatibility; DC-008 mandates nothing for them, their `field_types` is empty, and
//! [`set_tag_checked`] claims no constraint — see [`ExifTag`] for which they are.
//!
//! Everything else on the write path is lenient on purpose, because a caller reproducing a
//! non-conformant source file must be able to: [`Exif::set_tag`], [`Exif::set`],
//! [`Exif::exif_ifd_mut`], [`Exif::gps_ifd_mut`], [`Exif::interop_ifd_mut`] and
//! [`Exif::set_gps_ifd`] all write whatever they are given, as do their `image_mut` /
//! `set_exif_ifd` / `set_interop_ifd` siblings. So does the entire read path.
//!
//! The optional `describe` feature (default **off**) adds `describe`, `described_values`,
//! `default_value` and `reference_code`: what the enumerated tags' values *mean*, in the
//! specification's own wording, plus `flash` and `FlashDescription` for the `Flash` bitfield. It
//! is a few kilobytes of static strings a consumer that only writes or round-trips metadata never
//! reads, which is why it is opt-in. (Those names are not linked here: the items do not exist when
//! the feature is off.) A consumer of the `gamut-metadata` facade
//! or the `gamut` umbrella turns it on through their `exif-describe` feature, which forwards it.
//!
//! ```
//! use gamut_exif::{ByteOrder, Exif, ExifTag, Value};
//!
//! let mut exif = Exif::new(ByteOrder::LittleEndian);
//! exif.set_tag(ExifTag::Make, Value::Ascii("gamut".into()));
//! exif.set_tag(ExifTag::FNumber, Value::Rational(vec![(28, 10)]));
//!
//! let bytes = exif.to_bytes()?; // Exif\0\0 + TIFF, ready to embed
//! let parsed = Exif::parse(&bytes)?;
//! assert_eq!(parsed.make(), Some("gamut"));
//! assert_eq!(parsed.f_number().and_then(|r| r.to_f64()), Some(2.8));
//! # Ok::<(), gamut_exif::ExifError>(())
//! ```
#![forbid(unsafe_code)]

// Compiles README.md's code blocks as doctests; exists only while rustdoc collects them.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

#[cfg(feature = "describe")]
mod describe;
mod error;
mod exif;
mod gps;
mod maker_note;
mod reader;
mod report;
mod stream;
mod tag;
mod thumbnail;
mod value;
mod writer;

// EXIF is a TIFF profile: reuse the container's value and directory types directly rather than
// wrapping them in a parallel model.
#[cfg(feature = "describe")]
pub use describe::{
    FlashDescription, default_value, describe, described_values, flash, reference_code,
};
pub use error::{ExifError, Result};
pub use exif::{Exif, ExifEdition};
pub use gamut_ifd::{ByteOrder, FieldType, Ifd, Value};
#[cfg(feature = "geocoordinates")]
pub use gps::GpsConversionError;
pub use gps::{
    AltitudeRef, GpsAltitude, GpsInfo, GpsLatitude, GpsLongitude, LatitudeRef, LongitudeRef,
};
pub use maker_note::apple::AppleMakerNote;
pub use maker_note::canon::CanonMakerNote;
pub use maker_note::casio::{Casio1Tags, Casio2Tags, CasioMakerNote};
pub use maker_note::fujifilm::FujifilmMakerNote;
pub use maker_note::leica::{Leica4Tags, Leica9Tags, LeicaMakerNote};
pub use maker_note::minolta::MinoltaMakerNote;
pub use maker_note::nikon::{
    Nikon2Tags, Nikon3Tags, NikonCipherKey, NikonColorBalance, NikonLensData, NikonMakerNote,
    NikonRecord, NikonRecordKind, NikonRecordLayout, NikonShotInfo,
};
pub use maker_note::olympus::{
    OlympusCameraSettingsTags, OlympusEquipmentTags, OlympusMakerNote, OlympusTags,
};
pub use maker_note::panasonic::PanasonicMakerNote;
pub use maker_note::pentax::PentaxMakerNote;
pub use maker_note::samsung::{SamsungMakerNote, SamsungPictureWizard};
pub use maker_note::sigma::SigmaMakerNote;
pub use maker_note::sony::SonyMakerNote;
pub use maker_note::{
    AdobeMakerNote, MakerNote, MakerNoteDialect, MakerNoteLayout, MakerNoteVendor, OffsetBase,
};
pub use reader::{ExifReader, ReadOutcome};
pub use report::{DropReason, Dropped, DroppedEntry, DroppedRegion, EntryDropReason, ReadReport};
pub use tag::{ExifTag, IfdKind, TagCount};
pub use thumbnail::Thumbnail;
pub use value::{Rational, SRational, as_text};
pub use writer::{ExifWriter, check_tag, set_tag_checked};

//! The vendor-specific `MakerNote` block (Exif tag `0x927C`), the copy of it Adobe DNG Converter
//! moves into a DNG's `DNGPrivateData` (an `Adobe\0MakN` record), and the note a Pentax, Samsung
//! or Ricoh body writes there itself.

pub mod apple;
pub mod canon;
pub mod casio;
pub mod fujifilm;
pub mod leica;
pub mod minolta;
pub mod nikon;
pub mod olympus;
pub mod panasonic;
pub mod pentax;
pub mod samsung;
pub mod sigma;
pub mod sony;

use gamut_core::ErrorKind;
use gamut_ifd::{AuditFinding, ByteOrder, Ifd, IfdReader, RawIfd, ReadAt, Rebased, Value, Variant};

use crate::error::Result;
use crate::value::{Rational, SRational, as_text};

/// The bytes a one-entry IFD occupies before its next-IFD pointer: a 2-byte entry count plus one
/// 12-byte entry. A note shorter than its header plus this holds no IFD to decode.
const ONE_ENTRY_IFD: usize = 14;

/// A decoded-only-as-far-as-the-vendor MakerNote block (Exif tag `0x927C`): its detected vendor
/// and its raw bytes.
///
/// `MakerNote` is an `UNDEFINED` blob of vendor-proprietary data — usually a mini-IFD with
/// per-vendor quirks (its own header, byte order, and offset base). The crate preserves the bytes
/// verbatim, detects the vendor (from the `Make` tag), and resolves the block's **dispatch layout**
/// — which header dialect it is, the byte order and position of its IFD, and what that IFD's value
/// offsets count from. On top of that layout sit read-only per-vendor views:
///
/// - **Canon** — [`CanonMakerNote`](canon::CanonMakerNote), through [`MakerNote::canon`]
///   (issue #977).
/// - **Leica** — [`LeicaMakerNote`](leica::LeicaMakerNote), through [`MakerNote::leica`]
///   (issue #978).
/// - **Sony** — [`SonyMakerNote`](sony::SonyMakerNote), through [`MakerNote::sony`] (issue #980),
///   for the [`Sony2`](MakerNoteDialect::Sony2) and [`Sony1`](MakerNoteDialect::Sony1) dialects
///   (issue #1033).
/// - **Fujifilm** — [`FujifilmMakerNote`](fujifilm::FujifilmMakerNote), through
///   [`MakerNote::fujifilm`] (issue #981), for the [`Fujifilm`](MakerNoteDialect::Fujifilm)
///   dialect, Leica's Fujifilm-built bodies included.
/// - **Apple** — [`AppleMakerNote`](apple::AppleMakerNote), through [`MakerNote::apple`]
///   (issue #976).
/// - **Nikon** — [`NikonMakerNote`](nikon::NikonMakerNote), through [`MakerNote::nikon`]
///   (issue #979), for all three Nikon dialects; the enciphered records stay opaque.
/// - **Olympus / OM System** — [`OlympusMakerNote`](olympus::OlympusMakerNote), through
///   [`MakerNote::olympus`] (issue #982), for all three Olympus dialects, the subdirectories of
///   an [`Olympus2`](MakerNoteDialect::Olympus2) or [`OmSystem`](MakerNoteDialect::OmSystem) note
///   included.
/// - **Panasonic** — [`PanasonicMakerNote`](panasonic::PanasonicMakerNote), through
///   [`MakerNote::panasonic`] (issue #983), for the [`Panasonic`](MakerNoteDialect::Panasonic)
///   dialect and Leica's Panasonic-format [`Leica10`](MakerNoteDialect::Leica10).
/// - **Pentax / Ricoh** — [`PentaxMakerNote`](pentax::PentaxMakerNote), through
///   [`MakerNote::pentax`] (issue #984), for the [`Pentax`](MakerNoteDialect::Pentax) and
///   [`PentaxDng`](MakerNoteDialect::PentaxDng) dialects, which Ricoh and Pentax-built Samsung
///   bodies write too, and their [`SamsungDng`](MakerNoteDialect::SamsungDng) and
///   [`RicohDng`](MakerNoteDialect::RicohDng) headers (issue #1306).
/// - **Samsung** — [`SamsungMakerNote`](samsung::SamsungMakerNote), through
///   [`MakerNote::samsung`] (issue #985), for the [`Samsung`](MakerNoteDialect::Samsung) dialect
///   of genuine Samsung bodies.
/// - **Sigma** — [`SigmaMakerNote`](sigma::SigmaMakerNote), through [`MakerNote::sigma`]
///   (issue #986), for the [`Sigma`](MakerNoteDialect::Sigma) dialect, Foveon's signature
///   included.
/// - **Casio** — [`CasioMakerNote`](casio::CasioMakerNote), through [`MakerNote::casio`]
///   (issue #987), for both Casio dialects, [`Casio1`](MakerNoteDialect::Casio1) and
///   [`Casio2`](MakerNoteDialect::Casio2).
/// - **Minolta / Konica Minolta** — [`MinoltaMakerNote`](minolta::MinoltaMakerNote), through
///   [`MakerNote::minolta`] (issue #988), for the [`Minolta`](MakerNoteDialect::Minolta) dialect.
///
/// Every other vendor's tags stay undecoded; their views are the remainder of issue #418 and can
/// be added without breaking this API (every MakerNote enum and the layout struct are
/// `#[non_exhaustive]`). A view only reads: the block's bytes are never rewritten from it.
///
/// A DNG that Adobe DNG Converter wrote has no `0x927C` tag: the converter moves the raw file's
/// note into `DNGPrivateData` as an `Adobe\0MakN` record (issue #989).
/// [`MakerNote::from_adobe_makn`] reads it back, with the original file's byte order and the
/// note's original offset, which every view above then takes as `outer` and `note_at`. A Pentax,
/// Pentax-built Samsung or Ricoh body writing a DNG puts its note there itself, as the whole
/// block (issue #1306); [`MakerNote::from_dng_private_data`] reads either kind.
///
/// # Dispatch
///
/// [`MakerNoteLayout::detect`] follows exiv2's dispatch table (`TiffMnCreator::registry_` and the
/// `*MnHeader` classes in `third_party/exiv2/src/makernote_int.cpp`; summarised at
/// <https://exiv2.org/makernote.html>), plus Apple and Leica, which exiv2 does not handle
/// (ExifTool's `MakerNoteApple` and `MakerNoteLeica*` entries; Leica's are staked in
/// `references/exif/leica/README.md`). The vendor picks the candidate dialects and the note's own
/// signature picks among them. See `references/exif/README.md` for the per-dialect table and where
/// this reader deliberately differs from exiv2. A note no dialect recognises has no layout and
/// stays opaque.
///
/// # Round-trip behaviour
///
/// The *bytes* always round-trip exactly (value-level); resolving a layout reads them and changes
/// nothing. Additionally, a model that came from [`Exif::parse`](crate::Exif::parse) records the
/// note's absolute source offset ([`Exif::maker_note_offset`](crate::Exif::maker_note_offset)),
/// and the writer **pins** the note's byte range at that exact position on a rewrite — so
/// TIFF-header-absolute internal offsets a vendor encodes ([`OffsetBase::TiffHeader`]: Canon and
/// most others) stay valid even when edits shift the surrounding directories (issue #263). Only
/// when the new layout makes the pin unsatisfiable (the directory region grows past the note's old
/// position) does the writer fall back to relocating the block, in which case such vendor-internal
/// offsets may go stale. Note-relative offsets ([`OffsetBase::MakerNote`]) survive a relocation
/// too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MakerNote {
    /// The vendor whose dialect the block follows (detected from `Make`; [`MakerNoteVendor::Unknown`]
    /// if unrecognised).
    pub vendor: MakerNoteVendor,
    /// The opaque, verbatim block bytes.
    pub bytes: Vec<u8>,
}

impl MakerNote {
    /// The block's dispatch layout, given `outer` — the byte order of the TIFF stream the note sits
    /// in ([`Exif::byte_order`](crate::Exif::byte_order)), which most dialects inherit.
    ///
    /// `None` when the vendor has no known dialect or the bytes match none of its signatures; the
    /// block then stays opaque. See [`MakerNoteLayout::detect`].
    #[must_use]
    pub fn layout(&self, outer: ByteOrder) -> Option<MakerNoteLayout> {
        MakerNoteLayout::detect(self.vendor, &self.bytes, outer)
    }

    /// The copy cap of a view over these bytes ([`open_note_ifd`]): the note's own length. A view
    /// can only read bytes the note holds, and a value outside the note costs nothing: the view's
    /// source ([`Placed`]) denies it through [`ReadAt::readable`], so gamut-ifd refuses it before
    /// charging or allocating it. So a note whose in-note
    /// values overlap neither each other nor its directory copies at most its own bytes and is
    /// never refused by the cap. The cap stops a file-chosen `note_at` from scaling the budget,
    /// and leaves unreadable the entries past it that re-copy shared bytes (the storage TIFF 6.0
    /// §7 says a file should avoid).
    pub(crate) fn copy_limit(&self) -> u64 {
        self.bytes.len() as u64
    }

    /// The block decoded as a Canon note, given `outer` (as for [`layout`](Self::layout)) and
    /// `note_at`, the note's position in its TIFF stream
    /// ([`Exif::maker_note_offset`](crate::Exif::maker_note_offset)) — Canon's value offsets
    /// count from the TIFF header, so they mean nothing without it.
    ///
    /// Reads only these bytes, so a value whose offset points outside the note is unreadable here
    /// and named by [`CanonMakerNote::unreadable_tags`](canon::CanonMakerNote::unreadable_tags);
    /// [`CanonMakerNote::read`](canon::CanonMakerNote::read) reads through the whole stream
    /// instead.
    ///
    /// `Ok(None)` when the block has no [`MakerNoteDialect::Canon`] layout.
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD itself — its entry count,
    /// entries and next-IFD pointer — does not fit in the note.
    pub fn canon(&self, outer: ByteOrder, note_at: u64) -> Result<Option<canon::CanonMakerNote>> {
        let Some(layout) = self.layout(outer) else {
            return Ok(None);
        };
        let placed = Placed {
            bytes: &self.bytes,
            at: note_at,
        };
        canon::CanonMakerNote::read_capped(placed, note_at, layout, self.copy_limit())
    }

    /// The block decoded as a Leica note, given `outer` and `note_at` as for
    /// [`canon`](Self::canon): some Leica dialects count their value offsets from the TIFF header,
    /// the others from the note's start.
    ///
    /// Reads only these bytes, so a value whose offset points outside the note is unreadable here
    /// and named by [`LeicaMakerNote::unreadable_tags`](leica::LeicaMakerNote::unreadable_tags);
    /// [`LeicaMakerNote::read`](leica::LeicaMakerNote::read) reads through the whole stream
    /// instead.
    ///
    /// `Ok(None)` when the block has no layout, or one that is not a Leica IFD dialect (see
    /// [`LeicaMakerNote::read`](leica::LeicaMakerNote::read)).
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD itself — its entry count,
    /// entries and next-IFD pointer — does not fit in the note.
    pub fn leica(&self, outer: ByteOrder, note_at: u64) -> Result<Option<leica::LeicaMakerNote>> {
        let Some(layout) = self.layout(outer) else {
            return Ok(None);
        };
        let placed = Placed {
            bytes: &self.bytes,
            at: note_at,
        };
        leica::LeicaMakerNote::read_capped(placed, note_at, layout, self.copy_limit())
    }

    /// The block decoded as a Sony note, given `outer` and `note_at` as for
    /// [`canon`](Self::canon): Sony's value offsets count from the TIFF header.
    ///
    /// Reads only these bytes, so a value whose offset points outside the note is unreadable here
    /// and named by [`SonyMakerNote::unreadable_tags`](sony::SonyMakerNote::unreadable_tags);
    /// [`SonyMakerNote::read`](sony::SonyMakerNote::read) reads through the whole stream instead.
    ///
    /// `Ok(None)` when the block has neither a [`MakerNoteDialect::Sony2`] nor a
    /// [`MakerNoteDialect::Sony1`] layout.
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD itself — its entry count,
    /// entries and, for a `Sony2` note, next-IFD pointer — does not fit in the note.
    pub fn sony(&self, outer: ByteOrder, note_at: u64) -> Result<Option<sony::SonyMakerNote>> {
        let Some(layout) = self.layout(outer) else {
            return Ok(None);
        };
        let placed = Placed {
            bytes: &self.bytes,
            at: note_at,
        };
        sony::SonyMakerNote::read_capped(placed, note_at, layout, self.copy_limit())
    }

    /// The block decoded as a Fujifilm note, given `outer` and `note_at` as for
    /// [`canon`](Self::canon). Fujifilm's value offsets count from the note's own start and its IFD
    /// is little-endian whatever `outer` says, so a well-formed note reads completely from these
    /// bytes alone; `note_at` only places them in the stream's offset space.
    ///
    /// A value whose offset points outside the note is unreadable and named by
    /// [`FujifilmMakerNote::unreadable_tags`](fujifilm::FujifilmMakerNote::unreadable_tags).
    ///
    /// `Ok(None)` when the block has no [`MakerNoteDialect::Fujifilm`] layout. A Leica note in
    /// that dialect (Leica's Fujifilm-built bodies) reads too.
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD itself — its entry count,
    /// entries and next-IFD pointer — does not fit in the note.
    pub fn fujifilm(
        &self,
        outer: ByteOrder,
        note_at: u64,
    ) -> Result<Option<fujifilm::FujifilmMakerNote>> {
        let Some(layout) = self.layout(outer) else {
            return Ok(None);
        };
        let placed = Placed {
            bytes: &self.bytes,
            at: note_at,
        };
        fujifilm::FujifilmMakerNote::read_capped(placed, note_at, layout, self.copy_limit())
    }

    /// The block decoded as a Panasonic note, given `outer` and `note_at` as for
    /// [`canon`](Self::canon): Panasonic's value offsets count from the TIFF header.
    ///
    /// Reads only these bytes, so a value whose offset points outside the note is unreadable here
    /// and named by
    /// [`PanasonicMakerNote::unreadable_tags`](panasonic::PanasonicMakerNote::unreadable_tags);
    /// [`PanasonicMakerNote::read`](panasonic::PanasonicMakerNote::read) reads through the whole
    /// stream instead.
    ///
    /// `Ok(None)` when the block has neither a [`MakerNoteDialect::Panasonic`] layout nor a
    /// [`Leica10`](MakerNoteDialect::Leica10) one (Leica's Panasonic-format note, which reads
    /// too).
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD itself — its entry count
    /// and entries; it has no next-IFD pointer — does not fit in the note.
    pub fn panasonic(
        &self,
        outer: ByteOrder,
        note_at: u64,
    ) -> Result<Option<panasonic::PanasonicMakerNote>> {
        let Some(layout) = self.layout(outer) else {
            return Ok(None);
        };
        let placed = Placed {
            bytes: &self.bytes,
            at: note_at,
        };
        panasonic::PanasonicMakerNote::read_capped(placed, note_at, layout, self.copy_limit())
    }

    /// The block decoded as a Pentax-format note (Pentax, Ricoh, or a Pentax-built Samsung body),
    /// given `outer` and `note_at` as for [`canon`](Self::canon). A
    /// [`Pentax`](MakerNoteDialect::Pentax) note's value offsets count from the TIFF header, a
    /// [`PentaxDng`](MakerNoteDialect::PentaxDng), [`SamsungDng`](MakerNoteDialect::SamsungDng)
    /// or [`RicohDng`](MakerNoteDialect::RicohDng) note's from its own start.
    ///
    /// Reads only these bytes, so a value whose offset points outside the note is unreadable here
    /// and named by [`PentaxMakerNote::unreadable_tags`](pentax::PentaxMakerNote::unreadable_tags);
    /// [`PentaxMakerNote::read`](pentax::PentaxMakerNote::read) reads through the whole stream
    /// instead. A well-formed note of the three note-relative dialects reads completely from
    /// these bytes alone.
    ///
    /// `Ok(None)` when the block has none of those four layouts.
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD itself — its entry count,
    /// entries and next-IFD pointer — does not fit in the note.
    pub fn pentax(
        &self,
        outer: ByteOrder,
        note_at: u64,
    ) -> Result<Option<pentax::PentaxMakerNote>> {
        let Some(layout) = self.layout(outer) else {
            return Ok(None);
        };
        let placed = Placed {
            bytes: &self.bytes,
            at: note_at,
        };
        pentax::PentaxMakerNote::read_capped(placed, note_at, layout, self.copy_limit())
    }

    /// The block decoded as a genuine Samsung body's note, given `outer` and `note_at` as for
    /// [`canon`](Self::canon). Samsung's value offsets count from the note's own start, so a
    /// well-formed note reads completely from these bytes alone; `note_at` only places them in the
    /// stream's offset space.
    ///
    /// A value whose offset points outside the note is unreadable and named by
    /// [`SamsungMakerNote::unreadable_tags`](samsung::SamsungMakerNote::unreadable_tags).
    ///
    /// `Ok(None)` when the block has no [`MakerNoteDialect::Samsung`] layout — a Samsung note
    /// under a Pentax header included, which is a Pentax-format note for [`pentax`](Self::pentax).
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD itself — its entry count,
    /// entries and next-IFD pointer — does not fit in the note.
    pub fn samsung(
        &self,
        outer: ByteOrder,
        note_at: u64,
    ) -> Result<Option<samsung::SamsungMakerNote>> {
        let Some(layout) = self.layout(outer) else {
            return Ok(None);
        };
        let placed = Placed {
            bytes: &self.bytes,
            at: note_at,
        };
        samsung::SamsungMakerNote::read_capped(placed, note_at, layout, self.copy_limit())
    }

    /// The block decoded as a Sigma note, given `outer` and `note_at` as for
    /// [`canon`](Self::canon). The note's value offsets count from the TIFF header.
    ///
    /// Reads only these bytes, so a value whose offset points outside the note is unreadable here
    /// and named by [`SigmaMakerNote::unreadable_tags`](sigma::SigmaMakerNote::unreadable_tags);
    /// [`SigmaMakerNote::read`](sigma::SigmaMakerNote::read) reads through the whole stream
    /// instead.
    ///
    /// `Ok(None)` when the block has no [`MakerNoteDialect::Sigma`] layout.
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD itself — its entry count,
    /// entries and next-IFD pointer — does not fit in the note.
    pub fn sigma(&self, outer: ByteOrder, note_at: u64) -> Result<Option<sigma::SigmaMakerNote>> {
        let Some(layout) = self.layout(outer) else {
            return Ok(None);
        };
        let placed = Placed {
            bytes: &self.bytes,
            at: note_at,
        };
        sigma::SigmaMakerNote::read_capped(placed, note_at, layout, self.copy_limit())
    }

    /// The block decoded as a Casio note of either dialect, given `outer` and `note_at` as for
    /// [`canon`](Self::canon). Both dialects' value offsets count from the TIFF header; a
    /// [`Casio2`](MakerNoteDialect::Casio2) note is big-endian whatever `outer` says.
    ///
    /// Reads only these bytes, so a value whose offset points outside the note is unreadable here
    /// and named by [`CasioMakerNote::unreadable_tags`](casio::CasioMakerNote::unreadable_tags);
    /// [`CasioMakerNote::read`](casio::CasioMakerNote::read) reads through the whole stream
    /// instead.
    ///
    /// `Ok(None)` when the block has neither a [`MakerNoteDialect::Casio1`] layout nor a
    /// [`Casio2`](MakerNoteDialect::Casio2) one.
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD itself — its entry count,
    /// entries and next-IFD pointer — does not fit in the note.
    pub fn casio(&self, outer: ByteOrder, note_at: u64) -> Result<Option<casio::CasioMakerNote>> {
        let Some(layout) = self.layout(outer) else {
            return Ok(None);
        };
        let placed = Placed {
            bytes: &self.bytes,
            at: note_at,
        };
        casio::CasioMakerNote::read_capped(placed, note_at, layout, self.copy_limit())
    }

    /// The block decoded as a Minolta / Konica Minolta note, given `outer` and `note_at` as for
    /// [`canon`](Self::canon). Value offsets count from the TIFF header.
    ///
    /// Reads only these bytes, so a value whose offset points outside the note is unreadable here
    /// and named by
    /// [`MinoltaMakerNote::unreadable_tags`](minolta::MinoltaMakerNote::unreadable_tags);
    /// [`MinoltaMakerNote::read`](minolta::MinoltaMakerNote::read) reads through the whole stream
    /// instead.
    ///
    /// `Ok(None)` when the block has no [`MakerNoteDialect::Minolta`] layout.
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD itself — its entry count,
    /// entries and next-IFD pointer — does not fit in the note.
    pub fn minolta(
        &self,
        outer: ByteOrder,
        note_at: u64,
    ) -> Result<Option<minolta::MinoltaMakerNote>> {
        let Some(layout) = self.layout(outer) else {
            return Ok(None);
        };
        let placed = Placed {
            bytes: &self.bytes,
            at: note_at,
        };
        minolta::MinoltaMakerNote::read_capped(placed, note_at, layout, self.copy_limit())
    }

    /// The note an `Adobe\0MakN` record carries: the record Adobe DNG Converter writes into the
    /// DNG `DNGPrivateData` tag (`50740`, `0xC634`) when it moves a raw file's MakerNote out of
    /// Exif tag `0x927C`. `private_data` is that tag's whole value; `vendor` is the note's vendor,
    /// detected from the DNG's own `Make` ([`MakerNoteVendor::detect`]), which the converter
    /// copies from the raw file.
    ///
    /// The record keeps the note's bytes verbatim beside the byte order and the offset it had in
    /// its *original* raw file, which its file-absolute value offsets were computed against. The
    /// returned [`AdobeMakerNote`] carries both, so every vendor view reads the note unchanged:
    /// pass [`byte_order`](AdobeMakerNote::byte_order) as `outer` and
    /// [`original_offset`](AdobeMakerNote::original_offset) as `note_at`. The layout is staked in
    /// `references/exif/dng-makn/README.md`, after the DNG SDK's own reader and ExifTool's.
    ///
    /// `None` when `private_data` does not open `Adobe\0`, holds no `MakN` section with a note
    /// in it before a section runs past its end, or names a byte order that is neither `II` nor
    /// `MM`. Reads only `private_data` and changes none of it.
    #[must_use]
    pub fn from_adobe_makn(private_data: &[u8], vendor: MakerNoteVendor) -> Option<AdobeMakerNote> {
        let (header, note) = adobe_makn_section(private_data)?.split_first_chunk::<6>()?;
        let [order @ .., o0, o1, o2, o3] = *header;
        Some(AdobeMakerNote {
            note: MakerNote {
                vendor,
                bytes: note.to_vec(),
            },
            byte_order: mark(&order, 0)?,
            original_offset: u64::from(u32::from_be_bytes([o0, o1, o2, o3])),
        })
    }

    /// The MakerNote a DNG's `DNGPrivateData` tag (`50740`, `0xC634`) carries, in any of the four
    /// shapes Adobe's DNG SDK 1.7.1 reads there (`dng_info::ParseDNGPrivateData`).
    /// `private_data` is that tag's whole value, `vendor` the vendor detected from the DNG's own
    /// `Make` ([`MakerNoteVendor::detect`]), and `outer` the DNG's byte order
    /// ([`Exif::byte_order`](crate::Exif::byte_order)).
    ///
    /// - An `Adobe\0` block is read as [`from_adobe_makn`](Self::from_adobe_makn) reads it, with
    ///   `vendor`; `outer` is not used.
    /// - A block opening `PENTAX \0`, `SAMSUNG\0`, or `RICOH\0` and a byte-order mark is a note a
    ///   Pentax, Pentax-built Samsung or Ricoh body wrote there itself: the whole block is the
    ///   note, in the [`PentaxDng`](MakerNoteDialect::PentaxDng),
    ///   [`SamsungDng`](MakerNoteDialect::SamsungDng) or [`RicohDng`](MakerNoteDialect::RicohDng)
    ///   dialect, read by [`pentax`](Self::pentax). Its vendor is the one the block's identifying
    ///   string names (the DNG specification has that string start with the manufacturer's name),
    ///   not `vendor`. The returned [`byte_order`](AdobeMakerNote::byte_order) is `outer`, which
    ///   a note whose mark is neither `II` nor `MM` inherits, and its
    ///   [`original_offset`](AdobeMakerNote::original_offset) is 0: the note's offsets count from
    ///   its own start, so where it stands changes nothing. The shapes are staked in
    ///   `references/exif/pentax/README.md`, with where this match is narrower than the SDK's:
    ///   the names are matched exactly, case and NUL included (ExifTool's rule), where the SDK
    ///   takes any name starting `PENTAX`, `SAMSUNG` or `RICOH` in any case.
    ///
    /// `None` when the block opens none of those strings, when an `Adobe\0` block holds no note,
    /// or when an in-camera note has no layout (a `RICOH\0` header without its mark, or a block
    /// too short to hold its header and a one-entry IFD). Reads only `private_data` and changes
    /// none of it.
    #[must_use]
    pub fn from_dng_private_data(
        private_data: &[u8],
        vendor: MakerNoteVendor,
        outer: ByteOrder,
    ) -> Option<AdobeMakerNote> {
        let named = if private_data.starts_with(b"Adobe\0") {
            return Self::from_adobe_makn(private_data, vendor);
        } else if private_data.starts_with(b"PENTAX \0") {
            MakerNoteVendor::Pentax
        } else if private_data.starts_with(b"SAMSUNG\0") {
            MakerNoteVendor::Samsung
        } else if private_data.starts_with(b"RICOH\0") {
            MakerNoteVendor::Ricoh
        } else {
            return None;
        };
        let note = MakerNote {
            vendor: named,
            bytes: private_data.to_vec(),
        };
        note.layout(outer)?;
        Some(AdobeMakerNote {
            note,
            byte_order: outer,
            original_offset: 0,
        })
    }
}

/// A MakerNote read out of a DNG's `DNGPrivateData`: from an `Adobe\0MakN` record
/// ([`MakerNote::from_adobe_makn`]), with the two facts the record keeps about where the note came
/// from, or written there by the camera itself ([`MakerNote::from_dng_private_data`]).
///
/// Reading a vendor view needs nothing else: `note.canon(byte_order, original_offset)` (or any
/// other view) places the note where its offsets expect it. The record's own bytes stay in
/// `DNGPrivateData`, which a rewrite carries verbatim: an `Adobe\0MakN` record's offsets name
/// positions in the original raw file, and an in-camera note's count from the note's own start,
/// so moving the block within the DNG invalidates none of them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AdobeMakerNote {
    /// The note itself: its vendor and its verbatim bytes, without the record's header.
    pub note: MakerNote,
    /// The byte order of the raw file the note came from, which the note's dialect inherits in
    /// place of the DNG's own; for a note the camera wrote into the DNG itself, the DNG's own.
    pub byte_order: ByteOrder,
    /// Where the note stood in its original raw file, counted from that file's TIFF header: the
    /// base its file-absolute ([`OffsetBase::TiffHeader`]) value offsets count from. 0 for a note
    /// the camera wrote into the DNG itself, whose offsets count from the note's own start.
    pub original_offset: u64,
}

impl AdobeMakerNote {
    /// The note's dispatch layout, resolved against the original file's
    /// [`byte_order`](Self::byte_order). See [`MakerNote::layout`].
    #[must_use]
    pub fn layout(&self) -> Option<MakerNoteLayout> {
        self.note.layout(self.byte_order)
    }
}

/// The data of the first `MakN` section of an Adobe `DNGPrivateData` block that holds more than
/// its 6-byte header, or `None` when the block does not open `Adobe\0` or no such section comes
/// before one that runs past the block's end.
///
/// After `Adobe\0` the block is a run of sections, each a 4-byte key, a big-endian u32 data length
/// and the data, padded to an even length (the DNG SDK's `dng_info::ParseDNGPrivateData`). Each
/// step consumes at least the 8-byte section header, so the walk is bounded by the block itself.
fn adobe_makn_section(private_data: &[u8]) -> Option<&[u8]> {
    let mut rest = private_data.strip_prefix(b"Adobe\0")?;
    loop {
        let (key, after_key) = rest.split_first_chunk::<4>()?;
        let (size, after_size) = after_key.split_first_chunk::<4>()?;
        let size = usize::try_from(u32::from_be_bytes(*size)).ok()?;
        let data = after_size.get(..size)?;
        if key == b"MakN" && size > 6 {
            return Some(data);
        }
        rest = after_size.get(size + size % 2..)?;
    }
}

/// The copy cap of a view read through a whole TIFF stream ([`open_note_ifd`]): none, since that
/// stream's length counts only bytes it holds.
pub(crate) const NO_COPY_CAP: u64 = u64::MAX;

/// A note's bytes standing at `at` in the TIFF stream's offset space: offset `o` reads byte
/// `o - at` of the note, and every offset before the note is out of bounds.
///
/// The opposite of [`gamut_ifd::Rebased`], which maps `o` *forward* to `base + o`: a note whose
/// offsets count from the TIFF header needs the stream's offsets mapped *back* into the note, and
/// the [`Exif`](crate::Exif) model keeps the note's bytes, not the stream around them.
struct Placed<'a> {
    bytes: &'a [u8],
    at: u64,
}

impl ReadAt for Placed<'_> {
    fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> gamut_core::Result<()> {
        let within = offset.checked_sub(self.at).ok_or_else(|| {
            gamut_core::Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "MakerNote: read before the note",
            )
            .with_byte_offset(offset)
        })?;
        self.bytes.read_exact_at(within, buf)
    }

    fn len(&mut self) -> gamut_core::Result<u64> {
        // The stream is at least as long as the note's end; saturating keeps a hostile `at` from
        // wrapping the length below the note's own position.
        Ok(self.at.saturating_add(self.bytes.len() as u64))
    }

    fn readable(&mut self, offset: u64, len: u64) -> gamut_core::Result<bool> {
        // The length admits every offset below the note, but none of them is held: denied here,
        // a value there is refused before gamut-ifd charges or allocates it (#1277).
        match offset.checked_sub(self.at) {
            Some(within) => self.bytes.readable(within, len),
            None => Ok(false),
        }
    }
}

/// Reads the IFD a note laid out as `layout` holds, out of `stream` — the note's TIFF stream, or
/// any source in that stream's offset space — where the note starts at `note_at`.
///
/// File-absolute offsets ([`OffsetBase::TiffHeader`]) are read through `stream` directly;
/// note-relative ones through a [`gamut_ifd::Rebased`] view at the base's
/// [`origin`](OffsetBase::origin). The directory is decoded leniently: an entry whose value cannot
/// be read is left out, and its tag returned beside the directory, in on-disk order. A tag the
/// note repeats keeps its last readable occurrence.
///
/// The directory is read with its 4-byte next-IFD pointer where the dialect's
/// [`has_next_ifd`](MakerNoteDialect::has_next_ifd) holds, and as ending at its last entry where
/// it does not (Panasonic's); the pointer itself is never followed.
///
/// # Errors
///
/// [`ExifError::Core`](crate::ExifError::Core) when the directory does not fit in `stream` or
/// `stream` fails, and [`ExifError::BadOffset`](crate::ExifError::BadOffset) when the IFD's
/// position overflows `u64` or lies before the offset base.
pub(crate) fn read_note_ifd<S: ReadAt>(
    stream: S,
    note_at: u64,
    layout: MakerNoteLayout,
    copy_limit: u64,
) -> Result<(Ifd, Vec<u16>)> {
    let (mut reader, raw) = open_note_ifd(stream, note_at, layout, copy_limit)?;
    decode_lenient(&mut reader, &raw)
}

/// Reads the note's directory raw, as [`read_note_ifd`] does before decoding it, and returns it
/// with the reader it came from: a reader over `stream` rebased at the offset base's origin, so
/// any further offset the note holds (a vendor subdirectory's) reads in the same space.
///
/// The reader's copy budget is capped at `copy_limit` bytes
/// ([`IfdReader::with_copy_limit`]): a view over the note's own bytes ([`Placed`]) passes the
/// note's length, because that source's [`len`](ReadAt::len) counts the file-chosen `note_at`
/// as well, and a budget scaled by it would let a small note copy without bound (#1277). A read
/// over the whole stream passes [`NO_COPY_CAP`], leaving the budget at the stream's length.
///
/// # Errors
///
/// As [`read_note_ifd`]; past the cap, a directory is refused as not fitting the source.
pub(crate) fn open_note_ifd<S: ReadAt>(
    stream: S,
    note_at: u64,
    layout: MakerNoteLayout,
    copy_limit: u64,
) -> Result<(IfdReader<Rebased<S>>, RawIfd)> {
    let ifd_at = note_at
        .checked_add(u64::from(layout.ifd_offset))
        .ok_or(crate::ExifError::BadOffset(note_at))?;
    let origin = layout
        .offset_base
        .origin(note_at)
        .ok_or(crate::ExifError::BadOffset(note_at))?;
    let within = ifd_at
        .checked_sub(origin)
        .ok_or(crate::ExifError::BadOffset(ifd_at))?;
    let mut reader =
        IfdReader::with_layout(stream.rebased(origin), layout.byte_order, Variant::Classic)
            .with_copy_limit(copy_limit);
    let raw = if layout.dialect.has_next_ifd() {
        reader.read_ifd(within)?
    } else {
        reader.read_ifd_unterminated(within)?
    };
    Ok((reader, raw))
}

/// Decodes `raw` leniently: an entry whose value cannot be read is left out of the directory and
/// its tag returned beside it, in on-disk order. A tag `raw` repeats keeps its last readable
/// occurrence.
///
/// # Errors
///
/// [`ExifError::Core`](crate::ExifError::Core) only when the source fails (an I/O-kind error); an
/// unreadable value is never an error.
pub(crate) fn decode_lenient<S: ReadAt>(
    reader: &mut IfdReader<S>,
    raw: &RawIfd,
) -> Result<(Ifd, Vec<u16>)> {
    let gamut_ifd::DecodedIfd { ifd, findings } = reader.decode_ifd_lenient(raw)?;
    let unreadable = findings
        .iter()
        .filter_map(|finding| match finding {
            AuditFinding::UnreadableEntry { tag, .. } => Some(*tag),
            _ => None,
        })
        .collect();
    Ok((ifd, unreadable))
}

/// Reads and leniently decodes the vendor subdirectory at `at`, in `reader`'s offset space, with
/// the tags of its unreadable entries: the read-then-decode tail every view that follows a
/// subdirectory pointer shares. `Ok(None)` when the directory is not in the source.
///
/// # Errors
///
/// [`ExifError::Core`](crate::ExifError::Core) only when the source fails (an I/O-kind error).
pub(crate) fn read_subdirectory_at<S: ReadAt>(
    reader: &mut IfdReader<S>,
    at: u64,
) -> Result<Option<(Ifd, Vec<u16>)>> {
    let raw = match reader.read_ifd(at) {
        Ok(raw) => raw,
        Err(error) if error.kind() == ErrorKind::InvalidInput => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    decode_lenient(reader, &raw).map(Some)
}

/// `tag` of `ifd` as a whole `UNDEFINED` value, or `None` if absent or of another type.
pub(crate) fn undefined(ifd: &Ifd, tag: u16) -> Option<&[u8]> {
    match ifd.get(tag)? {
        Value::Undefined(values) => Some(values),
        _ => None,
    }
}

/// `tag` of `ifd` as a whole `BYTE` array, or `None` if absent or of another type.
pub(crate) fn bytes(ifd: &Ifd, tag: u16) -> Option<&[u8]> {
    match ifd.get(tag)? {
        Value::Byte(values) => Some(values),
        _ => None,
    }
}

/// `tag` of `ifd` as whole octets, from a `BYTE` or an `UNDEFINED` entry, or `None` if absent or
/// of another type: the tags exiv2 types `undefined` that bodies also write as `BYTE` (Pentax,
/// and Casio's `ArtModeParameters`, which ExifTool records as `int8u`).
pub(crate) fn octets(ifd: &Ifd, tag: u16) -> Option<&[u8]> {
    match ifd.get(tag)? {
        Value::Byte(values) | Value::Undefined(values) => Some(values),
        _ => None,
    }
}

/// `tag` of `ifd` as a single `BYTE`, or `None` if absent, of another type, or not one value.
pub(crate) fn byte(ifd: &Ifd, tag: u16) -> Option<u8> {
    single(bytes(ifd, tag)?)
}

/// `tag` of `ifd` as a whole `SHORT` array, or `None` if absent or of another type.
pub(crate) fn shorts(ifd: &Ifd, tag: u16) -> Option<&[u16]> {
    match ifd.get(tag)? {
        Value::Short(values) => Some(values),
        _ => None,
    }
}

/// `tag` of `ifd` as a single `SHORT`, or `None` if absent, of another type, or not one value.
pub(crate) fn short(ifd: &Ifd, tag: u16) -> Option<u16> {
    single(shorts(ifd, tag)?)
}

/// `tag` of `ifd` as a whole `SSHORT` array, or `None` if absent or of another type.
pub(crate) fn sshorts(ifd: &Ifd, tag: u16) -> Option<&[i16]> {
    match ifd.get(tag)? {
        Value::SShort(values) => Some(values),
        _ => None,
    }
}

/// `tag` of `ifd` as a single `SSHORT`, or `None` if absent, of another type, or not one value.
pub(crate) fn sshort(ifd: &Ifd, tag: u16) -> Option<i16> {
    single(sshorts(ifd, tag)?)
}

/// `tag` of `ifd` as a whole `LONG` array, or `None` if absent or of another type.
pub(crate) fn longs(ifd: &Ifd, tag: u16) -> Option<&[u32]> {
    match ifd.get(tag)? {
        Value::Long(values) => Some(values),
        _ => None,
    }
}

/// `tag` of `ifd` as a single `LONG`, or `None` if absent, of another type, or not one value.
pub(crate) fn long(ifd: &Ifd, tag: u16) -> Option<u32> {
    single(longs(ifd, tag)?)
}

/// `tag` of `ifd` as a whole `RATIONAL` array, or `None` if absent or of another type.
pub(crate) fn rationals(ifd: &Ifd, tag: u16) -> Option<&[(u32, u32)]> {
    match ifd.get(tag)? {
        Value::Rational(values) => Some(values),
        _ => None,
    }
}

/// `tag` of `ifd` as a single `RATIONAL`, or `None` if absent, of another type, or not one value.
pub(crate) fn rational(ifd: &Ifd, tag: u16) -> Option<Rational> {
    single(rationals(ifd, tag)?).map(Rational::from)
}

/// `tag` of `ifd` as a single `SRATIONAL`, or `None` if absent, of another type, or not one
/// value.
pub(crate) fn srational(ifd: &Ifd, tag: u16) -> Option<SRational> {
    match ifd.get(tag)? {
        Value::SRational(values) => single(values).map(SRational::from),
        _ => None,
    }
}

/// The one element of `values`, or `None` for an empty or multi-valued field. Shared by the
/// vendor views' scalar accessors.
pub(crate) fn single<T: Copy>(values: &[T]) -> Option<T> {
    match values {
        [value] => Some(*value),
        _ => None,
    }
}

/// `tag` of `ifd` as a single `SLONG`, or `None` if absent, of another type, or not one value.
pub(crate) fn slong(ifd: &Ifd, tag: u16) -> Option<i32> {
    single(slongs(ifd, tag)?)
}

/// `tag` of `ifd` as a whole `SLONG` array, or `None` if absent or of another type.
pub(crate) fn slongs(ifd: &Ifd, tag: u16) -> Option<&[i32]> {
    match ifd.get(tag)? {
        Value::SLong(values) => Some(values),
        _ => None,
    }
}

/// `tag` of `ifd` as text up to its first NUL. Vendors write fixed-width, NUL-padded text fields
/// and exiv2 and ExifTool report the same prefix; the padding stays in the raw value. The prefix
/// is taken from the decoded value, so a field holding any non-UTF-8 byte — padding after the NUL
/// included — is already among a view's unreadable tags and reads as `None`, where exiv2 still
/// reports the prefix (the divergence `references/exif/canon/README.md` records).
pub(crate) fn text(ifd: &Ifd, tag: u16) -> Option<&str> {
    as_text(ifd.get(tag)?)?.split('\0').next()
}

/// A MakerNote vendor dialect.
///
/// `#[non_exhaustive]`: more vendors — and, later, per-vendor decoding — can be added without a
/// breaking change. `#[repr(u8)]` with permanent, append-only discriminants, so the value crosses
/// a C boundary unchanged; a new vendor takes the next free discriminant, after
/// [`Leica`](Self::Leica), never a slot beside [`Unknown`](Self::Unknown).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MakerNoteVendor {
    /// Canon.
    Canon = 0,
    /// Nikon.
    Nikon = 1,
    /// Sony.
    Sony = 2,
    /// Fujifilm.
    Fujifilm = 3,
    /// Olympus / OM Digital.
    Olympus = 4,
    /// Panasonic / Lumix.
    Panasonic = 5,
    /// Apple.
    Apple = 6,
    /// An unrecognised or absent vendor.
    Unknown = 7,
    /// Minolta / Konica Minolta.
    Minolta = 8,
    /// Pentax.
    Pentax = 9,
    /// Ricoh (including Ricoh Imaging's Pentax-branded bodies).
    Ricoh = 10,
    /// Samsung.
    Samsung = 11,
    /// Sigma / Foveon.
    Sigma = 12,
    /// Casio.
    Casio = 13,
    /// Leica (`LEICA`, `Leica Camera AG`, `LEICA CAMERA AG`).
    Leica = 14,
}

impl MakerNoteVendor {
    /// Detects the vendor from the `Make` tag.
    ///
    /// A case-insensitive substring match on the manufacturer string — enough to route to the
    /// vendor's dialects, without inspecting the block's own signature (that is
    /// [`MakerNoteLayout::detect`]'s job).
    #[must_use]
    pub fn detect(make: Option<&str>) -> MakerNoteVendor {
        let Some(make) = make else {
            return MakerNoteVendor::Unknown;
        };
        let make = make.to_ascii_uppercase();
        let has = |needle: &str| make.contains(needle);
        if has("CANON") {
            MakerNoteVendor::Canon
        } else if has("NIKON") {
            MakerNoteVendor::Nikon
        } else if has("SONY") {
            MakerNoteVendor::Sony
        } else if has("FUJI") {
            MakerNoteVendor::Fujifilm
        } else if has("OLYMPUS") || has("OM DIGITAL") {
            MakerNoteVendor::Olympus
        } else if has("PANASONIC") || has("LUMIX") {
            MakerNoteVendor::Panasonic
        } else if has("APPLE") {
            MakerNoteVendor::Apple
        } else if has("MINOLTA") {
            MakerNoteVendor::Minolta
        } else if has("PENTAX") {
            MakerNoteVendor::Pentax
        } else if has("RICOH") {
            MakerNoteVendor::Ricoh
        } else if has("SAMSUNG") {
            MakerNoteVendor::Samsung
        } else if has("SIGMA") || has("FOVEON") {
            MakerNoteVendor::Sigma
        } else if has("CASIO") {
            MakerNoteVendor::Casio
        } else if has("LEICA") {
            MakerNoteVendor::Leica
        } else {
            MakerNoteVendor::Unknown
        }
    }
}

/// The header variant a MakerNote follows within its vendor, named after exiv2's makernote groups
/// (Leica's, which exiv2 lacks, after ExifTool's `MakerNoteLeica*` entries).
///
/// The discriminants are permanent and append-only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
#[non_exhaustive]
pub enum MakerNoteDialect {
    /// Canon: a bare IFD at byte 0.
    Canon = 0,
    /// Nikon type 1 (early Coolpix): a bare IFD at byte 0, no `Nikon` signature.
    Nikon1 = 1,
    /// Nikon type 2: `Nikon\0` + 2 version bytes, IFD at byte 8.
    Nikon2 = 2,
    /// Nikon type 3: `Nikon\0` + 4 version bytes, then an embedded TIFF header at byte 10 whose
    /// byte order and first-IFD offset the note's IFD follows.
    Nikon3 = 3,
    /// Sony with the `SONY DSC \0\0\0` header: IFD at byte 12, no next-IFD pointer.
    Sony1 = 4,
    /// Sony without a header: a bare IFD at byte 0.
    Sony2 = 5,
    /// Fujifilm: `FUJIFILM` + a little-endian IFD offset; the whole note is little-endian.
    Fujifilm = 6,
    /// Olympus type 1: `OLYMP\0` + 2 version bytes, IFD at byte 8.
    Olympus1 = 7,
    /// Olympus type 2: `OLYMPUS\0` + a byte-order mark + 2 version bytes, IFD at byte 12.
    Olympus2 = 8,
    /// OM System: `OM SYSTEM\0\0\0` + a byte-order mark + 2 version bytes, IFD at byte 16.
    OmSystem = 9,
    /// Panasonic: `Panasonic\0\0\0`, IFD at byte 12, no next-IFD pointer.
    Panasonic = 10,
    /// Pentax (and Pentax-format Ricoh/Samsung): `AOC\0` + a byte-order mark, IFD at byte 6.
    Pentax = 11,
    /// Pentax in DNG: `PENTAX \0` + a byte-order mark, IFD at byte 10.
    PentaxDng = 12,
    /// Samsung (genuine Samsung bodies): a bare IFD at byte 0.
    Samsung = 13,
    /// Sigma / Foveon: `SIGMA\0\0\0` or `FOVEON\0\0` + 2 version bytes, IFD at byte 10.
    Sigma = 14,
    /// Casio type 1: a bare IFD at byte 0.
    Casio1 = 15,
    /// Casio type 2: `QVC\0\0\0`, IFD at byte 6; the whole note is big-endian.
    Casio2 = 16,
    /// Minolta / Konica Minolta: a bare IFD at byte 0.
    Minolta = 17,
    /// Apple: `Apple iOS\0` + 2 version bytes + a byte-order mark, IFD at byte 14.
    Apple = 18,
    /// Leica R8/R9 (ExifTool's `MakerNoteLeica3`): a bare IFD at byte 0, offsets from the TIFF
    /// header.
    Leica3 = 19,
    /// Leica M9 / M Monochrom (`MakerNoteLeica4`): `LEICA0`, IFD at byte 8, offsets from the note's
    /// start.
    Leica4 = 20,
    /// Leica X1/X2/X Vario/T/X/X-U (`MakerNoteLeica5`): `LEICA\0` + a version byte + `\0`, IFD at
    /// byte 8, offsets from the note's start.
    Leica5 = 21,
    /// Leica Q/SL/CL (`MakerNoteLeica8`): `LEICA\0` + a version byte + `\0`, IFD at byte 8, offsets
    /// from the TIFF header.
    Leica8 = 22,
    /// Leica M10/S (`MakerNoteLeica9`): `LEICA\0\x02\0`, IFD at byte 8, offsets from the TIFF
    /// header.
    Leica9 = 23,
    /// Leica D-Lux 7 (`MakerNoteLeica10`): `LEICA CAMERA AG\0`, a Panasonic-format IFD at byte 18
    /// with no next-IFD pointer, offsets from the TIFF header.
    Leica10 = 24,
    /// Pentax-format note of a Pentax-built Samsung body in DNG `DNGPrivateData`: `SAMSUNG\0` + a
    /// byte-order mark, IFD at byte 10, offsets from the note's start (`PentaxDng`'s shape).
    SamsungDng = 25,
    /// Ricoh's Pentax-format note (GR III on), in `DNGPrivateData` or under `0x927C`: `RICOH\0` +
    /// a required `II`/`MM` mark, IFD at byte 8, offsets from the note's start.
    RicohDng = 26,
}

impl MakerNoteDialect {
    /// Whether the note's IFD ends in a 4-byte next-IFD pointer. Panasonic and Sony type 1 omit it
    /// (exiv2 builds both with `hasNext = false`), and so does Leica 10, a Panasonic-format note;
    /// every other dialect carries one.
    #[must_use]
    pub fn has_next_ifd(self) -> bool {
        !matches!(
            self,
            MakerNoteDialect::Panasonic | MakerNoteDialect::Sony1 | MakerNoteDialect::Leica10
        )
    }
}

/// What a MakerNote IFD's value offsets count from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OffsetBase {
    /// File-absolute: offsets count from the outer TIFF header, like the rest of the Exif stream.
    /// They stay valid on a rewrite only while the writer's pin holds the note in place.
    TiffHeader,
    /// Note-relative: offsets count from `at` bytes into the MakerNote value (`0` for most such
    /// dialects; `10`, the embedded TIFF header, for Nikon type 3).
    MakerNote {
        /// The base's position within the note.
        at: u32,
    },
}

impl OffsetBase {
    /// The base's absolute position in the TIFF stream, given `note_at`, the note's own position
    /// there ([`Exif::maker_note_offset`](crate::Exif::maker_note_offset)). `None` only if the sum
    /// overflows.
    #[must_use]
    pub fn origin(self, note_at: u64) -> Option<u64> {
        match self {
            OffsetBase::TiffHeader => Some(0),
            OffsetBase::MakerNote { at } => note_at.checked_add(u64::from(at)),
        }
    }
}

/// How a MakerNote block is laid out: the dispatch facts a vendor decoder needs before it reads a
/// single tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct MakerNoteLayout {
    /// The header variant the note follows.
    pub dialect: MakerNoteDialect,
    /// The byte order of the note's IFD: inherited from the outer stream, fixed by the dialect, or
    /// read from a byte-order mark in the note's header.
    pub byte_order: ByteOrder,
    /// Where the note's IFD (its 2-byte entry count) starts, in bytes from the start of the note.
    pub ifd_offset: u32,
    /// What the IFD's value offsets count from.
    pub offset_base: OffsetBase,
}

impl MakerNoteLayout {
    fn new(
        dialect: MakerNoteDialect,
        byte_order: ByteOrder,
        ifd_offset: u32,
        offset_base: OffsetBase,
    ) -> MakerNoteLayout {
        MakerNoteLayout {
            dialect,
            byte_order,
            ifd_offset,
            offset_base,
        }
    }

    /// Resolves the layout of `note`, a `vendor` MakerNote inside a TIFF stream of byte order
    /// `outer`.
    ///
    /// `None` when the vendor has no known dialect ([`MakerNoteVendor::Unknown`] always), when the
    /// note matches none of the vendor's signatures, or when it is too short to hold its header
    /// plus a one-entry IFD at [`ifd_offset`](Self::ifd_offset). Never reads past `note`.
    #[must_use]
    pub fn detect(
        vendor: MakerNoteVendor,
        note: &[u8],
        outer: ByteOrder,
    ) -> Option<MakerNoteLayout> {
        use MakerNoteDialect as D;
        let bare = |dialect| MakerNoteLayout::new(dialect, outer, 0, OffsetBase::TiffHeader);
        let layout = match vendor {
            MakerNoteVendor::Canon => bare(D::Canon),
            MakerNoteVendor::Minolta => bare(D::Minolta),
            MakerNoteVendor::Nikon => nikon(note, outer)?,
            MakerNoteVendor::Sony if note.starts_with(b"SONY DSC \0\0\0") => {
                MakerNoteLayout::new(D::Sony1, outer, 12, OffsetBase::TiffHeader)
            }
            MakerNoteVendor::Sony => bare(D::Sony2),
            MakerNoteVendor::Fujifilm => fujifilm(note)?,
            MakerNoteVendor::Olympus => olympus(note, outer)?,
            MakerNoteVendor::Panasonic if note.starts_with(b"Panasonic") => {
                MakerNoteLayout::new(D::Panasonic, outer, 12, OffsetBase::TiffHeader)
            }
            MakerNoteVendor::Pentax | MakerNoteVendor::Ricoh => pentax(note, outer)?,
            MakerNoteVendor::Samsung => pentax(note, outer).unwrap_or(MakerNoteLayout::new(
                D::Samsung,
                outer,
                0,
                OffsetBase::MakerNote { at: 0 },
            )),
            MakerNoteVendor::Sigma
                if note.starts_with(b"SIGMA\0\0\0") || note.starts_with(b"FOVEON\0\0") =>
            {
                MakerNoteLayout::new(D::Sigma, outer, 10, OffsetBase::TiffHeader)
            }
            MakerNoteVendor::Casio if note.starts_with(b"QVC\0\0\0") => {
                MakerNoteLayout::new(D::Casio2, ByteOrder::BigEndian, 6, OffsetBase::TiffHeader)
            }
            MakerNoteVendor::Casio => bare(D::Casio1),
            MakerNoteVendor::Apple if note.starts_with(b"Apple iOS\0") => MakerNoteLayout::new(
                D::Apple,
                mark(note, 12).unwrap_or(outer),
                14,
                OffsetBase::MakerNote { at: 0 },
            ),
            MakerNoteVendor::Leica => leica(note, outer)?,
            _ => return None,
        };
        let ifd_end = usize::try_from(layout.ifd_offset)
            .ok()?
            .checked_add(ONE_ENTRY_IFD)?;
        (ifd_end <= note.len()).then_some(layout)
    }
}

/// The byte order a two-byte mark at `at` names: `II` little-endian, `MM` big-endian, anything
/// else (or a mark past the end of `note`) none.
fn mark(note: &[u8], at: usize) -> Option<ByteOrder> {
    match note.get(at..at + 2)? {
        b"II" => Some(ByteOrder::LittleEndian),
        b"MM" => Some(ByteOrder::BigEndian),
        _ => None,
    }
}

/// Nikon, as exiv2's `newNikonMn` splits it: no `Nikon\0` signature is type 1; the signature
/// followed by a classic TIFF header at byte 10 is type 3; the signature alone is type 2.
fn nikon(note: &[u8], outer: ByteOrder) -> Option<MakerNoteLayout> {
    use MakerNoteDialect as D;
    if !note.starts_with(b"Nikon\0") {
        return Some(MakerNoteLayout::new(
            D::Nikon1,
            outer,
            0,
            OffsetBase::TiffHeader,
        ));
    }
    let Some(Ok(gamut_ifd::Header {
        order,
        variant: Variant::Classic,
        first_ifd,
    })) = note.get(10..).map(gamut_ifd::read_header)
    else {
        return Some(MakerNoteLayout::new(
            D::Nikon2,
            outer,
            8,
            OffsetBase::TiffHeader,
        ));
    };
    // A classic header's first-IFD offset is a u32, so only the `+ 10` can fail — and an IFD
    // that would start past 4 GiB into the note is no IFD this note holds.
    let ifd_offset = u32::try_from(first_ifd).ok()?.checked_add(10)?;
    Some(MakerNoteLayout::new(
        D::Nikon3,
        order,
        ifd_offset,
        OffsetBase::MakerNote { at: 10 },
    ))
}

/// Fujifilm: `FUJIFILM`, then the IFD's offset as a little-endian u32 at byte 8; the IFD and its
/// values are little-endian whatever the outer stream says.
fn fujifilm(note: &[u8]) -> Option<MakerNoteLayout> {
    if !note.starts_with(b"FUJIFILM") {
        return None;
    }
    let ifd_offset = u32::from_le_bytes(note.get(8..12)?.try_into().ok()?);
    Some(MakerNoteLayout::new(
        MakerNoteDialect::Fujifilm,
        ByteOrder::LittleEndian,
        ifd_offset,
        OffsetBase::MakerNote { at: 0 },
    ))
}

/// Olympus and OM System: the two newer headers carry a byte-order mark, which this reader
/// requires and follows; the oldest carries none and inherits.
fn olympus(note: &[u8], outer: ByteOrder) -> Option<MakerNoteLayout> {
    use MakerNoteDialect as D;
    let note_base = OffsetBase::MakerNote { at: 0 };
    if note.starts_with(b"OM SYSTEM\0\0\0") {
        Some(MakerNoteLayout::new(
            D::OmSystem,
            mark(note, 12)?,
            16,
            note_base,
        ))
    } else if note.starts_with(b"OLYMPUS\0") {
        Some(MakerNoteLayout::new(
            D::Olympus2,
            mark(note, 8)?,
            12,
            note_base,
        ))
    } else if note.starts_with(b"OLYMP\0") {
        Some(MakerNoteLayout::new(
            D::Olympus1,
            outer,
            8,
            OffsetBase::TiffHeader,
        ))
    } else {
        None
    }
}

/// Pentax-format notes (Pentax, Ricoh, and Pentax-built Samsung bodies): `PENTAX \0` or
/// `SAMSUNG\0` in DNG, `AOC\0` elsewhere, each followed by a byte-order mark the note's IFD follows
/// when it is one; or `RICOH\0`, whose mark is required (`references/exif/ricoh/README.md`).
fn pentax(note: &[u8], outer: ByteOrder) -> Option<MakerNoteLayout> {
    use MakerNoteDialect as D;
    let note_start = OffsetBase::MakerNote { at: 0 };
    if note.starts_with(b"PENTAX \0") {
        Some(MakerNoteLayout::new(
            D::PentaxDng,
            mark(note, 8).unwrap_or(outer),
            10,
            note_start,
        ))
    } else if note.starts_with(b"SAMSUNG\0") {
        Some(MakerNoteLayout::new(
            D::SamsungDng,
            mark(note, 8).unwrap_or(outer),
            10,
            note_start,
        ))
    } else if note.starts_with(b"RICOH\0") {
        Some(MakerNoteLayout::new(
            D::RicohDng,
            mark(note, 6)?,
            8,
            note_start,
        ))
    } else if note.starts_with(b"AOC\0") {
        Some(MakerNoteLayout::new(
            D::Pentax,
            mark(note, 4).unwrap_or(outer),
            6,
            OffsetBase::TiffHeader,
        ))
    } else {
        None
    }
}

/// Leica, after ExifTool's `MakerNoteLeica*` entries (`references/exif/leica/README.md`), as far
/// as the note's own bytes decide them: Fujifilm's signature (Leica's Fujifilm-built bodies), a
/// `LEICA` signature naming one of the dialects below, or no `LEICA` signature at all (a bare IFD).
/// Every Leica IFD inherits the outer byte order. A `LEICA` signature whose bytes fit none of them
/// — `LEICA\0\0\0` and `LEICA\0\x02\xff` among them, whose offset base ExifTool settles from
/// `Make` and `Model` — has no layout.
fn leica(note: &[u8], outer: ByteOrder) -> Option<MakerNoteLayout> {
    use MakerNoteDialect as D;
    let layout = |dialect, ifd_offset, offset_base| {
        Some(MakerNoteLayout::new(
            dialect,
            outer,
            ifd_offset,
            offset_base,
        ))
    };
    let note_start = OffsetBase::MakerNote { at: 0 };
    let tiff = OffsetBase::TiffHeader;
    if note.starts_with(b"FUJIFILM") {
        return fujifilm(note);
    }
    if note.starts_with(b"LEICA CAMERA AG\0") {
        return layout(D::Leica10, 18, tiff);
    }
    if note.starts_with(b"LEICA0") {
        return layout(D::Leica4, 8, note_start);
    }
    if !note.starts_with(b"LEICA") {
        return layout(D::Leica3, 0, tiff);
    }
    match note.get(5..8)? {
        [0, 0x01 | 0x04..=0x07 | 0x10 | 0x1a, 0] => layout(D::Leica5, 8, note_start),
        [0, 0x08..=0x0a, 0] => layout(D::Leica8, 8, tiff),
        [0, 0x02, 0] => layout(D::Leica9, 8, tiff),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use ByteOrder::{BigEndian as BE, LittleEndian as LE};
    use MakerNoteDialect as D;
    use MakerNoteVendor as V;
    use gamut_ifd::FieldType;

    use super::*;

    #[test]
    fn vendor_discriminants_are_the_frozen_c_abi_values() {
        let frozen = [
            (V::Canon, 0),
            (V::Nikon, 1),
            (V::Sony, 2),
            (V::Fujifilm, 3),
            (V::Olympus, 4),
            (V::Panasonic, 5),
            (V::Apple, 6),
            (V::Unknown, 7),
            (V::Minolta, 8),
            (V::Pentax, 9),
            (V::Ricoh, 10),
            (V::Samsung, 11),
            (V::Sigma, 12),
            (V::Casio, 13),
            (V::Leica, 14),
        ];
        for (vendor, discriminant) in frozen {
            assert_eq!(vendor as u8, discriminant, "{vendor:?}");
        }
    }

    /// `header` followed by a one-entry IFD and its next-IFD pointer — the shortest note every
    /// dialect accepts once its header matches.
    fn note(header: &[u8]) -> Vec<u8> {
        let mut bytes = header.to_vec();
        bytes.extend_from_slice(&[0; ONE_ENTRY_IFD + 4]);
        bytes
    }

    /// The layout `vendor` resolves for `bytes` inside a little-endian and a big-endian stream.
    fn both(vendor: MakerNoteVendor, bytes: &[u8]) -> [Option<MakerNoteLayout>; 2] {
        [LE, BE].map(|outer| MakerNoteLayout::detect(vendor, bytes, outer))
    }

    /// Asserts that `bytes` resolves, for `vendor` under both outer byte orders, to `dialect` at
    /// `ifd_offset` with `base`, and with the byte order `order` names (`None` = inherited).
    fn assert_layout(
        vendor: MakerNoteVendor,
        bytes: &[u8],
        dialect: MakerNoteDialect,
        order: Option<ByteOrder>,
        ifd_offset: u32,
        base: OffsetBase,
    ) {
        for (outer, got) in [LE, BE].into_iter().zip(both(vendor, bytes)) {
            let want = MakerNoteLayout::new(dialect, order.unwrap_or(outer), ifd_offset, base);
            assert_eq!(got, Some(want), "{vendor:?} under {outer:?}");
        }
    }

    const ABSOLUTE: OffsetBase = OffsetBase::TiffHeader;
    const RELATIVE: OffsetBase = OffsetBase::MakerNote { at: 0 };

    #[test]
    fn detects_vendors_case_insensitively() {
        let cases = [
            ("Canon", V::Canon),
            ("NIKON CORPORATION", V::Nikon),
            ("SONY", V::Sony),
            ("FUJIFILM", V::Fujifilm),
            ("OLYMPUS IMAGING CORP.", V::Olympus),
            ("OM Digital Solutions", V::Olympus),
            ("Panasonic", V::Panasonic),
            ("LUMIX", V::Panasonic),
            ("Apple", V::Apple),
            ("KONICA MINOLTA", V::Minolta),
            ("PENTAX Corporation", V::Pentax),
            ("RICOH IMAGING COMPANY, LTD.", V::Ricoh),
            ("SAMSUNG", V::Samsung),
            ("SIGMA", V::Sigma),
            ("FOVEON", V::Sigma),
            ("CASIO COMPUTER CO.,LTD.", V::Casio),
            ("Hasselblad", V::Unknown),
        ];
        for (make, vendor) in cases {
            assert_eq!(MakerNoteVendor::detect(Some(make)), vendor, "{make}");
        }
        assert_eq!(MakerNoteVendor::detect(None), V::Unknown);
    }

    #[test]
    fn bare_ifd_dialects_inherit_the_outer_order_at_byte_zero() {
        let bytes = note(b"");
        assert_layout(V::Canon, &bytes, D::Canon, None, 0, ABSOLUTE);
        assert_layout(V::Minolta, &bytes, D::Minolta, None, 0, ABSOLUTE);
        assert_layout(V::Nikon, &bytes, D::Nikon1, None, 0, ABSOLUTE);
        assert_layout(V::Sony, &bytes, D::Sony2, None, 0, ABSOLUTE);
        assert_layout(V::Casio, &bytes, D::Casio1, None, 0, ABSOLUTE);
        assert_layout(V::Samsung, &bytes, D::Samsung, None, 0, RELATIVE);
    }

    #[test]
    fn nikon_type_2_is_the_signature_without_an_embedded_tiff_header() {
        let bytes = note(b"Nikon\0\x01\x00");
        assert_layout(V::Nikon, &bytes, D::Nikon2, None, 8, ABSOLUTE);
        // A header with the wrong magic is not a TIFF header either.
        let bytes = note(b"Nikon\0\x02\x10\0\0II\x2b\0\x08\0\0\0");
        assert_layout(V::Nikon, &bytes, D::Nikon2, None, 8, ABSOLUTE);
    }

    #[test]
    fn nikon_type_3_follows_its_embedded_tiff_header() {
        let base = OffsetBase::MakerNote { at: 10 };
        let bytes = note(b"Nikon\0\x02\x10\0\0MM\0\x2a\0\0\0\x08");
        assert_layout(V::Nikon, &bytes, D::Nikon3, Some(BE), 18, base);
        let bytes = note(b"Nikon\0\x02\x10\0\0II\x2a\0\x08\0\0\0");
        assert_layout(V::Nikon, &bytes, D::Nikon3, Some(LE), 18, base);
        // The first-IFD offset is honoured, not assumed to be 8.
        let mut bytes = note(b"Nikon\0\x02\x10\0\0II\x2a\0\x0c\0\0\0");
        bytes.extend_from_slice(&[0; 4]);
        assert_layout(V::Nikon, &bytes, D::Nikon3, Some(LE), 22, base);
    }

    #[test]
    fn nikon_type_3_whose_ifd_lies_past_the_note_has_no_layout() {
        // 0xFFFF_FFFF + 10 does not fit a u32, so the header names no IFD the note can hold.
        let bytes = note(b"Nikon\0\x02\x10\0\0II\x2a\0\xff\xff\xff\xff");
        assert_eq!(both(V::Nikon, &bytes), [None, None]);
        // The largest offset that does fit resolves, and is then refused as past the note.
        let bytes = note(b"Nikon\0\x02\x10\0\0II\x2a\0\xf5\xff\xff\xff");
        assert_eq!(both(V::Nikon, &bytes), [None, None]);
    }

    #[test]
    fn sony_type_1_carries_its_header() {
        let bytes = note(b"SONY DSC \0\0\0");
        assert_layout(V::Sony, &bytes, D::Sony1, None, 12, ABSOLUTE);
    }

    #[test]
    fn fujifilm_is_little_endian_with_a_header_named_ifd_offset() {
        let bytes = note(b"FUJIFILM\x0c\0\0\0");
        assert_layout(V::Fujifilm, &bytes, D::Fujifilm, Some(LE), 12, RELATIVE);
        let mut bytes = note(b"FUJIFILM\x10\0\0\0");
        bytes.extend_from_slice(&[0; 4]);
        assert_layout(V::Fujifilm, &bytes, D::Fujifilm, Some(LE), 16, RELATIVE);
        // Signature without the offset field, and no signature at all.
        assert_eq!(both(V::Fujifilm, b"FUJIFILM\x0c\0\0"), [None, None]);
        assert_eq!(
            both(V::Fujifilm, &note(b"FUJIFILX\x0c\0\0\0")),
            [None, None]
        );
    }

    #[test]
    fn olympus_dialects_split_on_their_signatures() {
        let bytes = note(b"OLYMP\0\x01\0");
        assert_layout(V::Olympus, &bytes, D::Olympus1, None, 8, ABSOLUTE);
        let bytes = note(b"OLYMPUS\0II\x03\0");
        assert_layout(V::Olympus, &bytes, D::Olympus2, Some(LE), 12, RELATIVE);
        let bytes = note(b"OLYMPUS\0MM\x03\0");
        assert_layout(V::Olympus, &bytes, D::Olympus2, Some(BE), 12, RELATIVE);
        let bytes = note(b"OM SYSTEM\0\0\0II\x04\0");
        assert_layout(V::Olympus, &bytes, D::OmSystem, Some(LE), 16, RELATIVE);
        let bytes = note(b"OM SYSTEM\0\0\0MM\x04\0");
        assert_layout(V::Olympus, &bytes, D::OmSystem, Some(BE), 16, RELATIVE);
    }

    #[test]
    fn olympus_type_2_and_om_system_require_their_byte_order_mark() {
        assert_eq!(both(V::Olympus, &note(b"OLYMPUS\0XX\x03\0")), [None, None]);
        assert_eq!(
            both(V::Olympus, &note(b"OM SYSTEM\0\0\0XX\x04\0")),
            [None, None]
        );
        assert_eq!(both(V::Olympus, &note(b"OLYMQ\0\x01\0")), [None, None]);
    }

    #[test]
    fn panasonic_carries_its_header() {
        let bytes = note(b"Panasonic\0\0\0");
        assert_layout(V::Panasonic, &bytes, D::Panasonic, None, 12, ABSOLUTE);
        assert_eq!(both(V::Panasonic, &note(b"Panasonix\0\0\0")), [None, None]);
    }

    #[test]
    fn pentax_format_notes_follow_their_mark_or_inherit() {
        for vendor in [V::Pentax, V::Ricoh, V::Samsung] {
            let bytes = note(b"AOC\0MM");
            assert_layout(vendor, &bytes, D::Pentax, Some(BE), 6, ABSOLUTE);
            let bytes = note(b"AOC\0II");
            assert_layout(vendor, &bytes, D::Pentax, Some(LE), 6, ABSOLUTE);
            let bytes = note(b"AOC\0  ");
            assert_layout(vendor, &bytes, D::Pentax, None, 6, ABSOLUTE);
            let bytes = note(b"PENTAX \0MM");
            assert_layout(vendor, &bytes, D::PentaxDng, Some(BE), 10, RELATIVE);
            let bytes = note(b"PENTAX \0II");
            assert_layout(vendor, &bytes, D::PentaxDng, Some(LE), 10, RELATIVE);
            let bytes = note(b"PENTAX \0  ");
            assert_layout(vendor, &bytes, D::PentaxDng, None, 10, RELATIVE);
        }
        for vendor in [V::Pentax, V::Ricoh] {
            assert_eq!(both(vendor, &note(b"Ricoh\0\0\0")), [None, None]);
        }
    }

    /// The two in-camera DNG headers of `references/exif/pentax/README.md` (issue #1306), under
    /// every vendor whose notes are Pentax-format.
    #[test]
    fn samsung_dng_follows_its_mark_or_inherits() {
        for vendor in [V::Pentax, V::Ricoh, V::Samsung] {
            let bytes = note(b"SAMSUNG\0MM");
            assert_layout(vendor, &bytes, D::SamsungDng, Some(BE), 10, RELATIVE);
            let bytes = note(b"SAMSUNG\0II");
            assert_layout(vendor, &bytes, D::SamsungDng, Some(LE), 10, RELATIVE);
            let bytes = note(b"SAMSUNG\0  ");
            assert_layout(vendor, &bytes, D::SamsungDng, None, 10, RELATIVE);
        }
    }

    #[test]
    fn ricoh_dng_follows_its_mark() {
        for vendor in [V::Pentax, V::Ricoh, V::Samsung] {
            let bytes = note(b"RICOH\0MM");
            assert_layout(vendor, &bytes, D::RicohDng, Some(BE), 8, RELATIVE);
            let bytes = note(b"RICOH\0II");
            assert_layout(vendor, &bytes, D::RicohDng, Some(LE), 8, RELATIVE);
        }
    }

    /// A `RICOH\0` header without `II`/`MM` is Ricoh's own pre-Pentax note (ExifTool's
    /// `MakerNoteRicoh`), which has no layout, where the SDK would read it as little-endian.
    #[test]
    fn ricoh_dng_without_its_mark_has_no_layout() {
        for vendor in [V::Pentax, V::Ricoh] {
            assert_eq!(both(vendor, &note(b"RICOH\0\0\0")), [None, None]);
            assert_eq!(both(vendor, &note(b"RICOH\0  ")), [None, None]);
        }
    }

    #[test]
    fn sigma_accepts_either_signature() {
        let bytes = note(b"SIGMA\0\0\0\x01\0");
        assert_layout(V::Sigma, &bytes, D::Sigma, None, 10, ABSOLUTE);
        let bytes = note(b"FOVEON\0\0\x01\0");
        assert_layout(V::Sigma, &bytes, D::Sigma, None, 10, ABSOLUTE);
        assert_eq!(both(V::Sigma, &note(b"SIGMB\0\0\0\x01\0")), [None, None]);
    }

    #[test]
    fn casio_type_2_is_big_endian() {
        let bytes = note(b"QVC\0\0\0");
        assert_layout(V::Casio, &bytes, D::Casio2, Some(BE), 6, ABSOLUTE);
    }

    #[test]
    fn apple_is_note_relative_and_follows_its_mark() {
        // The iPhone 12 Pro sample in `third_party/gamut-dng-samples` opens `Apple iOS\0\0\x01MM`.
        let bytes = note(b"Apple iOS\0\0\x01MM");
        assert_layout(V::Apple, &bytes, D::Apple, Some(BE), 14, RELATIVE);
        let bytes = note(b"Apple iOS\0\0\x01II");
        assert_layout(V::Apple, &bytes, D::Apple, Some(LE), 14, RELATIVE);
        let bytes = note(b"Apple iOS\0\0\x01\0\0");
        assert_layout(V::Apple, &bytes, D::Apple, None, 14, RELATIVE);
        assert_eq!(both(V::Apple, &note(b"Apple iOS!\0\x01MM")), [None, None]);
    }

    #[test]
    fn leica_is_any_make_naming_leica() {
        for make in ["LEICA", "Leica Camera AG", "LEICA CAMERA AG"] {
            assert_eq!(MakerNoteVendor::detect(Some(make)), V::Leica, "{make}");
        }
    }

    #[test]
    fn leica_signatures_pick_their_dialect() {
        // `Leica3`: anything not signed `LEICA` (or `FUJIFILM`) is a bare IFD.
        assert_layout(V::Leica, &note(b""), D::Leica3, None, 0, ABSOLUTE);
        assert_layout(V::Leica, &note(b"LEIC"), D::Leica3, None, 0, ABSOLUTE);
        // `Leica4`: `LEICA0`, whatever follows (the M Monochrom fixture opens `LEICA0\x03\0`).
        assert_layout(
            V::Leica,
            &note(b"LEICA0\x03\0"),
            D::Leica4,
            None,
            8,
            RELATIVE,
        );
        assert_layout(V::Leica, &note(b"LEICA0\0\0"), D::Leica4, None, 8, RELATIVE);
        // Each version byte separately: an or-pattern alternative is invisible to the gate.
        for version in [0x01, 0x04, 0x05, 0x06, 0x07, 0x10, 0x1a] {
            let bytes = note(&[b'L', b'E', b'I', b'C', b'A', 0, version, 0]);
            assert_layout(V::Leica, &bytes, D::Leica5, None, 8, RELATIVE);
        }
        for version in [0x08, 0x09, 0x0a] {
            let bytes = note(&[b'L', b'E', b'I', b'C', b'A', 0, version, 0]);
            assert_layout(V::Leica, &bytes, D::Leica8, None, 8, ABSOLUTE);
        }
        assert_layout(
            V::Leica,
            &note(b"LEICA\0\x02\0"),
            D::Leica9,
            None,
            8,
            ABSOLUTE,
        );
        let mut bytes = note(b"LEICA CAMERA AG\0\0\0");
        bytes.truncate(18 + ONE_ENTRY_IFD);
        assert_layout(V::Leica, &bytes, D::Leica10, None, 18, ABSOLUTE);
    }

    #[test]
    fn leica_signatures_the_bytes_cannot_decide_have_no_layout() {
        for header in [
            &b"LEICA\0\0\0"[..],
            b"LEICA\0\x02\xff",
            b"LEICA\0\x03\0",
            b"LEICA\0\x0b\0",
            b"LEICA\x01\x02\0",
            b"LEICA\0\x02\x01",
            b"LEICA CAMERA AG!",
        ] {
            assert_eq!(both(V::Leica, &note(header)), [None, None], "{header:?}");
        }
        // A signature cut short of its version bytes names no dialect.
        assert_eq!(both(V::Leica, b"LEICA\0\x02"), [None, None]);
    }

    #[test]
    fn leica_fujifilm_bodies_follow_the_fujifilm_dialect() {
        let bytes = note(b"FUJIFILM\x0c\0\0\0");
        assert_layout(V::Leica, &bytes, D::Fujifilm, Some(LE), 12, RELATIVE);
    }

    #[test]
    fn leica_10_must_hold_its_18_byte_header_and_a_one_entry_ifd() {
        let mut bytes = note(b"LEICA CAMERA AG\0\0\0");
        bytes.truncate(18 + ONE_ENTRY_IFD - 1);
        assert_eq!(both(V::Leica, &bytes), [None, None]);
    }

    #[test]
    fn unknown_vendors_have_no_layout() {
        assert_eq!(both(V::Unknown, &note(b"")), [None, None]);
    }

    #[test]
    fn a_note_must_hold_its_header_and_a_one_entry_ifd() {
        // Exactly the header plus a one-entry IFD resolves; one byte less does not.
        let fits = b"Panasonic\0\0\0".iter().copied().chain([0; ONE_ENTRY_IFD]);
        let fits: Vec<u8> = fits.collect();
        assert!(both(V::Panasonic, &fits).iter().all(Option::is_some));
        assert_eq!(both(V::Panasonic, &fits[..fits.len() - 1]), [None, None]);
        assert!(
            both(V::Canon, &[0; ONE_ENTRY_IFD])
                .iter()
                .all(Option::is_some)
        );
        assert_eq!(both(V::Canon, &[0; ONE_ENTRY_IFD - 1]), [None, None]);
        // A Fujifilm offset past the note is refused, never read.
        assert_eq!(
            both(V::Fujifilm, &note(b"FUJIFILM\xff\xff\xff\xff")),
            [None, None]
        );
    }

    #[test]
    fn only_panasonic_sony_type_1_and_leica_10_omit_the_next_ifd_pointer() {
        assert!(!D::Panasonic.has_next_ifd());
        assert!(!D::Sony1.has_next_ifd());
        assert!(!D::Leica10.has_next_ifd());
        assert!(D::Leica9.has_next_ifd());
        assert!(D::Sony2.has_next_ifd());
        assert!(D::Canon.has_next_ifd());
    }

    #[test]
    fn offset_base_origin() {
        assert_eq!(OffsetBase::TiffHeader.origin(100), Some(0));
        assert_eq!(OffsetBase::MakerNote { at: 0 }.origin(100), Some(100));
        assert_eq!(OffsetBase::MakerNote { at: 10 }.origin(100), Some(110));
        assert_eq!(OffsetBase::MakerNote { at: 1 }.origin(u64::MAX), None);
    }

    #[test]
    fn single_takes_exactly_one_value() {
        assert_eq!(single::<u8>(&[]), None);
        assert_eq!(single(&[7]), Some(7));
        assert_eq!(single(&[7, 8]), None);
    }

    /// One `DNGPrivateData` section: `key`, its big-endian length, `data`, and the pad byte an
    /// odd length takes.
    fn section(key: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut bytes = key.to_vec();
        bytes.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
        bytes.extend_from_slice(data);
        if data.len() % 2 == 1 {
            bytes.push(0);
        }
        bytes
    }

    /// `Adobe\0` followed by `sections`.
    fn adobe(sections: &[Vec<u8>]) -> Vec<u8> {
        let mut bytes = b"Adobe\0".to_vec();
        sections.iter().for_each(|s| bytes.extend_from_slice(s));
        bytes
    }

    /// A `MakN` section's data: byte-order `mark`, big-endian original offset, then `note`.
    fn makn(mark: &[u8; 2], original: u32, note: &[u8]) -> Vec<u8> {
        let mut data = mark.to_vec();
        data.extend_from_slice(&original.to_be_bytes());
        data.extend_from_slice(note);
        data
    }

    #[test]
    fn an_adobe_makn_record_yields_its_note_order_and_original_offset() {
        let note = vec![0xA5; 20];
        for (mark, order) in [(b"II", LE), (b"MM", BE)] {
            let record = adobe(&[section(b"MakN", &makn(mark, 0x0102_0304, &note))]);
            let got = MakerNote::from_adobe_makn(&record, V::Canon).expect("a record");
            assert_eq!(got.note.vendor, V::Canon);
            assert_eq!(got.note.bytes, note);
            assert_eq!(got.byte_order, order);
            assert_eq!(got.original_offset, 0x0102_0304);
            let want = MakerNoteLayout::new(D::Canon, order, 0, ABSOLUTE);
            assert_eq!(got.layout(), Some(want));
        }
    }

    #[test]
    fn adobe_makn_skips_other_sections_and_their_padding() {
        let note = [7; 3];
        let makn = section(b"MakN", &makn(b"II", 9, &note));
        // An odd-length section (5 bytes + 1 pad) and an even one (4 bytes) come first.
        let record = adobe(&[section(b"SR2 ", &[1; 5]), section(b"RAF ", &[2; 4]), makn]);
        let got = MakerNote::from_adobe_makn(&record, V::Sony).expect("a record");
        assert_eq!(
            (got.note.bytes.as_slice(), got.original_offset),
            (&note[..], 9)
        );
    }

    #[test]
    fn adobe_makn_needs_a_note_after_its_header() {
        // A `MakN` section that is only its 6-byte header holds no note and is passed over.
        let empty = section(b"MakN", &makn(b"II", 1, &[]));
        let full = section(b"MakN", &makn(b"MM", 2, &[3]));
        assert_eq!(
            MakerNote::from_adobe_makn(&adobe(std::slice::from_ref(&empty)), V::Canon),
            None
        );
        let got = MakerNote::from_adobe_makn(&adobe(&[empty, full]), V::Canon).expect("a record");
        assert_eq!((got.note.bytes, got.original_offset), (vec![3], 2));
    }

    #[test]
    fn adobe_makn_refuses_what_is_not_a_whole_record() {
        let good = section(b"MakN", &makn(b"II", 1, &[3; 4]));
        let refuse = |bytes: &[u8]| assert_eq!(MakerNote::from_adobe_makn(bytes, V::Canon), None);
        // Another manufacturer's private data, and the right signature with no section.
        refuse(&[b"PENTAX \0".as_slice(), &good].concat());
        refuse(b"Adobe\0");
        // A section header cut short, and a section running past the block's end.
        refuse(&adobe(&[good[..6].to_vec()]));
        refuse(&adobe(&[good[..good.len() - 1].to_vec()]));
        // A byte-order mark that is neither `II` nor `MM`.
        refuse(&adobe(&[section(b"MakN", &makn(b"XX", 1, &[3; 4]))]));
        // A section that is not `MakN`, however much it holds.
        refuse(&adobe(&[section(b"MakX", &makn(b"II", 1, &[3; 4]))]));
    }

    /// The private data's identifying string, not `Make`, names an in-camera note's vendor; the
    /// whole block is the note, in the DNG's byte order and at original offset 0.
    #[test]
    fn dng_private_data_in_camera_note_is_the_whole_block() {
        let shapes: [(&[u8], V, D); 3] = [
            (b"PENTAX \0II", V::Pentax, D::PentaxDng),
            (b"SAMSUNG\0II", V::Samsung, D::SamsungDng),
            (b"RICOH\0II", V::Ricoh, D::RicohDng),
        ];
        for (header, named, dialect) in shapes {
            let block = note(header);
            for outer in [LE, BE] {
                let got = MakerNote::from_dng_private_data(&block, V::Canon, outer)
                    .expect("an in-camera note");
                assert_eq!(got.note.vendor, named, "{dialect:?}");
                assert_eq!(got.note.bytes, block, "{dialect:?}");
                assert_eq!(got.byte_order, outer, "{dialect:?}");
                assert_eq!(got.original_offset, 0, "{dialect:?}");
                let layout = got.layout().expect("a layout");
                assert_eq!(layout.dialect, dialect);
                assert_eq!(layout.byte_order, LE, "the mark decides, {dialect:?}");
            }
        }
    }

    /// A `PENTAX \0` note without a mark inherits the DNG's order, as the SDK's does.
    #[test]
    fn dng_private_data_unmarked_pentax_note_inherits_the_dng_order() {
        for outer in [LE, BE] {
            let got = MakerNote::from_dng_private_data(&note(b"PENTAX \0  "), V::Unknown, outer)
                .expect("an in-camera note");
            assert_eq!(got.layout().map(|layout| layout.byte_order), Some(outer));
        }
    }

    /// An `Adobe\0` block is read as `from_adobe_makn` reads it, with the vendor given.
    #[test]
    fn dng_private_data_adobe_block_reads_as_makn() {
        let record = adobe(&[section(b"MakN", &makn(b"MM", 996, &note(&[])))]);
        let got = MakerNote::from_dng_private_data(&record, V::Canon, LE);
        assert_eq!(got, MakerNote::from_adobe_makn(&record, V::Canon));
        assert_eq!(got.map(|got| got.byte_order), Some(BE));
    }

    #[test]
    fn dng_private_data_refuses_what_holds_no_note() {
        let refuse = |bytes: &[u8]| {
            for outer in [LE, BE] {
                let got = MakerNote::from_dng_private_data(bytes, V::Pentax, outer);
                assert_eq!(got, None, "{bytes:?}");
            }
        };
        // Another manufacturer's block, and the names without the NUL ExifTool requires.
        refuse(&note(b"NIKON\0\0\0II"));
        refuse(&note(b"PENTAXII"));
        refuse(&note(b"SAMSUNGXII"));
        refuse(b"");
        // A `RICOH\0` header without its mark.
        refuse(&note(b"RICOH\0\0\0"));
        // One byte short of the header plus a one-entry IFD.
        refuse(&[b"PENTAX \0II".as_slice(), &[0; ONE_ENTRY_IFD - 1]].concat());
        refuse(&[b"SAMSUNG\0II".as_slice(), &[0; ONE_ENTRY_IFD - 1]].concat());
        refuse(&[b"RICOH\0II".as_slice(), &[0; ONE_ENTRY_IFD - 1]].concat());
        // An `Adobe\0` block with no `MakN` note.
        refuse(b"Adobe\0");
    }

    /// #1277: an `Adobe\0MakN` record states the note's original offset itself, so a hostile
    /// record stands a 2 206-byte Canon note at `0xF000_0000`, its 100 `UNDEFINED` entries all
    /// naming one 1 000-byte value. Uncapped, the view's budget would scale with that offset and
    /// every entry would copy the value (100 KB); capped at the note's length, the first entry
    /// spends it and the other 99 are named unreadable.
    #[test]
    fn adobe_makn_hostile_original_offset_bounded() {
        let (original, repeats, value_len) = (0xF000_0000_u32, 100_u16, 1000_u32);
        let ifd_len = 2 + 12 * u32::from(repeats) + 4;
        let mut note = repeats.to_le_bytes().to_vec();
        for tag in 1..=repeats {
            note.extend_from_slice(&tag.to_le_bytes());
            note.extend_from_slice(&FieldType::Undefined.code().to_le_bytes());
            note.extend_from_slice(&value_len.to_le_bytes());
            note.extend_from_slice(&(original + ifd_len).to_le_bytes());
        }
        note.extend_from_slice(&[0; 4]);
        note.resize((ifd_len + value_len) as usize, 0xA5);
        let record = adobe(&[section(b"MakN", &makn(b"II", original, &note))]);
        let adobe = MakerNote::from_adobe_makn(&record, V::Canon).expect("a record");
        let view = adobe
            .note
            .canon(adobe.byte_order, adobe.original_offset)
            .expect("reads")
            .expect("Canon");
        assert_eq!(view.ifd().fields().len(), 1);
        assert_eq!(view.unreadable_tags(), (2..=repeats).collect::<Vec<_>>());
    }

    #[test]
    fn maker_note_layout_reads_its_own_bytes_and_vendor() {
        let maker = MakerNote {
            vendor: V::Fujifilm,
            bytes: note(b"FUJIFILM\x0c\0\0\0"),
        };
        let want = MakerNoteLayout::new(D::Fujifilm, LE, 12, RELATIVE);
        assert_eq!(maker.layout(BE), Some(want));
    }
}

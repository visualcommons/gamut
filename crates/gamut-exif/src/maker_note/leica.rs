//! A read-only view of a Leica `MakerNote` (issue #978).

use std::collections::{BTreeMap, btree_map};

use gamut_ifd::{Ifd, IfdReader, ReadAt, Value};

use super::{
    MakerNoteDialect, MakerNoteLayout, NO_COPY_CAP, decode_lenient, open_note_ifd,
    read_subdirectory_at, single, slong, text,
};
use crate::error::Result;
use crate::value::{Rational, SRational};

/// The `Leica4` entries that each hold a subdirectory, in the order the view stores them.
const SUBDIRECTORIES: [u16; 4] = [0x3000, 0x3100, 0x3400, 0x3900];

/// The decoded IFD of a Leica `MakerNote`: every entry, the `Leica4` subdirectories, and typed
/// accessors for the tags staked in `references/exif/leica/README.md` (issue #978).
///
/// Leica has written several note layouts, which [`MakerNoteLayout::detect`] tells apart by their
/// leading bytes ([`MakerNoteDialect::Leica3`] … [`MakerNoteDialect::Leica10`], after ExifTool's
/// `MakerNoteLeica*` entries). The view decodes the note's IFD through [`gamut_ifd`] at that layout
/// for the five IFD dialects `Leica3`, `Leica4`, `Leica5`, `Leica8` and `Leica9`, keeps every entry
/// as a [`Value`] ([`LeicaMakerNote::ifd`]), and adds typed accessors for the two tag tables the
/// sample corpus holds, after ExifTool's `Panasonic.pm`:
///
/// - **`Leica9`** (M10, S) — [`LeicaMakerNote::leica9`], [`Leica9Tags`].
/// - **`Leica4`** (M9, M Monochrom) — [`LeicaMakerNote::leica4`], [`Leica4Tags`]. Its four
///   entries `0x3000`, `0x3100`, `0x3400` and `0x3900` each hold an IFD of their own whose offsets
///   count from the note's base; the view reads them too ([`LeicaMakerNote::subdirectory`]).
///
/// `Leica10` (D-Lux 7) is a Panasonic-format note and a `Fujifilm`-signed Leica note follows
/// Fujifilm's table, so neither is read here. Values are returned raw, as stored: ExifTool's value
/// conversions (`LensType`'s split, `FNumber / 1000`, `MeasuredLV / 1e5`, …) are not applied.
///
/// The view never writes. The block it was read from re-emits byte-identically, because nothing
/// here changes it; see [`MakerNote`](super::MakerNote) on how the writer keeps file-absolute
/// offsets valid.
///
/// Built by [`MakerNote::leica`](super::MakerNote::leica) from the note's own bytes, or by
/// [`read`](Self::read) from the whole TIFF stream.
#[derive(Debug, Clone, PartialEq)]
pub struct LeicaMakerNote {
    dialect: MakerNoteDialect,
    ifd: Ifd,
    /// One slot per [`SUBDIRECTORIES`] tag, filled only for a `Leica4` note.
    subdirectories: [Option<Ifd>; 4],
    unreadable: Vec<u16>,
}

impl LeicaMakerNote {
    /// Decodes the Leica note laid out as `layout` that starts at `note_at` in `stream` — the TIFF
    /// stream the note sits in (the bytes after any `Exif\0\0` marker), or any [`ReadAt`] in that
    /// stream's offset space.
    ///
    /// `Ok(None)` unless `layout` is one of the IFD dialects [`MakerNoteDialect::Leica3`],
    /// [`Leica4`](MakerNoteDialect::Leica4), [`Leica5`](MakerNoteDialect::Leica5),
    /// [`Leica8`](MakerNoteDialect::Leica8) or [`Leica9`](MakerNoteDialect::Leica9). An entry
    /// whose value cannot be read is left out of [`ifd`](Self::ifd) (or its subdirectory) and
    /// named by [`unreadable_tags`](Self::unreadable_tags), and so is a `Leica4` subdirectory
    /// entry whose IFD cannot be read.
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD — entry count, entries and
    /// next-IFD pointer — does not fit in `stream`, or `stream` fails;
    /// [`ExifError::BadOffset`](crate::ExifError::BadOffset) when `note_at` plus the IFD's offset
    /// overflows.
    pub fn read<S: ReadAt>(
        stream: S,
        note_at: u64,
        layout: MakerNoteLayout,
    ) -> Result<Option<Self>> {
        Self::read_capped(stream, note_at, layout, NO_COPY_CAP)
    }

    /// [`read`](Self::read) with the reader's copy budget capped at `copy_limit` bytes, as the
    /// view over the note's own bytes reads it (`open_note_ifd`). A `Leica4` note's subdirectory
    /// reader carries the same cap, so such a note copies at most twice `copy_limit`.
    pub(crate) fn read_capped<S: ReadAt>(
        stream: S,
        note_at: u64,
        layout: MakerNoteLayout,
        copy_limit: u64,
    ) -> Result<Option<Self>> {
        use MakerNoteDialect as D;
        let dialect = layout.dialect;
        if !matches!(
            dialect,
            D::Leica3 | D::Leica4 | D::Leica5 | D::Leica8 | D::Leica9
        ) {
            return Ok(None);
        }
        let (mut reader, raw) = open_note_ifd(stream, note_at, layout, copy_limit)?;
        let (ifd, mut unreadable) = decode_lenient(&mut reader, &raw)?;
        let mut subdirectories = [None, None, None, None];
        if dialect == D::Leica4 {
            // A `Leica4` subdirectory sits inside its entry's `UNDEFINED` value, which the note's
            // own decode has already copied and charged: parsing those bytes again as a directory
            // is the shared storage TIFF 6.0 §7 says a file *should* avoid, here by design. So the
            // subdirectories are read through a reader of their own over the same source, whose
            // copy budget — the note's length again — they share. That reader charges each offset
            // once and decodes it again free, so each distinct offset is read here once: an entry
            // repeating one reuses its result, and repeated subdirectory tags cannot multiply the
            // copies (gamut-ifd #1316). This reader carries the note's cap too (#1277), so its
            // budget rests on the note's bytes, never on what the source's length counts: the
            // note reads at most twice its length. (`Leica4` offsets are note-relative, so the
            // rebased source's length is already the note's; the cap keeps that a stated bound
            // rather than a consequence of the dialect.)
            let (order, variant) = (reader.order(), reader.variant());
            let mut sub_reader = IfdReader::with_layout(reader.source_mut(), order, variant)
                .with_copy_limit(copy_limit);
            let mut read_at: BTreeMap<u64, Option<Ifd>> = BTreeMap::new();
            // The offset of the last readable subdirectory each slot's tag names.
            let mut chosen: [Option<u64>; 4] = [None; 4];
            for entry in &raw.entries {
                let Some(slot) = SUBDIRECTORIES.iter().position(|&tag| tag == entry.tag) else {
                    continue;
                };
                // A value small enough to sit inline holds no IFD.
                let Some(at) = sub_reader.value_offset(entry) else {
                    unreadable.push(entry.tag);
                    continue;
                };
                let sub = match read_at.entry(at) {
                    btree_map::Entry::Occupied(seen) => seen.into_mut(),
                    btree_map::Entry::Vacant(first) => {
                        let read =
                            read_subdirectory_at(&mut sub_reader, at)?.map(|(sub, inner)| {
                                unreadable.extend(inner);
                                sub
                            });
                        first.insert(read)
                    }
                };
                match sub {
                    Some(_) => chosen[slot] = Some(at),
                    None => unreadable.push(entry.tag),
                }
            }
            // At most one copy per slot, of a directory already read.
            subdirectories = chosen.map(|at| read_at.get(&at?)?.clone());
        }
        Ok(Some(Self {
            dialect,
            ifd,
            subdirectories,
            unreadable,
        }))
    }

    /// The dialect the note was read as.
    #[must_use]
    pub fn dialect(&self) -> MakerNoteDialect {
        self.dialect
    }

    /// Every entry of the note's IFD that could be read, by tag. A `Leica4` subdirectory entry is
    /// here as its raw `UNDEFINED` bytes; its decoded IFD is [`subdirectory`](Self::subdirectory).
    #[must_use]
    pub fn ifd(&self) -> &Ifd {
        &self.ifd
    }

    /// The IFD a `Leica4` note's entry `tag` (`0x3000`, `0x3100`, `0x3400` or `0x3900`) holds.
    ///
    /// `None` for any other tag, for a note of another dialect, and for a subdirectory that is
    /// absent or could not be read (then named by [`unreadable_tags`](Self::unreadable_tags)).
    /// Where the note repeats a subdirectory tag, the last readable one is kept.
    #[must_use]
    pub fn subdirectory(&self, tag: u16) -> Option<&Ifd> {
        let slot = SUBDIRECTORIES.iter().position(|&known| known == tag)?;
        self.subdirectories[slot].as_ref()
    }

    /// The tags whose values could not be read (an offset past the source, or a malformed value):
    /// the note's own entries first, in on-disk order; then, for each `Leica4` subdirectory entry
    /// in the order the note lists them, either its IFD's unreadable entries or, when that IFD
    /// itself could not be read, the subdirectory's own tag. An entry naming the same offset as an
    /// earlier one reuses that read: it adds its own tag again if the IFD could not be read, and
    /// nothing if it could. Empty for a well-formed note.
    #[must_use]
    pub fn unreadable_tags(&self) -> &[u16] {
        &self.unreadable
    }

    /// The `Leica4` tags (M9, M Monochrom), or `None` for a note of another dialect.
    #[must_use]
    pub fn leica4(&self) -> Option<Leica4Tags<'_>> {
        (self.dialect == MakerNoteDialect::Leica4).then_some(Leica4Tags { note: self })
    }

    /// The `Leica9` tags (M10, S), or `None` for a note of another dialect.
    #[must_use]
    pub fn leica9(&self) -> Option<Leica9Tags<'_>> {
        (self.dialect == MakerNoteDialect::Leica9).then_some(Leica9Tags { ifd: &self.ifd })
    }
}

/// The `Leica9` tags of a [`LeicaMakerNote`] (ExifTool's `Panasonic::Leica9` table), raw as
/// stored. Every accessor returns `None` for an absent tag or one stored in another type.
#[derive(Debug, Clone, Copy)]
pub struct Leica9Tags<'a> {
    ifd: &'a Ifd,
}

impl Leica9Tags<'_> {
    /// `FocusDistance` (`0x0304`, `LONG`).
    #[must_use]
    pub fn focus_distance(&self) -> Option<u32> {
        self.ifd.get_u32(0x0304)
    }

    /// `ExternalSensorBrightnessValue` (`0x0311`): signed, whether stored as `SRATIONAL` or as
    /// `RATIONAL` (ExifTool: "may be incorrectly unsigned in JPEG images"), bit for bit.
    #[must_use]
    pub fn external_sensor_brightness_value(&self) -> Option<SRational> {
        signed_rational(self.ifd, 0x0311)
    }

    /// `MeasuredLV` (`0x0312`): signed, as for
    /// [`external_sensor_brightness_value`](Self::external_sensor_brightness_value).
    #[must_use]
    pub fn measured_lv(&self) -> Option<SRational> {
        signed_rational(self.ifd, 0x0312)
    }

    /// `UserProfile` (`0x034c`), the text before its first NUL.
    #[must_use]
    pub fn user_profile(&self) -> Option<&str> {
        text(self.ifd, 0x034c)
    }

    /// `ISOSelected` (`0x0359`, `SLONG`).
    #[must_use]
    pub fn iso_selected(&self) -> Option<i32> {
        slong(self.ifd, 0x0359)
    }

    /// `FNumber` (`0x035a`, `SLONG`): the f-number times 1000 (`5600` is f/5.6).
    #[must_use]
    pub fn f_number(&self) -> Option<i32> {
        slong(self.ifd, 0x035a)
    }

    /// `CorrelatedColorTemp` (`0x035b`, `SHORT`), in kelvin.
    #[must_use]
    pub fn correlated_color_temp(&self) -> Option<u16> {
        match self.ifd.get(0x035b)? {
            Value::Short(values) => single(values),
            _ => None,
        }
    }

    /// `ColorTint` (`0x035c`, `SSHORT`).
    #[must_use]
    pub fn color_tint(&self) -> Option<i16> {
        match self.ifd.get(0x035c)? {
            Value::SShort(values) => single(values),
            _ => None,
        }
    }

    /// `WhitePoint` (`0x035d`, `RATIONAL`): the chromaticity `x`, `y` pairs, all of them as stored.
    #[must_use]
    pub fn white_point(&self) -> Option<&[(u32, u32)]> {
        self.ifd.get(0x035d)?.as_rationals()
    }

    /// `LensProfileName` (`0x0370`), the text before its first NUL.
    #[must_use]
    pub fn lens_profile_name(&self) -> Option<&str> {
        text(self.ifd, 0x0370)
    }
}

/// The `Leica4` tags of a [`LeicaMakerNote`] (ExifTool's `Panasonic::Subdir` table, read in the
/// subdirectory each tag lives in), raw as stored. Every accessor returns `None` for an absent
/// tag, one stored in another type, or a subdirectory that is absent or unreadable.
#[derive(Debug, Clone, Copy)]
pub struct Leica4Tags<'a> {
    note: &'a LeicaMakerNote,
}

impl<'a> Leica4Tags<'a> {
    /// The subdirectory `0x3000` (image settings).
    fn settings(&self) -> Option<&'a Ifd> {
        self.note.subdirectory(0x3000)
    }

    /// The subdirectory `0x3100` (camera).
    fn camera(&self) -> Option<&'a Ifd> {
        self.note.subdirectory(0x3100)
    }

    /// The subdirectory `0x3400` (exposure).
    fn exposure(&self) -> Option<&'a Ifd> {
        self.note.subdirectory(0x3400)
    }

    /// `Contrast` (`0x300a` in `0x3000`, `LONG`).
    #[must_use]
    pub fn contrast(&self) -> Option<u32> {
        self.settings()?.get_u32(0x300a)
    }

    /// `Sharpening` (`0x300b` in `0x3000`, `LONG`).
    #[must_use]
    pub fn sharpening(&self) -> Option<u32> {
        self.settings()?.get_u32(0x300b)
    }

    /// `Saturation` (`0x300d` in `0x3000`, `LONG`).
    #[must_use]
    pub fn saturation(&self) -> Option<u32> {
        self.settings()?.get_u32(0x300d)
    }

    /// `WhiteBalance` (`0x3033` in `0x3000`, `LONG`).
    #[must_use]
    pub fn white_balance(&self) -> Option<u32> {
        self.settings()?.get_u32(0x3033)
    }

    /// `JPEGQuality` (`0x3034` in `0x3000`, `LONG`).
    #[must_use]
    pub fn jpeg_quality(&self) -> Option<u32> {
        self.settings()?.get_u32(0x3034)
    }

    /// `WB_RGBLevels` (`0x3036` in `0x3000`, `RATIONAL`): the red, green and blue levels, all of
    /// them as stored.
    #[must_use]
    pub fn wb_rgb_levels(&self) -> Option<&'a [(u32, u32)]> {
        self.settings()?.get(0x3036)?.as_rationals()
    }

    /// `UserProfile` (`0x3038` in `0x3000`), the text before its first NUL.
    #[must_use]
    pub fn user_profile(&self) -> Option<&'a str> {
        text(self.settings()?, 0x3038)
    }

    /// `JPEGSize` (`0x303a` in `0x3000`, `LONG`).
    #[must_use]
    pub fn jpeg_size(&self) -> Option<u32> {
        self.settings()?.get_u32(0x303a)
    }

    /// `SerialNumber` (`0x3103` in `0x3100`), the text before its first NUL.
    #[must_use]
    pub fn serial_number(&self) -> Option<&'a str> {
        text(self.camera()?, 0x3103)
    }

    /// `FirmwareVersion` (`0x3109` in `0x3100`), the text before its first NUL.
    #[must_use]
    pub fn firmware_version(&self) -> Option<&'a str> {
        text(self.camera()?, 0x3109)
    }

    /// `BaseISO` (`0x312a` in `0x3100`, `LONG`).
    #[must_use]
    pub fn base_iso(&self) -> Option<u32> {
        self.camera()?.get_u32(0x312a)
    }

    /// `SensorWidth` (`0x312b` in `0x3100`, `LONG`).
    #[must_use]
    pub fn sensor_width(&self) -> Option<u32> {
        self.camera()?.get_u32(0x312b)
    }

    /// `SensorHeight` (`0x312c` in `0x3100`, `LONG`).
    #[must_use]
    pub fn sensor_height(&self) -> Option<u32> {
        self.camera()?.get_u32(0x312c)
    }

    /// `SensorBitDepth` (`0x312d` in `0x3100`, `LONG`).
    #[must_use]
    pub fn sensor_bit_depth(&self) -> Option<u32> {
        self.camera()?.get_u32(0x312d)
    }

    /// `CameraTemperature` (`0x3402` in `0x3400`, `SLONG`).
    #[must_use]
    pub fn camera_temperature(&self) -> Option<i32> {
        slong(self.exposure()?, 0x3402)
    }

    /// `LensType` (`0x3405` in `0x3400`, `LONG`): the raw word, whose bits above the low two are
    /// the lens ID and whose low two ExifTool reads as a frame-selector code.
    #[must_use]
    pub fn lens_type(&self) -> Option<u32> {
        self.exposure()?.get_u32(0x3405)
    }

    /// `ApproximateFNumber` (`0x3406` in `0x3400`, `RATIONAL`).
    #[must_use]
    pub fn approximate_f_number(&self) -> Option<Rational> {
        match self.exposure()?.get(0x3406)?.as_rationals()? {
            [pair] => Some(Rational::from(*pair)),
            _ => None,
        }
    }

    /// `MeasuredLV` (`0x3407` in `0x3400`, `SLONG`): the light value times 100 000.
    #[must_use]
    pub fn measured_lv(&self) -> Option<i32> {
        slong(self.exposure()?, 0x3407)
    }

    /// `ExternalSensorBrightnessValue` (`0x3408` in `0x3400`, `SLONG`): the value times 100 000.
    #[must_use]
    pub fn external_sensor_brightness_value(&self) -> Option<i32> {
        slong(self.exposure()?, 0x3408)
    }
}

/// `tag` as a single signed rational, an unsigned `RATIONAL` reinterpreted bit for bit.
fn signed_rational(ifd: &Ifd, tag: u16) -> Option<SRational> {
    match ifd.get(tag)? {
        Value::SRational(pairs) => single(pairs).map(SRational::from),
        Value::Rational(pairs) => {
            let (num, den) = single(pairs)?;
            Some(SRational::from((num.cast_signed(), den.cast_signed())))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;

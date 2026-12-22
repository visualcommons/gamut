//! A read-only view of a Panasonic `MakerNote` (issue #983).

use gamut_ifd::{Ifd, ReadAt};

use super::{
    MakerNoteDialect, MakerNoteLayout, NO_COPY_CAP, bytes, longs, read_note_ifd, short, single,
    sshort, text, undefined,
};
use crate::error::Result;

/// `Quality`: a `SHORT`.
const QUALITY: u16 = 0x0001;
/// `FirmwareVersion`: an `UNDEFINED` array.
const FIRMWARE_VERSION: u16 = 0x0002;
/// `WhiteBalance`: a `SHORT`.
const WHITE_BALANCE: u16 = 0x0003;
/// `FocusMode`: a `SHORT`.
const FOCUS_MODE: u16 = 0x0007;
/// `AFMode`: a `BYTE` array.
const AF_MODE: u16 = 0x000f;
/// `ImageStabilization`: a `SHORT`.
const IMAGE_STABILIZATION: u16 = 0x001a;
/// `Macro`: a `SHORT`.
const MACRO: u16 = 0x001c;
/// `ShootingMode`: a `SHORT`.
const SHOOTING_MODE: u16 = 0x001f;
/// `WhiteBalanceBias`: an `SSHORT`.
const WHITE_BALANCE_BIAS: u16 = 0x0023;
/// `FlashBias`: an `SSHORT`.
const FLASH_BIAS: u16 = 0x0024;
/// `InternalSerialNumber`: an `UNDEFINED` array.
const INTERNAL_SERIAL_NUMBER: u16 = 0x0025;
/// `ColorEffect`: a `SHORT`.
const COLOR_EFFECT: u16 = 0x0028;
/// `TimeSincePowerOn`: a `LONG`, in 1/100 s.
const TIME_SINCE_POWER_ON: u16 = 0x0029;
/// `SequenceNumber`: a `LONG`.
const SEQUENCE_NUMBER: u16 = 0x002b;
/// `Contrast`: a `SHORT`.
const CONTRAST: u16 = 0x002c;
/// `NoiseReduction`: a `SHORT`.
const NOISE_REDUCTION: u16 = 0x002d;
/// `Rotation`: a `SHORT`.
const ROTATION: u16 = 0x0030;
/// `ColorTempKelvin`: a `SHORT`, in kelvin.
const COLOR_TEMP_KELVIN: u16 = 0x0044;
/// `ImageWidth`: a `LONG`.
const IMAGE_WIDTH: u16 = 0x004b;
/// `ImageHeight`: a `LONG`.
const IMAGE_HEIGHT: u16 = 0x004c;
/// `LensType`: text.
const LENS_TYPE: u16 = 0x0051;
/// `LensSerialNumber`: text.
const LENS_SERIAL_NUMBER: u16 = 0x0052;
/// `PhotoStyle`: a `SHORT`.
const PHOTO_STYLE: u16 = 0x0089;
/// `MakerNoteVersion`: an `UNDEFINED` array.
const MAKER_NOTE_VERSION: u16 = 0x8000;

/// The decoded IFD of a Panasonic `MakerNote`: every entry, plus typed accessors for the tags
/// staked in `references/exif/panasonic/README.md` (issue #983).
///
/// A Panasonic note is the 12-byte header `Panasonic\0\0\0` followed by an IFD in the outer
/// stream's byte order that ends at its last entry — it has **no** next-IFD pointer — and whose
/// value offsets count from the outer TIFF header ([`MakerNoteDialect::Panasonic`]). The Leica
/// D-Lux 7 writes the same IFD behind `LEICA CAMERA AG\0` at byte 18
/// ([`MakerNoteDialect::Leica10`]), and the view reads that too. It decodes the IFD through
/// [`gamut_ifd`] at the layout [`MakerNoteLayout::detect`] resolves, keeps every entry as a
/// [`Value`](gamut_ifd::Value) ([`PanasonicMakerNote::ifd`]), and adds typed accessors for those
/// tags, after exiv2's `PanasonicMakerNote::tagInfo_[]`
/// (`third_party/exiv2/src/panasonicmn_int.cpp`), which is also the differential oracle.
///
/// Values are returned raw: `quality` is the number exiv2 prints as "High", the bias fields are
/// the stored `SSHORT` (ExifTool's 1/3 EV steps are not applied), and the `UNDEFINED` and `BYTE`
/// arrays come back whole.
///
/// The view never writes. The block it was read from re-emits byte-identically, because nothing
/// here changes it; see [`MakerNote`](super::MakerNote) on how the writer keeps file-absolute
/// offsets valid.
///
/// Built by [`MakerNote::panasonic`](super::MakerNote::panasonic) from the note's own bytes, or by
/// [`read`](Self::read) from the whole TIFF stream.
#[derive(Debug, Clone, PartialEq)]
pub struct PanasonicMakerNote {
    dialect: MakerNoteDialect,
    ifd: Ifd,
    unreadable: Vec<u16>,
}

impl PanasonicMakerNote {
    /// Decodes the Panasonic note laid out as `layout` that starts at `note_at` in `stream` — the
    /// TIFF stream the note sits in (the bytes after any `Exif\0\0` marker), or any [`ReadAt`] in
    /// that stream's offset space.
    ///
    /// `Ok(None)` unless `layout` is [`MakerNoteDialect::Panasonic`] or
    /// [`Leica10`](MakerNoteDialect::Leica10). An entry whose value cannot be read is left out of
    /// [`ifd`](Self::ifd) and named by [`unreadable_tags`](Self::unreadable_tags), as exiv2 skips
    /// it too.
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD — entry count and entries;
    /// it has no next-IFD pointer — does not fit in `stream`, or `stream` fails;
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
    /// view over the note's own bytes reads it (`open_note_ifd`).
    pub(crate) fn read_capped<S: ReadAt>(
        stream: S,
        note_at: u64,
        layout: MakerNoteLayout,
        copy_limit: u64,
    ) -> Result<Option<Self>> {
        let dialect = layout.dialect;
        if !matches!(
            dialect,
            MakerNoteDialect::Panasonic | MakerNoteDialect::Leica10
        ) {
            return Ok(None);
        }
        let (ifd, unreadable) = read_note_ifd(stream, note_at, layout, copy_limit)?;
        Ok(Some(Self {
            dialect,
            ifd,
            unreadable,
        }))
    }

    /// The dialect the note was read as: [`MakerNoteDialect::Panasonic`] or
    /// [`Leica10`](MakerNoteDialect::Leica10).
    #[must_use]
    pub fn dialect(&self) -> MakerNoteDialect {
        self.dialect
    }

    /// Every entry of the note's IFD that could be read, by tag.
    #[must_use]
    pub fn ifd(&self) -> &Ifd {
        &self.ifd
    }

    /// The tags of the entries whose values could not be read (an offset past the source, or a
    /// malformed value), in on-disk order. Empty for a well-formed note.
    #[must_use]
    pub fn unreadable_tags(&self) -> &[u16] {
        &self.unreadable
    }

    /// `Quality` (`0x0001`): Panasonic's image-quality code (2 is "High").
    #[must_use]
    pub fn quality(&self) -> Option<u16> {
        short(&self.ifd, QUALITY)
    }

    /// `FirmwareVersion` (`0x0002`): the whole `UNDEFINED` array (four bytes, e.g. `0 1 0 2`, in
    /// Panasonic's bodies).
    #[must_use]
    pub fn firmware_version(&self) -> Option<&[u8]> {
        undefined(&self.ifd, FIRMWARE_VERSION)
    }

    /// `WhiteBalance` (`0x0003`): Panasonic's white-balance code.
    #[must_use]
    pub fn white_balance(&self) -> Option<u16> {
        short(&self.ifd, WHITE_BALANCE)
    }

    /// `FocusMode` (`0x0007`): Panasonic's focus-mode code.
    #[must_use]
    pub fn focus_mode(&self) -> Option<u16> {
        short(&self.ifd, FOCUS_MODE)
    }

    /// `AFMode` (`0x000f`): the whole `BYTE` array (two bytes in Panasonic's bodies, which exiv2
    /// prints as one AF-area name).
    #[must_use]
    pub fn af_mode(&self) -> Option<&[u8]> {
        bytes(&self.ifd, AF_MODE)
    }

    /// `ImageStabilization` (`0x001a`): Panasonic's stabiliser-mode code.
    #[must_use]
    pub fn image_stabilization(&self) -> Option<u16> {
        short(&self.ifd, IMAGE_STABILIZATION)
    }

    /// `Macro` (`0x001c`): Panasonic's macro-mode code.
    #[must_use]
    pub fn macro_mode(&self) -> Option<u16> {
        short(&self.ifd, MACRO)
    }

    /// `ShootingMode` (`0x001f`): Panasonic's shooting-mode (scene) code.
    #[must_use]
    pub fn shooting_mode(&self) -> Option<u16> {
        short(&self.ifd, SHOOTING_MODE)
    }

    /// `WhiteBalanceBias` (`0x0023`): the stored `SSHORT` (ExifTool reads it in 1/3 EV).
    #[must_use]
    pub fn white_balance_bias(&self) -> Option<i16> {
        sshort(&self.ifd, WHITE_BALANCE_BIAS)
    }

    /// `FlashBias` (`0x0024`): the stored `SSHORT` (ExifTool reads it in 1/3 EV).
    #[must_use]
    pub fn flash_bias(&self) -> Option<i16> {
        sshort(&self.ifd, FLASH_BIAS)
    }

    /// `InternalSerialNumber` (`0x0025`): the whole `UNDEFINED` array, NUL padding included. It
    /// holds text in Panasonic's bodies, but exiv2 types it `undefined`, and so does the view.
    #[must_use]
    pub fn internal_serial_number(&self) -> Option<&[u8]> {
        undefined(&self.ifd, INTERNAL_SERIAL_NUMBER)
    }

    /// `ColorEffect` (`0x0028`): Panasonic's colour-effect code.
    #[must_use]
    pub fn color_effect(&self) -> Option<u16> {
        short(&self.ifd, COLOR_EFFECT)
    }

    /// `TimeSincePowerOn` (`0x0029`): the time from power-on to the write, in 1/100 s.
    #[must_use]
    pub fn time_since_power_on(&self) -> Option<u32> {
        single(longs(&self.ifd, TIME_SINCE_POWER_ON)?)
    }

    /// `SequenceNumber` (`0x002b`): the frame's number within a burst (0 outside one).
    #[must_use]
    pub fn sequence_number(&self) -> Option<u32> {
        single(longs(&self.ifd, SEQUENCE_NUMBER)?)
    }

    /// `Contrast` (`0x002c`): Panasonic's contrast code.
    #[must_use]
    pub fn contrast(&self) -> Option<u16> {
        short(&self.ifd, CONTRAST)
    }

    /// `NoiseReduction` (`0x002d`): Panasonic's noise-reduction code.
    #[must_use]
    pub fn noise_reduction(&self) -> Option<u16> {
        short(&self.ifd, NOISE_REDUCTION)
    }

    /// `Rotation` (`0x0030`): Panasonic's rotation code.
    #[must_use]
    pub fn rotation(&self) -> Option<u16> {
        short(&self.ifd, ROTATION)
    }

    /// `ColorTempKelvin` (`0x0044`), in kelvin.
    #[must_use]
    pub fn color_temp_kelvin(&self) -> Option<u16> {
        short(&self.ifd, COLOR_TEMP_KELVIN)
    }

    /// `ImageWidth` (`0x004b`).
    #[must_use]
    pub fn image_width(&self) -> Option<u32> {
        single(longs(&self.ifd, IMAGE_WIDTH)?)
    }

    /// `ImageHeight` (`0x004c`).
    #[must_use]
    pub fn image_height(&self) -> Option<u32> {
        single(longs(&self.ifd, IMAGE_HEIGHT)?)
    }

    /// `LensType` (`0x0051`), e.g. `"LUMIX G VARIO 12-60/F3.5-5.6"`.
    #[must_use]
    pub fn lens_type(&self) -> Option<&str> {
        text(&self.ifd, LENS_TYPE)
    }

    /// `LensSerialNumber` (`0x0052`).
    #[must_use]
    pub fn lens_serial_number(&self) -> Option<&str> {
        text(&self.ifd, LENS_SERIAL_NUMBER)
    }

    /// `PhotoStyle` (`0x0089`): Panasonic's photo-style code.
    #[must_use]
    pub fn photo_style(&self) -> Option<u16> {
        short(&self.ifd, PHOTO_STYLE)
    }

    /// `MakerNoteVersion` (`0x8000`): the whole `UNDEFINED` array (four ASCII digits, e.g.
    /// `0130`, in Panasonic's bodies).
    #[must_use]
    pub fn maker_note_version(&self) -> Option<&[u8]> {
        undefined(&self.ifd, MAKER_NOTE_VERSION)
    }
}

#[cfg(test)]
mod tests {
    use gamut_ifd::ByteOrder::{BigEndian as BE, LittleEndian as LE};
    use gamut_ifd::{ByteOrder, FieldType, Value};

    use super::super::{MakerNote, MakerNoteVendor};
    use super::*;

    /// One IFD entry to lay out: tag, field type, count, and the value's bytes in the note's order.
    struct Entry {
        tag: u16,
        ty: FieldType,
        count: u32,
        bytes: Vec<u8>,
    }

    fn entry(tag: u16, ty: FieldType, count: usize, bytes: Vec<u8>) -> Entry {
        Entry {
            tag,
            ty,
            count: count as u32,
            bytes,
        }
    }

    fn shorts(tag: u16, values: &[u16], order: ByteOrder) -> Entry {
        let bytes = values.iter().flat_map(|&v| order.pack_u16(v)).collect();
        entry(tag, FieldType::Short, values.len(), bytes)
    }

    fn sshorts(tag: u16, values: &[i16], order: ByteOrder) -> Entry {
        let bytes = values
            .iter()
            .flat_map(|&v| order.pack_u16(v as u16))
            .collect();
        entry(tag, FieldType::SShort, values.len(), bytes)
    }

    fn longs(tag: u16, values: &[u32], order: ByteOrder) -> Entry {
        let bytes = values.iter().flat_map(|&v| order.pack_u32(v)).collect();
        entry(tag, FieldType::Long, values.len(), bytes)
    }

    fn bytes(tag: u16, values: &[u8]) -> Entry {
        entry(tag, FieldType::Byte, values.len(), values.to_vec())
    }

    fn undefined(tag: u16, values: &[u8]) -> Entry {
        entry(tag, FieldType::Undefined, values.len(), values.to_vec())
    }

    fn ascii(tag: u16, text: &[u8]) -> Entry {
        entry(tag, FieldType::Ascii, text.len(), text.to_vec())
    }

    const PANASONIC: &[u8] = b"Panasonic\0\0\0";
    const LEICA10: &[u8] = b"LEICA CAMERA AG\0\0\0";

    /// A note: `header`, then an IFD that ends at its last entry (no next-IFD pointer), then each
    /// out-of-line value, addressed from the TIFF header as if the note stood at `note_at`.
    fn note(header: &[u8], entries: &[Entry], order: ByteOrder, note_at: u32) -> Vec<u8> {
        let count = entries.len() as u32;
        let mut data_at = header.len() as u32 + 2 + 12 * count;
        let mut ifd = header.to_vec();
        ifd.extend_from_slice(&order.pack_u16(count as u16));
        let mut data = Vec::new();
        for entry in entries {
            ifd.extend_from_slice(&order.pack_u16(entry.tag));
            ifd.extend_from_slice(&order.pack_u16(entry.ty.code()));
            ifd.extend_from_slice(&order.pack_u32(entry.count));
            if entry.bytes.len() <= 4 {
                let mut word = entry.bytes.clone();
                word.resize(4, 0);
                ifd.extend_from_slice(&word);
            } else {
                ifd.extend_from_slice(&order.pack_u32(note_at + data_at));
                data.extend_from_slice(&entry.bytes);
                data_at += entry.bytes.len() as u32;
            }
        }
        ifd.extend_from_slice(&data);
        ifd
    }

    fn maker(vendor: MakerNoteVendor, bytes: Vec<u8>) -> MakerNote {
        MakerNote { vendor, bytes }
    }

    fn panasonic(bytes: Vec<u8>) -> MakerNote {
        maker(MakerNoteVendor::Panasonic, bytes)
    }

    /// One entry per accessor, each holding a value no other accessor's tag holds, so reading the
    /// wrong tag is always visible.
    fn every_tag(order: ByteOrder) -> Vec<Entry> {
        vec![
            shorts(QUALITY, &[2], order),
            undefined(FIRMWARE_VERSION, &[0, 1, 0, 2]),
            shorts(WHITE_BALANCE, &[3], order),
            shorts(FOCUS_MODE, &[4], order),
            bytes(AF_MODE, &[16, 1]),
            shorts(IMAGE_STABILIZATION, &[5], order),
            shorts(MACRO, &[6], order),
            shorts(SHOOTING_MODE, &[7], order),
            sshorts(WHITE_BALANCE_BIAS, &[-3], order),
            sshorts(FLASH_BIAS, &[-6], order),
            undefined(INTERNAL_SERIAL_NUMBER, b"F541908190127\0\0\0"),
            shorts(COLOR_EFFECT, &[8], order),
            longs(TIME_SINCE_POWER_ON, &[123_456], order),
            longs(SEQUENCE_NUMBER, &[9], order),
            shorts(CONTRAST, &[10], order),
            shorts(NOISE_REDUCTION, &[11], order),
            shorts(ROTATION, &[12], order),
            shorts(COLOR_TEMP_KELVIN, &[5_200], order),
            longs(IMAGE_WIDTH, &[5_184], order),
            longs(IMAGE_HEIGHT, &[3_888], order),
            ascii(LENS_TYPE, b"LUMIX G VARIO 12-60/F3.5-5.6\0"),
            ascii(LENS_SERIAL_NUMBER, b"XA1234567\0"),
            shorts(PHOTO_STYLE, &[13], order),
            undefined(MAKER_NOTE_VERSION, b"0130"),
        ]
    }

    fn assert_every_accessor(view: &PanasonicMakerNote) {
        assert_eq!(view.quality(), Some(2));
        assert_eq!(view.firmware_version(), Some(&[0, 1, 0, 2][..]));
        assert_eq!(view.white_balance(), Some(3));
        assert_eq!(view.focus_mode(), Some(4));
        assert_eq!(view.af_mode(), Some(&[16, 1][..]));
        assert_eq!(view.image_stabilization(), Some(5));
        assert_eq!(view.macro_mode(), Some(6));
        assert_eq!(view.shooting_mode(), Some(7));
        assert_eq!(view.white_balance_bias(), Some(-3));
        assert_eq!(view.flash_bias(), Some(-6));
        assert_eq!(
            view.internal_serial_number(),
            Some(&b"F541908190127\0\0\0"[..])
        );
        assert_eq!(view.color_effect(), Some(8));
        assert_eq!(view.time_since_power_on(), Some(123_456));
        assert_eq!(view.sequence_number(), Some(9));
        assert_eq!(view.contrast(), Some(10));
        assert_eq!(view.noise_reduction(), Some(11));
        assert_eq!(view.rotation(), Some(12));
        assert_eq!(view.color_temp_kelvin(), Some(5_200));
        assert_eq!(view.image_width(), Some(5_184));
        assert_eq!(view.image_height(), Some(3_888));
        assert_eq!(view.lens_type(), Some("LUMIX G VARIO 12-60/F3.5-5.6"));
        assert_eq!(view.lens_serial_number(), Some("XA1234567"));
        assert_eq!(view.photo_style(), Some(13));
        assert_eq!(view.maker_note_version(), Some(&b"0130"[..]));
        assert_eq!(view.ifd().fields().len(), 24);
        assert!(view.unreadable_tags().is_empty());
    }

    #[test]
    fn every_accessor_reads_its_own_tag() {
        for order in [LE, BE] {
            let note = panasonic(note(PANASONIC, &every_tag(order), order, 200));
            let view = note.panasonic(order, 200).expect("reads").expect("a view");
            assert_eq!(view.dialect(), MakerNoteDialect::Panasonic);
            assert_every_accessor(&view);
        }
    }

    /// Leica's D-Lux 7 note is the same IFD behind its own 18-byte header.
    #[test]
    fn a_leica_10_note_reads_as_panasonic() {
        for order in [LE, BE] {
            let note = maker(
                MakerNoteVendor::Leica,
                note(LEICA10, &every_tag(order), order, 200),
            );
            let view = note.panasonic(order, 200).expect("reads").expect("a view");
            assert_eq!(view.dialect(), MakerNoteDialect::Leica10);
            assert_every_accessor(&view);
        }
    }

    /// The IFD ends at its last entry: a note with nothing after it reads, which a reader that
    /// expected a next-IFD pointer would refuse as truncated.
    #[test]
    fn the_ifd_has_no_next_ifd_pointer() {
        let order = LE;
        let bytes = note(PANASONIC, &[shorts(QUALITY, &[2], order)], order, 0);
        assert_eq!(bytes.len(), PANASONIC.len() + 14);
        let layout = panasonic(bytes.clone()).layout(order).expect("a layout");
        let view = panasonic(bytes.clone())
            .panasonic(order, 0)
            .expect("reads")
            .expect("a view");
        assert_eq!(view.quality(), Some(2));
        // One byte short of the entry is an error, not an empty view.
        assert!(PanasonicMakerNote::read(&bytes[..bytes.len() - 1], 0, layout).is_err());
    }

    /// Each typed accessor refuses the entry under another type, and the raw value stays
    /// reachable through `ifd()`.
    #[test]
    fn a_retyped_tag_reads_as_none() {
        let order = LE;
        let note = panasonic(note(
            PANASONIC,
            &[
                longs(QUALITY, &[2], order),
                bytes(FIRMWARE_VERSION, &[0, 1, 0, 2]),
                undefined(AF_MODE, &[16, 1]),
                shorts(WHITE_BALANCE_BIAS, &[1], order),
                shorts(TIME_SINCE_POWER_ON, &[1], order),
                undefined(LENS_TYPE, b"LUMIX\0"),
            ],
            order,
            0,
        ));
        let view = note.panasonic(order, 0).expect("reads").expect("a view");
        assert_eq!(view.quality(), None);
        assert_eq!(view.firmware_version(), None);
        assert_eq!(view.af_mode(), None);
        assert_eq!(view.white_balance_bias(), None);
        assert_eq!(view.time_since_power_on(), None);
        assert_eq!(view.lens_type(), None);
        assert_eq!(view.ifd().get(QUALITY), Some(&Value::Long(vec![2])));
    }

    /// A scalar accessor takes exactly one value; exiv2 would print them all.
    #[test]
    fn a_scalar_with_more_than_one_value_reads_as_none() {
        let order = BE;
        let note = panasonic(note(
            PANASONIC,
            &[
                shorts(QUALITY, &[2, 3], order),
                sshorts(FLASH_BIAS, &[1, 2], order),
                longs(IMAGE_WIDTH, &[1, 2], order),
            ],
            order,
            0,
        ));
        let view = note.panasonic(order, 0).expect("reads").expect("a view");
        assert_eq!(view.quality(), None);
        assert_eq!(view.flash_bias(), None);
        assert_eq!(view.image_width(), None);
    }

    #[test]
    fn an_absent_tag_reads_as_none() {
        let order = LE;
        let note = panasonic(note(PANASONIC, &[shorts(ROTATION, &[1], order)], order, 0));
        let view = note.panasonic(order, 0).expect("reads").expect("a view");
        assert_eq!(view.quality(), None);
        assert_eq!(view.firmware_version(), None);
        assert_eq!(view.af_mode(), None);
        assert_eq!(view.flash_bias(), None);
        assert_eq!(view.sequence_number(), None);
        assert_eq!(view.lens_serial_number(), None);
    }

    #[test]
    fn offsets_count_from_the_tiff_header() {
        let order = LE;
        let bytes = note(PANASONIC, &every_tag(order), order, 200);
        // Read as if the note stood at the stream's start, every out-of-line value points past it.
        let view = panasonic(bytes.clone())
            .panasonic(order, 0)
            .expect("reads")
            .expect("a view");
        assert_eq!(view.lens_type(), None);
        assert_eq!(
            view.unreadable_tags().first(),
            Some(&INTERNAL_SERIAL_NUMBER)
        );
        // An inline value has no offset and reads wherever the note stands.
        assert_eq!(view.quality(), Some(2));
        // The whole stream, with the note at 200, reads the same as the note alone.
        let mut stream = vec![0; 200];
        stream.extend_from_slice(&bytes);
        let layout = panasonic(bytes.clone()).layout(order).expect("a layout");
        let read = PanasonicMakerNote::read(&stream[..], 200, layout).expect("reads");
        assert_eq!(read, panasonic(bytes).panasonic(order, 200).expect("reads"));
    }

    #[test]
    fn only_a_panasonic_or_leica_10_layout_is_read() {
        let order = LE;
        let bytes = note(PANASONIC, &[shorts(QUALITY, &[1], order)], order, 0);
        let sony = maker(MakerNoteVendor::Sony, bytes.clone());
        assert_eq!(sony.panasonic(order, 0).expect("not an error"), None);
        let unknown = maker(MakerNoteVendor::Unknown, bytes);
        assert_eq!(unknown.panasonic(order, 0).expect("not an error"), None);
        let leica9 = maker(
            MakerNoteVendor::Leica,
            note(b"LEICA\0\x02\0", &[shorts(QUALITY, &[1], order)], order, 0),
        );
        assert_eq!(leica9.panasonic(order, 0).expect("not an error"), None);
    }
}

//! A read-only view of a Pentax `MakerNote`, Ricoh's and Pentax-built Samsung bodies' included
//! (issue #984).

use gamut_ifd::{Ifd, ReadAt, Value};

use super::{
    MakerNoteDialect, MakerNoteLayout, NO_COPY_CAP, bytes, octets, read_note_ifd, single, slong,
    text,
};
use crate::error::Result;

/// `Version`: four bytes.
const VERSION: u16 = 0x0000;
/// `Mode`: an integer code.
const MODE: u16 = 0x0001;
/// `ModelID`: an integer code.
const MODEL_ID: u16 = 0x0005;
/// `Date`: four bytes.
const DATE: u16 = 0x0006;
/// `Time`: three bytes.
const TIME: u16 = 0x0007;
/// `Quality`: an integer code.
const QUALITY: u16 = 0x0008;
/// `Size`: an integer code.
const SIZE: u16 = 0x0009;
/// `Focus`: an integer code.
const FOCUS: u16 = 0x000d;
/// `AFPoint`: an integer code, then on newer bodies the AF-area mode.
const AF_POINT: u16 = 0x000e;
/// `ExposureTime`: an integer, in 1/100 000 s.
const EXPOSURE_TIME: u16 = 0x0012;
/// `FNumber`: an integer, in tenths.
const F_NUMBER: u16 = 0x0013;
/// `ISO`: an integer code.
const ISO: u16 = 0x0014;
/// `ExposureCompensation`: an integer, biased by 50, signed on some bodies.
const EXPOSURE_COMPENSATION: u16 = 0x0016;
/// `MeteringMode`: an integer code.
const METERING_MODE: u16 = 0x0017;
/// `WhiteBalance`: an integer code.
const WHITE_BALANCE: u16 = 0x0019;
/// `WhiteBalanceMode`: an integer code.
const WHITE_BALANCE_MODE: u16 = 0x001a;
/// `FocalLength`: an integer, in 1/100 mm.
const FOCAL_LENGTH: u16 = 0x001d;
/// `Saturation`: an integer code.
const SATURATION: u16 = 0x001f;
/// `Contrast`: an integer code.
const CONTRAST: u16 = 0x0020;
/// `Sharpness`: an integer code.
const SHARPNESS: u16 = 0x0021;
/// `FrameNumber`: an integer.
const FRAME_NUMBER: u16 = 0x0029;
/// `ColorSpace`: an integer code.
const COLOR_SPACE: u16 = 0x0037;
/// `LensType`: a `BYTE` array.
const LENS_TYPE: u16 = 0x003f;
/// `Temperature`: an `SBYTE` (or a `BYTE` read as signed), in °C.
const TEMPERATURE: u16 = 0x0047;
/// `FlashExposureCompensation`: an `SLONG`.
const FLASH_EXPOSURE_COMPENSATION: u16 = 0x004d;
/// `ImageTone`: an integer code.
const IMAGE_TONE: u16 = 0x004f;
/// `ColorTemperature`: an integer.
const COLOR_TEMPERATURE: u16 = 0x0050;
/// `ShutterCount`: four bytes, enciphered by newer bodies.
const SHUTTER_COUNT: u16 = 0x005d;
/// `SerialNumber`: text.
const SERIAL_NUMBER: u16 = 0x0229;

/// The decoded IFD of a Pentax-format `MakerNote`: every entry, plus typed accessors for the tags
/// staked in `references/exif/pentax/README.md` (issue #984).
///
/// Pentax, Ricoh (Ricoh Imaging's Pentax-made bodies) and Pentax-built Samsung bodies write the
/// same note, chiefly in two dialects. [`MakerNoteDialect::Pentax`] is `AOC\0` and a byte-order
/// mark, then the IFD at byte 6, whose value offsets count from the outer TIFF header;
/// [`MakerNoteDialect::PentaxDng`] is `PENTAX \0` and a mark, then the IFD at byte 10, whose
/// offsets count from the note's own start. Two more headers carry the same note with
/// note-relative offsets, mostly in a DNG's `DNGPrivateData` (issue #1306,
/// `references/exif/pentax/README.md`): [`SamsungDng`](MakerNoteDialect::SamsungDng),
/// `SAMSUNG\0` and a mark with the IFD at byte 10, and [`RicohDng`](MakerNoteDialect::RicohDng),
/// `RICOH\0` and a mark with the IFD at byte 8. The view decodes that IFD through [`gamut_ifd`] at
/// the layout [`MakerNoteLayout::detect`] resolves, keeps every entry as a [`Value`]
/// ([`PentaxMakerNote::ifd`]), and adds typed accessors for those tags, after exiv2's
/// `PentaxMakerNote::tagInfo_[]` (`third_party/exiv2/src/pentaxmn_int.cpp`), which is also the
/// differential oracle.
///
/// exiv2's table type is only the type it writes; Pentax bodies store several of these tags in
/// another width, so each integer code accepts a single `BYTE`, `SHORT` or `LONG` and returns a
/// `u32` (`af_point` and `exposure_compensation` the first of one or two, the latter also from an
/// `SSHORT`), and each byte array accepts `BYTE` or `UNDEFINED`. Values are returned raw: nothing
/// is scaled (`f_number` is in tenths) and `shutter_count` stays enciphered as stored.
///
/// The view never writes. The block it was read from re-emits byte-identically, because nothing
/// here changes it; see [`MakerNote`](super::MakerNote) on how the writer keeps a `Pentax` note's
/// file-absolute offsets valid.
///
/// Built by [`MakerNote::pentax`](super::MakerNote::pentax) from the note's own bytes, or by
/// [`read`](Self::read) from the whole TIFF stream.
#[derive(Debug, Clone, PartialEq)]
pub struct PentaxMakerNote {
    dialect: MakerNoteDialect,
    ifd: Ifd,
    unreadable: Vec<u16>,
}

impl PentaxMakerNote {
    /// Decodes the Pentax-format note laid out as `layout` that starts at `note_at` in `stream` —
    /// the TIFF stream the note sits in (the bytes after any `Exif\0\0` marker), or any [`ReadAt`]
    /// in that stream's offset space.
    ///
    /// `Ok(None)` unless `layout` is [`MakerNoteDialect::Pentax`],
    /// [`PentaxDng`](MakerNoteDialect::PentaxDng), [`SamsungDng`](MakerNoteDialect::SamsungDng)
    /// or [`RicohDng`](MakerNoteDialect::RicohDng). An entry whose value cannot be read is left out
    /// of [`ifd`](Self::ifd) and named by [`unreadable_tags`](Self::unreadable_tags), as exiv2 skips
    /// it too.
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
            MakerNoteDialect::Pentax
                | MakerNoteDialect::PentaxDng
                | MakerNoteDialect::SamsungDng
                | MakerNoteDialect::RicohDng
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

    /// The dialect the note was read as: [`MakerNoteDialect::Pentax`],
    /// [`PentaxDng`](MakerNoteDialect::PentaxDng), [`SamsungDng`](MakerNoteDialect::SamsungDng)
    /// or [`RicohDng`](MakerNoteDialect::RicohDng).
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

    /// `Version` (`0x0000`): the whole byte array (four bytes, e.g. `3 0 0 0`).
    #[must_use]
    pub fn version(&self) -> Option<&[u8]> {
        octets(&self.ifd, VERSION)
    }

    /// `Mode` (`0x0001`): Pentax's shooting-mode code.
    #[must_use]
    pub fn mode(&self) -> Option<u32> {
        self.ifd.get_u32(MODE)
    }

    /// `ModelID` (`0x0005`): Pentax's model code, which exiv2 prints as a camera name.
    #[must_use]
    pub fn model_id(&self) -> Option<u32> {
        self.ifd.get_u32(MODEL_ID)
    }

    /// `Date` (`0x0006`): the whole byte array — a big-endian year, then month and day.
    #[must_use]
    pub fn date(&self) -> Option<&[u8]> {
        octets(&self.ifd, DATE)
    }

    /// `Time` (`0x0007`): the whole byte array — hour, minute and second.
    #[must_use]
    pub fn time(&self) -> Option<&[u8]> {
        octets(&self.ifd, TIME)
    }

    /// `Quality` (`0x0008`): Pentax's image-quality code.
    #[must_use]
    pub fn quality(&self) -> Option<u32> {
        self.ifd.get_u32(QUALITY)
    }

    /// `Size` (`0x0009`): Pentax's image-size code.
    #[must_use]
    pub fn size(&self) -> Option<u32> {
        self.ifd.get_u32(SIZE)
    }

    /// `Focus` (`0x000d`): Pentax's focus-mode code.
    #[must_use]
    pub fn focus(&self) -> Option<u32> {
        self.ifd.get_u32(FOCUS)
    }

    /// `AFPoint` (`0x000e`): Pentax's selected-AF-point code. Newer bodies store a second value
    /// after it (ExifTool's `AFPointSelected` "Value 1", the AF-area mode, which a Pentax K-50
    /// writes as `65535 0`); the code is the first value, the one exiv2 prints, and the second
    /// stays in [`ifd`](Self::ifd).
    #[must_use]
    pub fn af_point(&self) -> Option<u32> {
        one_or_two(&self.ifd.get_u32_vec(AF_POINT)?)
    }

    /// `ExposureTime` (`0x0012`), in 1/100 000 s.
    #[must_use]
    pub fn exposure_time(&self) -> Option<u32> {
        self.ifd.get_u32(EXPOSURE_TIME)
    }

    /// `FNumber` (`0x0013`), in tenths (`56` is f/5.6).
    #[must_use]
    pub fn f_number(&self) -> Option<u32> {
        self.ifd.get_u32(F_NUMBER)
    }

    /// `ISO` (`0x0014`): Pentax's ISO code.
    #[must_use]
    pub fn iso(&self) -> Option<u32> {
        self.ifd.get_u32(ISO)
    }

    /// `ExposureCompensation` (`0x0016`): biased by 50, in 1/10 EV (`50` is 0 EV). Some bodies
    /// store a second value after it (ExifTool: "some models write two values here"), and some,
    /// a Pentax K-50 among them, store it as an `SSHORT`; the compensation is the first value, the
    /// one exiv2 prints. A negative `SSHORT`, more than 5 EV below the bias, has no `u32` and
    /// reads as `None`; the raw value stays in [`ifd`](Self::ifd).
    #[must_use]
    pub fn exposure_compensation(&self) -> Option<u32> {
        match self.ifd.get(EXPOSURE_COMPENSATION)? {
            Value::SShort(values) => u32::try_from(one_or_two(values)?).ok(),
            other => one_or_two(&other.as_u32_vec()?),
        }
    }

    /// `MeteringMode` (`0x0017`): Pentax's metering-mode code.
    #[must_use]
    pub fn metering_mode(&self) -> Option<u32> {
        self.ifd.get_u32(METERING_MODE)
    }

    /// `WhiteBalance` (`0x0019`): Pentax's white-balance code.
    #[must_use]
    pub fn white_balance(&self) -> Option<u32> {
        self.ifd.get_u32(WHITE_BALANCE)
    }

    /// `WhiteBalanceMode` (`0x001a`): Pentax's white-balance-mode code.
    #[must_use]
    pub fn white_balance_mode(&self) -> Option<u32> {
        self.ifd.get_u32(WHITE_BALANCE_MODE)
    }

    /// `FocalLength` (`0x001d`), in 1/100 mm.
    #[must_use]
    pub fn focal_length(&self) -> Option<u32> {
        self.ifd.get_u32(FOCAL_LENGTH)
    }

    /// `Saturation` (`0x001f`): Pentax's saturation code.
    #[must_use]
    pub fn saturation(&self) -> Option<u32> {
        self.ifd.get_u32(SATURATION)
    }

    /// `Contrast` (`0x0020`): Pentax's contrast code.
    #[must_use]
    pub fn contrast(&self) -> Option<u32> {
        self.ifd.get_u32(CONTRAST)
    }

    /// `Sharpness` (`0x0021`): Pentax's sharpness code.
    #[must_use]
    pub fn sharpness(&self) -> Option<u32> {
        self.ifd.get_u32(SHARPNESS)
    }

    /// `FrameNumber` (`0x0029`).
    #[must_use]
    pub fn frame_number(&self) -> Option<u32> {
        self.ifd.get_u32(FRAME_NUMBER)
    }

    /// `ColorSpace` (`0x0037`): Pentax's colour-space code.
    #[must_use]
    pub fn color_space(&self) -> Option<u32> {
        self.ifd.get_u32(COLOR_SPACE)
    }

    /// `LensType` (`0x003f`): the whole `BYTE` array (a lens series and number, which exiv2 prints
    /// as a lens name).
    #[must_use]
    pub fn lens_type(&self) -> Option<&[u8]> {
        bytes(&self.ifd, LENS_TYPE)
    }

    /// `Temperature` (`0x0047`): the camera's temperature, in °C. Stored as one `SBYTE`, or as an
    /// unsigned `BYTE` that is read as signed, the type exiv2 relabels it to (its `exif_get` still
    /// reports the byte unsigned).
    #[must_use]
    pub fn temperature(&self) -> Option<i8> {
        match self.ifd.get(TEMPERATURE)? {
            Value::SByte(values) => single(values),
            Value::Byte(values) => single(values).map(|byte| i8::from_ne_bytes([byte])),
            _ => None,
        }
    }

    /// `FlashExposureCompensation` (`0x004d`): the stored `SLONG`.
    #[must_use]
    pub fn flash_exposure_compensation(&self) -> Option<i32> {
        slong(&self.ifd, FLASH_EXPOSURE_COMPENSATION)
    }

    /// `ImageTone` (`0x004f`): Pentax's image-tone (custom image) code.
    #[must_use]
    pub fn image_tone(&self) -> Option<u32> {
        self.ifd.get_u32(IMAGE_TONE)
    }

    /// `ColorTemperature` (`0x0050`).
    #[must_use]
    pub fn color_temperature(&self) -> Option<u32> {
        self.ifd.get_u32(COLOR_TEMPERATURE)
    }

    /// `ShutterCount` (`0x005d`): the whole byte array as stored. Newer bodies encipher it with
    /// `Date` and `Time`, which exiv2 undoes for display; the view does not.
    #[must_use]
    pub fn shutter_count(&self) -> Option<&[u8]> {
        octets(&self.ifd, SHUTTER_COUNT)
    }

    /// `SerialNumber` (`0x0229`).
    #[must_use]
    pub fn serial_number(&self) -> Option<&str> {
        text(&self.ifd, SERIAL_NUMBER)
    }
}

/// The first of one or two values, or `None` for any other count: the shape ExifTool's
/// `Pentax::Main` gives `AFPointSelected` (two values) and `ExposureCompensation` (one, or two on
/// newer bodies), whose first value exiv2's `printTag`/`printCompensation` print (`toInt64()`).
fn one_or_two<T: Copy>(values: &[T]) -> Option<T> {
    match values {
        [first] | [first, _] => Some(*first),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use gamut_ifd::ByteOrder::{BigEndian as BE, LittleEndian as LE};
    use gamut_ifd::{ByteOrder, FieldType};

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

    fn longs(tag: u16, values: &[u32], order: ByteOrder) -> Entry {
        let bytes = values.iter().flat_map(|&v| order.pack_u32(v)).collect();
        entry(tag, FieldType::Long, values.len(), bytes)
    }

    fn sshorts(tag: u16, values: &[i16], order: ByteOrder) -> Entry {
        let bytes = values
            .iter()
            .flat_map(|&v| order.pack_u16(v as u16))
            .collect();
        entry(tag, FieldType::SShort, values.len(), bytes)
    }

    fn slongs(tag: u16, values: &[i32], order: ByteOrder) -> Entry {
        let bytes = values
            .iter()
            .flat_map(|&v| order.pack_u32(v as u32))
            .collect();
        entry(tag, FieldType::SLong, values.len(), bytes)
    }

    fn bytes(tag: u16, values: &[u8]) -> Entry {
        entry(tag, FieldType::Byte, values.len(), values.to_vec())
    }

    fn sbytes(tag: u16, values: &[i8]) -> Entry {
        let bytes = values.iter().map(|&v| v as u8).collect();
        entry(tag, FieldType::SByte, values.len(), bytes)
    }

    fn undefined(tag: u16, values: &[u8]) -> Entry {
        entry(tag, FieldType::Undefined, values.len(), values.to_vec())
    }

    fn ascii(tag: u16, text: &[u8]) -> Entry {
        entry(tag, FieldType::Ascii, text.len(), text.to_vec())
    }

    /// The `AOC\0` header with its byte-order mark.
    fn aoc(order: ByteOrder) -> Vec<u8> {
        [b"AOC\0".as_slice(), mark(order)].concat()
    }

    /// The `PENTAX \0` header with its byte-order mark.
    fn pentax_dng(order: ByteOrder) -> Vec<u8> {
        [b"PENTAX \0".as_slice(), mark(order)].concat()
    }

    /// The `SAMSUNG\0` header with its byte-order mark (issue #1306).
    fn samsung_dng(order: ByteOrder) -> Vec<u8> {
        [b"SAMSUNG\0".as_slice(), mark(order)].concat()
    }

    /// The `RICOH\0` header with its byte-order mark (issue #1306).
    fn ricoh_dng(order: ByteOrder) -> Vec<u8> {
        [b"RICOH\0".as_slice(), mark(order)].concat()
    }

    fn mark(order: ByteOrder) -> &'static [u8] {
        match order {
            LE => b"II",
            BE => b"MM",
        }
    }

    /// A note: `header`, then an IFD with a zero next-IFD pointer, then each out-of-line value,
    /// addressed from `base` (the TIFF header's position relative to the note, so `note_at` for
    /// file-absolute offsets and `0` for note-relative ones).
    fn note(header: &[u8], entries: &[Entry], order: ByteOrder, base: u32) -> Vec<u8> {
        let count = entries.len() as u32;
        let mut data_at = header.len() as u32 + 2 + 12 * count + 4;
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
                ifd.extend_from_slice(&order.pack_u32(base + data_at));
                data.extend_from_slice(&entry.bytes);
                data_at += entry.bytes.len() as u32;
            }
        }
        ifd.extend_from_slice(&[0; 4]);
        ifd.extend_from_slice(&data);
        ifd
    }

    fn maker(vendor: MakerNoteVendor, bytes: Vec<u8>) -> MakerNote {
        MakerNote { vendor, bytes }
    }

    fn pentax(bytes: Vec<u8>) -> MakerNote {
        maker(MakerNoteVendor::Pentax, bytes)
    }

    /// One entry per accessor, each holding a value no other accessor's tag holds, so reading the
    /// wrong tag is always visible. The integer codes alternate `SHORT` and `LONG`, and the byte
    /// arrays `BYTE` and `UNDEFINED`, so every accepted type is read somewhere.
    fn every_tag(order: ByteOrder) -> Vec<Entry> {
        vec![
            bytes(VERSION, &[3, 0, 0, 0]),
            shorts(MODE, &[13], order),
            longs(MODEL_ID, &[0x12_cd2], order),
            undefined(DATE, &[0x07, 0xe8, 5, 17]),
            bytes(TIME, &[13, 45, 9]),
            shorts(QUALITY, &[2], order),
            longs(SIZE, &[3], order),
            shorts(FOCUS, &[16], order),
            longs(AF_POINT, &[65_534], order),
            longs(EXPOSURE_TIME, &[400], order),
            shorts(F_NUMBER, &[56], order),
            shorts(ISO, &[17], order),
            shorts(EXPOSURE_COMPENSATION, &[47], order),
            shorts(METERING_MODE, &[4], order),
            shorts(WHITE_BALANCE, &[5], order),
            shorts(WHITE_BALANCE_MODE, &[6], order),
            longs(FOCAL_LENGTH, &[3_500], order),
            shorts(SATURATION, &[7], order),
            shorts(CONTRAST, &[8], order),
            shorts(SHARPNESS, &[9], order),
            longs(FRAME_NUMBER, &[1_234], order),
            shorts(COLOR_SPACE, &[10], order),
            bytes(LENS_TYPE, &[8, 18]),
            sbytes(TEMPERATURE, &[-12]),
            slongs(FLASH_EXPOSURE_COMPENSATION, &[-6], order),
            shorts(IMAGE_TONE, &[11], order),
            shorts(COLOR_TEMPERATURE, &[5_500], order),
            undefined(SHUTTER_COUNT, &[0x5a, 0xa5, 0x0f, 0xf0]),
            ascii(SERIAL_NUMBER, b"4567890\0"),
        ]
    }

    fn assert_every_accessor(view: &PentaxMakerNote) {
        assert_eq!(view.version(), Some(&[3, 0, 0, 0][..]));
        assert_eq!(view.mode(), Some(13));
        assert_eq!(view.model_id(), Some(0x12_cd2));
        assert_eq!(view.date(), Some(&[0x07, 0xe8, 5, 17][..]));
        assert_eq!(view.time(), Some(&[13, 45, 9][..]));
        assert_eq!(view.quality(), Some(2));
        assert_eq!(view.size(), Some(3));
        assert_eq!(view.focus(), Some(16));
        assert_eq!(view.af_point(), Some(65_534));
        assert_eq!(view.exposure_time(), Some(400));
        assert_eq!(view.f_number(), Some(56));
        assert_eq!(view.iso(), Some(17));
        assert_eq!(view.exposure_compensation(), Some(47));
        assert_eq!(view.metering_mode(), Some(4));
        assert_eq!(view.white_balance(), Some(5));
        assert_eq!(view.white_balance_mode(), Some(6));
        assert_eq!(view.focal_length(), Some(3_500));
        assert_eq!(view.saturation(), Some(7));
        assert_eq!(view.contrast(), Some(8));
        assert_eq!(view.sharpness(), Some(9));
        assert_eq!(view.frame_number(), Some(1_234));
        assert_eq!(view.color_space(), Some(10));
        assert_eq!(view.lens_type(), Some(&[8, 18][..]));
        assert_eq!(view.temperature(), Some(-12));
        assert_eq!(view.flash_exposure_compensation(), Some(-6));
        assert_eq!(view.image_tone(), Some(11));
        assert_eq!(view.color_temperature(), Some(5_500));
        assert_eq!(view.shutter_count(), Some(&[0x5a, 0xa5, 0x0f, 0xf0][..]));
        assert_eq!(view.serial_number(), Some("4567890"));
        assert_eq!(view.ifd().fields().len(), 29);
        assert!(view.unreadable_tags().is_empty());
    }

    #[test]
    fn every_accessor_reads_its_own_tag_in_an_aoc_note() {
        for order in [LE, BE] {
            let note = pentax(note(&aoc(order), &every_tag(order), order, 200));
            let view = note.pentax(order, 200).expect("reads").expect("a view");
            assert_eq!(view.dialect(), MakerNoteDialect::Pentax);
            assert_every_accessor(&view);
        }
    }

    #[test]
    fn every_accessor_reads_its_own_tag_in_a_pentax_dng_note() {
        for order in [LE, BE] {
            let note = pentax(note(&pentax_dng(order), &every_tag(order), order, 0));
            let view = note.pentax(order, 200).expect("reads").expect("a view");
            assert_eq!(view.dialect(), MakerNoteDialect::PentaxDng);
            assert_every_accessor(&view);
        }
    }

    /// The two in-camera DNG headers carry the same note, with offsets from its own start, so it
    /// reads completely wherever it stands.
    #[test]
    fn every_accessor_reads_its_own_tag_in_a_samsung_or_ricoh_dng_note() {
        for dialect in [MakerNoteDialect::SamsungDng, MakerNoteDialect::RicohDng] {
            for order in [LE, BE] {
                let header = match dialect {
                    MakerNoteDialect::SamsungDng => samsung_dng(order),
                    _ => ricoh_dng(order),
                };
                let note = pentax(note(&header, &every_tag(order), order, 0));
                for at in [0, 4_000] {
                    let view = note.pentax(order, at).expect("reads").expect("a view");
                    assert_eq!(view.dialect(), dialect);
                    assert_every_accessor(&view);
                }
            }
        }
    }

    /// The note's own mark decides its byte order, whatever the outer stream's is.
    #[test]
    fn the_mark_decides_the_byte_order() {
        let headers = [
            (aoc(BE), 200),
            (pentax_dng(BE), 0),
            (samsung_dng(BE), 0),
            (ricoh_dng(BE), 0),
        ];
        for (header, base) in headers {
            let note = pentax(note(&header, &every_tag(BE), BE, base));
            let view = note.pentax(LE, 200).expect("reads").expect("a view");
            assert_every_accessor(&view);
        }
    }

    /// Ricoh and Pentax-built Samsung bodies write the same note.
    #[test]
    fn ricoh_and_samsung_notes_read_as_pentax() {
        let order = LE;
        for vendor in [MakerNoteVendor::Ricoh, MakerNoteVendor::Samsung] {
            let note = maker(vendor, note(&aoc(order), &every_tag(order), order, 200));
            let view = note.pentax(order, 200).expect("reads").expect("a view");
            assert_every_accessor(&view);
        }
    }

    /// A `PENTAX \0` note's offsets count from its own start, so it reads completely wherever it
    /// stands; an `AOC\0` note's count from the TIFF header, so read as if it stood at the
    /// stream's start every out-of-line value points past it.
    #[test]
    fn offsets_count_from_the_dialects_base() {
        let order = LE;
        let dng = pentax(note(&pentax_dng(order), &every_tag(order), order, 0));
        for at in [0, 200, 4_000] {
            let view = dng.pentax(order, at).expect("reads").expect("a view");
            assert_every_accessor(&view);
        }
        let bytes = note(&aoc(order), &every_tag(order), order, 200);
        let view = pentax(bytes.clone())
            .pentax(order, 0)
            .expect("reads")
            .expect("a view");
        assert_eq!(view.serial_number(), None);
        assert_eq!(view.unreadable_tags(), [SERIAL_NUMBER]);
        // An inline value has no offset and reads wherever the note stands.
        assert_eq!(view.quality(), Some(2));
        // The whole stream, with the note at 200, reads the same as the note alone.
        let mut stream = vec![0; 200];
        stream.extend_from_slice(&bytes);
        let layout = pentax(bytes.clone()).layout(order).expect("a layout");
        let read = PentaxMakerNote::read(&stream[..], 200, layout).expect("reads");
        assert_eq!(read, pentax(bytes).pentax(order, 200).expect("reads"));
    }

    /// The IFD ends in a next-IFD pointer: a note cut inside it is an error, not an empty view.
    #[test]
    fn a_note_without_its_next_ifd_pointer_is_an_error() {
        let order = LE;
        let bytes = note(&aoc(order), &[shorts(QUALITY, &[2], order)], order, 0);
        assert_eq!(bytes.len(), 6 + 2 + 12 + 4);
        let layout = pentax(bytes.clone()).layout(order).expect("a layout");
        assert!(PentaxMakerNote::read(&bytes[..], 0, layout).is_ok());
        assert!(PentaxMakerNote::read(&bytes[..bytes.len() - 1], 0, layout).is_err());
    }

    /// The integer codes take any single unsigned integer, a `BYTE` included.
    #[test]
    fn an_integer_code_reads_from_a_byte() {
        let order = BE;
        let note = pentax(note(&aoc(order), &[bytes(QUALITY, &[4])], order, 0));
        let view = note.pentax(order, 0).expect("reads").expect("a view");
        assert_eq!(view.quality(), Some(4));
    }

    /// The byte arrays take `UNDEFINED` and `BYTE` alike.
    #[test]
    fn a_byte_array_reads_as_byte_or_undefined() {
        let order = LE;
        let note = pentax(note(
            &aoc(order),
            &[
                undefined(VERSION, &[4, 0, 0, 0]),
                bytes(DATE, &[0x07, 0xe9, 1, 2]),
            ],
            order,
            0,
        ));
        let view = note.pentax(order, 0).expect("reads").expect("a view");
        assert_eq!(view.version(), Some(&[4, 0, 0, 0][..]));
        assert_eq!(view.date(), Some(&[0x07, 0xe9, 1, 2][..]));
    }

    /// A `Temperature` stored as an unsigned `BYTE` reads as signed, the type exiv2 relabels it to.
    #[test]
    fn an_unsigned_temperature_reads_as_signed() {
        let order = LE;
        for (stored, read) in [(0xf6, -10), (0x7f, 127), (0x80, -128), (0x00, 0)] {
            let note = pentax(note(
                &aoc(order),
                &[bytes(TEMPERATURE, &[stored])],
                order,
                0,
            ));
            let view = note.pentax(order, 0).expect("reads").expect("a view");
            assert_eq!(view.temperature(), Some(read), "{stored:#04x}");
        }
    }

    /// Each typed accessor refuses the entry under a type it does not accept, and the raw value
    /// stays reachable through `ifd()`.
    #[test]
    fn a_retyped_tag_reads_as_none() {
        let order = LE;
        let note = pentax(note(
            &aoc(order),
            &[
                shorts(VERSION, &[3, 0], order),
                slongs(QUALITY, &[2], order),
                undefined(FOCUS, &[16]),
                undefined(LENS_TYPE, &[8, 18]),
                shorts(TEMPERATURE, &[12], order),
                longs(FLASH_EXPOSURE_COMPENSATION, &[6], order),
                undefined(SERIAL_NUMBER, b"4567890\0"),
            ],
            order,
            0,
        ));
        let view = note.pentax(order, 0).expect("reads").expect("a view");
        assert_eq!(view.version(), None);
        assert_eq!(view.quality(), None);
        assert_eq!(view.focus(), None);
        assert_eq!(view.lens_type(), None);
        assert_eq!(view.temperature(), None);
        assert_eq!(view.flash_exposure_compensation(), None);
        assert_eq!(view.serial_number(), None);
        assert_eq!(view.ifd().get(QUALITY), Some(&Value::SLong(vec![2])));
    }

    /// A scalar accessor takes exactly one value; exiv2 would print them all.
    #[test]
    fn a_scalar_with_more_than_one_value_reads_as_none() {
        let order = BE;
        let signed = pentax(note(
            &aoc(order),
            &[
                shorts(QUALITY, &[2, 3], order),
                sbytes(TEMPERATURE, &[1, 2]),
                bytes(ISO, &[1, 2]),
                slongs(FLASH_EXPOSURE_COMPENSATION, &[1, 2], order),
            ],
            order,
            0,
        ));
        let view = signed.pentax(order, 0).expect("reads").expect("a view");
        assert_eq!(view.quality(), None);
        assert_eq!(view.temperature(), None);
        assert_eq!(view.iso(), None);
        assert_eq!(view.flash_exposure_compensation(), None);
        let unsigned = pentax(note(&aoc(order), &[bytes(TEMPERATURE, &[1, 2])], order, 0));
        let view = unsigned.pentax(order, 0).expect("reads").expect("a view");
        assert_eq!(view.temperature(), None);
    }

    /// The view of a note in `order` holding the single entry `stored`.
    fn one_entry(stored: Entry, order: ByteOrder) -> PentaxMakerNote {
        let note = pentax(note(&aoc(order), &[stored], order, 0));
        note.pentax(order, 0).expect("reads").expect("a view")
    }

    /// `AFPoint` is the first of one or two unsigned values (issue #1333: a Pentax K-50 stores
    /// `SHORT[2]` = `65535 0`); three values, or a signed type, read as `None`.
    #[test]
    fn af_point_reads_the_first_of_one_or_two_values() {
        let order = LE;
        let cases = [
            (shorts(AF_POINT, &[65_533], order), Some(65_533)),
            (shorts(AF_POINT, &[65_535, 0], order), Some(65_535)),
            (longs(AF_POINT, &[2, 1], order), Some(2)),
            (bytes(AF_POINT, &[3, 1]), Some(3)),
            (shorts(AF_POINT, &[1, 2, 3], order), None),
            (sshorts(AF_POINT, &[1], order), None),
        ];
        for (stored, read) in cases {
            assert_eq!(one_entry(stored, order).af_point(), read);
        }
    }

    /// `ExposureCompensation` is the first of one or two values, unsigned or `SSHORT` (issue
    /// #1333: a Pentax K-50 stores `SSHORT` = `57`); a negative `SSHORT` has no `u32`, and three
    /// values read as `None`.
    #[test]
    fn exposure_compensation_reads_the_first_of_one_or_two_values_signed_or_not() {
        let order = BE;
        let cases = [
            (shorts(EXPOSURE_COMPENSATION, &[47], order), Some(47)),
            (shorts(EXPOSURE_COMPENSATION, &[47, 0], order), Some(47)),
            (longs(EXPOSURE_COMPENSATION, &[53], order), Some(53)),
            (sshorts(EXPOSURE_COMPENSATION, &[57], order), Some(57)),
            (sshorts(EXPOSURE_COMPENSATION, &[57, 0], order), Some(57)),
            (sshorts(EXPOSURE_COMPENSATION, &[0], order), Some(0)),
            (sshorts(EXPOSURE_COMPENSATION, &[-1], order), None),
            (sshorts(EXPOSURE_COMPENSATION, &[-1, 57], order), None),
            (sshorts(EXPOSURE_COMPENSATION, &[57, 0, 0], order), None),
            (shorts(EXPOSURE_COMPENSATION, &[47, 0, 0], order), None),
            (slongs(EXPOSURE_COMPENSATION, &[57], order), None),
        ];
        for (stored, read) in cases {
            let view = one_entry(stored, order);
            assert_eq!(view.exposure_compensation(), read);
            assert!(view.ifd().get(EXPOSURE_COMPENSATION).is_some());
        }
    }

    #[test]
    fn an_absent_tag_reads_as_none() {
        let order = LE;
        let note = pentax(note(&aoc(order), &[shorts(ISO, &[1], order)], order, 0));
        let view = note.pentax(order, 0).expect("reads").expect("a view");
        assert_eq!(view.version(), None);
        assert_eq!(view.quality(), None);
        assert_eq!(view.lens_type(), None);
        assert_eq!(view.temperature(), None);
        assert_eq!(view.flash_exposure_compensation(), None);
        assert_eq!(view.serial_number(), None);
    }

    #[test]
    fn only_a_pentax_or_pentax_dng_layout_is_read() {
        let order = LE;
        let bytes = note(&aoc(order), &[shorts(QUALITY, &[1], order)], order, 0);
        let sony = maker(MakerNoteVendor::Sony, bytes.clone());
        assert_eq!(sony.pentax(order, 0).expect("not an error"), None);
        let unknown = maker(MakerNoteVendor::Unknown, bytes);
        assert_eq!(unknown.pentax(order, 0).expect("not an error"), None);
        // A genuine Samsung note is a bare IFD: it has a layout, but not a Pentax one.
        let samsung = maker(
            MakerNoteVendor::Samsung,
            note(b"", &[shorts(QUALITY, &[1], order)], order, 0),
        );
        assert!(samsung.layout(order).is_some());
        assert_eq!(samsung.pentax(order, 0).expect("not an error"), None);
    }
}

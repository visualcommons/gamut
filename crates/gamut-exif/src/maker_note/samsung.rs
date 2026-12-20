//! A read-only view of a Samsung `MakerNote` (issue #985).

use gamut_ifd::{Ifd, ReadAt, Value};

use super::{
    MakerNoteDialect, MakerNoteLayout, NO_COPY_CAP, decode_lenient, longs, open_note_ifd, rational,
    read_subdirectory_at, short, shorts, single, slongs, srational, text, undefined,
};
use crate::error::Result;
use crate::value::{Rational, SRational};

/// `Version`: an `UNDEFINED` array.
const VERSION: u16 = 0x0001;
/// `PictureWizard`: five `SHORT`s.
const PICTURE_WIZARD: u16 = 0x0021;
/// `LocalLocationName`: text.
const LOCAL_LOCATION_NAME: u16 = 0x0030;
/// `LocationName`: text.
const LOCATION_NAME: u16 = 0x0031;
/// `Preview`: a `LONG` pointing at the preview IFD.
const PREVIEW: u16 = 0x0035;
/// `CameraTemperature`: an `SRATIONAL`, in °C.
const CAMERA_TEMPERATURE: u16 = 0x0043;
/// `FirmwareName`: text.
const FIRMWARE_NAME: u16 = 0xa001;
/// `LensType`: a `SHORT`.
const LENS_TYPE: u16 = 0xa003;
/// `LensFirmware`: text.
const LENS_FIRMWARE: u16 = 0xa004;
/// `SensorAreas`: a `LONG` array.
const SENSOR_AREAS: u16 = 0xa010;
/// `ColorSpace`: a `SHORT`.
const COLOR_SPACE: u16 = 0xa011;
/// `SmartRange`: a `SHORT`.
const SMART_RANGE: u16 = 0xa012;
/// `ExposureBiasValue`: an `SRATIONAL`.
const EXPOSURE_BIAS_VALUE: u16 = 0xa013;
/// `ISO`: a `LONG`.
const ISO: u16 = 0xa014;
/// `ExposureTime`: a `RATIONAL`.
const EXPOSURE_TIME: u16 = 0xa018;
/// `FNumber`: a `RATIONAL`.
const F_NUMBER: u16 = 0xa019;
/// `FocalLengthIn35mmFormat`: a `LONG`, in 1/10 mm.
const FOCAL_LENGTH_IN_35MM_FORMAT: u16 = 0xa01a;
/// `EncryptionKey`: a `LONG`.
const ENCRYPTION_KEY: u16 = 0xa020;
/// `WB_RGGBLevelsUncorrected`: a `LONG` array.
const WB_RGGB_LEVELS_UNCORRECTED: u16 = 0xa021;
/// `WB_RGGBLevelsAuto`: a `LONG` array.
const WB_RGGB_LEVELS_AUTO: u16 = 0xa022;
/// `WB_RGGBLevelsIlluminator1`: a `LONG` array.
const WB_RGGB_LEVELS_ILLUMINATOR1: u16 = 0xa023;
/// `WB_RGGBLevelsIlluminator2`: a `LONG` array.
const WB_RGGB_LEVELS_ILLUMINATOR2: u16 = 0xa024;
/// `WB_RGGBLevelsBlack`: an `SLONG` array.
const WB_RGGB_LEVELS_BLACK: u16 = 0xa028;
/// `ColorMatrix`: an `SLONG` array.
const COLOR_MATRIX: u16 = 0xa030;
/// `ColorMatrixSRGB`: an `SLONG` array.
const COLOR_MATRIX_SRGB: u16 = 0xa031;
/// `ColorMatrixAdobeRGB`: an `SLONG` array.
const COLOR_MATRIX_ADOBE_RGB: u16 = 0xa032;
/// `ToneCurve1`: a `LONG` array.
const TONE_CURVE1: u16 = 0xa040;
/// `ToneCurve2`: a `LONG` array.
const TONE_CURVE2: u16 = 0xa041;
/// `ToneCurve3`: a `LONG` array.
const TONE_CURVE3: u16 = 0xa042;
/// `ToneCurve4`: a `LONG` array.
const TONE_CURVE4: u16 = 0xa043;

/// The five fields of a Samsung note's `PictureWizard` (`0x0021`) array, as exiv2 splits it
/// (`Exif.SamsungPictureWizard.*`), each the raw `SHORT` stored.
///
/// exiv2's `exif_print` shows `saturation`, `sharpness` and `contrast` minus 4 (so 4 is "0") and a
/// `color` of 65535 as "Neutral"; these fields are the stored numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SamsungPictureWizard {
    /// `Mode`: the picture-wizard preset (0 Standard, 1 Vivid, … 9–11 Custom1–3).
    pub mode: u16,
    /// `Color`: the hue in degrees, or 65535 for no colour change.
    pub color: u16,
    /// `Saturation`, stored offset by 4.
    pub saturation: u16,
    /// `Sharpness`, stored offset by 4.
    pub sharpness: u16,
    /// `Contrast`, stored offset by 4.
    pub contrast: u16,
}

/// The decoded IFD of a genuine Samsung body's `MakerNote`: every entry, the preview IFD it
/// points at, and typed accessors for the tags staked in `references/exif/samsung/README.md`
/// (issue #985).
///
/// A Samsung note is a bare IFD at the note's first byte, in the outer stream's byte order, whose
/// value offsets count from the note's own start ([`MakerNoteDialect::Samsung`]). A Samsung note
/// under a Pentax-format header is a [`MakerNoteDialect::Pentax`],
/// [`PentaxDng`](MakerNoteDialect::PentaxDng) or [`SamsungDng`](MakerNoteDialect::SamsungDng)
/// (`SAMSUNG\0`) note, which this view does not read. It decodes the
/// IFD through [`gamut_ifd`] at the layout [`MakerNoteLayout::detect`] resolves, keeps every entry
/// as a [`Value`] ([`SamsungMakerNote::ifd`]), follows the `Preview` (`0x0035`) pointer to its IFD
/// ([`SamsungMakerNote::preview`]), and adds typed accessors for the tags of exiv2's
/// `Samsung2MakerNote::tagInfo_[]` (`third_party/exiv2/src/samsungmn_int.cpp`), which is also the
/// differential oracle.
///
/// Values are returned raw: `lens_type` is the number exiv2 prints as a lens name,
/// `focal_length_in_35mm_format` is in tenths of a millimetre, and the arrays come back whole.
///
/// The view never writes. The block it was read from re-emits byte-identically, because nothing
/// here changes it; its note-relative offsets stay valid wherever the writer places it.
///
/// Built by [`MakerNote::samsung`](super::MakerNote::samsung) from the note's own bytes, or by
/// [`read`](Self::read) from the whole TIFF stream.
#[derive(Debug, Clone, PartialEq)]
pub struct SamsungMakerNote {
    ifd: Ifd,
    preview: Option<Ifd>,
    unreadable: Vec<u16>,
}

impl SamsungMakerNote {
    /// Decodes the Samsung note laid out as `layout` that starts at `note_at` in `stream` — the
    /// TIFF stream the note sits in (the bytes after any `Exif\0\0` marker), or any [`ReadAt`] in
    /// that stream's offset space.
    ///
    /// `Ok(None)` unless `layout` is [`MakerNoteDialect::Samsung`]. An entry whose value cannot be
    /// read is left out of [`ifd`](Self::ifd) and named by
    /// [`unreadable_tags`](Self::unreadable_tags), as exiv2 skips it too; so is a `Preview`
    /// pointer that is not one `LONG` or `IFD` value, or names no IFD the source holds.
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD — entry count, entries and
    /// next-IFD pointer — does not fit in `stream`, or `stream` fails;
    /// [`ExifError::BadOffset`](crate::ExifError::BadOffset) when `note_at` overflows.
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
        if layout.dialect != MakerNoteDialect::Samsung {
            return Ok(None);
        }
        let (mut reader, raw) = open_note_ifd(stream, note_at, layout, copy_limit)?;
        let (ifd, mut unreadable) = decode_lenient(&mut reader, &raw)?;
        let mut preview = None;
        if let Some(value) = ifd.get(PREVIEW) {
            let found = match value {
                Value::Long(offsets) | Value::Ifd(offsets) => match single(offsets) {
                    Some(at) => read_subdirectory_at(&mut reader, u64::from(at))?,
                    None => None,
                },
                _ => None,
            };
            match found {
                Some((sub, inner)) => {
                    preview = Some(sub);
                    unreadable.extend(inner);
                }
                None => unreadable.push(PREVIEW),
            }
        }
        Ok(Some(Self {
            ifd,
            preview,
            unreadable,
        }))
    }

    /// Every entry of the note's IFD that could be read, by tag. The `Preview` entry is here as
    /// the raw pointer it holds; its decoded IFD is [`preview`](Self::preview).
    #[must_use]
    pub fn ifd(&self) -> &Ifd {
        &self.ifd
    }

    /// The preview IFD the `Preview` (`0x0035`) entry points at, every readable entry by tag —
    /// `0x0201`/`0x0202`, the preview JPEG's note-relative offset and its length, uninterpreted.
    ///
    /// `None` when the note has no `Preview` entry, or one that could not be followed (then named
    /// by [`unreadable_tags`](Self::unreadable_tags)).
    #[must_use]
    pub fn preview(&self) -> Option<&Ifd> {
        self.preview.as_ref()
    }

    /// The tags whose values could not be read (an offset past the source, or a malformed value):
    /// the note's own entries first, in on-disk order; then either the preview IFD's unreadable
    /// entries or, when the `Preview` pointer could not be followed, `0x0035` itself. Empty for a
    /// well-formed note.
    #[must_use]
    pub fn unreadable_tags(&self) -> &[u16] {
        &self.unreadable
    }

    /// `Version` (`0x0001`): the whole `UNDEFINED` array (four ASCII digits, e.g. `0100`).
    #[must_use]
    pub fn version(&self) -> Option<&[u8]> {
        undefined(&self.ifd, VERSION)
    }

    /// `PictureWizard` (`0x0021`): the five picture-wizard settings, when the entry is a `SHORT`
    /// array of exactly five values.
    #[must_use]
    pub fn picture_wizard(&self) -> Option<SamsungPictureWizard> {
        let &[mode, color, saturation, sharpness, contrast] = shorts(&self.ifd, PICTURE_WIZARD)?
        else {
            return None;
        };
        Some(SamsungPictureWizard {
            mode,
            color,
            saturation,
            sharpness,
            contrast,
        })
    }

    /// `LocalLocationName` (`0x0030`): the place name, in the local language.
    #[must_use]
    pub fn local_location_name(&self) -> Option<&str> {
        text(&self.ifd, LOCAL_LOCATION_NAME)
    }

    /// `LocationName` (`0x0031`): the place name.
    #[must_use]
    pub fn location_name(&self) -> Option<&str> {
        text(&self.ifd, LOCATION_NAME)
    }

    /// `CameraTemperature` (`0x0043`), in °C.
    #[must_use]
    pub fn camera_temperature(&self) -> Option<SRational> {
        srational(&self.ifd, CAMERA_TEMPERATURE)
    }

    /// `FirmwareName` (`0xa001`), e.g. `"GH1144F"`.
    #[must_use]
    pub fn firmware_name(&self) -> Option<&str> {
        text(&self.ifd, FIRMWARE_NAME)
    }

    /// `LensType` (`0xa003`): Samsung's lens code (0 is the built-in lens).
    #[must_use]
    pub fn lens_type(&self) -> Option<u16> {
        short(&self.ifd, LENS_TYPE)
    }

    /// `LensFirmware` (`0xa004`).
    #[must_use]
    pub fn lens_firmware(&self) -> Option<&str> {
        text(&self.ifd, LENS_FIRMWARE)
    }

    /// `SensorAreas` (`0xa010`): the whole `LONG` array.
    #[must_use]
    pub fn sensor_areas(&self) -> Option<&[u32]> {
        longs(&self.ifd, SENSOR_AREAS)
    }

    /// `ColorSpace` (`0xa011`): 0 sRGB, 1 Adobe RGB.
    #[must_use]
    pub fn color_space(&self) -> Option<u16> {
        short(&self.ifd, COLOR_SPACE)
    }

    /// `SmartRange` (`0xa012`): 0 off, 1 on.
    #[must_use]
    pub fn smart_range(&self) -> Option<u16> {
        short(&self.ifd, SMART_RANGE)
    }

    /// `ExposureBiasValue` (`0xa013`), in EV.
    #[must_use]
    pub fn exposure_bias_value(&self) -> Option<SRational> {
        srational(&self.ifd, EXPOSURE_BIAS_VALUE)
    }

    /// `ISO` (`0xa014`).
    #[must_use]
    pub fn iso(&self) -> Option<u32> {
        single(longs(&self.ifd, ISO)?)
    }

    /// `ExposureTime` (`0xa018`), in seconds.
    #[must_use]
    pub fn exposure_time(&self) -> Option<Rational> {
        rational(&self.ifd, EXPOSURE_TIME)
    }

    /// `FNumber` (`0xa019`).
    #[must_use]
    pub fn f_number(&self) -> Option<Rational> {
        rational(&self.ifd, F_NUMBER)
    }

    /// `FocalLengthIn35mmFormat` (`0xa01a`), in tenths of a millimetre (0 is unknown).
    #[must_use]
    pub fn focal_length_in_35mm_format(&self) -> Option<u32> {
        single(longs(&self.ifd, FOCAL_LENGTH_IN_35MM_FORMAT)?)
    }

    /// `EncryptionKey` (`0xa020`): the key Samsung's SRW raw data is enciphered with.
    #[must_use]
    pub fn encryption_key(&self) -> Option<u32> {
        single(longs(&self.ifd, ENCRYPTION_KEY)?)
    }

    /// `WB_RGGBLevelsUncorrected` (`0xa021`): the whole `LONG` array (R, G, G, B), not corrected
    /// for [`wb_rggb_levels_black`](Self::wb_rggb_levels_black).
    #[must_use]
    pub fn wb_rggb_levels_uncorrected(&self) -> Option<&[u32]> {
        longs(&self.ifd, WB_RGGB_LEVELS_UNCORRECTED)
    }

    /// `WB_RGGBLevelsAuto` (`0xa022`): the whole `LONG` array.
    #[must_use]
    pub fn wb_rggb_levels_auto(&self) -> Option<&[u32]> {
        longs(&self.ifd, WB_RGGB_LEVELS_AUTO)
    }

    /// `WB_RGGBLevelsIlluminator1` (`0xa023`): the whole `LONG` array.
    #[must_use]
    pub fn wb_rggb_levels_illuminator1(&self) -> Option<&[u32]> {
        longs(&self.ifd, WB_RGGB_LEVELS_ILLUMINATOR1)
    }

    /// `WB_RGGBLevelsIlluminator2` (`0xa024`): the whole `LONG` array.
    #[must_use]
    pub fn wb_rggb_levels_illuminator2(&self) -> Option<&[u32]> {
        longs(&self.ifd, WB_RGGB_LEVELS_ILLUMINATOR2)
    }

    /// `WB_RGGBLevelsBlack` (`0xa028`): the whole `SLONG` array.
    #[must_use]
    pub fn wb_rggb_levels_black(&self) -> Option<&[i32]> {
        slongs(&self.ifd, WB_RGGB_LEVELS_BLACK)
    }

    /// `ColorMatrix` (`0xa030`): the whole `SLONG` array (nine values in Samsung's bodies).
    #[must_use]
    pub fn color_matrix(&self) -> Option<&[i32]> {
        slongs(&self.ifd, COLOR_MATRIX)
    }

    /// `ColorMatrixSRGB` (`0xa031`): the whole `SLONG` array.
    #[must_use]
    pub fn color_matrix_srgb(&self) -> Option<&[i32]> {
        slongs(&self.ifd, COLOR_MATRIX_SRGB)
    }

    /// `ColorMatrixAdobeRGB` (`0xa032`): the whole `SLONG` array.
    #[must_use]
    pub fn color_matrix_adobe_rgb(&self) -> Option<&[i32]> {
        slongs(&self.ifd, COLOR_MATRIX_ADOBE_RGB)
    }

    /// `ToneCurve1` (`0xa040`): the whole `LONG` array.
    #[must_use]
    pub fn tone_curve1(&self) -> Option<&[u32]> {
        longs(&self.ifd, TONE_CURVE1)
    }

    /// `ToneCurve2` (`0xa041`): the whole `LONG` array.
    #[must_use]
    pub fn tone_curve2(&self) -> Option<&[u32]> {
        longs(&self.ifd, TONE_CURVE2)
    }

    /// `ToneCurve3` (`0xa042`): the whole `LONG` array.
    #[must_use]
    pub fn tone_curve3(&self) -> Option<&[u32]> {
        longs(&self.ifd, TONE_CURVE3)
    }

    /// `ToneCurve4` (`0xa043`): the whole `LONG` array.
    #[must_use]
    pub fn tone_curve4(&self) -> Option<&[u32]> {
        longs(&self.ifd, TONE_CURVE4)
    }
}

#[cfg(test)]
mod tests {
    use gamut_ifd::ByteOrder::{self, BigEndian as BE, LittleEndian as LE};
    use gamut_ifd::FieldType;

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

    fn slongs(tag: u16, values: &[i32], order: ByteOrder) -> Entry {
        let bytes = values
            .iter()
            .flat_map(|&v| order.pack_u32(v as u32))
            .collect();
        entry(tag, FieldType::SLong, values.len(), bytes)
    }

    fn rational(tag: u16, num: u32, den: u32, order: ByteOrder) -> Entry {
        let bytes = [order.pack_u32(num), order.pack_u32(den)].concat();
        entry(tag, FieldType::Rational, 1, bytes)
    }

    fn srational(tag: u16, num: i32, den: i32, order: ByteOrder) -> Entry {
        let bytes = [order.pack_u32(num as u32), order.pack_u32(den as u32)].concat();
        entry(tag, FieldType::SRational, 1, bytes)
    }

    fn undefined(tag: u16, values: &[u8]) -> Entry {
        entry(tag, FieldType::Undefined, values.len(), values.to_vec())
    }

    fn ascii(tag: u16, text: &[u8]) -> Entry {
        entry(tag, FieldType::Ascii, text.len(), text.to_vec())
    }

    /// An IFD at `at` in note space: entry count, entries, a zero next-IFD pointer, then each
    /// out-of-line value, addressed from the note's start.
    fn ifd_at(entries: &[Entry], order: ByteOrder, at: u32) -> Vec<u8> {
        let count = entries.len() as u32;
        let mut data_at = at + 2 + 12 * count + 4;
        let mut ifd = order.pack_u16(count as u16).to_vec();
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
                ifd.extend_from_slice(&order.pack_u32(data_at));
                data.extend_from_slice(&entry.bytes);
                data_at += entry.bytes.len() as u32;
            }
        }
        ifd.extend_from_slice(&[0; 4]);
        ifd.extend_from_slice(&data);
        ifd
    }

    /// A note: the IFD at byte 0, with every out-of-line value after it.
    fn note(entries: &[Entry], order: ByteOrder) -> Vec<u8> {
        ifd_at(entries, order, 0)
    }

    fn samsung(bytes: Vec<u8>) -> MakerNote {
        MakerNote {
            vendor: MakerNoteVendor::Samsung,
            bytes,
        }
    }

    /// One entry per accessor, each holding a value no other accessor's tag holds, so reading the
    /// wrong tag is always visible.
    fn every_tag(order: ByteOrder) -> Vec<Entry> {
        vec![
            undefined(VERSION, b"0100"),
            shorts(PICTURE_WIZARD, &[1, 65_535, 5, 3, 6], order),
            ascii(LOCAL_LOCATION_NAME, b"Seoul\0"),
            ascii(LOCATION_NAME, b"Korea\0\0\0"),
            srational(CAMERA_TEMPERATURE, -15, 10, order),
            ascii(FIRMWARE_NAME, b"GH1144F\0"),
            shorts(LENS_TYPE, &[2], order),
            ascii(LENS_FIRMWARE, b"01.10\0"),
            longs(SENSOR_AREAS, &[0, 0, 5_536, 3_656], order),
            shorts(COLOR_SPACE, &[1], order),
            shorts(SMART_RANGE, &[7], order),
            srational(EXPOSURE_BIAS_VALUE, -2, 3, order),
            longs(ISO, &[400], order),
            rational(EXPOSURE_TIME, 1, 250, order),
            rational(F_NUMBER, 56, 10, order),
            longs(FOCAL_LENGTH_IN_35MM_FORMAT, &[825], order),
            longs(ENCRYPTION_KEY, &[0x1234_5678], order),
            longs(WB_RGGB_LEVELS_UNCORRECTED, &[11, 12, 13, 14], order),
            longs(WB_RGGB_LEVELS_AUTO, &[21, 22, 23, 24], order),
            longs(WB_RGGB_LEVELS_ILLUMINATOR1, &[31, 32, 33, 34], order),
            longs(WB_RGGB_LEVELS_ILLUMINATOR2, &[41, 42, 43, 44], order),
            slongs(WB_RGGB_LEVELS_BLACK, &[-1, 2, -3, 4], order),
            slongs(COLOR_MATRIX, &[1, -2, 3, -4, 5, -6, 7, -8, 9], order),
            slongs(COLOR_MATRIX_SRGB, &[-11, 12], order),
            slongs(COLOR_MATRIX_ADOBE_RGB, &[-21, 22], order),
            longs(TONE_CURVE1, &[101, 102], order),
            longs(TONE_CURVE2, &[201, 202], order),
            longs(TONE_CURVE3, &[301, 302], order),
            longs(TONE_CURVE4, &[401, 402], order),
        ]
    }

    #[test]
    fn every_accessor_reads_its_own_tag() {
        for order in [LE, BE] {
            let note = samsung(note(&every_tag(order), order));
            let view = note.samsung(order, 200).expect("reads").expect("a view");
            assert_eq!(view.version(), Some(&b"0100"[..]));
            assert_eq!(
                view.picture_wizard(),
                Some(SamsungPictureWizard {
                    mode: 1,
                    color: 65_535,
                    saturation: 5,
                    sharpness: 3,
                    contrast: 6,
                })
            );
            assert_eq!(view.local_location_name(), Some("Seoul"));
            assert_eq!(view.location_name(), Some("Korea"));
            assert_eq!(
                view.camera_temperature(),
                Some(SRational { num: -15, den: 10 })
            );
            assert_eq!(view.firmware_name(), Some("GH1144F"));
            assert_eq!(view.lens_type(), Some(2));
            assert_eq!(view.lens_firmware(), Some("01.10"));
            assert_eq!(view.sensor_areas(), Some(&[0, 0, 5_536, 3_656][..]));
            assert_eq!(view.color_space(), Some(1));
            assert_eq!(view.smart_range(), Some(7));
            assert_eq!(
                view.exposure_bias_value(),
                Some(SRational { num: -2, den: 3 })
            );
            assert_eq!(view.iso(), Some(400));
            assert_eq!(view.exposure_time(), Some(Rational { num: 1, den: 250 }));
            assert_eq!(view.f_number(), Some(Rational { num: 56, den: 10 }));
            assert_eq!(view.focal_length_in_35mm_format(), Some(825));
            assert_eq!(view.encryption_key(), Some(0x1234_5678));
            assert_eq!(
                view.wb_rggb_levels_uncorrected(),
                Some(&[11, 12, 13, 14][..])
            );
            assert_eq!(view.wb_rggb_levels_auto(), Some(&[21, 22, 23, 24][..]));
            assert_eq!(
                view.wb_rggb_levels_illuminator1(),
                Some(&[31, 32, 33, 34][..])
            );
            assert_eq!(
                view.wb_rggb_levels_illuminator2(),
                Some(&[41, 42, 43, 44][..])
            );
            assert_eq!(view.wb_rggb_levels_black(), Some(&[-1, 2, -3, 4][..]));
            assert_eq!(
                view.color_matrix(),
                Some(&[1, -2, 3, -4, 5, -6, 7, -8, 9][..])
            );
            assert_eq!(view.color_matrix_srgb(), Some(&[-11, 12][..]));
            assert_eq!(view.color_matrix_adobe_rgb(), Some(&[-21, 22][..]));
            assert_eq!(view.tone_curve1(), Some(&[101, 102][..]));
            assert_eq!(view.tone_curve2(), Some(&[201, 202][..]));
            assert_eq!(view.tone_curve3(), Some(&[301, 302][..]));
            assert_eq!(view.tone_curve4(), Some(&[401, 402][..]));
            assert_eq!(view.ifd().fields().len(), 29);
            assert_eq!(view.preview(), None);
            assert!(view.unreadable_tags().is_empty());
        }
    }

    /// Each typed accessor refuses the entry under another type, and the raw value stays
    /// reachable through `ifd()`.
    #[test]
    fn a_retyped_tag_reads_as_none() {
        let order = LE;
        let note = samsung(note(
            &[
                ascii(VERSION, b"010\0"),
                longs(PICTURE_WIZARD, &[1, 2, 3, 4, 5], order),
                undefined(LOCATION_NAME, b"Korea\0"),
                rational(CAMERA_TEMPERATURE, 15, 10, order),
                longs(LENS_TYPE, &[2], order),
                shorts(SENSOR_AREAS, &[1, 2], order),
                srational(EXPOSURE_TIME, 1, 250, order),
                shorts(ISO, &[400], order),
                longs(WB_RGGB_LEVELS_BLACK, &[1, 2], order),
                slongs(TONE_CURVE1, &[1, 2], order),
            ],
            order,
        ));
        let view = note.samsung(order, 0).expect("reads").expect("a view");
        assert_eq!(view.version(), None);
        assert_eq!(view.picture_wizard(), None);
        assert_eq!(view.location_name(), None);
        assert_eq!(view.camera_temperature(), None);
        assert_eq!(view.lens_type(), None);
        assert_eq!(view.sensor_areas(), None);
        assert_eq!(view.exposure_time(), None);
        assert_eq!(view.iso(), None);
        assert_eq!(view.wb_rggb_levels_black(), None);
        assert_eq!(view.tone_curve1(), None);
        assert_eq!(view.ifd().get(ISO), Some(&Value::Short(vec![400])));
    }

    /// A scalar accessor takes exactly one value; exiv2 would print them all.
    #[test]
    fn a_scalar_with_more_than_one_value_reads_as_none() {
        let order = BE;
        let note = samsung(note(
            &[
                shorts(COLOR_SPACE, &[0, 1], order),
                longs(ISO, &[100, 200], order),
                longs(FOCAL_LENGTH_IN_35MM_FORMAT, &[1, 2], order),
                longs(ENCRYPTION_KEY, &[1, 2], order),
            ],
            order,
        ));
        let view = note.samsung(order, 0).expect("reads").expect("a view");
        assert_eq!(view.color_space(), None);
        assert_eq!(view.iso(), None);
        assert_eq!(view.focal_length_in_35mm_format(), None);
        assert_eq!(view.encryption_key(), None);
    }

    /// `PictureWizard` is exactly five `SHORT`s: one more or one fewer is not exiv2's array.
    #[test]
    fn a_picture_wizard_of_another_length_reads_as_none() {
        let order = LE;
        for values in [&[1, 2, 3, 4][..], &[1, 2, 3, 4, 5, 6][..]] {
            let note = samsung(note(&[shorts(PICTURE_WIZARD, values, order)], order));
            let view = note.samsung(order, 0).expect("reads").expect("a view");
            assert_eq!(view.picture_wizard(), None);
            assert_eq!(
                view.ifd().get(PICTURE_WIZARD),
                Some(&Value::Short(values.to_vec()))
            );
        }
    }

    #[test]
    fn an_absent_tag_reads_as_none() {
        let order = LE;
        let note = samsung(note(&[shorts(COLOR_SPACE, &[1], order)], order));
        let view = note.samsung(order, 0).expect("reads").expect("a view");
        assert_eq!(view.version(), None);
        assert_eq!(view.picture_wizard(), None);
        assert_eq!(view.firmware_name(), None);
        assert_eq!(view.camera_temperature(), None);
        assert_eq!(view.f_number(), None);
        assert_eq!(view.color_matrix(), None);
        assert_eq!(view.preview(), None);
        assert!(view.unreadable_tags().is_empty());
    }

    /// The note's IFD, a `Preview` pointer, and the preview IFD after the note's own data.
    fn with_preview(order: ByteOrder, pointer: Entry) -> Vec<u8> {
        let main = [shorts(LENS_TYPE, &[3], order), pointer];
        let mut bytes = note(&main, order);
        let at = bytes.len() as u32;
        let preview = [
            longs(0x0201, &[1_000], order),
            longs(0x0202, &[2_000], order),
            ascii(0x0300, b"outside\0"),
        ];
        bytes.extend(ifd_at(&preview, order, at));
        bytes
    }

    /// Where the main IFD ends, so a test can point `Preview` at the IFD `with_preview` appends.
    fn preview_at(order: ByteOrder) -> u32 {
        note(
            &[shorts(LENS_TYPE, &[3], order), longs(PREVIEW, &[0], order)],
            order,
        )
        .len() as u32
    }

    #[test]
    fn the_preview_pointer_is_followed_from_the_note_start() {
        for order in [LE, BE] {
            let at = preview_at(order);
            let bytes = with_preview(order, longs(PREVIEW, &[at], order));
            let view = samsung(bytes)
                .samsung(order, 300)
                .expect("reads")
                .expect("a view");
            let preview = view.preview().expect("a preview IFD");
            assert_eq!(preview.get(0x0201), Some(&Value::Long(vec![1_000])));
            assert_eq!(preview.get(0x0202), Some(&Value::Long(vec![2_000])));
            assert_eq!(preview.get(0x0300), Some(&Value::Ascii("outside".into())));
            assert_eq!(view.ifd().get(PREVIEW), Some(&Value::Long(vec![at])));
            assert_eq!(view.lens_type(), Some(3));
            assert!(view.unreadable_tags().is_empty());
        }
    }

    /// A preview IFD's unreadable entry is named by its own tag, after the note's own.
    #[test]
    fn an_unreadable_preview_entry_is_named_by_its_tag() {
        let order = LE;
        let at = preview_at(order);
        let mut bytes = with_preview(order, longs(PREVIEW, &[at], order));
        // Point the preview IFD's third entry (an out-of-line ASCII) past the note.
        let value_at = at as usize + 2 + 2 * 12 + 8;
        bytes[value_at..value_at + 4].copy_from_slice(&order.pack_u32(0xFFFF));
        let view = samsung(bytes)
            .samsung(order, 0)
            .expect("reads")
            .expect("a view");
        let preview = view.preview().expect("a preview IFD");
        assert_eq!(preview.get(0x0300), None);
        assert_eq!(preview.get(0x0201), Some(&Value::Long(vec![1_000])));
        assert_eq!(view.unreadable_tags(), &[0x0300]);
    }

    #[test]
    fn a_preview_pointer_that_cannot_be_followed_is_unreadable() {
        let order = BE;
        let at = preview_at(order);
        for pointer in [
            longs(PREVIEW, &[0xFFFF], order),
            longs(PREVIEW, &[at, at], order),
            shorts(PREVIEW, &[at as u16], order),
        ] {
            let bytes = with_preview(order, pointer);
            let view = samsung(bytes)
                .samsung(order, 0)
                .expect("reads")
                .expect("a view");
            assert_eq!(view.preview(), None);
            assert_eq!(view.unreadable_tags(), &[PREVIEW]);
            assert_eq!(view.lens_type(), Some(3));
        }
    }

    /// An `IFD`-typed pointer is followed like a `LONG` one, as exiv2's sub-IFD reader does.
    #[test]
    fn an_ifd_typed_preview_pointer_is_followed() {
        let order = LE;
        let at = preview_at(order);
        let pointer = entry(PREVIEW, FieldType::Ifd, 1, order.pack_u32(at).to_vec());
        let view = samsung(with_preview(order, pointer))
            .samsung(order, 0)
            .expect("reads")
            .expect("a view");
        assert!(view.preview().is_some());
        assert!(view.unreadable_tags().is_empty());
    }

    #[test]
    fn offsets_count_from_the_note_start() {
        let order = LE;
        let bytes = note(&every_tag(order), order);
        // The whole stream, with the note at 200, reads the same as the note alone.
        let mut stream = vec![0; 200];
        stream.extend_from_slice(&bytes);
        let layout = samsung(bytes.clone()).layout(order).expect("a layout");
        assert_eq!(layout.dialect, MakerNoteDialect::Samsung);
        let read = SamsungMakerNote::read(&stream[..], 200, layout)
            .expect("reads")
            .expect("a view");
        assert_eq!(read.firmware_name(), Some("GH1144F"));
        assert_eq!(
            Some(read.clone()),
            samsung(bytes.clone()).samsung(order, 200).expect("reads")
        );
        // So does the note standing at the stream's start: nothing depends on where it is.
        let alone = SamsungMakerNote::read(&bytes[..], 0, layout).expect("reads");
        assert_eq!(alone, Some(read));
    }

    /// The note's IFD carries a next-IFD pointer: one byte short of it is an error.
    #[test]
    fn the_ifd_ends_in_a_next_ifd_pointer() {
        let order = LE;
        let bytes = note(&[shorts(LENS_TYPE, &[2], order)], order);
        assert_eq!(bytes.len(), 18);
        let layout = samsung(bytes.clone()).layout(order).expect("a layout");
        assert!(SamsungMakerNote::read(&bytes[..], 0, layout).is_ok());
        assert!(SamsungMakerNote::read(&bytes[..17], 0, layout).is_err());
    }

    #[test]
    fn only_a_samsung_layout_is_read() {
        let order = LE;
        let bytes = note(&[shorts(LENS_TYPE, &[1], order)], order);
        let canon = MakerNote {
            vendor: MakerNoteVendor::Canon,
            bytes: bytes.clone(),
        };
        assert_eq!(canon.samsung(order, 0).expect("not an error"), None);
        let unknown = MakerNote {
            vendor: MakerNoteVendor::Unknown,
            bytes,
        };
        assert_eq!(unknown.samsung(order, 0).expect("not an error"), None);
        // A Samsung-branded Pentax body's note is Pentax's.
        let mut pentax = b"AOC\0II".to_vec();
        pentax.extend(note(&[shorts(LENS_TYPE, &[1], order)], order));
        assert_eq!(
            samsung(pentax).samsung(order, 0).expect("not an error"),
            None
        );
    }
}

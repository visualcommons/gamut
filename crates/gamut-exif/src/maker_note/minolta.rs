//! A read-only view of a Minolta / Konica Minolta `MakerNote` (issue #988).

use gamut_ifd::{Ifd, ReadAt};

use super::{
    MakerNoteDialect, MakerNoteLayout, NO_COPY_CAP, long, octets, read_note_ifd, srational,
};
use crate::error::Result;
use crate::value::SRational;

/// `Version`: octets.
const VERSION: u16 = 0x0000;
/// `CameraSettingsStdOld`: octets, which exiv2 splits into big-endian `LONG` elements.
const CAMERA_SETTINGS_STD_OLD: u16 = 0x0001;
/// `CameraSettingsStdNew`: octets, which exiv2 splits into big-endian `LONG` elements.
const CAMERA_SETTINGS_STD_NEW: u16 = 0x0003;
/// `CameraSettings7D`: octets, which exiv2 splits into big-endian `SHORT` elements.
const CAMERA_SETTINGS_7D: u16 = 0x0004;
/// `ImageStabilizationData`: octets.
const IMAGE_STABILIZATION_DATA: u16 = 0x0018;
/// `WBInfoA100`: octets.
const WB_INFO_A100: u16 = 0x0020;
/// `CompressedImageSize`: `LONG`.
const COMPRESSED_IMAGE_SIZE: u16 = 0x0040;
/// `Thumbnail`: octets.
const THUMBNAIL: u16 = 0x0081;
/// `ThumbnailOffset`: `LONG`.
const THUMBNAIL_OFFSET: u16 = 0x0088;
/// `ThumbnailLength`: `LONG`.
const THUMBNAIL_LENGTH: u16 = 0x0089;
/// `SceneMode`: `LONG`.
const SCENE_MODE: u16 = 0x0100;
/// `ColorMode`: `LONG`.
const COLOR_MODE: u16 = 0x0101;
/// `Quality`: `LONG`.
const QUALITY: u16 = 0x0102;
/// `FlashExposureComp`: `SRATIONAL`.
const FLASH_EXPOSURE_COMP: u16 = 0x0104;
/// `Teleconverter`: `LONG`.
const TELECONVERTER: u16 = 0x0105;
/// `ImageStabilization`: `LONG`.
const IMAGE_STABILIZATION: u16 = 0x0107;
/// `RawAndJpgRecording`: `LONG`.
const RAW_AND_JPG_RECORDING: u16 = 0x0109;
/// `ZoneMatching`: `LONG`.
const ZONE_MATCHING: u16 = 0x010a;
/// `ColorTemperature`: `LONG`.
const COLOR_TEMPERATURE: u16 = 0x010b;
/// `LensID`: `LONG`.
const LENS_ID: u16 = 0x010c;
/// `ColorCompensationFilter`: `LONG`.
const COLOR_COMPENSATION_FILTER: u16 = 0x0111;
/// `WhiteBalanceFineTune`: `LONG`.
const WHITE_BALANCE_FINE_TUNE: u16 = 0x0112;
/// `ImageStabilizationA100`: `LONG`.
const IMAGE_STABILIZATION_A100: u16 = 0x0113;
/// `CameraSettings5D`: octets, which exiv2 splits into big-endian `SHORT` elements.
const CAMERA_SETTINGS_5D: u16 = 0x0114;
/// `WhiteBalance`: `LONG`.
const WHITE_BALANCE: u16 = 0x0115;
/// `PrintIM`: octets.
const PRINT_IM: u16 = 0x0e00;
/// `CameraSettingsZ1`: octets.
const CAMERA_SETTINGS_Z1: u16 = 0x0f00;

/// The decoded IFD of a Minolta or Konica Minolta `MakerNote`: every entry, plus typed accessors
/// for the tags staked in `references/exif/minolta/README.md` (issue #988).
///
/// The note is a bare IFD at byte 0 in the outer stream's byte order, its value offsets counted
/// from the outer TIFF header ([`Minolta`](MakerNoteDialect::Minolta)). The view decodes it
/// through [`gamut_ifd`] at that layout and keeps every entry as a [`Value`](gamut_ifd::Value)
/// ([`MinoltaMakerNote::ifd`]). Typed accessors follow exiv2's `Minolta` table
/// (`third_party/exiv2/src/minoltamn_int.cpp`), which is also the differential oracle.
///
/// Values are returned raw: exiv2's printed names for the codes are not applied, and the four
/// camera-settings arrays exiv2 splits into elements come back as their octets.
///
/// The view never writes. The block it was read from re-emits byte-identically, because nothing
/// here changes it; see [`MakerNote`](super::MakerNote) on how the writer keeps the note's
/// file-absolute offsets valid.
///
/// Built by [`MakerNote::minolta`](super::MakerNote::minolta) from the note's own bytes, or by
/// [`read`](Self::read) from the whole TIFF stream.
#[derive(Debug, Clone, PartialEq)]
pub struct MinoltaMakerNote {
    ifd: Ifd,
    unreadable: Vec<u16>,
}

impl MinoltaMakerNote {
    /// Decodes the Minolta note laid out as `layout` that starts at `note_at` in `stream` — the
    /// TIFF stream the note sits in (the bytes after any `Exif\0\0` marker), or any [`ReadAt`] in
    /// that stream's offset space.
    ///
    /// `Ok(None)` unless `layout` is [`MakerNoteDialect::Minolta`]. An entry whose value cannot be
    /// read is left out of [`ifd`](Self::ifd) and named by
    /// [`unreadable_tags`](Self::unreadable_tags), as exiv2 skips it too.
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
        if layout.dialect != MakerNoteDialect::Minolta {
            return Ok(None);
        }
        let (ifd, unreadable) = read_note_ifd(stream, note_at, layout, copy_limit)?;
        Ok(Some(Self { ifd, unreadable }))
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

    /// `Version` (`0x0000`): the note's version string, whole and uninterpreted (exiv2 describes
    /// it as `MLT0`, not NUL-terminated).
    #[must_use]
    pub fn version(&self) -> Option<&[u8]> {
        octets(&self.ifd, VERSION)
    }

    /// `CameraSettingsStdOld` (`0x0001`): the older bodies' camera settings, whole. exiv2 reads
    /// it as big-endian `LONG` elements (`Exif.MinoltaCsOld.*`); the view does not split it.
    #[must_use]
    pub fn camera_settings_std_old(&self) -> Option<&[u8]> {
        octets(&self.ifd, CAMERA_SETTINGS_STD_OLD)
    }

    /// `CameraSettingsStdNew` (`0x0003`): the newer bodies' camera settings, whole. exiv2 reads
    /// it as big-endian `LONG` elements (`Exif.MinoltaCsNew.*`); the view does not split it.
    #[must_use]
    pub fn camera_settings_std_new(&self) -> Option<&[u8]> {
        octets(&self.ifd, CAMERA_SETTINGS_STD_NEW)
    }

    /// `CameraSettings7D` (`0x0004`): the Dynax 7D's camera settings, whole. exiv2 reads it as
    /// big-endian `SHORT` elements (`Exif.MinoltaCs7D.*`); the view does not split it.
    #[must_use]
    pub fn camera_settings_7d(&self) -> Option<&[u8]> {
        octets(&self.ifd, CAMERA_SETTINGS_7D)
    }

    /// `ImageStabilizationData` (`0x0018`): the image-stabilisation record, whole and
    /// uninterpreted.
    #[must_use]
    pub fn image_stabilization_data(&self) -> Option<&[u8]> {
        octets(&self.ifd, IMAGE_STABILIZATION_DATA)
    }

    /// `WBInfoA100` (`0x0020`): the Sony DSLR-A100's white-balance record, whole and
    /// uninterpreted.
    #[must_use]
    pub fn wb_info_a100(&self) -> Option<&[u8]> {
        octets(&self.ifd, WB_INFO_A100)
    }

    /// `CompressedImageSize` (`0x0040`): the compressed image's size in bytes.
    #[must_use]
    pub fn compressed_image_size(&self) -> Option<u32> {
        long(&self.ifd, COMPRESSED_IMAGE_SIZE)
    }

    /// `Thumbnail` (`0x0081`): the embedded thumbnail JPEG, whole and uninterpreted.
    #[must_use]
    pub fn thumbnail(&self) -> Option<&[u8]> {
        octets(&self.ifd, THUMBNAIL)
    }

    /// `ThumbnailOffset` (`0x0088`): the thumbnail JPEG's offset, from the TIFF header (not
    /// followed).
    #[must_use]
    pub fn thumbnail_offset(&self) -> Option<u32> {
        long(&self.ifd, THUMBNAIL_OFFSET)
    }

    /// `ThumbnailLength` (`0x0089`): the thumbnail JPEG's length in bytes.
    #[must_use]
    pub fn thumbnail_length(&self) -> Option<u32> {
        long(&self.ifd, THUMBNAIL_LENGTH)
    }

    /// `SceneMode` (`0x0100`): the scene mode's code.
    #[must_use]
    pub fn scene_mode(&self) -> Option<u32> {
        long(&self.ifd, SCENE_MODE)
    }

    /// `ColorMode` (`0x0101`): the colour mode's code.
    #[must_use]
    pub fn color_mode(&self) -> Option<u32> {
        long(&self.ifd, COLOR_MODE)
    }

    /// `Quality` (`0x0102`): the image quality's code.
    #[must_use]
    pub fn quality(&self) -> Option<u32> {
        long(&self.ifd, QUALITY)
    }

    /// `FlashExposureComp` (`0x0104`): the flash exposure compensation, in EV.
    #[must_use]
    pub fn flash_exposure_comp(&self) -> Option<SRational> {
        srational(&self.ifd, FLASH_EXPOSURE_COMP)
    }

    /// `Teleconverter` (`0x0105`): the teleconverter model's code.
    #[must_use]
    pub fn teleconverter(&self) -> Option<u32> {
        long(&self.ifd, TELECONVERTER)
    }

    /// `ImageStabilization` (`0x0107`): the image stabilisation's code.
    #[must_use]
    pub fn image_stabilization(&self) -> Option<u32> {
        long(&self.ifd, IMAGE_STABILIZATION)
    }

    /// `RawAndJpgRecording` (`0x0109`): whether RAW and JPEG were recorded together, as a code.
    #[must_use]
    pub fn raw_and_jpg_recording(&self) -> Option<u32> {
        long(&self.ifd, RAW_AND_JPG_RECORDING)
    }

    /// `ZoneMatching` (`0x010a`): the zone matching's code.
    #[must_use]
    pub fn zone_matching(&self) -> Option<u32> {
        long(&self.ifd, ZONE_MATCHING)
    }

    /// `ColorTemperature` (`0x010b`): the colour temperature setting, as stored.
    #[must_use]
    pub fn color_temperature(&self) -> Option<u32> {
        long(&self.ifd, COLOR_TEMPERATURE)
    }

    /// `LensID` (`0x010c`): the lens identifier.
    #[must_use]
    pub fn lens_id(&self) -> Option<u32> {
        long(&self.ifd, LENS_ID)
    }

    /// `ColorCompensationFilter` (`0x0111`): the colour compensation filter (negative is green,
    /// positive magenta), as stored: a negative value reads as its two's-complement `u32`, since
    /// exiv2 types the tag unsigned.
    #[must_use]
    pub fn color_compensation_filter(&self) -> Option<u32> {
        long(&self.ifd, COLOR_COMPENSATION_FILTER)
    }

    /// `WhiteBalanceFineTune` (`0x0112`): the white-balance fine-tune value, as stored: a negative
    /// value reads as its two's-complement `u32`, since exiv2 types the tag unsigned.
    #[must_use]
    pub fn white_balance_fine_tune(&self) -> Option<u32> {
        long(&self.ifd, WHITE_BALANCE_FINE_TUNE)
    }

    /// `ImageStabilizationA100` (`0x0113`): the Sony DSLR-A100's image stabilisation, as a code.
    #[must_use]
    pub fn image_stabilization_a100(&self) -> Option<u32> {
        long(&self.ifd, IMAGE_STABILIZATION_A100)
    }

    /// `CameraSettings5D` (`0x0114`): the Dynax 5D's camera settings, whole. exiv2 reads it as
    /// big-endian `SHORT` elements (`Exif.MinoltaCs5D.*`); the view does not split it.
    #[must_use]
    pub fn camera_settings_5d(&self) -> Option<&[u8]> {
        octets(&self.ifd, CAMERA_SETTINGS_5D)
    }

    /// `WhiteBalance` (`0x0115`): the white balance's code.
    #[must_use]
    pub fn white_balance(&self) -> Option<u32> {
        long(&self.ifd, WHITE_BALANCE)
    }

    /// `PrintIM` (`0x0e00`): the PRINT Image Matching block, whole and uninterpreted.
    #[must_use]
    pub fn print_im(&self) -> Option<&[u8]> {
        octets(&self.ifd, PRINT_IM)
    }

    /// `CameraSettingsZ1` (`0x0f00`): the Z1 / DiMAGE X / F100 camera settings, whole and
    /// uninterpreted.
    #[must_use]
    pub fn camera_settings_z1(&self) -> Option<&[u8]> {
        octets(&self.ifd, CAMERA_SETTINGS_Z1)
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

    fn long_entry(tag: u16, value: u32, order: ByteOrder) -> Entry {
        entry(tag, FieldType::Long, 1, order.pack_u32(value).to_vec())
    }

    fn srational_entry(tag: u16, value: (i32, i32), order: ByteOrder) -> Entry {
        let bytes = [
            order.pack_u32(value.0 as u32),
            order.pack_u32(value.1 as u32),
        ]
        .concat();
        entry(tag, FieldType::SRational, 1, bytes)
    }

    fn octets_entry(tag: u16, ty: FieldType, values: &[u8]) -> Entry {
        entry(tag, ty, values.len(), values.to_vec())
    }

    fn undefined_entry(tag: u16, values: &[u8]) -> Entry {
        octets_entry(tag, FieldType::Undefined, values)
    }

    /// A bare note: an IFD in `order` with a zero next-IFD pointer, then each out-of-line value,
    /// addressed from the TIFF header with the note at `base`.
    fn note(entries: &[Entry], order: ByteOrder, base: u32) -> Vec<u8> {
        let count = entries.len() as u32;
        let mut data_at = 2 + 12 * count + 4;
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
                ifd.extend_from_slice(&order.pack_u32(base + data_at));
                data.extend_from_slice(&entry.bytes);
                data_at += entry.bytes.len() as u32;
            }
        }
        ifd.extend_from_slice(&[0; 4]);
        ifd.extend_from_slice(&data);
        ifd
    }

    fn minolta(bytes: Vec<u8>) -> MakerNote {
        MakerNote {
            vendor: MakerNoteVendor::Minolta,
            bytes,
        }
    }

    /// One entry per accessor, each holding a value no other accessor's tag holds, so reading the
    /// wrong tag is always visible.
    fn every_tag(order: ByteOrder) -> Vec<Entry> {
        let l = |tag, value| long_entry(tag, value, order);
        vec![
            undefined_entry(VERSION, b"MLT0"),
            undefined_entry(CAMERA_SETTINGS_STD_OLD, &[1, 2, 3, 4, 5, 6, 7, 8]),
            undefined_entry(CAMERA_SETTINGS_STD_NEW, &[9, 10, 11, 12, 13, 14, 15, 16]),
            undefined_entry(CAMERA_SETTINGS_7D, &[17, 18, 19, 20, 21, 22]),
            undefined_entry(IMAGE_STABILIZATION_DATA, &[23, 24, 25, 26, 27]),
            undefined_entry(WB_INFO_A100, &[28, 29, 30, 31, 32, 33]),
            l(COMPRESSED_IMAGE_SIZE, 1_000_001),
            undefined_entry(THUMBNAIL, &[0xFF, 0xD8, 0xFF, 0xD9, 0]),
            l(THUMBNAIL_OFFSET, 1_000_002),
            l(THUMBNAIL_LENGTH, 1_000_003),
            l(SCENE_MODE, 301),
            l(COLOR_MODE, 302),
            l(QUALITY, 303),
            srational_entry(FLASH_EXPOSURE_COMP, (-2, 3), order),
            l(TELECONVERTER, 305),
            l(IMAGE_STABILIZATION, 306),
            l(RAW_AND_JPG_RECORDING, 307),
            l(ZONE_MATCHING, 308),
            l(COLOR_TEMPERATURE, 309),
            l(LENS_ID, 25_501),
            l(COLOR_COMPENSATION_FILTER, (-2_i32) as u32),
            l(WHITE_BALANCE_FINE_TUNE, 311),
            l(IMAGE_STABILIZATION_A100, 312),
            undefined_entry(CAMERA_SETTINGS_5D, &[34, 35, 36, 37, 38, 39]),
            l(WHITE_BALANCE, 313),
            undefined_entry(PRINT_IM, b"PrintIM\x000300"),
            undefined_entry(CAMERA_SETTINGS_Z1, &[40, 41, 42, 43, 44]),
        ]
    }

    fn assert_every_tag(view: &MinoltaMakerNote) {
        assert_eq!(view.version(), Some(&b"MLT0"[..]));
        assert_eq!(
            view.camera_settings_std_old(),
            Some(&[1, 2, 3, 4, 5, 6, 7, 8][..])
        );
        assert_eq!(
            view.camera_settings_std_new(),
            Some(&[9, 10, 11, 12, 13, 14, 15, 16][..])
        );
        assert_eq!(
            view.camera_settings_7d(),
            Some(&[17, 18, 19, 20, 21, 22][..])
        );
        assert_eq!(
            view.image_stabilization_data(),
            Some(&[23, 24, 25, 26, 27][..])
        );
        assert_eq!(view.wb_info_a100(), Some(&[28, 29, 30, 31, 32, 33][..]));
        assert_eq!(view.compressed_image_size(), Some(1_000_001));
        assert_eq!(view.thumbnail(), Some(&[0xFF, 0xD8, 0xFF, 0xD9, 0][..]));
        assert_eq!(view.thumbnail_offset(), Some(1_000_002));
        assert_eq!(view.thumbnail_length(), Some(1_000_003));
        assert_eq!(view.scene_mode(), Some(301));
        assert_eq!(view.color_mode(), Some(302));
        assert_eq!(view.quality(), Some(303));
        assert_eq!(
            view.flash_exposure_comp(),
            Some(SRational { num: -2, den: 3 })
        );
        assert_eq!(view.teleconverter(), Some(305));
        assert_eq!(view.image_stabilization(), Some(306));
        assert_eq!(view.raw_and_jpg_recording(), Some(307));
        assert_eq!(view.zone_matching(), Some(308));
        assert_eq!(view.color_temperature(), Some(309));
        assert_eq!(view.lens_id(), Some(25_501));
        assert_eq!(view.color_compensation_filter(), Some(0xFFFF_FFFE));
        assert_eq!(view.white_balance_fine_tune(), Some(311));
        assert_eq!(view.image_stabilization_a100(), Some(312));
        assert_eq!(
            view.camera_settings_5d(),
            Some(&[34, 35, 36, 37, 38, 39][..])
        );
        assert_eq!(view.white_balance(), Some(313));
        assert_eq!(view.print_im(), Some(&b"PrintIM\x000300"[..]));
        assert_eq!(view.camera_settings_z1(), Some(&[40, 41, 42, 43, 44][..]));
        assert_eq!(view.ifd().fields().len(), 27);
        assert!(view.unreadable_tags().is_empty());
    }

    #[test]
    fn every_accessor_reads_its_own_tag_in_either_order() {
        for order in [LE, BE] {
            let note = minolta(note(&every_tag(order), order, 300));
            let view = note.minolta(order, 300).expect("reads").expect("a view");
            assert_every_tag(&view);
        }
    }

    /// The note has no byte-order mark: its IFD is read in the outer stream's order.
    #[test]
    fn the_outer_order_decides_the_byte_order() {
        let bytes = note(&[long_entry(QUALITY, 0x0102_0304, BE)], BE, 0);
        let as_be = minolta(bytes.clone())
            .minolta(BE, 0)
            .expect("reads")
            .expect("a view");
        assert_eq!(as_be.quality(), Some(0x0102_0304));
        // Read little-endian, the one-entry count is 256 entries that do not fit: an error.
        assert!(minolta(bytes).minolta(LE, 0).is_err());
    }

    /// Offsets count from the TIFF header: read as if the note stood at the stream's start, every
    /// out-of-line value points past it, while the whole stream reads the same as the note alone.
    #[test]
    fn offsets_count_from_the_tiff_header() {
        let bytes = note(&every_tag(LE), LE, 300);
        let view = minolta(bytes.clone())
            .minolta(LE, 0)
            .expect("reads")
            .expect("a view");
        assert_eq!(view.print_im(), None);
        assert!(view.unreadable_tags().contains(&PRINT_IM));
        // An inline value has no offset and reads wherever the note stands.
        assert_eq!(view.quality(), Some(303));
        let mut stream = vec![0; 300];
        stream.extend_from_slice(&bytes);
        let layout = minolta(bytes.clone()).layout(LE).expect("a layout");
        let read = MinoltaMakerNote::read(&stream[..], 300, layout).expect("reads");
        assert_eq!(read, minolta(bytes).minolta(LE, 300).expect("reads"));
    }

    /// The IFD ends in a next-IFD pointer: a note cut inside it is an error, not an empty view.
    #[test]
    fn a_note_without_its_next_ifd_pointer_is_an_error() {
        let bytes = note(&[long_entry(QUALITY, 2, LE)], LE, 0);
        assert_eq!(bytes.len(), 2 + 12 + 4);
        let layout = minolta(bytes.clone()).layout(LE).expect("a layout");
        assert!(MinoltaMakerNote::read(&bytes[..], 0, layout).is_ok());
        assert!(MinoltaMakerNote::read(&bytes[..bytes.len() - 1], 0, layout).is_err());
    }

    /// A scalar reads only as exiv2's type with one value.
    #[test]
    fn a_scalar_needs_exiv2s_type_and_one_value() {
        let order = LE;
        let two_longs = [order.pack_u32(1), order.pack_u32(2)].concat();
        let entries = [
            entry(QUALITY, FieldType::Long, 2, two_longs),
            entry(SCENE_MODE, FieldType::Short, 1, order.pack_u16(3).to_vec()),
            entry(
                COLOR_COMPENSATION_FILTER,
                FieldType::SLong,
                1,
                order.pack_u32(4).to_vec(),
            ),
            long_entry(FLASH_EXPOSURE_COMP, 5, order),
        ];
        let view = minolta(note(&entries, order, 0))
            .minolta(order, 0)
            .expect("reads")
            .expect("a view");
        assert_eq!(view.quality(), None);
        assert_eq!(view.scene_mode(), None);
        assert_eq!(view.color_compensation_filter(), None);
        assert_eq!(view.flash_exposure_comp(), None);
        assert_eq!(view.ifd().fields().len(), 4);
    }

    /// An octet tag reads from an `UNDEFINED` and from a `BYTE` entry, and from nothing else.
    #[test]
    fn an_octet_tag_reads_from_undefined_or_byte_only() {
        for (ty, expected) in [
            (FieldType::Undefined, Some(&[1, 2, 3][..])),
            (FieldType::Byte, Some(&[1, 2, 3][..])),
            (FieldType::Ascii, None),
        ] {
            let entries = [octets_entry(CAMERA_SETTINGS_7D, ty, &[1, 2, 3])];
            let view = minolta(note(&entries, LE, 0))
                .minolta(LE, 0)
                .expect("reads")
                .expect("a view");
            assert_eq!(view.camera_settings_7d(), expected, "{ty:?}");
        }
    }

    #[test]
    fn an_absent_tag_reads_as_none() {
        let view = minolta(note(&[long_entry(QUALITY, 2, LE)], LE, 0))
            .minolta(LE, 0)
            .expect("reads")
            .expect("a view");
        assert_eq!(view.quality(), Some(2));
        assert_eq!(view.lens_id(), None);
        assert_eq!(view.version(), None);
        assert_eq!(view.flash_exposure_comp(), None);
    }

    #[test]
    fn only_a_minolta_layout_is_read() {
        let bytes = note(&[long_entry(QUALITY, 2, LE)], LE, 0);
        // A Canon note is laid out exactly as a Minolta note, so it has a layout, which the view
        // refuses by dialect; an unknown vendor's note has no layout at all.
        for vendor in [MakerNoteVendor::Canon, MakerNoteVendor::Unknown] {
            let other = MakerNote {
                vendor,
                bytes: bytes.clone(),
            };
            assert_eq!(other.minolta(LE, 0).expect("not an error"), None);
        }
        let canon = MakerNote {
            vendor: MakerNoteVendor::Canon,
            bytes: bytes.clone(),
        };
        assert!(canon.layout(LE).is_some());
        // A Minolta `Make` over a note too short for one entry has no layout.
        assert_eq!(
            minolta(bytes[..13].to_vec())
                .minolta(LE, 0)
                .expect("not an error"),
            None
        );
    }
}

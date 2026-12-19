//! A read-only view of a Casio `MakerNote` (issue #987).

use gamut_ifd::{Ifd, ReadAt, Value};

use super::{
    MakerNoteDialect, MakerNoteLayout, byte, bytes, longs, rational, read_note_ifd, short, shorts,
    single, text,
};
use crate::error::Result;
use crate::value::Rational;

/// Type 1 tags, after exiv2's `CasioMakerNote::tagInfo_[]` (`Exif.Casio.*`).
mod tag1 {
    /// `RecodingMode` (sic): `SHORT`.
    pub(super) const RECORDING_MODE: u16 = 0x0001;
    /// `Quality`: `SHORT`.
    pub(super) const QUALITY: u16 = 0x0002;
    /// `FocusMode`: `SHORT`.
    pub(super) const FOCUS_MODE: u16 = 0x0003;
    /// `FlashMode`: `SHORT`.
    pub(super) const FLASH_MODE: u16 = 0x0004;
    /// `FlashIntensity`: `SHORT`.
    pub(super) const FLASH_INTENSITY: u16 = 0x0005;
    /// `ObjectDistance`: `LONG`.
    pub(super) const OBJECT_DISTANCE: u16 = 0x0006;
    /// `WhiteBalance`: `SHORT`.
    pub(super) const WHITE_BALANCE: u16 = 0x0007;
    /// `DigitalZoom`: `LONG`.
    pub(super) const DIGITAL_ZOOM: u16 = 0x000a;
    /// `Sharpness`: `SHORT`.
    pub(super) const SHARPNESS: u16 = 0x000b;
    /// `Contrast`: `SHORT`.
    pub(super) const CONTRAST: u16 = 0x000c;
    /// `Saturation`: `SHORT`.
    pub(super) const SATURATION: u16 = 0x000d;
    /// `ISO`: `SHORT`.
    pub(super) const ISO: u16 = 0x0014;
    /// `FirmwareDate`: text.
    pub(super) const FIRMWARE_DATE: u16 = 0x0015;
    /// `Enhancement`: `SHORT`.
    pub(super) const ENHANCEMENT: u16 = 0x0016;
    /// `ColorFilter`: `SHORT`.
    pub(super) const COLOR_FILTER: u16 = 0x0017;
    /// `AFPoint`: `SHORT`.
    pub(super) const AF_POINT: u16 = 0x0018;
    /// `FlashIntensity2`: `SHORT`.
    pub(super) const FLASH_INTENSITY2: u16 = 0x0019;
    /// `CCDSensitivity`: `SHORT`.
    pub(super) const CCD_SENSITIVITY: u16 = 0x0020;
    /// `PrintIM`: octets.
    pub(super) const PRINT_IM: u16 = 0x0e00;
}

/// Type 2 tags, after exiv2's `Casio2MakerNote::tagInfo_[]` (`Exif.Casio2.*`).
mod tag2 {
    /// `PreviewImageSize`: a `SHORT` array.
    pub(super) const PREVIEW_IMAGE_SIZE: u16 = 0x0002;
    /// `PreviewImageLength`: `LONG`.
    pub(super) const PREVIEW_IMAGE_LENGTH: u16 = 0x0003;
    /// `PreviewImageStart`: `LONG`.
    pub(super) const PREVIEW_IMAGE_START: u16 = 0x0004;
    /// `QualityMode`: `SHORT`.
    pub(super) const QUALITY_MODE: u16 = 0x0008;
    /// `ImageSize`: `SHORT`.
    pub(super) const IMAGE_SIZE: u16 = 0x0009;
    /// `FocusMode`: `SHORT`.
    pub(super) const FOCUS_MODE: u16 = 0x000d;
    /// `ISOSpeed`: `SHORT`.
    pub(super) const ISO_SPEED: u16 = 0x0014;
    /// `WhiteBalance`: `SHORT`.
    pub(super) const WHITE_BALANCE: u16 = 0x0019;
    /// `FocalLength`: `RATIONAL`.
    pub(super) const FOCAL_LENGTH: u16 = 0x001d;
    /// `Saturation`: `SHORT`.
    pub(super) const SATURATION: u16 = 0x001f;
    /// `Contrast`: `SHORT`.
    pub(super) const CONTRAST: u16 = 0x0020;
    /// `Sharpness`: `SHORT`.
    pub(super) const SHARPNESS: u16 = 0x0021;
    /// `PrintIM`: octets.
    pub(super) const PRINT_IM: u16 = 0x0e00;
    /// `PreviewImage`: octets.
    pub(super) const PREVIEW_IMAGE: u16 = 0x2000;
    /// `FirmwareDate`: text.
    pub(super) const FIRMWARE_DATE: u16 = 0x2001;
    /// `WhiteBalanceBias`: a `SHORT` array.
    pub(super) const WHITE_BALANCE_BIAS: u16 = 0x2011;
    /// `WhiteBalance2`: `SHORT`.
    pub(super) const WHITE_BALANCE2: u16 = 0x2012;
    /// `AFPointPosition`: a `SHORT` array.
    pub(super) const AF_POINT_POSITION: u16 = 0x2021;
    /// `ObjectDistance`: `LONG`.
    pub(super) const OBJECT_DISTANCE: u16 = 0x2022;
    /// `FlashDistance`: `SHORT`.
    pub(super) const FLASH_DISTANCE: u16 = 0x2034;
    /// `SpecialEffectMode`: a `BYTE` array.
    pub(super) const SPECIAL_EFFECT_MODE: u16 = 0x2076;
    /// `FaceInfo`: octets.
    pub(super) const FACE_INFO: u16 = 0x2089;
    /// `FacesDetected`: `BYTE`.
    pub(super) const FACES_DETECTED: u16 = 0x211c;
    /// `RecordMode`: `SHORT`.
    pub(super) const RECORD_MODE: u16 = 0x3000;
    /// `ReleaseMode`: `SHORT`.
    pub(super) const RELEASE_MODE: u16 = 0x3001;
    /// `Quality`: `SHORT`.
    pub(super) const QUALITY: u16 = 0x3002;
    /// `FocusMode2`: `SHORT`.
    pub(super) const FOCUS_MODE2: u16 = 0x3003;
    /// `HometownCity`: text.
    pub(super) const HOMETOWN_CITY: u16 = 0x3006;
    /// `BestShotMode`: `SHORT`.
    pub(super) const BEST_SHOT_MODE: u16 = 0x3007;
    /// `AutoISO`: `SHORT`.
    pub(super) const AUTO_ISO: u16 = 0x3008;
    /// `AFMode`: `SHORT`.
    pub(super) const AF_MODE: u16 = 0x3009;
    /// `Sharpness2`: octets.
    pub(super) const SHARPNESS2: u16 = 0x3011;
    /// `Contrast2`: octets.
    pub(super) const CONTRAST2: u16 = 0x3012;
    /// `Saturation2`: octets.
    pub(super) const SATURATION2: u16 = 0x3013;
    /// `ISO`: `SHORT`.
    pub(super) const ISO: u16 = 0x3014;
    /// `ColorMode`: `SHORT`.
    pub(super) const COLOR_MODE: u16 = 0x3015;
    /// `Enhancement`: `SHORT`.
    pub(super) const ENHANCEMENT: u16 = 0x3016;
    /// `ColorFilter`: `SHORT`.
    pub(super) const COLOR_FILTER: u16 = 0x3017;
    /// `ArtMode`: `SHORT`.
    pub(super) const ART_MODE: u16 = 0x301b;
    /// `SequenceNumber`: `SHORT`.
    pub(super) const SEQUENCE_NUMBER: u16 = 0x301c;
    /// `ImageStabilization`: `SHORT`.
    pub(super) const IMAGE_STABILIZATION: u16 = 0x3020;
    /// `LightingMode`: `SHORT`.
    pub(super) const LIGHTING_MODE: u16 = 0x302a;
    /// `PortraitRefiner`: `SHORT`.
    pub(super) const PORTRAIT_REFINER: u16 = 0x302b;
    /// `SpecialEffectLevel`: `SHORT`.
    pub(super) const SPECIAL_EFFECT_LEVEL: u16 = 0x3030;
    /// `SpecialEffectSetting`: `SHORT`.
    pub(super) const SPECIAL_EFFECT_SETTING: u16 = 0x3031;
    /// `DriveMode`: `SHORT`.
    pub(super) const DRIVE_MODE: u16 = 0x3103;
    /// `ArtModeParameters`: octets.
    pub(super) const ART_MODE_PARAMETERS: u16 = 0x310b;
    /// `CaptureFrameRate`: a `SHORT` array.
    pub(super) const CAPTURE_FRAME_RATE: u16 = 0x4001;
    /// `VideoQuality`: `SHORT`.
    pub(super) const VIDEO_QUALITY: u16 = 0x4003;
}

/// `tag` of `ifd` as a single `LONG`, or `None` if absent, of another type, or not one value.
fn long(ifd: &Ifd, tag: u16) -> Option<u32> {
    single(longs(ifd, tag)?)
}

/// `tag` of `ifd` as whole octets, from an `UNDEFINED` or a `BYTE` entry: the tags exiv2 types
/// `undefined`, some of which (`ArtModeParameters`) ExifTool records as `int8u`.
fn octets(ifd: &Ifd, tag: u16) -> Option<&[u8]> {
    match ifd.get(tag)? {
        Value::Undefined(values) | Value::Byte(values) => Some(values),
        _ => None,
    }
}

/// The decoded IFD of a Casio `MakerNote`: every entry, plus typed accessors for the tags staked
/// in `references/exif/casio/README.md` (issue #987).
///
/// Casio writes two dialects ([`MakerNoteLayout::detect`] tells them apart): a bare IFD at byte 0
/// in the outer stream's byte order ([`Casio1`](MakerNoteDialect::Casio1)), and `QVC\0\0\0`
/// followed by the IFD at byte 6, big-endian whatever the outer stream says
/// ([`Casio2`](MakerNoteDialect::Casio2)). Both count their value offsets from the outer TIFF
/// header. The view decodes the IFD through [`gamut_ifd`] at that layout and keeps every entry as
/// a [`Value`] ([`CasioMakerNote::ifd`]). Typed accessors follow exiv2's two tables
/// (`third_party/exiv2/src/casiomn_int.cpp`), which are also the differential oracle; the tables
/// reuse tag numbers for different things, so they sit on per-dialect views:
/// [`casio1`](Self::casio1) for a `Casio1` note and [`casio2`](Self::casio2) for a `Casio2` note.
///
/// Values are returned raw: exiv2's printed names for the codes are not applied.
///
/// The view never writes. The block it was read from re-emits byte-identically, because nothing
/// here changes it; see [`MakerNote`](super::MakerNote) on how the writer keeps the note's
/// file-absolute offsets valid.
///
/// Built by [`MakerNote::casio`](super::MakerNote::casio) from the note's own bytes, or by
/// [`read`](Self::read) from the whole TIFF stream.
#[derive(Debug, Clone, PartialEq)]
pub struct CasioMakerNote {
    dialect: MakerNoteDialect,
    ifd: Ifd,
    unreadable: Vec<u16>,
}

impl CasioMakerNote {
    /// Decodes the Casio note laid out as `layout` that starts at `note_at` in `stream` — the TIFF
    /// stream the note sits in (the bytes after any `Exif\0\0` marker), or any [`ReadAt`] in that
    /// stream's offset space.
    ///
    /// `Ok(None)` unless `layout` is [`MakerNoteDialect::Casio1`] or
    /// [`Casio2`](MakerNoteDialect::Casio2). An entry whose value cannot be read is left out of
    /// [`ifd`](Self::ifd) and named by [`unreadable_tags`](Self::unreadable_tags), as exiv2 skips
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
        use MakerNoteDialect as D;
        if !matches!(layout.dialect, D::Casio1 | D::Casio2) {
            return Ok(None);
        }
        let (ifd, unreadable) = read_note_ifd(stream, note_at, layout)?;
        Ok(Some(Self {
            dialect: layout.dialect,
            ifd,
            unreadable,
        }))
    }

    /// The dialect the note was read as: [`Casio1`](MakerNoteDialect::Casio1) or
    /// [`Casio2`](MakerNoteDialect::Casio2).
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

    /// The tags of exiv2's `Casio` table, for a `Casio1` note, or `None` for a `Casio2` note.
    #[must_use]
    pub fn casio1(&self) -> Option<Casio1Tags<'_>> {
        (self.dialect == MakerNoteDialect::Casio1).then_some(Casio1Tags { ifd: &self.ifd })
    }

    /// The tags of exiv2's `Casio2` table, for a `Casio2` note, or `None` for a `Casio1` note.
    #[must_use]
    pub fn casio2(&self) -> Option<Casio2Tags<'_>> {
        (self.dialect == MakerNoteDialect::Casio2).then_some(Casio2Tags { ifd: &self.ifd })
    }
}

/// The tags of exiv2's `Casio` table (`CasioMakerNote::tagInfo_[]`) a type 1
/// [`CasioMakerNote`] types, raw as stored. Every accessor returns `None` for an absent tag or one
/// stored in another type than exiv2's, a numeric one also for a count other than one.
#[derive(Debug, Clone, Copy)]
pub struct Casio1Tags<'a> {
    ifd: &'a Ifd,
}

impl<'a> Casio1Tags<'a> {
    /// `RecodingMode` (`0x0001`, exiv2's spelling): the recording mode's code.
    #[must_use]
    pub fn recording_mode(&self) -> Option<u16> {
        short(self.ifd, tag1::RECORDING_MODE)
    }

    /// `Quality` (`0x0002`): the quality's code.
    #[must_use]
    pub fn quality(&self) -> Option<u16> {
        short(self.ifd, tag1::QUALITY)
    }

    /// `FocusMode` (`0x0003`): the focus mode's code.
    #[must_use]
    pub fn focus_mode(&self) -> Option<u16> {
        short(self.ifd, tag1::FOCUS_MODE)
    }

    /// `FlashMode` (`0x0004`): the flash mode's code.
    #[must_use]
    pub fn flash_mode(&self) -> Option<u16> {
        short(self.ifd, tag1::FLASH_MODE)
    }

    /// `FlashIntensity` (`0x0005`): the flash intensity's code.
    #[must_use]
    pub fn flash_intensity(&self) -> Option<u16> {
        short(self.ifd, tag1::FLASH_INTENSITY)
    }

    /// `ObjectDistance` (`0x0006`): the distance to the subject, in millimetres.
    #[must_use]
    pub fn object_distance(&self) -> Option<u32> {
        long(self.ifd, tag1::OBJECT_DISTANCE)
    }

    /// `WhiteBalance` (`0x0007`): the white balance's code.
    #[must_use]
    pub fn white_balance(&self) -> Option<u16> {
        short(self.ifd, tag1::WHITE_BALANCE)
    }

    /// `DigitalZoom` (`0x000a`): the digital zoom's code (exiv2 names `0x10000` "Off").
    #[must_use]
    pub fn digital_zoom(&self) -> Option<u32> {
        long(self.ifd, tag1::DIGITAL_ZOOM)
    }

    /// `Sharpness` (`0x000b`): the sharpness's code.
    #[must_use]
    pub fn sharpness(&self) -> Option<u16> {
        short(self.ifd, tag1::SHARPNESS)
    }

    /// `Contrast` (`0x000c`): the contrast's code.
    #[must_use]
    pub fn contrast(&self) -> Option<u16> {
        short(self.ifd, tag1::CONTRAST)
    }

    /// `Saturation` (`0x000d`): the saturation's code.
    #[must_use]
    pub fn saturation(&self) -> Option<u16> {
        short(self.ifd, tag1::SATURATION)
    }

    /// `ISO` (`0x0014`): the ISO speed.
    #[must_use]
    pub fn iso(&self) -> Option<u16> {
        short(self.ifd, tag1::ISO)
    }

    /// `FirmwareDate` (`0x0015`): the firmware's date as stored, up to its first NUL.
    #[must_use]
    pub fn firmware_date(&self) -> Option<&'a str> {
        text(self.ifd, tag1::FIRMWARE_DATE)
    }

    /// `Enhancement` (`0x0016`): the enhancement's code.
    #[must_use]
    pub fn enhancement(&self) -> Option<u16> {
        short(self.ifd, tag1::ENHANCEMENT)
    }

    /// `ColorFilter` (`0x0017`): the colour filter's code.
    #[must_use]
    pub fn color_filter(&self) -> Option<u16> {
        short(self.ifd, tag1::COLOR_FILTER)
    }

    /// `AFPoint` (`0x0018`): the AF point.
    #[must_use]
    pub fn af_point(&self) -> Option<u16> {
        short(self.ifd, tag1::AF_POINT)
    }

    /// `FlashIntensity2` (`0x0019`): the second flash intensity's code.
    #[must_use]
    pub fn flash_intensity2(&self) -> Option<u16> {
        short(self.ifd, tag1::FLASH_INTENSITY2)
    }

    /// `CCDSensitivity` (`0x0020`): the CCD sensitivity's code.
    #[must_use]
    pub fn ccd_sensitivity(&self) -> Option<u16> {
        short(self.ifd, tag1::CCD_SENSITIVITY)
    }

    /// `PrintIM` (`0x0e00`): the PRINT Image Matching block, whole and uninterpreted.
    #[must_use]
    pub fn print_im(&self) -> Option<&'a [u8]> {
        octets(self.ifd, tag1::PRINT_IM)
    }
}

/// The tags of exiv2's `Casio2` table (`Casio2MakerNote::tagInfo_[]`) a type 2
/// [`CasioMakerNote`] types, raw as stored. Every accessor returns `None` for an absent tag or one
/// stored in another type than exiv2's, a scalar also for a count other than one; the octet tags
/// read from a `BYTE` entry as well as an `UNDEFINED` one.
#[derive(Debug, Clone, Copy)]
pub struct Casio2Tags<'a> {
    ifd: &'a Ifd,
}

impl<'a> Casio2Tags<'a> {
    /// `PreviewImageSize` (`0x0002`): the whole `SHORT` array, the preview's width and height.
    #[must_use]
    pub fn preview_image_size(&self) -> Option<&'a [u16]> {
        shorts(self.ifd, tag2::PREVIEW_IMAGE_SIZE)
    }

    /// `PreviewImageLength` (`0x0003`): the preview JPEG's length in bytes.
    #[must_use]
    pub fn preview_image_length(&self) -> Option<u32> {
        long(self.ifd, tag2::PREVIEW_IMAGE_LENGTH)
    }

    /// `PreviewImageStart` (`0x0004`): the preview JPEG's offset, from the TIFF header.
    #[must_use]
    pub fn preview_image_start(&self) -> Option<u32> {
        long(self.ifd, tag2::PREVIEW_IMAGE_START)
    }

    /// `QualityMode` (`0x0008`): the quality mode's code.
    #[must_use]
    pub fn quality_mode(&self) -> Option<u16> {
        short(self.ifd, tag2::QUALITY_MODE)
    }

    /// `ImageSize` (`0x0009`): the image size's code.
    #[must_use]
    pub fn image_size(&self) -> Option<u16> {
        short(self.ifd, tag2::IMAGE_SIZE)
    }

    /// `FocusMode` (`0x000d`): the focus mode's code.
    #[must_use]
    pub fn focus_mode(&self) -> Option<u16> {
        short(self.ifd, tag2::FOCUS_MODE)
    }

    /// `ISOSpeed` (`0x0014`): the ISO speed's code.
    #[must_use]
    pub fn iso_speed(&self) -> Option<u16> {
        short(self.ifd, tag2::ISO_SPEED)
    }

    /// `WhiteBalance` (`0x0019`): the white balance's code.
    #[must_use]
    pub fn white_balance(&self) -> Option<u16> {
        short(self.ifd, tag2::WHITE_BALANCE)
    }

    /// `FocalLength` (`0x001d`): the focal length, in millimetres.
    #[must_use]
    pub fn focal_length(&self) -> Option<Rational> {
        rational(self.ifd, tag2::FOCAL_LENGTH)
    }

    /// `Saturation` (`0x001f`): the saturation's code.
    #[must_use]
    pub fn saturation(&self) -> Option<u16> {
        short(self.ifd, tag2::SATURATION)
    }

    /// `Contrast` (`0x0020`): the contrast's code.
    #[must_use]
    pub fn contrast(&self) -> Option<u16> {
        short(self.ifd, tag2::CONTRAST)
    }

    /// `Sharpness` (`0x0021`): the sharpness's code.
    #[must_use]
    pub fn sharpness(&self) -> Option<u16> {
        short(self.ifd, tag2::SHARPNESS)
    }

    /// `PrintIM` (`0x0e00`): the PRINT Image Matching block, whole and uninterpreted.
    #[must_use]
    pub fn print_im(&self) -> Option<&'a [u8]> {
        octets(self.ifd, tag2::PRINT_IM)
    }

    /// `PreviewImage` (`0x2000`): the embedded preview JPEG, whole and uninterpreted.
    #[must_use]
    pub fn preview_image(&self) -> Option<&'a [u8]> {
        octets(self.ifd, tag2::PREVIEW_IMAGE)
    }

    /// `FirmwareDate` (`0x2001`): the firmware's date as stored, up to its first NUL.
    #[must_use]
    pub fn firmware_date(&self) -> Option<&'a str> {
        text(self.ifd, tag2::FIRMWARE_DATE)
    }

    /// `WhiteBalanceBias` (`0x2011`): the whole `SHORT` array.
    #[must_use]
    pub fn white_balance_bias(&self) -> Option<&'a [u16]> {
        shorts(self.ifd, tag2::WHITE_BALANCE_BIAS)
    }

    /// `WhiteBalance2` (`0x2012`): the second white-balance setting's code.
    #[must_use]
    pub fn white_balance2(&self) -> Option<u16> {
        short(self.ifd, tag2::WHITE_BALANCE2)
    }

    /// `AFPointPosition` (`0x2021`): the whole `SHORT` array.
    #[must_use]
    pub fn af_point_position(&self) -> Option<&'a [u16]> {
        shorts(self.ifd, tag2::AF_POINT_POSITION)
    }

    /// `ObjectDistance` (`0x2022`): the distance to the subject, in millimetres.
    #[must_use]
    pub fn object_distance(&self) -> Option<u32> {
        long(self.ifd, tag2::OBJECT_DISTANCE)
    }

    /// `FlashDistance` (`0x2034`): the flash distance.
    #[must_use]
    pub fn flash_distance(&self) -> Option<u16> {
        short(self.ifd, tag2::FLASH_DISTANCE)
    }

    /// `SpecialEffectMode` (`0x2076`): the whole `BYTE` array.
    #[must_use]
    pub fn special_effect_mode(&self) -> Option<&'a [u8]> {
        bytes(self.ifd, tag2::SPECIAL_EFFECT_MODE)
    }

    /// `FaceInfo` (`0x2089`): the face-detection record, whole and uninterpreted.
    #[must_use]
    pub fn face_info(&self) -> Option<&'a [u8]> {
        octets(self.ifd, tag2::FACE_INFO)
    }

    /// `FacesDetected` (`0x211c`): the number of faces detected.
    #[must_use]
    pub fn faces_detected(&self) -> Option<u8> {
        byte(self.ifd, tag2::FACES_DETECTED)
    }

    /// `RecordMode` (`0x3000`): the record mode's code.
    #[must_use]
    pub fn record_mode(&self) -> Option<u16> {
        short(self.ifd, tag2::RECORD_MODE)
    }

    /// `ReleaseMode` (`0x3001`): the release mode's code.
    #[must_use]
    pub fn release_mode(&self) -> Option<u16> {
        short(self.ifd, tag2::RELEASE_MODE)
    }

    /// `Quality` (`0x3002`): the quality's code.
    #[must_use]
    pub fn quality(&self) -> Option<u16> {
        short(self.ifd, tag2::QUALITY)
    }

    /// `FocusMode2` (`0x3003`): the second focus-mode setting's code.
    #[must_use]
    pub fn focus_mode2(&self) -> Option<u16> {
        short(self.ifd, tag2::FOCUS_MODE2)
    }

    /// `HometownCity` (`0x3006`): the home-town city as stored, up to its first NUL.
    #[must_use]
    pub fn hometown_city(&self) -> Option<&'a str> {
        text(self.ifd, tag2::HOMETOWN_CITY)
    }

    /// `BestShotMode` (`0x3007`): the Best Shot scene's code.
    #[must_use]
    pub fn best_shot_mode(&self) -> Option<u16> {
        short(self.ifd, tag2::BEST_SHOT_MODE)
    }

    /// `AutoISO` (`0x3008`): the auto-ISO setting's code.
    #[must_use]
    pub fn auto_iso(&self) -> Option<u16> {
        short(self.ifd, tag2::AUTO_ISO)
    }

    /// `AFMode` (`0x3009`): the AF mode's code.
    #[must_use]
    pub fn af_mode(&self) -> Option<u16> {
        short(self.ifd, tag2::AF_MODE)
    }

    /// `Sharpness2` (`0x3011`): the second sharpness setting, whole and uninterpreted.
    #[must_use]
    pub fn sharpness2(&self) -> Option<&'a [u8]> {
        octets(self.ifd, tag2::SHARPNESS2)
    }

    /// `Contrast2` (`0x3012`): the second contrast setting, whole and uninterpreted.
    #[must_use]
    pub fn contrast2(&self) -> Option<&'a [u8]> {
        octets(self.ifd, tag2::CONTRAST2)
    }

    /// `Saturation2` (`0x3013`): the second saturation setting, whole and uninterpreted.
    #[must_use]
    pub fn saturation2(&self) -> Option<&'a [u8]> {
        octets(self.ifd, tag2::SATURATION2)
    }

    /// `ISO` (`0x3014`): the ISO speed.
    #[must_use]
    pub fn iso(&self) -> Option<u16> {
        short(self.ifd, tag2::ISO)
    }

    /// `ColorMode` (`0x3015`): the colour mode's code.
    #[must_use]
    pub fn color_mode(&self) -> Option<u16> {
        short(self.ifd, tag2::COLOR_MODE)
    }

    /// `Enhancement` (`0x3016`): the enhancement's code.
    #[must_use]
    pub fn enhancement(&self) -> Option<u16> {
        short(self.ifd, tag2::ENHANCEMENT)
    }

    /// `ColorFilter` (`0x3017`): the colour filter's code.
    #[must_use]
    pub fn color_filter(&self) -> Option<u16> {
        short(self.ifd, tag2::COLOR_FILTER)
    }

    /// `ArtMode` (`0x301b`): the art mode's code.
    #[must_use]
    pub fn art_mode(&self) -> Option<u16> {
        short(self.ifd, tag2::ART_MODE)
    }

    /// `SequenceNumber` (`0x301c`): the shot's number in its sequence.
    #[must_use]
    pub fn sequence_number(&self) -> Option<u16> {
        short(self.ifd, tag2::SEQUENCE_NUMBER)
    }

    /// `ImageStabilization` (`0x3020`): the image stabilisation's code.
    #[must_use]
    pub fn image_stabilization(&self) -> Option<u16> {
        short(self.ifd, tag2::IMAGE_STABILIZATION)
    }

    /// `LightingMode` (`0x302a`): the lighting mode's code.
    #[must_use]
    pub fn lighting_mode(&self) -> Option<u16> {
        short(self.ifd, tag2::LIGHTING_MODE)
    }

    /// `PortraitRefiner` (`0x302b`): the portrait refiner's code.
    #[must_use]
    pub fn portrait_refiner(&self) -> Option<u16> {
        short(self.ifd, tag2::PORTRAIT_REFINER)
    }

    /// `SpecialEffectLevel` (`0x3030`): the special effect's level.
    #[must_use]
    pub fn special_effect_level(&self) -> Option<u16> {
        short(self.ifd, tag2::SPECIAL_EFFECT_LEVEL)
    }

    /// `SpecialEffectSetting` (`0x3031`): the special effect's code.
    #[must_use]
    pub fn special_effect_setting(&self) -> Option<u16> {
        short(self.ifd, tag2::SPECIAL_EFFECT_SETTING)
    }

    /// `DriveMode` (`0x3103`): the drive mode's code.
    #[must_use]
    pub fn drive_mode(&self) -> Option<u16> {
        short(self.ifd, tag2::DRIVE_MODE)
    }

    /// `ArtModeParameters` (`0x310b`): the art mode's parameters, whole and uninterpreted.
    #[must_use]
    pub fn art_mode_parameters(&self) -> Option<&'a [u8]> {
        octets(self.ifd, tag2::ART_MODE_PARAMETERS)
    }

    /// `CaptureFrameRate` (`0x4001`): the whole `SHORT` array.
    #[must_use]
    pub fn capture_frame_rate(&self) -> Option<&'a [u16]> {
        shorts(self.ifd, tag2::CAPTURE_FRAME_RATE)
    }

    /// `VideoQuality` (`0x4003`): the video quality's code.
    #[must_use]
    pub fn video_quality(&self) -> Option<u16> {
        short(self.ifd, tag2::VIDEO_QUALITY)
    }
}

#[cfg(test)]
mod tests;

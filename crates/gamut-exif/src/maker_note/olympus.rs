//! A read-only view of an Olympus or OM System `MakerNote` (issue #982).

use gamut_core::ErrorKind;
use gamut_ifd::{ByteOrder, Ifd, IfdReader, ReadAt, Value};

use super::{
    MakerNote, MakerNoteDialect, MakerNoteLayout, Placed, decode_lenient, open_note_ifd, single,
    text,
};
use crate::error::Result;
use crate::value::{Rational, SRational};

/// The `Olympus2` entries exiv2 reads as sub-IFDs (`tiffimage_int.cpp` lines 1601–1616), in the
/// order the view stores and reads them: `Equipment`, `CameraSettings`, `RawDevelopment`,
/// `RawDevelopment2`, `ImageProcessing`, `FocusInfo`, the nine `FaceDetect` directories and
/// `RawInfo`.
const SUBDIRECTORIES: [u16; 16] = [
    0x2010, 0x2020, 0x2030, 0x2031, 0x2040, 0x2050, 0x2100, 0x2200, 0x2300, 0x2400, 0x2500, 0x2600,
    0x2700, 0x2800, 0x2900, 0x3000,
];
/// `Equipment`: the subdirectory [`OlympusEquipmentTags`] reads.
const EQUIPMENT: u16 = 0x2010;
/// `CameraSettings`: the subdirectory [`OlympusCameraSettingsTags`] reads.
const CAMERA_SETTINGS: u16 = 0x2020;

impl MakerNote {
    /// The block decoded as an Olympus or OM System note, given `outer` and `note_at` as for
    /// [`canon`](Self::canon). An [`Olympus2`](MakerNoteDialect::Olympus2) or
    /// [`OmSystem`](MakerNoteDialect::OmSystem) note counts its value offsets, its subdirectories'
    /// included, from its own start, so it reads completely from these bytes; an
    /// [`Olympus1`](MakerNoteDialect::Olympus1) note counts them from the outer TIFF header, so
    /// `note_at` places the bytes in the stream's offset space and a value outside the note is
    /// unreadable here.
    ///
    /// Such a value is named by [`OlympusMakerNote::unreadable_tags`];
    /// [`OlympusMakerNote::read`] reads through the whole stream instead.
    ///
    /// `Ok(None)` when the block has no Olympus layout.
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD itself — its entry count,
    /// entries and next-IFD pointer — does not fit in the note.
    pub fn olympus(&self, outer: ByteOrder, note_at: u64) -> Result<Option<OlympusMakerNote>> {
        let Some(layout) = self.layout(outer) else {
            return Ok(None);
        };
        let placed = Placed {
            bytes: &self.bytes,
            at: note_at,
        };
        OlympusMakerNote::read(placed, note_at, layout)
    }
}

/// The decoded IFD of an Olympus or OM System `MakerNote`: every entry, the subdirectories, and
/// typed accessors for the tags staked in `references/exif/olympus/README.md` (issue #982).
///
/// Olympus writes three dialects ([`MakerNoteLayout::detect`] tells them apart):
/// [`Olympus1`](MakerNoteDialect::Olympus1) — `OLYMP\0` and two version bytes, then the IFD at
/// byte 8 in the outer byte order, with offsets from the outer TIFF header — and the newer
/// [`Olympus2`](MakerNoteDialect::Olympus2) (`OLYMPUS\0`, the IFD at byte 12) and
/// [`OmSystem`](MakerNoteDialect::OmSystem) (`OM SYSTEM\0\0\0`, the IFD at byte 16), each in the
/// byte order its `II`/`MM` mark names, with offsets from the note's start. The view decodes the
/// IFD through [`gamut_ifd`] at that layout and keeps every entry as a [`Value`]
/// ([`OlympusMakerNote::ifd`]).
///
/// An `Olympus2` or `OmSystem` note keeps most of what a modern body records in subdirectories:
/// the entries `0x2010` (`Equipment`), `0x2020` (`CameraSettings`), `0x2030`, `0x2031`, `0x2040`,
/// `0x2050`, `0x2100`–`0x2900` and `0x3000` each point at an IFD in the note's own offset space.
/// The view reads them all ([`OlympusMakerNote::subdirectory`]), as exiv2 does; an `Olympus1`
/// note's entries at those numbers stay plain values, as exiv2 reads them too.
///
/// Typed accessors follow exiv2's tables (`third_party/exiv2/src/olympusmn_int.cpp`), which are
/// also the differential oracle: [`tags`](Self::tags) for the note's own IFD,
/// [`equipment`](Self::equipment) and [`camera_settings`](Self::camera_settings) for the two
/// subdirectories of those names. Values are returned raw.
///
/// The view never writes. The block it was read from re-emits byte-identically, because nothing
/// here changes it; see [`MakerNote`] on how the writer keeps file-absolute offsets valid.
///
/// Built by [`MakerNote::olympus`] from the note's own bytes, or by [`read`](Self::read) from the
/// whole TIFF stream.
#[derive(Debug, Clone, PartialEq)]
pub struct OlympusMakerNote {
    dialect: MakerNoteDialect,
    ifd: Ifd,
    /// One slot per [`SUBDIRECTORIES`] tag, filled only for an `Olympus2` or `OmSystem` note.
    subdirectories: [Option<Ifd>; 16],
    unreadable: Vec<u16>,
}

impl OlympusMakerNote {
    /// Decodes the Olympus note laid out as `layout` that starts at `note_at` in `stream` — the
    /// TIFF stream the note sits in (the bytes after any `Exif\0\0` marker), or any [`ReadAt`] in
    /// that stream's offset space.
    ///
    /// `Ok(None)` when `layout` is not one of the three Olympus dialects. An entry whose value
    /// cannot be read is left out of [`ifd`](Self::ifd) (or its subdirectory) and named by
    /// [`unreadable_tags`](Self::unreadable_tags), as exiv2 skips it too; so is a subdirectory
    /// entry that names no IFD the source holds.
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
        let dialect = layout.dialect;
        if !matches!(dialect, D::Olympus1 | D::Olympus2 | D::OmSystem) {
            return Ok(None);
        }
        let (mut reader, raw) = open_note_ifd(stream, note_at, layout)?;
        let (ifd, mut unreadable) = decode_lenient(&mut reader, &raw)?;
        let mut subdirectories = [const { None }; 16];
        if dialect != D::Olympus1 {
            for (slot, &tag) in subdirectories.iter_mut().zip(&SUBDIRECTORIES) {
                let Some(value) = ifd.get(tag) else {
                    continue;
                };
                match read_subdirectory(&mut reader, value)? {
                    Some((sub, inner)) => {
                        *slot = Some(sub);
                        unreadable.extend(inner);
                    }
                    None => unreadable.push(tag),
                }
            }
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

    /// Every entry of the note's IFD that could be read, by tag. A subdirectory entry is here as
    /// the raw pointer it holds; its decoded IFD is [`subdirectory`](Self::subdirectory).
    #[must_use]
    pub fn ifd(&self) -> &Ifd {
        &self.ifd
    }

    /// The IFD an `Olympus2` or `OmSystem` note's entry `tag` points at: `0x2010` (`Equipment`),
    /// `0x2020` (`CameraSettings`), `0x2030` (`RawDevelopment`), `0x2031` (`RawDevelopment2`),
    /// `0x2040` (`ImageProcessing`), `0x2050` (`FocusInfo`), `0x2100`–`0x2900` in steps of
    /// `0x100` (`FaceDetect`) or `0x3000` (`RawInfo`).
    ///
    /// `None` for any other tag, for an `Olympus1` note, and for a subdirectory that is absent or
    /// could not be read (then named by [`unreadable_tags`](Self::unreadable_tags)).
    #[must_use]
    pub fn subdirectory(&self, tag: u16) -> Option<&Ifd> {
        let slot = SUBDIRECTORIES.iter().position(|&known| known == tag)?;
        self.subdirectories[slot].as_ref()
    }

    /// The tags whose values could not be read (an offset past the source, or a malformed value):
    /// the note's own entries first, in on-disk order; then, for each subdirectory the note
    /// carries, in ascending tag order, either its IFD's unreadable entries or, when it names no
    /// IFD the source holds, the subdirectory's own tag. Empty for a well-formed note.
    #[must_use]
    pub fn unreadable_tags(&self) -> &[u16] {
        &self.unreadable
    }

    /// The tags of exiv2's main Olympus table, which the `Olympus` (an `Olympus1` note) and
    /// `Olympus2` (an `Olympus2` or `OmSystem` note) groups share.
    #[must_use]
    pub fn tags(&self) -> OlympusTags<'_> {
        OlympusTags { ifd: &self.ifd }
    }

    /// The tags of the `Equipment` subdirectory (`0x2010`), or `None` when the note has none
    /// readable.
    #[must_use]
    pub fn equipment(&self) -> Option<OlympusEquipmentTags<'_>> {
        let ifd = self.subdirectory(EQUIPMENT)?;
        Some(OlympusEquipmentTags { ifd })
    }

    /// The tags of the `CameraSettings` subdirectory (`0x2020`), or `None` when the note has none
    /// readable.
    #[must_use]
    pub fn camera_settings(&self) -> Option<OlympusCameraSettingsTags<'_>> {
        let ifd = self.subdirectory(CAMERA_SETTINGS)?;
        Some(OlympusCameraSettingsTags { ifd })
    }
}

/// Reads the subdirectory a pointer entry's `value` names, in `reader`'s offset space (the note's
/// base), with the tags of its unreadable entries. As exiv2's `visitSubIfd`, only a `LONG`,
/// `SLONG` or `IFD` value names one, at its first element. `Ok(None)` when the value names none,
/// or the directory it names is not in the source.
///
/// # Errors
///
/// [`ExifError::Core`](crate::ExifError::Core) only when the source fails (an I/O-kind error).
fn read_subdirectory<S: ReadAt>(
    reader: &mut IfdReader<S>,
    value: &Value,
) -> Result<Option<(Ifd, Vec<u16>)>> {
    let at = match value {
        Value::Long(offsets) | Value::Ifd(offsets) => offsets.first().copied(),
        Value::SLong(offsets) => offsets.first().map(|&offset| offset.cast_unsigned()),
        _ => None,
    };
    let Some(at) = at else {
        return Ok(None);
    };
    let raw = match reader.read_ifd(u64::from(at)) {
        Ok(raw) => raw,
        Err(error) if error.kind() == ErrorKind::InvalidInput => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    decode_lenient(reader, &raw).map(Some)
}

/// The tags of exiv2's main Olympus table (`OlympusMakerNote::tagInfo_[]`) that an
/// [`OlympusMakerNote`] types, raw as stored. Every accessor returns `None` for an absent tag or
/// one stored in another type than exiv2's, a scalar also for a count other than one — except the
/// `LONG` scalars [`image_width`](Self::image_width) and [`image_height`](Self::image_height),
/// which also read from a `BYTE` or `SHORT` entry (as `Ifd::get_u32` does).
#[derive(Debug, Clone, Copy)]
pub struct OlympusTags<'a> {
    ifd: &'a Ifd,
}

impl<'a> OlympusTags<'a> {
    /// `BodyFirmwareVersion` (`0x0104`).
    #[must_use]
    pub fn body_firmware_version(&self) -> Option<&'a str> {
        text(self.ifd, 0x0104)
    }

    /// `SpecialMode` (`0x0200`): the whole `LONG` array (shooting mode, sequence number and
    /// panorama direction, in Olympus's bodies).
    #[must_use]
    pub fn special_mode(&self) -> Option<&'a [u32]> {
        longs(self.ifd, 0x0200)
    }

    /// `Quality` (`0x0201`): Olympus's image-quality code.
    #[must_use]
    pub fn quality(&self) -> Option<u16> {
        short(self.ifd, 0x0201)
    }

    /// `Macro` (`0x0202`): Olympus's macro-mode code.
    #[must_use]
    pub fn macro_mode(&self) -> Option<u16> {
        short(self.ifd, 0x0202)
    }

    /// `BWMode` (`0x0203`): 0 off, 1 on.
    #[must_use]
    pub fn bw_mode(&self) -> Option<u16> {
        short(self.ifd, 0x0203)
    }

    /// `DigitalZoom` (`0x0204`): the digital-zoom ratio.
    #[must_use]
    pub fn digital_zoom(&self) -> Option<Rational> {
        rational(self.ifd, 0x0204)
    }

    /// `FocalPlaneDiagonal` (`0x0205`), in millimetres.
    #[must_use]
    pub fn focal_plane_diagonal(&self) -> Option<Rational> {
        rational(self.ifd, 0x0205)
    }

    /// `CameraType` (`0x0207`): Olympus's internal model code.
    #[must_use]
    pub fn camera_type(&self) -> Option<&'a str> {
        text(self.ifd, 0x0207)
    }

    /// `CameraID` (`0x0209`).
    #[must_use]
    pub fn camera_id(&self) -> Option<&'a str> {
        text(self.ifd, 0x0209)
    }

    /// `Software` (`0x020d`).
    #[must_use]
    pub fn software(&self) -> Option<&'a str> {
        text(self.ifd, 0x020d)
    }

    /// `Firmware` (`0x0404`).
    #[must_use]
    pub fn firmware(&self) -> Option<&'a str> {
        text(self.ifd, 0x0404)
    }

    /// `ShutterSpeed` (`0x1000`): the APEX shutter-speed value, the `SRATIONAL` exactly as stored.
    #[must_use]
    pub fn shutter_speed(&self) -> Option<SRational> {
        srational(self.ifd, 0x1000)
    }

    /// `ISOSpeed` (`0x1001`): the APEX speed value, the `SRATIONAL` exactly as stored.
    #[must_use]
    pub fn iso_speed(&self) -> Option<SRational> {
        srational(self.ifd, 0x1001)
    }

    /// `ApertureValue` (`0x1002`): the APEX aperture value, the `SRATIONAL` exactly as stored.
    #[must_use]
    pub fn aperture_value(&self) -> Option<SRational> {
        srational(self.ifd, 0x1002)
    }

    /// `Brightness` (`0x1003`): the APEX brightness value, the `SRATIONAL` exactly as stored.
    #[must_use]
    pub fn brightness(&self) -> Option<SRational> {
        srational(self.ifd, 0x1003)
    }

    /// `FlashMode` (`0x1004`): Olympus's flash-mode code.
    #[must_use]
    pub fn flash_mode(&self) -> Option<u16> {
        short(self.ifd, 0x1004)
    }

    /// `SensorTemperature` (`0x1007`), signed.
    #[must_use]
    pub fn sensor_temperature(&self) -> Option<i16> {
        sshort(self.ifd, 0x1007)
    }

    /// `LensTemperature` (`0x1008`), signed.
    #[must_use]
    pub fn lens_temperature(&self) -> Option<i16> {
        sshort(self.ifd, 0x1008)
    }

    /// `FocusMode` (`0x100b`): Olympus's focus-mode code.
    #[must_use]
    pub fn focus_mode(&self) -> Option<u16> {
        short(self.ifd, 0x100b)
    }

    /// `FocusDistance` (`0x100c`): the manual focus distance.
    #[must_use]
    pub fn focus_distance(&self) -> Option<Rational> {
        rational(self.ifd, 0x100c)
    }

    /// `WhiteBalance` (`0x1015`): the whole `SHORT` array (mode and setting, in Olympus's
    /// bodies).
    #[must_use]
    pub fn white_balance(&self) -> Option<&'a [u16]> {
        shorts(self.ifd, 0x1015)
    }

    /// `RedBalance` (`0x1017`): the whole `SHORT` array.
    #[must_use]
    pub fn red_balance(&self) -> Option<&'a [u16]> {
        shorts(self.ifd, 0x1017)
    }

    /// `BlueBalance` (`0x1018`): the whole `SHORT` array.
    #[must_use]
    pub fn blue_balance(&self) -> Option<&'a [u16]> {
        shorts(self.ifd, 0x1018)
    }

    /// `SerialNumber2` (`0x101a`).
    #[must_use]
    pub fn serial_number2(&self) -> Option<&'a str> {
        text(self.ifd, 0x101a)
    }

    /// `FlashBias` (`0x1023`): flash compensation in EV, the `SRATIONAL` exactly as stored.
    #[must_use]
    pub fn flash_bias(&self) -> Option<SRational> {
        srational(self.ifd, 0x1023)
    }

    /// `Contrast` (`0x1029`): Olympus's contrast code.
    #[must_use]
    pub fn contrast(&self) -> Option<u16> {
        short(self.ifd, 0x1029)
    }

    /// `ImageWidth` (`0x102e`).
    #[must_use]
    pub fn image_width(&self) -> Option<u32> {
        self.ifd.get_u32(0x102e)
    }

    /// `ImageHeight` (`0x102f`).
    #[must_use]
    pub fn image_height(&self) -> Option<u32> {
        self.ifd.get_u32(0x102f)
    }

    /// `CompressionRatio` (`0x1034`).
    #[must_use]
    pub fn compression_ratio(&self) -> Option<Rational> {
        rational(self.ifd, 0x1034)
    }

    /// `NoiseReduction` (`0x103a`): 0 off, 1 on.
    #[must_use]
    pub fn noise_reduction(&self) -> Option<u16> {
        short(self.ifd, 0x103a)
    }
}

/// The tags of exiv2's `OlympusEq` table (`OlympusMakerNote::tagInfoEq_[]`), the `Equipment`
/// subdirectory, that an [`OlympusMakerNote`] types, raw as stored. Every accessor returns `None`
/// as for [`OlympusTags`]; the `LONG` scalars are the two firmware versions.
#[derive(Debug, Clone, Copy)]
pub struct OlympusEquipmentTags<'a> {
    ifd: &'a Ifd,
}

impl<'a> OlympusEquipmentTags<'a> {
    /// `EquipmentVersion` (`0x0000`): the whole `UNDEFINED` value (four ASCII digits, such as
    /// `b"0100"`).
    #[must_use]
    pub fn equipment_version(&self) -> Option<&'a [u8]> {
        undefined(self.ifd, 0x0000)
    }

    /// `CameraType` (`0x0100`): Olympus's internal model code.
    #[must_use]
    pub fn camera_type(&self) -> Option<&'a str> {
        text(self.ifd, 0x0100)
    }

    /// `SerialNumber` (`0x0101`): the body's serial number.
    #[must_use]
    pub fn serial_number(&self) -> Option<&'a str> {
        text(self.ifd, 0x0101)
    }

    /// `InternalSerialNumber` (`0x0102`).
    #[must_use]
    pub fn internal_serial_number(&self) -> Option<&'a str> {
        text(self.ifd, 0x0102)
    }

    /// `FocalPlaneDiagonal` (`0x0103`), in millimetres.
    #[must_use]
    pub fn focal_plane_diagonal(&self) -> Option<Rational> {
        rational(self.ifd, 0x0103)
    }

    /// `BodyFirmwareVersion` (`0x0104`).
    #[must_use]
    pub fn body_firmware_version(&self) -> Option<u32> {
        self.ifd.get_u32(0x0104)
    }

    /// `LensType` (`0x0201`): the whole `BYTE` array (make, model and sub-model, in six bytes).
    #[must_use]
    pub fn lens_type(&self) -> Option<&'a [u8]> {
        bytes(self.ifd, 0x0201)
    }

    /// `LensSerialNumber` (`0x0202`).
    #[must_use]
    pub fn lens_serial_number(&self) -> Option<&'a str> {
        text(self.ifd, 0x0202)
    }

    /// `LensModel` (`0x0203`).
    #[must_use]
    pub fn lens_model(&self) -> Option<&'a str> {
        text(self.ifd, 0x0203)
    }

    /// `LensFirmwareVersion` (`0x0204`).
    #[must_use]
    pub fn lens_firmware_version(&self) -> Option<u32> {
        self.ifd.get_u32(0x0204)
    }

    /// `MaxApertureAtMinFocal` (`0x0205`): Olympus's encoded f-number.
    #[must_use]
    pub fn max_aperture_at_min_focal(&self) -> Option<u16> {
        short(self.ifd, 0x0205)
    }

    /// `MaxApertureAtMaxFocal` (`0x0206`): Olympus's encoded f-number.
    #[must_use]
    pub fn max_aperture_at_max_focal(&self) -> Option<u16> {
        short(self.ifd, 0x0206)
    }

    /// `MinFocalLength` (`0x0207`), in millimetres.
    #[must_use]
    pub fn min_focal_length(&self) -> Option<u16> {
        short(self.ifd, 0x0207)
    }

    /// `MaxFocalLength` (`0x0208`), in millimetres.
    #[must_use]
    pub fn max_focal_length(&self) -> Option<u16> {
        short(self.ifd, 0x0208)
    }

    /// `MaxApertureAtCurrentFocal` (`0x020a`): Olympus's encoded f-number.
    #[must_use]
    pub fn max_aperture_at_current_focal(&self) -> Option<u16> {
        short(self.ifd, 0x020a)
    }

    /// `LensProperties` (`0x020b`).
    #[must_use]
    pub fn lens_properties(&self) -> Option<u16> {
        short(self.ifd, 0x020b)
    }

    /// `Extender` (`0x0301`): the whole `BYTE` array, in `LensType`'s layout.
    #[must_use]
    pub fn extender(&self) -> Option<&'a [u8]> {
        bytes(self.ifd, 0x0301)
    }

    /// `FlashType` (`0x1000`): Olympus's flash-type code.
    #[must_use]
    pub fn flash_type(&self) -> Option<u16> {
        short(self.ifd, 0x1000)
    }

    /// `FlashModel` (`0x1001`): Olympus's flash-model code.
    #[must_use]
    pub fn flash_model(&self) -> Option<u16> {
        short(self.ifd, 0x1001)
    }
}

/// The tags of exiv2's `OlympusCs` table (`OlympusMakerNote::tagInfoCs_[]`), the
/// `CameraSettings` subdirectory, that an [`OlympusMakerNote`] types, raw as stored. Every
/// accessor returns `None` as for [`OlympusTags`]; the `LONG` scalars are
/// [`preview_image_valid`](Self::preview_image_valid) and
/// [`image_stabilization`](Self::image_stabilization).
#[derive(Debug, Clone, Copy)]
pub struct OlympusCameraSettingsTags<'a> {
    ifd: &'a Ifd,
}

impl<'a> OlympusCameraSettingsTags<'a> {
    /// `CameraSettingsVersion` (`0x0000`): the whole `UNDEFINED` value (four ASCII digits).
    #[must_use]
    pub fn camera_settings_version(&self) -> Option<&'a [u8]> {
        undefined(self.ifd, 0x0000)
    }

    /// `PreviewImageValid` (`0x0100`): 0 no, 1 yes.
    #[must_use]
    pub fn preview_image_valid(&self) -> Option<u32> {
        self.ifd.get_u32(0x0100)
    }

    /// `ExposureMode` (`0x0200`): Olympus's exposure-mode code.
    #[must_use]
    pub fn exposure_mode(&self) -> Option<u16> {
        short(self.ifd, 0x0200)
    }

    /// `AELock` (`0x0201`): 0 off, 1 on.
    #[must_use]
    pub fn ae_lock(&self) -> Option<u16> {
        short(self.ifd, 0x0201)
    }

    /// `MeteringMode` (`0x0202`): Olympus's metering-mode code.
    #[must_use]
    pub fn metering_mode(&self) -> Option<u16> {
        short(self.ifd, 0x0202)
    }

    /// `ExposureShift` (`0x0203`), in EV, the `SRATIONAL` exactly as stored.
    #[must_use]
    pub fn exposure_shift(&self) -> Option<SRational> {
        srational(self.ifd, 0x0203)
    }

    /// `MacroMode` (`0x0300`): Olympus's macro-mode code.
    #[must_use]
    pub fn macro_mode(&self) -> Option<u16> {
        short(self.ifd, 0x0300)
    }

    /// `FocusMode` (`0x0301`): the whole `SHORT` array (mode, then a bit field of AF options).
    #[must_use]
    pub fn focus_mode(&self) -> Option<&'a [u16]> {
        shorts(self.ifd, 0x0301)
    }

    /// `FocusProcess` (`0x0302`): the whole `SHORT` array.
    #[must_use]
    pub fn focus_process(&self) -> Option<&'a [u16]> {
        shorts(self.ifd, 0x0302)
    }

    /// `AFSearch` (`0x0303`): 0 not ready, 1 ready.
    #[must_use]
    pub fn af_search(&self) -> Option<u16> {
        short(self.ifd, 0x0303)
    }

    /// `FlashMode` (`0x0400`): Olympus's flash-mode bit field.
    #[must_use]
    pub fn flash_mode(&self) -> Option<u16> {
        short(self.ifd, 0x0400)
    }

    /// `FlashExposureComp` (`0x0401`), in EV, the `SRATIONAL` exactly as stored.
    #[must_use]
    pub fn flash_exposure_comp(&self) -> Option<SRational> {
        srational(self.ifd, 0x0401)
    }

    /// `WhiteBalance` (`0x0500`): Olympus's white-balance code.
    #[must_use]
    pub fn white_balance(&self) -> Option<u16> {
        short(self.ifd, 0x0500)
    }

    /// `WhiteBalanceTemperature` (`0x0501`), in kelvin.
    #[must_use]
    pub fn white_balance_temperature(&self) -> Option<u16> {
        short(self.ifd, 0x0501)
    }

    /// `CustomSaturation` (`0x0503`): the whole `SSHORT` array (value, minimum, maximum).
    #[must_use]
    pub fn custom_saturation(&self) -> Option<&'a [i16]> {
        sshorts(self.ifd, 0x0503)
    }

    /// `ContrastSetting` (`0x0505`): the whole `SSHORT` array (value, minimum, maximum).
    #[must_use]
    pub fn contrast_setting(&self) -> Option<&'a [i16]> {
        sshorts(self.ifd, 0x0505)
    }

    /// `SharpnessSetting` (`0x0506`): the whole `SSHORT` array (value, minimum, maximum).
    #[must_use]
    pub fn sharpness_setting(&self) -> Option<&'a [i16]> {
        sshorts(self.ifd, 0x0506)
    }

    /// `ColorSpace` (`0x0507`): 0 sRGB, 1 Adobe RGB, 2 Pro Photo RGB.
    #[must_use]
    pub fn color_space(&self) -> Option<u16> {
        short(self.ifd, 0x0507)
    }

    /// `SceneMode` (`0x0509`): Olympus's scene-mode code.
    #[must_use]
    pub fn scene_mode(&self) -> Option<u16> {
        short(self.ifd, 0x0509)
    }

    /// `NoiseReduction` (`0x050a`): Olympus's noise-reduction bit field.
    #[must_use]
    pub fn noise_reduction(&self) -> Option<u16> {
        short(self.ifd, 0x050a)
    }

    /// `DistortionCorrection` (`0x050b`): 0 off, 1 on.
    #[must_use]
    pub fn distortion_correction(&self) -> Option<u16> {
        short(self.ifd, 0x050b)
    }

    /// `ShadingCompensation` (`0x050c`): 0 off, 1 on.
    #[must_use]
    pub fn shading_compensation(&self) -> Option<u16> {
        short(self.ifd, 0x050c)
    }

    /// `Gradation` (`0x050f`): the whole `SSHORT` array.
    #[must_use]
    pub fn gradation(&self) -> Option<&'a [i16]> {
        sshorts(self.ifd, 0x050f)
    }

    /// `PictureMode` (`0x0520`): the whole `SHORT` array.
    #[must_use]
    pub fn picture_mode(&self) -> Option<&'a [u16]> {
        shorts(self.ifd, 0x0520)
    }

    /// `ArtFilter` (`0x0529`): the whole `SHORT` array.
    #[must_use]
    pub fn art_filter(&self) -> Option<&'a [u16]> {
        shorts(self.ifd, 0x0529)
    }

    /// `DriveMode` (`0x0600`): the whole `SHORT` array.
    #[must_use]
    pub fn drive_mode(&self) -> Option<&'a [u16]> {
        shorts(self.ifd, 0x0600)
    }

    /// `Quality` (`0x0603`): Olympus's image-quality code.
    #[must_use]
    pub fn quality(&self) -> Option<u16> {
        short(self.ifd, 0x0603)
    }

    /// `ImageStabilization` (`0x0604`): Olympus's image-stabilisation code.
    #[must_use]
    pub fn image_stabilization(&self) -> Option<u32> {
        self.ifd.get_u32(0x0604)
    }
}

fn undefined(ifd: &Ifd, tag: u16) -> Option<&[u8]> {
    match ifd.get(tag)? {
        Value::Undefined(values) => Some(values),
        _ => None,
    }
}

fn bytes(ifd: &Ifd, tag: u16) -> Option<&[u8]> {
    match ifd.get(tag)? {
        Value::Byte(values) => Some(values),
        _ => None,
    }
}

fn shorts(ifd: &Ifd, tag: u16) -> Option<&[u16]> {
    match ifd.get(tag)? {
        Value::Short(values) => Some(values),
        _ => None,
    }
}

fn short(ifd: &Ifd, tag: u16) -> Option<u16> {
    single(shorts(ifd, tag)?)
}

fn sshorts(ifd: &Ifd, tag: u16) -> Option<&[i16]> {
    match ifd.get(tag)? {
        Value::SShort(values) => Some(values),
        _ => None,
    }
}

fn sshort(ifd: &Ifd, tag: u16) -> Option<i16> {
    single(sshorts(ifd, tag)?)
}

fn longs(ifd: &Ifd, tag: u16) -> Option<&[u32]> {
    match ifd.get(tag)? {
        Value::Long(values) => Some(values),
        _ => None,
    }
}

fn rational(ifd: &Ifd, tag: u16) -> Option<Rational> {
    match ifd.get(tag)? {
        Value::Rational(values) => single(values).map(Rational::from),
        _ => None,
    }
}

fn srational(ifd: &Ifd, tag: u16) -> Option<SRational> {
    match ifd.get(tag)? {
        Value::SRational(values) => single(values).map(SRational::from),
        _ => None,
    }
}

#[cfg(test)]
mod tests;

# Olympus and OM System MakerNote (not a specification; issue #982)

Olympus (now OM Digital Solutions) has never published the layout of its `MakerNote` (`0x927C`)
payload. This directory stakes what `gamut-exif`'s Olympus view (`gamut_exif::OlympusMakerNote`)
is held to, before any tag is decoded, as the parent table in
[`../README.md`](../README.md#makernote-dialects-not-a-specification-issue-418) asks of every
vendor.

## Sources

- **exiv2** — `third_party/exiv2/src/olympusmn_int.cpp` at the pinned submodule commit
  `2cd987a731236037b6b78cbff897d08685a8ef49`: the tables `OlympusMakerNote::tagInfo_[]` (from
  line 104, the note's own IFD), `tagInfoEq_[]` (from line 584, the `Equipment` subdirectory) and
  `tagInfoCs_[]` (from line 457, the `CameraSettings` subdirectory) name each tag and the type
  exiv2 expects. `third_party/exiv2/src/tags_int.cpp` lines 127–144 name the groups: `Olympus`
  (an `Olympus1` note) and `Olympus2` (an `Olympus2` or `OmSystem` note) share the first table, and
  the subdirectories are `OlympusEq`, `OlympusCs`, `OlympusRd`, `OlympusRd2`, `OlympusIp`,
  `OlympusFi`, `OlympusFe1`–`OlympusFe9` and `OlympusRi`. The keys are therefore
  `Exif.Olympus.*`, `Exif.Olympus2.*`, `Exif.OlympusEq.*`, `Exif.OlympusCs.*`, … The same exiv2 is
  what `tooling/exiv2-oracle` builds, so it is both the written source and the differential
  oracle: its `exif_get` reads any of those keys.
- **exiv2's dispatch** — `third_party/exiv2/src/makernote_int.cpp`: line 115 registers `OLYMPUS`
  with `newOlympusMn` (line 659) and line 116 `OM Digital` with `newOMSystemMn` (line 688).
  `newOlympusMn` picks `OMSystemMnHeader` for a note opening `OM SYSTEM\0\0\0II` (the IFD at byte
  16), `Olympus2MnHeader` for one opening `OLYMPUS\0II` (the IFD at byte 12), and
  `OlympusMnHeader` otherwise (`OLYMP\0`, the IFD at byte 8). The two newer headers count value
  offsets from the note's start (`baseOffset` returns `mnOffset`, lines 230 and 266); the oldest
  counts them from the outer TIFF header. These are the three Olympus rows of the parent table,
  which `MakerNoteLayout::detect` resolves; where it reads the `II`/`MM` mark that exiv2 ignores
  is recorded there.
- **exiv2's subdirectories** — `third_party/exiv2/src/tiffimage_int.cpp` lines 1601–1616 read the
  `Olympus2` entries `0x2010`, `0x2020`, `0x2030`, `0x2031`, `0x2040`, `0x2050`, `0x2100`–`0x2900`
  (in steps of `0x100`) and `0x3000` as sub-IFDs (`newTiffSubIfd`), and line 1596 reads every
  `Olympus` (type 1) entry, those numbers included, as a plain entry. `TiffReader::visitSubIfd`
  (`third_party/exiv2/src/tiffvisitor_int.cpp` from line 1139) follows such an entry only when it
  is a `LONG`, `SLONG` or `IFD` with at least one value, and reads the directory at that value
  counted from the note's offset base. Lines 1593–1594 and 1599–1600 split `0x0001` and `0x0003`
  into Minolta binary arrays in both groups, so exiv2 holds no plain entry for them.
- **ExifTool** — `lib/Image/ExifTool/Olympus.pm` (not vendored; the tag tables are published at
  <https://exiftool.org/TagNames/Olympus.html>). Used only to cross-read the value counts the
  bodies write where exiv2 types a tag with count `-1`; no tag here depends on it alone.

## What the view decodes

The view reads all three dialects. It keeps every entry of the note's IFD as a `gamut_ifd::Value`
(`OlympusMakerNote::ifd`), so any tag is reachable by number, and names the dialect it read
(`OlympusMakerNote::dialect`). For an `Olympus2` or `OmSystem` note it also reads each of the
sixteen subdirectories above that the note carries, in the note's byte order and offset space
(`OlympusMakerNote::subdirectory`). An `Olympus1` note's entries at those numbers stay plain
entries, as exiv2 reads them.

The typed accessors come in three sets:

- **`OlympusTags`** (`OlympusMakerNote::tags`) for the note's own IFD, in every dialect.
- **`OlympusEquipmentTags`** (`OlympusMakerNote::equipment`) for the `Equipment` subdirectory
  (`0x2010`).
- **`OlympusCameraSettingsTags`** (`OlympusMakerNote::camera_settings`) for the `CameraSettings`
  subdirectory (`0x2020`).

Each accessor is checked against exiv2 tag by tag in `crates/gamut-exif/tests/oracle_olympus.rs`.

### `OlympusTags`

| Tag | exiv2 key (`Exif.Olympus.` / `Exif.Olympus2.` +) | exiv2 type (`olympusmn_int.cpp`) | Accessor |
| --- | --- | --- | --- |
| `0x0104` | `BodyFirmwareVersion` | `asciiString` (line 112) | `body_firmware_version` |
| `0x0200` | `SpecialMode` | `unsignedLong` (line 114) | `special_mode` (array) |
| `0x0201` | `Quality` | `unsignedShort` (line 116) | `quality` |
| `0x0202` | `Macro` | `unsignedShort` (line 118) | `macro_mode` |
| `0x0203` | `BWMode` | `unsignedShort` (line 120) | `bw_mode` |
| `0x0204` | `DigitalZoom` | `unsignedRational` (line 122) | `digital_zoom` |
| `0x0205` | `FocalPlaneDiagonal` | `unsignedRational` (line 124) | `focal_plane_diagonal` |
| `0x0207` | `CameraType` | `asciiString` (line 128) | `camera_type` |
| `0x0209` | `CameraID` | `asciiString` (line 132) | `camera_id` |
| `0x020d` | `Software` | `asciiString` (line 138) | `software` |
| `0x0404` | `Firmware` | `asciiString` (line 154) | `firmware` |
| `0x1000` | `ShutterSpeed` | `signedRational` (line 162) | `shutter_speed` |
| `0x1001` | `ISOSpeed` | `signedRational` (line 164) | `iso_speed` |
| `0x1002` | `ApertureValue` | `signedRational` (line 166) | `aperture_value` |
| `0x1003` | `Brightness` | `signedRational` (line 168) | `brightness` |
| `0x1004` | `FlashMode` | `unsignedShort` (line 170) | `flash_mode` |
| `0x1007` | `SensorTemperature` | `signedShort` (line 176) | `sensor_temperature` |
| `0x1008` | `LensTemperature` | `signedShort` (line 178) | `lens_temperature` |
| `0x100b` | `FocusMode` | `unsignedShort` (line 184) | `focus_mode` |
| `0x100c` | `FocusDistance` | `unsignedRational` (line 186) | `focus_distance` |
| `0x1015` | `WhiteBalance` | `unsignedShort` (line 202) | `white_balance` (array) |
| `0x1017` | `RedBalance` | `unsignedShort` (line 205) | `red_balance` (array) |
| `0x1018` | `BlueBalance` | `unsignedShort` (line 207) | `blue_balance` (array) |
| `0x101a` | `SerialNumber2` | `asciiString` (line 211) | `serial_number2` |
| `0x1023` | `FlashBias` | `signedRational` (line 221) | `flash_bias` |
| `0x1029` | `Contrast` | `unsignedShort` (line 231) | `contrast` |
| `0x102e` | `ImageWidth` | `unsignedLong` (line 241) | `image_width` |
| `0x102f` | `ImageHeight` | `unsignedLong` (line 243) | `image_height` |
| `0x1034` | `CompressionRatio` | `unsignedRational` (line 249) | `compression_ratio` |
| `0x103a` | `NoiseReduction` | `unsignedShort` (line 259) | `noise_reduction` |

### `OlympusEquipmentTags`

| Tag | exiv2 key (`Exif.OlympusEq.` +) | exiv2 type (`olympusmn_int.cpp`) | Accessor |
| --- | --- | --- | --- |
| `0x0000` | `EquipmentVersion` | `undefined` (line 585) | `equipment_version` |
| `0x0100` | `CameraType` | `asciiString` (line 587) | `camera_type` |
| `0x0101` | `SerialNumber` | `asciiString` (line 589) | `serial_number` |
| `0x0102` | `InternalSerialNumber` | `asciiString` (line 591) | `internal_serial_number` |
| `0x0103` | `FocalPlaneDiagonal` | `unsignedRational` (line 593) | `focal_plane_diagonal` |
| `0x0104` | `BodyFirmwareVersion` | `unsignedLong` (line 595) | `body_firmware_version` |
| `0x0201` | `LensType` | `unsignedByte` (line 597) | `lens_type` (array) |
| `0x0202` | `LensSerialNumber` | `asciiString` (line 599) | `lens_serial_number` |
| `0x0203` | `LensModel` | `asciiString` (line 601) | `lens_model` |
| `0x0204` | `LensFirmwareVersion` | `unsignedLong` (line 603) | `lens_firmware_version` |
| `0x0205` | `MaxApertureAtMinFocal` | `unsignedShort` (line 605) | `max_aperture_at_min_focal` |
| `0x0206` | `MaxApertureAtMaxFocal` | `unsignedShort` (line 607) | `max_aperture_at_max_focal` |
| `0x0207` | `MinFocalLength` | `unsignedShort` (line 609) | `min_focal_length` |
| `0x0208` | `MaxFocalLength` | `unsignedShort` (line 611) | `max_focal_length` |
| `0x020a` | `MaxApertureAtCurrentFocal` | `unsignedShort` (line 613) | `max_aperture_at_current_focal` |
| `0x020b` | `LensProperties` | `unsignedShort` (line 615) | `lens_properties` |
| `0x0301` | `Extender` | `unsignedByte` (line 617) | `extender` (array) |
| `0x1000` | `FlashType` | `unsignedShort` (line 627) | `flash_type` |
| `0x1001` | `FlashModel` | `unsignedShort` (line 629) | `flash_model` |

### `OlympusCameraSettingsTags`

| Tag | exiv2 key (`Exif.OlympusCs.` +) | exiv2 type (`olympusmn_int.cpp`) | Accessor |
| --- | --- | --- | --- |
| `0x0000` | `CameraSettingsVersion` | `undefined` (line 458) | `camera_settings_version` |
| `0x0100` | `PreviewImageValid` | `unsignedLong` (line 460) | `preview_image_valid` |
| `0x0200` | `ExposureMode` | `unsignedShort` (line 466) | `exposure_mode` |
| `0x0201` | `AELock` | `unsignedShort` (line 468) | `ae_lock` |
| `0x0202` | `MeteringMode` | `unsignedShort` (line 470) | `metering_mode` |
| `0x0203` | `ExposureShift` | `signedRational` (line 472) | `exposure_shift` |
| `0x0300` | `MacroMode` | `unsignedShort` (line 474) | `macro_mode` |
| `0x0301` | `FocusMode` | `unsignedShort` (line 476) | `focus_mode` (array) |
| `0x0302` | `FocusProcess` | `unsignedShort` (line 478) | `focus_process` (array) |
| `0x0303` | `AFSearch` | `unsignedShort` (line 480) | `af_search` |
| `0x0400` | `FlashMode` | `unsignedShort` (line 488) | `flash_mode` |
| `0x0401` | `FlashExposureComp` | `signedRational` (line 490) | `flash_exposure_comp` |
| `0x0500` | `WhiteBalance` | `unsignedShort` (line 500) | `white_balance` |
| `0x0501` | `WhiteBalanceTemperature` | `unsignedShort` (line 502) | `white_balance_temperature` |
| `0x0503` | `CustomSaturation` | `signedShort` (line 506) | `custom_saturation` (array) |
| `0x0505` | `ContrastSetting` | `signedShort` (line 510) | `contrast_setting` (array) |
| `0x0506` | `SharpnessSetting` | `signedShort` (line 512) | `sharpness_setting` (array) |
| `0x0507` | `ColorSpace` | `unsignedShort` (line 514) | `color_space` |
| `0x0509` | `SceneMode` | `unsignedShort` (line 516) | `scene_mode` |
| `0x050a` | `NoiseReduction` | `unsignedShort` (line 518) | `noise_reduction` |
| `0x050b` | `DistortionCorrection` | `unsignedShort` (line 520) | `distortion_correction` |
| `0x050c` | `ShadingCompensation` | `unsignedShort` (line 522) | `shading_compensation` |
| `0x050f` | `Gradation` | `signedShort` (line 526) | `gradation` (array) |
| `0x0520` | `PictureMode` | `unsignedShort` (line 528) | `picture_mode` (array) |
| `0x0529` | `ArtFilter` | `unsignedShort` (line 544) | `art_filter` (array) |
| `0x0600` | `DriveMode` | `unsignedShort` (line 548) | `drive_mode` (array) |
| `0x0603` | `Quality` | `unsignedShort` (line 552) | `quality` |
| `0x0604` | `ImageStabilization` | `unsignedLong` (line 554) | `image_stabilization` |

Notes on reading them:

- **Types.** A `LONG` scalar accessor (`image_width`, `image_height`, the firmware versions,
  `preview_image_valid`, `image_stabilization`) accepts any unsigned integer type with a count of
  one, as `Ifd::get_u32` does; every other accessor returns its value only when the entry has
  exiv2's type (and, for a scalar, a count of one). Anything else reads as `None` and stays in
  `ifd()` or `subdirectory()`. Rationals are the raw numerator/denominator pairs, not floats.
- **Arrays.** exiv2 types every Olympus tag with count `-1`. The accessors marked *(array)* return
  the whole value because the bodies write several values there (ExifTool: `SpecialMode` three
  `LONG`s, `WhiteBalance`, `RedBalance`, `BlueBalance`, `FocusMode`, `FocusProcess` and
  `PictureMode` two `SHORT`s, `CustomSaturation`, `ContrastSetting`, `SharpnessSetting` and
  `Gradation` three or more `SSHORT`s, `ArtFilter` four `SHORT`s, `DriveMode` two to five,
  `LensType` and `Extender` six `BYTE`s); the view does not enforce a count on them. The rest are
  scalars and need a count of one.
- **Text** fields return the text before the first NUL, which is what exiv2 reports; the raw value
  with any padding stays in `ifd()`. As for Canon (`../canon/README.md`), stale non-UTF-8 bytes in
  that padding do not hide the text, and text that is itself not UTF-8 reads as `None` where exiv2
  still reports its bytes.
- **Offsets.** An `Olympus2` or `OmSystem` note's offsets, its subdirectories' included, count
  from the note's start, so `MakerNote::olympus` reads it completely from the note's own bytes. An
  `Olympus1` note's are file-absolute: a view built from the note's bytes alone can read only
  values that lie inside the note itself, while `OlympusMakerNote::read` reads through the whole
  TIFF stream, as exiv2 does.
- **Subdirectories.** A subdirectory entry is followed when it is a `LONG`, `SLONG` or `IFD` with
  at least one value, at its first value, as `visitSubIfd` does; exiv2 also reads the further
  values of a multi-valued pointer, as numbered groups, which the view does not. A subdirectory
  entry of any other shape, or one whose directory cannot be read, is named among
  `unreadable_tags`, and its raw value stays in `ifd()`.

## Decisions

- **Olympus 1 notes have no subdirectories.** exiv2 reads an `Olympus1` note's `0x2010`… entries
  as plain values (`tiffimage_int.cpp` line 1596), so there is nothing to hold a subdirectory
  reading to; ExifTool, which does read some of them, is not the oracle here. Their raw values stay
  in `ifd()`.
- **The `II` mark only, in the differential test.** exiv2 recognises an `Olympus2` or `OmSystem`
  note only with an `II` mark and then reads the note in the outer stream's byte order. The
  oracle test therefore places those notes, `II`, in a little-endian stream; a `MM` note, which
  exiv2 cannot read, and an `II` note in a big-endian stream, which exiv2 reads in the wrong order,
  are checked only against the view's own unit tests.

Not decoded, and not promised: the interpretation of any value (exiv2's `exif_print` names
`Quality`, `LensType` and the `CameraSettings` codes; the view returns the numbers), the Minolta
binary arrays exiv2 splits from `0x0001` and `0x0003`, the typed contents of the
`RawDevelopment`, `RawDevelopment2`, `ImageProcessing`, `FocusInfo`, `FaceDetect` and `RawInfo`
subdirectories (read, and reachable by tag number through `subdirectory()`), the preview image
`PreviewImageStart`/`PreviewImageLength` point at, and the untyped tags of all three tables.

# Minolta MakerNote (not a specification; issue #988)

Minolta (later Konica Minolta) has never published the layout of its `MakerNote` (`0x927C`)
payload. This directory stakes what `gamut-exif`'s Minolta view (`gamut_exif::MinoltaMakerNote`)
is held to, before any tag is decoded, as the parent table in
[`../README.md`](../README.md#makernote-dialects-not-a-specification-issue-418) asks of every
vendor.

## Sources

- **exiv2** — `third_party/exiv2/src/minoltamn_int.cpp` at the pinned submodule commit
  `2cd987a731236037b6b78cbff897d08685a8ef49`: the `MinoltaMakerNote::tagInfo_[]` table (lines
  44–119) names each tag of the note and the type exiv2 expects; `tags_int.cpp` line 87 maps it to
  the `Minolta` group. The same exiv2 is what `tooling/exiv2-oracle` builds, so it is both the
  written source and the differential oracle: its `exif_get` reads any `Exif.Minolta.*` key.
- **exiv2's dispatch** — `third_party/exiv2/src/makernote_int.cpp`: lines 112–113 register a
  `Make` starting `KONICA MINOLTA` or `Minolta` with `newIfdMn` (line 647), which needs at least
  a one-entry IFD (14 bytes) and builds a bare IFD at byte 0, in the outer byte order, with value
  offsets from the outer TIFF header. The IFD's next-IFD pointer is ignored
  (`tiffimage_int.cpp` line 1930). This is the `Minolta` row of the parent table, which
  `MakerNoteLayout::detect` resolves (the `Minolta` dialect).
- **exiv2's binary arrays** — `third_party/exiv2/src/tiffimage_int.cpp` lines 896–951 and
  1923–1937: exiv2 splits four of the note's tags into element groups instead of reporting them
  as `Exif.Minolta.*` entries — `CameraSettingsStdOld` (`0x0001`, group `MinoltaCsOld`) and
  `CameraSettingsStdNew` (`0x0003`, `MinoltaCsNew`) into big-endian `LONG` elements,
  `CameraSettings7D` (`0x0004`, `MinoltaCs7D`) and `CameraSettings5D` (`0x0114`, `MinoltaCs5D`)
  into big-endian `SHORT` elements, a few of them `SSHORT` (`MinoltaCs7D` elements `0x001e` and
  `0x003f`, `MinoltaCs5D` element `0x0049`). Element *n* is the *n*-th element-sized slice of the
  value; `tags_int.cpp` lines 88–91 name the groups.
- **ExifTool** — `lib/Image/ExifTool/Minolta.pm` (not vendored; the tag table is published at
  <https://exiftool.org/TagNames/Minolta.html>). Used only to cross-read the meaning of a tag
  exiv2 leaves unnamed (see `0x0103` below); no tag here depends on it alone.

## What the view decodes

The view keeps every entry of the note's IFD as a `gamut_ifd::Value`
(`MinoltaMakerNote::ifd`), so any tag is reachable by number. Typed accessors cover twenty-seven
of the twenty-eight tags of exiv2's `Minolta` table; each is checked against exiv2 tag by tag in
`crates/gamut-exif/tests/oracle_minolta.rs`.

| Tag | exiv2 key (`Exif.Minolta.` +) | exiv2 type (`minoltamn_int.cpp`) | Accessor |
| --- | --- | --- | --- |
| `0x0000` | `Version` | `undefined` (line 46) | `version` |
| `0x0001` | `CameraSettingsStdOld` | `undefined` (line 49), split | `camera_settings_std_old` |
| `0x0003` | `CameraSettingsStdNew` | `undefined` (line 52), split | `camera_settings_std_new` |
| `0x0004` | `CameraSettings7D` | `undefined` (line 54), split | `camera_settings_7d` |
| `0x0018` | `ImageStabilizationData` | `undefined` (line 56) | `image_stabilization_data` |
| `0x0020` | `WBInfoA100` | `undefined` (line 60) | `wb_info_a100` |
| `0x0040` | `CompressedImageSize` | `unsignedLong` (line 63) | `compressed_image_size` |
| `0x0081` | `Thumbnail` | `undefined` (line 65) | `thumbnail` |
| `0x0088` | `ThumbnailOffset` | `unsignedLong` (line 67) | `thumbnail_offset` |
| `0x0089` | `ThumbnailLength` | `unsignedLong` (line 69) | `thumbnail_length` |
| `0x0100` | `SceneMode` | `unsignedLong` (line 70) | `scene_mode` |
| `0x0101` | `ColorMode` | `unsignedLong` (line 74) | `color_mode` |
| `0x0102` | `Quality` | `unsignedLong` (line 77) | `quality` |
| `0x0104` | `FlashExposureComp` | `signedRational` (line 85) | `flash_exposure_comp` |
| `0x0105` | `Teleconverter` | `unsignedLong` (line 87) | `teleconverter` |
| `0x0107` | `ImageStabilization` | `unsignedLong` (line 89) | `image_stabilization` |
| `0x0109` | `RawAndJpgRecording` | `unsignedLong` (line 91) | `raw_and_jpg_recording` |
| `0x010a` | `ZoneMatching` | `unsignedLong` (line 93) | `zone_matching` |
| `0x010b` | `ColorTemperature` | `unsignedLong` (line 95) | `color_temperature` |
| `0x010c` | `LensID` | `unsignedLong` (line 96) | `lens_id` |
| `0x0111` | `ColorCompensationFilter` | `unsignedLong` (line 100) | `color_compensation_filter` |
| `0x0112` | `WhiteBalanceFineTune` | `unsignedLong` (line 102) | `white_balance_fine_tune` |
| `0x0113` | `ImageStabilizationA100` | `unsignedLong` (line 104) | `image_stabilization_a100` |
| `0x0114` | `CameraSettings5D` | `undefined` (line 108), split | `camera_settings_5d` |
| `0x0115` | `WhiteBalance` | `unsignedLong` (line 111) | `white_balance` |
| `0x0e00` | `PrintIM` | `undefined` (line 113) | `print_im` |
| `0x0f00` | `CameraSettingsZ1` | `undefined` (line 115) | `camera_settings_z1` |

Notes on reading them:

- **Types.** A numeric accessor returns its value only when the entry has exiv2's type and a count
  of one; anything else reads as `None` and stays in `ifd()`. `ColorCompensationFilter` and
  `WhiteBalanceFineTune` hold signed quantities (ExifTool reads them as `int32s`), but exiv2 types
  them `unsignedLong` and the view returns them as stored, a negative value as its two's-complement
  `u32`.
- **Octet tags.** The tags exiv2 types `undefined` come back whole, as stored, from an `UNDEFINED`
  *or* a `BYTE` entry, which exiv2 reports alike (the bytes as decimals). They are not
  interpreted: `Version` is a short version string exiv2 describes as `MLT0` without a NUL,
  `Thumbnail` an embedded JPEG and `PrintIM` the Epson PRINT Image Matching block.
- **Camera settings.** The four tags exiv2 splits (marked *split* above) come back as their raw
  octets, the elements not decoded. exiv2 reports no `Exif.Minolta.*` key for them, only their
  elements, so the oracle test holds each returned octet string to exiv2's elements: every
  element of `MinoltaCsOld`/`MinoltaCsNew` as the big-endian `u32` at its slice, of
  `MinoltaCs7D`/`MinoltaCs5D` as the big-endian `u16` (`i16` for the three signed elements) at
  its slice. These arrays are big-endian whatever the outer stream's order.
- **`0x0103`** is in exiv2's table with no name (`Exif.Minolta.0x0103`, "Unknown"; ExifTool reads
  it as the image size on some models and the quality on others) and is left untyped: it is
  reachable through `ifd()`.
- **`ThumbnailOffset`** is a value offset from the TIFF header, as exiv2 reads it (its
  `newTiffThumbData` locates the JPEG with `ThumbnailLength`); the view returns the number and
  does not follow it.
- **Byte order.** The note has no mark: its IFD inherits the outer stream's order.
- **Offsets** are file-absolute. A view built from the note's bytes alone (`MakerNote::minolta`)
  reads only the values that lie inside the note itself; `MinoltaMakerNote::read` reads through
  the whole TIFF stream, as exiv2 does.
- **`Make`.** exiv2 routes only a `Make` that starts `KONICA MINOLTA` or `Minolta`;
  `MakerNoteVendor::detect` routes any `Make` that contains `MINOLTA` in any case.
- **The next-IFD pointer is required**, as for every dialect but the three the parent table
  marks: a note cut inside its 4-byte pointer is an error from `MakerNote::minolta`, where exiv2
  warns and keeps the entries. Read through the whole stream (`MinoltaMakerNote::read`), the four
  bytes after such a note complete the IFD, as they do for exiv2.

Not decoded, and not promised: the interpretation of any value (exiv2's `exif_print` names the
codes, prints `LensID` as a lens name and `FlashExposureComp` in EV; the view returns the numbers),
the elements of the four camera-settings arrays, the JPEG `ThumbnailOffset`/`ThumbnailLength`
locate, `0x0103`, and the tags ExifTool adds beyond exiv2's table (reachable through `ifd()`).
A Sony body's Minolta-format note (`Exif.SonyMinolta.*`) is the Sony view's, not this one.

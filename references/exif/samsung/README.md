# Samsung MakerNote (not a specification; issue #985)

Samsung has never published the layout of its `MakerNote` (`0x927C`) payload. This directory
stakes what `gamut-exif`'s Samsung view (`gamut_exif::SamsungMakerNote`) is held to, before any
tag is decoded, as the parent table in
[`../README.md`](../README.md#makernote-dialects-not-a-specification-issue-418) asks of every
vendor.

## Sources

- **exiv2** — `third_party/exiv2/src/samsungmn_int.cpp` at the pinned submodule commit
  `2cd987a731236037b6b78cbff897d08685a8ef49`: the `Samsung2MakerNote::tagInfo_[]` table (from
  line 70) names each tag of the note's IFD and the type exiv2 expects, and
  `Samsung2MakerNote::tagInfoPw_[]` (from line 168) names the five fields of the `PictureWizard`
  array; `tags_int.cpp` lines 148–150 map them to the `Samsung2`, `SamsungPreview` and
  `SamsungPictureWizard` groups. The same exiv2 is what `tooling/exiv2-oracle` builds, so it is
  both the written source and the differential oracle: its `exif_get` reads any `Exif.Samsung2.*`,
  `Exif.SamsungPictureWizard.*` or `Exif.SamsungPreview.*` key.
- **exiv2's dispatch** — `third_party/exiv2/src/makernote_int.cpp`: line 120 registers a `Make`
  starting `SAMSUNG` with `newSamsungMn` (line 782). A note starting `AOC\0` is a Samsung-branded
  Pentax body and is built as a Pentax note (that is the Pentax view's, issue #984); any other
  note is a genuine Samsung note, built by `newSamsungMn2` (line 798) as a `TiffIfdMakernote`
  under `SamsungMnHeader` (lines 516–534): no header (`size()` is 0), so the IFD is at byte 0;
  no byte order of its own, so the IFD inherits the outer one; and `baseOffset` is the note's own
  offset, so value offsets count from the note's start. The IFD carries a next-IFD pointer, which
  exiv2 ignores (`tiffimage_int.cpp` line 1826). This is the Samsung row of the parent table,
  which `MakerNoteLayout::detect` resolves.
- **exiv2's tree** — `third_party/exiv2/src/tiffimage_int.cpp`: `0x0021` is decoded as the
  `samsungPwCfg`/`samsungPwDef` binary array (lines 1238–1256, line 1824): five `SHORT`s at byte
  offsets 0, 2, 4, 6 and 8, in the note's byte order. `0x0035` is a sub-IFD pointer
  (`newTiffSubIfd<IfdId::samsungPvId>`, line 1825) into the `SamsungPreview` group, whose
  `0x0201`/`0x0202` are a preview JPEG's offset and length (lines 1833–1834).
- **ExifTool** — `lib/Image/ExifTool/Samsung.pm` (not vendored; the tag tables are published at
  <https://exiftool.org/TagNames/Samsung.html>, `Samsung Type2`). Used only to cross-read a name,
  count or unit (`FocalLengthIn35mmFormat` in tenths of a millimetre, the four-value
  `WB_RGGBLevels*`, the nine-value `ColorMatrix*`); no tag here depends on it alone.

## What the view decodes

The view reads one dialect, `Samsung`: a genuine Samsung body's note. A Samsung note under a
Pentax header (`AOC\0`, `PENTAX \0` as `../README.md` records, or the `SAMSUNG\0` header below)
is a Pentax note, read by the Pentax view.

The view keeps every entry of the note's IFD as a `gamut_ifd::Value` (`SamsungMakerNote::ifd`),
so any tag is reachable by number. These thirty of exiv2's thirty-one tags have typed accessors,
and the thirty-first, `Preview`, is followed to the IFD it points at; each is checked against
exiv2 tag by tag in `crates/gamut-exif/tests/oracle_samsung.rs`:

| Tag | exiv2 key (`Exif.Samsung2.` +) | exiv2 type (`samsungmn_int.cpp`) | Accessor |
| --- | --- | --- | --- |
| `0x0001` | `Version` | `undefined` (line 71) | `version` |
| `0x0021` | `PictureWizard` | `unsignedShort` (line 73) | `picture_wizard` |
| `0x0030` | `LocalLocationName` | `asciiString` (line 75) | `local_location_name` |
| `0x0031` | `LocationName` | `asciiString` (line 77) | `location_name` |
| `0x0035` | `Preview` | `unsignedLong` (line 79) | `preview` (the IFD) |
| `0x0043` | `CameraTemperature` | `signedRational` (line 81) | `camera_temperature` |
| `0xa001` | `FirmwareName` | `asciiString` (line 83) | `firmware_name` |
| `0xa003` | `LensType` | `unsignedShort` (line 85) | `lens_type` |
| `0xa004` | `LensFirmware` | `asciiString` (line 87) | `lens_firmware` |
| `0xa010` | `SensorAreas` | `unsignedLong` (line 89) | `sensor_areas` |
| `0xa011` | `ColorSpace` | `unsignedShort` (line 91) | `color_space` |
| `0xa012` | `SmartRange` | `unsignedShort` (line 93) | `smart_range` |
| `0xa013` | `ExposureBiasValue` | `signedRational` (line 95) | `exposure_bias_value` |
| `0xa014` | `ISO` | `unsignedLong` (line 97) | `iso` |
| `0xa018` | `ExposureTime` | `unsignedRational` (line 98) | `exposure_time` |
| `0xa019` | `FNumber` | `unsignedRational` (line 100) | `f_number` |
| `0xa01a` | `FocalLengthIn35mmFormat` | `unsignedLong` (line 102) | `focal_length_in_35mm_format` |
| `0xa020` | `EncryptionKey` | `unsignedLong` (line 104) | `encryption_key` |
| `0xa021` | `WB_RGGBLevelsUncorrected` | `unsignedLong` (line 106) | `wb_rggb_levels_uncorrected` |
| `0xa022` | `WB_RGGBLevelsAuto` | `unsignedLong` (line 109) | `wb_rggb_levels_auto` |
| `0xa023` | `WB_RGGBLevelsIlluminator1` | `unsignedLong` (line 111) | `wb_rggb_levels_illuminator1` |
| `0xa024` | `WB_RGGBLevelsIlluminator2` | `unsignedLong` (line 113) | `wb_rggb_levels_illuminator2` |
| `0xa028` | `WB_RGGBLevelsBlack` | `signedLong` (line 115) | `wb_rggb_levels_black` |
| `0xa030` | `ColorMatrix` | `signedLong` (line 117) | `color_matrix` |
| `0xa031` | `ColorMatrixSRGB` | `signedLong` (line 119) | `color_matrix_srgb` |
| `0xa032` | `ColorMatrixAdobeRGB` | `signedLong` (line 121) | `color_matrix_adobe_rgb` |
| `0xa040` | `ToneCurve1` | `unsignedLong` (line 123) | `tone_curve1` |
| `0xa041` | `ToneCurve2` | `unsignedLong` (line 125) | `tone_curve2` |
| `0xa042` | `ToneCurve3` | `unsignedLong` (line 127) | `tone_curve3` |
| `0xa043` | `ToneCurve4` | `unsignedLong` (line 129) | `tone_curve4` |

`picture_wizard` returns a `SamsungPictureWizard`, the five fields exiv2 splits the array into
(`Exif.SamsungPictureWizard.` + `Mode`, `Color`, `Saturation`, `Sharpness`, `Contrast`;
`tagInfoPw_[]` lines 169–177), each the raw `SHORT`.

Notes on reading them:

- **Types.** Every accessor returns its value only when the entry has exiv2's type and, for a
  scalar, a count of one. Anything else reads as `None` and stays in `ifd()`. exiv2 gives every
  main-table tag a count of `-1` (any); the view takes `LensType`, `ColorSpace`, `SmartRange`,
  `CameraTemperature`, `ExposureBiasValue`, `ISO`, `ExposureTime`, `FNumber`,
  `FocalLengthIn35mmFormat` and `EncryptionKey` as scalars, as their meaning (and ExifTool's
  table) makes them, and returns the other numeric tags (`SensorAreas`, the `WB_RGGBLevels*`,
  the `ColorMatrix*` and the `ToneCurve*`) as whole arrays.
- **`PictureWizard`** reads only as a `SHORT` array of exactly five values, the five elements
  `samsungPwDef` lays out; any other count reads as `None` and stays in `ifd()`. The values are
  raw: exiv2's `exif_print` shows `Saturation`, `Sharpness` and `Contrast` minus 4, and `Color`
  65535 as "Neutral"; the view does neither.
- **`Version`** comes back whole, as stored (four ASCII digits, e.g. `0100`).
- **Text** fields return the text before the first NUL, which is what exiv2 reports; the raw value
  with any padding stays in `ifd()`. As for Canon (`../canon/README.md`), stale non-UTF-8 bytes in
  that padding do not hide the text, and text that is itself not UTF-8 reads as `None` where exiv2
  still reports its bytes.
- **`Preview`** is followed: the IFD at the `LONG` or `IFD` offset it holds, counted from the
  note's start, is read leniently and returned whole by `preview()`; its entries
  (`0x0201`/`0x0202`, the preview JPEG's offset and length, also note-relative) are not
  interpreted. A pointer that is not one `LONG` or `IFD` value, or that names no IFD the source
  holds, leaves `preview()` `None` and puts `0x0035` among
  the unreadable tags; an unreadable entry inside the preview IFD is named by its own tag.
- **Offsets** count from the note's start, so a well-formed note reads completely from its own
  bytes (`MakerNote::samsung`), wherever it stands in the stream.

Not decoded, and not promised: the interpretation of any value (exiv2's `exif_print` names
`LensType` 2 "Samsung NX 18-55mm F3.5-5.6 OIS" and prints `FocalLengthIn35mmFormat` in
millimetres; the view returns the number), the preview image itself (its bytes are reachable
through the preview IFD's offset and length), the tags ExifTool adds beyond exiv2's table
(`DeviceType`, `SamsungModelID`, `FaceDetect`, …; reachable through `ifd()`), and Samsung's
Pentax-format notes, which are the Pentax view's.

## The Pentax-format note under `SAMSUNG\0` (issue #1306)

The Pentax-built Samsung bodies (GX10, GX20) write their Pentax-format MakerNote straight into a
DNG's `DNGPrivateData` (`0xC634`) under a `SAMSUNG\0` header instead of `PENTAX \0`. This section
stakes that header shape, which `gamut_exif::MakerNoteLayout::detect` resolves as the
`SamsungDng` dialect. Its tags are Pentax's ([`../pentax/README.md`](../pentax/README.md)), read
by `PentaxMakerNote`; this view does not read it.

### Sources

- **Adobe's DNG SDK 1.7.1**, vendored as
  [`../../dng/dng_sdk_1_7_1_2611_20260609.zip`](../../dng/): `dng_sdk/source/dng_info.cpp`
  (SHA-256 `300a7f5b…30e8`), `dng_info::ParseDNGPrivateData`. Lines 1972–1973 send a block whose
  NUL-terminated name starts `PENTAX` or `SAMSUNG`, in any case (`dng_string::StartsWith`, whose
  `case_sensitive` defaults to `false`: `dng_string.h` lines 125–126, `dng_string.cpp` line 1388),
  down one branch. Lines 1988–2023 require at
  least 10 bytes, read a byte-order mark at byte 8 (`MM` big-endian, `II` little-endian, anything
  else keeps the DNG's own order) and parse the IFD at byte 10 as a `tcPentaxMakerNote`, with a
  value offset `o` reading byte `o` of the private data and every value held inside it.
- **ExifTool** — `lib/Image/ExifTool/Exif.pm` (module version 4.68; not vendored), tag `0xc634`'s
  `MakerNotePentax` and `MakerNotePentax5` entries, both with the condition
  `$$valPt =~ /^(PENTAX |SAMSUNG)\0/`, the table `Image::ExifTool::Pentax::Main`,
  `Start => '$valuePtr + 10'` and `Base => '$start - 10'` (offsets from the note's own start).
  `MakerNotePentax`'s model list names `GX(10|20)`.
- **exiv2** (`third_party/exiv2` at `2cd987a731236037b6b78cbff897d08685a8ef49`) has no reader for
  it: a `SAMSUNG` `Make` reaches `newSamsungMn` (`src/makernote_int.cpp`, line 782), which
  checks only `AOC\0` and reads any other block, this one included, as a genuine Samsung note
  (a bare IFD at byte 0). exiv2 is therefore no oracle for this shape, and it is held by unit
  tests against the bytes above.

### Layout

| Bytes | Field |
| --- | --- |
| 0–7 | `SAMSUNG\0` |
| 8–9 | `II` or `MM`, the note's byte order; anything else inherits the DNG's |
| 10– | the note's IFD (Pentax's tags), with a next-IFD pointer; value offsets count from byte 0 |

The shape is `PentaxDng`'s with another name, and it is resolved the same way: under any `Make`
naming Pentax, Ricoh or Samsung, wherever the note sits, and as a DNG's whole `DNGPrivateData`
through `MakerNote::from_dng_private_data` and `Exif::dng_maker_note`. Where this reader differs
from the SDK, in both cases following ExifTool's case-sensitive `SAMSUNG\0`: it requires the NUL
at byte 7, where the SDK takes any name starting `SAMSUNG`, so a block such as `SAMSUNGX…` has no
layout here; and it matches the name byte for byte, where the SDK ignores case, so a block opening
`Samsung\0` has no layout here either. Why the match stays narrow is recorded in
[`../pentax/README.md`](../pentax/README.md#the-note-in-a-dngs-dngprivatedata-issue-1306).

The shape is checked against a body's own bytes: `third_party/gamut-dng-samples` carries a CC0
in-camera Samsung GX10 DNG whose `DNGPrivateData` opens `SAMSUNG\0MM` (issue #1334), read by
`tooling/gamut-dng-real-conformance/tests/dng_maker_note.rs`.

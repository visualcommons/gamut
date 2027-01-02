# Casio MakerNote (not a specification; issue #987)

Casio has never published the layout of its `MakerNote` (`0x927C`) payload. This directory stakes
what `gamut-exif`'s Casio view (`gamut_exif::CasioMakerNote`) is held to, before any tag is
decoded, as the parent table in
[`../README.md`](../README.md#makernote-dialects-not-a-specification-issue-418) asks of every
vendor. Casio wrote two unrelated notes over its bodies' lifetime, and they share no tag table.

## Sources

- **exiv2** — `third_party/exiv2/src/casiomn_int.cpp` at the pinned submodule commit
  `2cd987a731236037b6b78cbff897d08685a8ef49`: the `CasioMakerNote::tagInfo_[]` table (from line
  81) names each tag of a type 1 note and the type exiv2 expects, and
  `Casio2MakerNote::tagInfo_[]` (from line 275) those of a type 2 note; `tags_int.cpp` lines
  84–85 map them to the `Casio` and `Casio2` groups. The same exiv2 is what
  `tooling/exiv2-oracle` builds, so it is both the written source and the differential oracle:
  its `exif_get` reads any `Exif.Casio.*` or `Exif.Casio2.*` key.
- **exiv2's dispatch** — `third_party/exiv2/src/makernote_int.cpp`: line 123 registers a `Make`
  starting `CASIO` with `newCasioMn` (line 837). A note longer than six bytes that opens
  `QVC\0\0\0` is a type 2 note, built by `newCasio2Mn2` (line 847) under `Casio2MnHeader`
  (lines 605–642): the IFD at byte 6, **big-endian whatever the outer stream says**
  (`byteOrder_`, line 606), and value offsets from the outer TIFF header (the header does not
  override `baseOffset`). Any other note of at least 14 bytes is a type 1 note, built by
  `newIfdMn2` (line 655) with no header: a bare IFD at byte 0, in the outer byte order, offsets
  from the TIFF header. Both IFDs carry a next-IFD pointer, which exiv2 ignores
  (`tiffimage_int.cpp` lines 1952 and 1956). These are the `Casio 1` and `Casio 2` rows of the
  parent table, which `MakerNoteLayout::detect` resolves (the `Casio1` and `Casio2` dialects).
- **ExifTool** — `lib/Image/ExifTool/Casio.pm` (not vendored; the tag tables are published at
  <https://exiftool.org/TagNames/Casio.html>, `Casio Tags` and `Casio Type2 Tags`). Used only to
  cross-read a count or the on-disk type where exiv2's table leaves it open (see *Types* below);
  no tag here depends on it alone.

## What the view decodes

The view reads both dialects into one `CasioMakerNote`, which keeps every entry of the note's IFD
as a `gamut_ifd::Value` (`CasioMakerNote::ifd`), so any tag is reachable by number, and names the
dialect it read (`CasioMakerNote::dialect`). Because the two tables reuse tag numbers for
different things (`0x000d` is type 1's `Saturation` and type 2's `FocusMode`), the typed
accessors sit on two per-dialect views: `CasioMakerNote::casio1` (`Casio1Tags`) is `Some` only for
a type 1 note and `CasioMakerNote::casio2` (`Casio2Tags`) only for a type 2 note. Each accessor
is checked against exiv2 tag by tag in `crates/gamut-exif/tests/oracle_casio.rs`.

### Type 1 (`Casio1Tags`)

All nineteen tags of exiv2's `Casio` table:

| Tag | exiv2 key (`Exif.Casio.` +) | exiv2 type (`casiomn_int.cpp`) | Accessor |
| --- | --- | --- | --- |
| `0x0001` | `RecodingMode` (sic) | `unsignedShort` (line 83) | `recording_mode` |
| `0x0002` | `Quality` | `unsignedShort` (line 85) | `quality` |
| `0x0003` | `FocusMode` | `unsignedShort` (line 87) | `focus_mode` |
| `0x0004` | `FlashMode` | `unsignedShort` (line 89) | `flash_mode` |
| `0x0005` | `FlashIntensity` | `unsignedShort` (line 91) | `flash_intensity` |
| `0x0006` | `ObjectDistance` | `unsignedLong` (line 93) | `object_distance` |
| `0x0007` | `WhiteBalance` | `unsignedShort` (line 95) | `white_balance` |
| `0x000a` | `DigitalZoom` | `unsignedLong` (line 97) | `digital_zoom` |
| `0x000b` | `Sharpness` | `unsignedShort` (line 99) | `sharpness` |
| `0x000c` | `Contrast` | `unsignedShort` (line 101) | `contrast` |
| `0x000d` | `Saturation` | `unsignedShort` (line 103) | `saturation` |
| `0x0014` | `ISO` | `unsignedShort` (line 105) | `iso` |
| `0x0015` | `FirmwareDate` | `asciiString` (line 106) | `firmware_date` |
| `0x0016` | `Enhancement` | `unsignedShort` (line 108) | `enhancement` |
| `0x0017` | `ColorFilter` | `unsignedShort` (line 110) | `color_filter` |
| `0x0018` | `AFPoint` | `unsignedShort` (line 112) | `af_point` |
| `0x0019` | `FlashIntensity2` | `unsignedShort` (line 114) | `flash_intensity2` |
| `0x0020` | `CCDSensitivity` | `unsignedShort` (line 116) | `ccd_sensitivity` |
| `0x0e00` | `PrintIM` | `undefined` (line 118) | `print_im` |

### Type 2 (`Casio2Tags`)

All forty-nine tags of exiv2's `Casio2` table:

| Tag | exiv2 key (`Exif.Casio2.` +) | exiv2 type (`casiomn_int.cpp`) | Accessor |
| --- | --- | --- | --- |
| `0x0002` | `PreviewImageSize` | `unsignedShort` (line 276) | `preview_image_size` (array) |
| `0x0003` | `PreviewImageLength` | `unsignedLong` (line 278) | `preview_image_length` |
| `0x0004` | `PreviewImageStart` | `unsignedLong` (line 280) | `preview_image_start` |
| `0x0008` | `QualityMode` | `unsignedShort` (line 282) | `quality_mode` |
| `0x0009` | `ImageSize` | `unsignedShort` (line 284) | `image_size` |
| `0x000d` | `FocusMode` | `unsignedShort` (line 286) | `focus_mode` |
| `0x0014` | `ISOSpeed` | `unsignedShort` (line 288) | `iso_speed` |
| `0x0019` | `WhiteBalance` | `unsignedShort` (line 290) | `white_balance` |
| `0x001d` | `FocalLength` | `unsignedRational` (line 292) | `focal_length` |
| `0x001f` | `Saturation` | `unsignedShort` (line 294) | `saturation` |
| `0x0020` | `Contrast` | `unsignedShort` (line 296) | `contrast` |
| `0x0021` | `Sharpness` | `unsignedShort` (line 298) | `sharpness` |
| `0x0e00` | `PrintIM` | `undefined` (line 300) | `print_im` |
| `0x2000` | `PreviewImage` | `undefined` (line 302) | `preview_image` |
| `0x2001` | `FirmwareDate` | `asciiString` (line 304) | `firmware_date` |
| `0x2011` | `WhiteBalanceBias` | `unsignedShort` (line 306) | `white_balance_bias` (array) |
| `0x2012` | `WhiteBalance2` | `unsignedShort` (line 308) | `white_balance2` |
| `0x2021` | `AFPointPosition` | `unsignedShort` (line 310) | `af_point_position` (array) |
| `0x2022` | `ObjectDistance` | `unsignedLong` (line 312) | `object_distance` |
| `0x2034` | `FlashDistance` | `unsignedShort` (line 314) | `flash_distance` |
| `0x2076` | `SpecialEffectMode` | `unsignedByte` (line 316) | `special_effect_mode` (array) |
| `0x2089` | `FaceInfo` | `undefined` (line 318) | `face_info` |
| `0x211c` | `FacesDetected` | `unsignedByte` (line 320) | `faces_detected` |
| `0x3000` | `RecordMode` | `unsignedShort` (line 322) | `record_mode` |
| `0x3001` | `ReleaseMode` | `unsignedShort` (line 324) | `release_mode` |
| `0x3002` | `Quality` | `unsignedShort` (line 326) | `quality` |
| `0x3003` | `FocusMode2` | `unsignedShort` (line 328) | `focus_mode2` |
| `0x3006` | `HometownCity` | `asciiString` (line 330) | `hometown_city` |
| `0x3007` | `BestShotMode` | `unsignedShort` (line 332) | `best_shot_mode` |
| `0x3008` | `AutoISO` | `unsignedShort` (line 334) | `auto_iso` |
| `0x3009` | `AFMode` | `unsignedShort` (line 336) | `af_mode` |
| `0x3011` | `Sharpness2` | `undefined` (line 338) | `sharpness2` |
| `0x3012` | `Contrast2` | `undefined` (line 340) | `contrast2` |
| `0x3013` | `Saturation2` | `undefined` (line 342) | `saturation2` |
| `0x3014` | `ISO` | `unsignedShort` (line 344) | `iso` |
| `0x3015` | `ColorMode` | `unsignedShort` (line 345) | `color_mode` |
| `0x3016` | `Enhancement` | `unsignedShort` (line 347) | `enhancement` |
| `0x3017` | `ColorFilter` | `unsignedShort` (line 349) | `color_filter` |
| `0x301b` | `ArtMode` | `unsignedShort` (line 351) | `art_mode` |
| `0x301c` | `SequenceNumber` | `unsignedShort` (line 353) | `sequence_number` |
| `0x3020` | `ImageStabilization` | `unsignedShort` (line 355) | `image_stabilization` |
| `0x302a` | `LightingMode` | `unsignedShort` (line 357) | `lighting_mode` |
| `0x302b` | `PortraitRefiner` | `unsignedShort` (line 359) | `portrait_refiner` |
| `0x3030` | `SpecialEffectLevel` | `unsignedShort` (line 361) | `special_effect_level` |
| `0x3031` | `SpecialEffectSetting` | `unsignedShort` (line 363) | `special_effect_setting` |
| `0x3103` | `DriveMode` | `unsignedShort` (line 365) | `drive_mode` |
| `0x310b` | `ArtModeParameters` | `undefined` (line 367) | `art_mode_parameters` |
| `0x4001` | `CaptureFrameRate` | `unsignedShort` (line 369) | `capture_frame_rate` (array) |
| `0x4003` | `VideoQuality` | `unsignedShort` (line 371) | `video_quality` |

Notes on reading them:

- **Types.** A numeric accessor returns its value only when the entry has exiv2's type and, for a
  scalar, a count of one; anything else reads as `None` and stays in `ifd()`. exiv2 gives every
  tag a count of `-1` (any); the view returns as whole arrays the five tags ExifTool records with
  more than one value — `PreviewImageSize` (`int16u[2]`), `WhiteBalanceBias` (`int16u[2]`),
  `AFPointPosition` (`int16u[4]`), `SpecialEffectMode` (`int8u[3]`) and `CaptureFrameRate`
  (`int16u[n]`) — and every other numeric tag as a scalar.
- **Octet tags.** The tags exiv2 types `undefined` (`PrintIM`, `PreviewImage`, `FaceInfo`,
  `Sharpness2`, `Contrast2`, `Saturation2`, `ArtModeParameters`) come back whole, as stored, from
  an `UNDEFINED` *or* a `BYTE` entry: ExifTool records `ArtModeParameters` as `int8u[3]`, so a
  body may write it as `BYTE`, and exiv2 reports both the same way (the bytes as decimals). The
  octets are not interpreted: `PrintIM` is the Epson PRINT Image Matching block and
  `PreviewImage` an embedded JPEG.
- **Text** fields (`FirmwareDate`, `HometownCity`) return the text before the first NUL, which is
  what exiv2's `exif_get` reports; the raw value with any padding stays in `ifd()`. exiv2's
  `exif_print` reformats `FirmwareDate` as a date (`print0x0015`, `print0x2001`); the view does
  not. As for Canon (`../canon/README.md`), stale non-UTF-8 bytes in that padding do not hide the
  text, and text that is itself not UTF-8 reads as `None` where exiv2 still reports its bytes.
- **Byte order.** A type 1 note inherits the outer stream's order; a type 2 note is big-endian
  even inside a little-endian stream.
- **Offsets** are file-absolute in both dialects. A view built from the note's bytes alone
  (`MakerNote::casio`) reads only the values that lie inside the note itself;
  `CasioMakerNote::read` reads through the whole TIFF stream, as exiv2 does.
- **The next-IFD pointer is required**, as for every dialect but the three the parent table
  marks: a note cut inside its 4-byte pointer is an error from `MakerNote::casio`, where exiv2
  warns and keeps the entries (`tiffvisitor_int.cpp` line 1128). Read through the whole stream
  (`CasioMakerNote::read`), the four bytes after such a note complete the IFD, as they do for
  exiv2.

Not decoded, and not promised: the interpretation of any value (exiv2's `exif_print` names the
codes, scales `ObjectDistance` to metres and the digital zoom to a factor; the view returns the
numbers), the preview image `PreviewImageStart`/`PreviewImageLength` locate, the face records
inside `FaceInfo`, and the tags ExifTool adds beyond exiv2's tables (`BracketSequence`,
`0x301d`, among them; reachable through `ifd()`).

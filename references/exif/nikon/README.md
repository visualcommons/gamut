# Nikon MakerNote (not a specification; issue #979)

Nikon has never published the layout of its `MakerNote` (`0x927C`) payload. This directory stakes
what `gamut-exif`'s Nikon view (`gamut_exif::NikonMakerNote`) is held to, before any tag is
decoded, as the parent table in
[`../README.md`](../README.md#makernote-dialects-not-a-specification-issue-418) asks of every
vendor.

## Sources

- **exiv2** — `third_party/exiv2/src/nikonmn_int.cpp` at the pinned submodule commit
  `2cd987a731236037b6b78cbff897d08685a8ef49`: the tables `Nikon1MakerNote::tagInfo_[]` (from line
  112), `Nikon2MakerNote::tagInfo_[]` (from line 314) and `Nikon3MakerNote::tagInfo_[]` (from line
  361) name each tag of the note's IFD and the type exiv2 expects. `third_party/exiv2/src/tags_int.cpp`
  lines 92–94 name the groups `Nikon1`, `Nikon2` and `Nikon3`, so the keys are `Exif.Nikon1.*`,
  `Exif.Nikon2.*` and `Exif.Nikon3.*`. The same exiv2 is what `tooling/exiv2-oracle` builds, so it
  is both the written source and the differential oracle: its `exif_get` reads any of those keys.
- **exiv2's dispatch** — `third_party/exiv2/src/makernote_int.cpp`: line 114 registers `NIKON`
  with `newNikonMn` (line 712), which picks `Nikon1` for a note not opening `Nikon\0` (a bare IFD
  at byte 0), `Nikon2` for a `Nikon\0` note with no classic TIFF header at byte 10
  (`Nikon2MnHeader`, lines 326–358: the IFD at byte 8), and `Nikon3` for one with it
  (`Nikon3MnHeader`, lines 360–415: the IFD at `10 +` the header's first-IFD offset, in the
  header's byte order, value offsets counted from note byte 10, `baseOffset` at line 384). `Nikon1`
  and `Nikon2` inherit the outer byte order and count value offsets from the outer TIFF header.
  These are the three Nikon rows of the parent table, which `MakerNoteLayout::detect` resolves.
  exiv2 reads each dialect's next-IFD pointer and does not follow it (`tiffimage_int.cpp` lines
  1719, 1723 and 1727, `ignoreTiffComponent` for `Tag::next`).
- **exiv2's records** — `third_party/exiv2/src/tiffimage_int.cpp` lines 1734–1736 split the
  `Nikon3` tags `ShotInfo` (`0x0091`), `ColorBalance` (`0x0097`) and `LensData` (`0x0098`) into
  binary arrays, choosing the layout by the record's four-byte version through `nikonSelector` and
  the `nikonArrayIdx` table (`makernote_int.cpp` lines 852–924). For most versions the bytes after a
  given start are enciphered: `nikonCrypt` (lines 926–965) deciphers them with `ncrypt` (from line
  1069), keyed by the note's `SerialNumber` (`0x001d`) and `ShutterCount` (`0x00a7`).
- **ExifTool** — `lib/Image/ExifTool/Nikon.pm` (not vendored; the tag tables are published at
  <https://exiftool.org/TagNames/Nikon.html>). Used only to cross-read a name or meaning where
  exiv2's table is silent; no tag here depends on it alone.

## What the view decodes

The view reads all three dialects. It keeps every entry of the note's IFD as a `gamut_ifd::Value`
(`NikonMakerNote::ifd`), so any tag is reachable by number, and names the dialect it read
(`NikonMakerNote::dialect`). The typed accessors come in two sets, one per numbering:

- **`Nikon3Tags`** (`NikonMakerNote::nikon3`) for a `Nikon3` note and for a `Nikon1` note: every
  tag of exiv2's `Nikon1` table that the view types (`Version`, `ISOSpeed`, `ColorMode`,
  `Quality`, `WhiteBalance`, `Sharpening`, `Focus`, `FlashSetting`, `ISOSelection`,
  `ImageAdjustment`, `AuxiliaryLens`, `FocusDistance`, `DigitalZoom`) has the same number, name and
  type in the `Nikon3` table, so one set serves both; a `Nikon1` note simply carries none of the
  others.
- **`Nikon2Tags`** (`NikonMakerNote::nikon2`) for a `Nikon2` note (the E700/E800/E900-era Coolpix),
  whose table numbers its tags differently.

Each accessor is checked against exiv2 tag by tag in `crates/gamut-exif/tests/oracle_nikon.rs`.

### `Nikon3Tags`

| Tag | exiv2 key (`Exif.Nikon3.` +) | exiv2 type (`nikonmn_int.cpp`) | Accessor |
| --- | --- | --- | --- |
| `0x0001` | `Version` | `undefined` (line 362) | `version` |
| `0x0002` | `ISOSpeed` | `unsignedShort` (line 364) | `iso_speed` |
| `0x0003` | `ColorMode` | `asciiString` (line 366) | `color_mode` |
| `0x0004` | `Quality` | `asciiString` (line 368) | `quality` |
| `0x0005` | `WhiteBalance` | `asciiString` (line 370) | `white_balance` |
| `0x0006` | `Sharpening` | `asciiString` (line 372) | `sharpening` |
| `0x0007` | `Focus` | `asciiString` (line 374) | `focus` |
| `0x0008` | `FlashSetting` | `asciiString` (line 376) | `flash_setting` |
| `0x0009` | `FlashDevice` | `asciiString` (line 378) | `flash_device` |
| `0x000b` | `WhiteBalanceBias` | `signedShort` (line 382) | `white_balance_bias` |
| `0x000c` | `WB_RBLevels` | `unsignedRational` (line 384) | `wb_rb_levels` |
| `0x000f` | `ISOSelection` | `asciiString` (line 390) | `iso_selection` |
| `0x0019` | `ExposureBracketComp` | `signedRational` (line 406) | `exposure_bracket_comp` |
| `0x001d` | `SerialNumber` | `asciiString` (line 414) | `serial_number` |
| `0x001e` | `ColorSpace` | `unsignedShort` (line 416) | `color_space` |
| `0x0022` | `ActiveDLighting` | `unsignedShort` (line 421) | `active_d_lighting` |
| `0x002a` | `VignetteControl` | `unsignedShort` (line 429) | `vignette_control` |
| `0x0080` | `ImageAdjustment` | `asciiString` (line 437) | `image_adjustment` |
| `0x0081` | `ToneComp` | `asciiString` (line 439) | `tone_comp` |
| `0x0082` | `AuxiliaryLens` | `asciiString` (line 441) | `auxiliary_lens` |
| `0x0083` | `LensType` | `unsignedByte` (line 443) | `lens_type` |
| `0x0084` | `Lens` | `unsignedRational` (line 445) | `lens` |
| `0x0085` | `FocusDistance` | `unsignedRational` (line 447) | `focus_distance` |
| `0x0086` | `DigitalZoom` | `unsignedRational` (line 449) | `digital_zoom` |
| `0x0087` | `FlashMode` | `unsignedByte` (line 451) | `flash_mode` |
| `0x0089` | `ShootingMode` | `unsignedShort` (line 454) | `shooting_mode` |
| `0x008f` | `SceneMode` | `asciiString` (line 464) | `scene_mode` |
| `0x0090` | `LightSource` | `asciiString` (line 466) | `light_source` |
| `0x0091` | `ShotInfo` | `undefined` (line 468) | `shot_info` (a `NikonRecord`), `shot_info_fields` |
| `0x0092` | `HueAdjustment` | `signedShort` (line 470) | `hue_adjustment` |
| `0x0093` | `NEFCompression` | `unsignedShort` (line 472) | `nef_compression` |
| `0x0095` | `NoiseReduction` | `asciiString` (line 476) | `noise_reduction` |
| `0x0097` | `ColorBalance` | `undefined` (line 480) | `color_balance` (a `NikonRecord`), `color_balance_fields` |
| `0x0098` | `LensData` | `undefined` (line 482) | `lens_data` (a `NikonRecord`), `lens_data_fields` |
| `0x00a5` | `ImageCount` | `unsignedLong` (line 499) | `image_count` |
| `0x00a7` | `ShutterCount` | `unsignedLong` (line 503) | `shutter_count` |
| `0x00ac` | `ImageStabilization` | `asciiString` (line 513) | `image_stabilization` |
| `0x00b1` | `HighISONoiseReduction` | `unsignedShort` (line 519) | `high_iso_noise_reduction` |

### `Nikon2Tags`

| Tag | exiv2 key (`Exif.Nikon2.` +) | exiv2 type (`nikonmn_int.cpp`) | Accessor |
| --- | --- | --- | --- |
| `0x0003` | `Quality` | `unsignedShort` (line 316) | `quality` |
| `0x0004` | `ColorMode` | `unsignedShort` (line 318) | `color_mode` |
| `0x0005` | `ImageAdjustment` | `unsignedShort` (line 320) | `image_adjustment` |
| `0x0006` | `ISOSpeed` | `unsignedShort` (line 322) | `iso_speed` |
| `0x0007` | `WhiteBalance` | `unsignedShort` (line 324) | `white_balance` |
| `0x0008` | `Focus` | `unsignedRational` (line 326) | `focus` |
| `0x000a` | `DigitalZoom` | `unsignedRational` (line 329) | `digital_zoom` |
| `0x000b` | `AuxiliaryLens` | `unsignedShort` (line 331) | `auxiliary_lens` |

Notes on reading them:

- **Types.** A `LONG` scalar accessor (`image_count`, `shutter_count`) accepts any unsigned
  integer type with a count of one, as `Ifd::get_u32` does; every other accessor returns its value
  only when the entry has exiv2's type (and, for a scalar, a count of one). Anything else reads as
  `None` and stays in `ifd()`. Rationals are the raw numerator/denominator pairs, not floats.
- **Arrays** (`Version`, `ISOSpeed`, `WhiteBalanceBias`, `WB_RBLevels`, `Lens`) come back whole;
  exiv2 types them with count `-1`, so the view does not enforce a count either.
- **Text** fields return the text before the first NUL, which is what exiv2 reports; the raw value
  with any padding stays in `ifd()`. As for Canon (`../canon/README.md`), stale non-UTF-8 bytes in
  that padding do not hide the text, and text that is itself not UTF-8 reads as `None` where exiv2
  still reports its bytes.
- **Offsets.** A `Nikon3` note's are note-relative (from its embedded TIFF header), so
  `MakerNote::nikon` reads it completely from the note's own bytes. A `Nikon1` or `Nikon2` note's
  are file-absolute: a view built from the note's bytes alone can read only values that lie inside
  the note itself, while `NikonMakerNote::read` reads through the whole TIFF stream, as exiv2 does.

## The version-gated records (issues #979, #1283)

`ShotInfo`, `ColorBalance` and `LensData` are `UNDEFINED` records whose first four bytes are an
ASCII version (`0100`, `0204`, …). Which layout the rest follows, and whether it is enciphered, is
gated on that version (and, for `ShotInfo` `0210`, on the record's length).

Each accessor (`shot_info`, `color_balance`, `lens_data`) returns a `NikonRecord`: the record
(`NikonRecordKind`), its four version bytes, the whole value verbatim, version included, and the
layout and cipher start its version selects (`layout`, `cipher_start`). A value shorter than its
four version bytes is no record: the accessor returns `None`, as exiv2's `nikonSelector` refuses
it, and the bytes stay in `ifd()`. A record stored in a type other than `UNDEFINED` is also no
record — gamut's own choice, not exiv2's: `nikonSelector` checks only the length and reads the raw
bytes of any type, while the view keeps a record only where its value is the stored bytes as such
(exiv2's table types all three `undefined`), so such an entry stays in `ifd()` only.

`Nikon3Tags::shot_info_fields`, `color_balance_fields` and `lens_data_fields` decipher the record
and type its fields (`NikonShotInfo`, `NikonColorBalance`, `NikonLensData`). They read only; the
stored bytes are never changed, and the record re-emits byte-identically when unmodified: the view
never writes, and the `Exif` model keeps the note's bytes verbatim (`tests/oracle_nikon.rs` checks
a stream carrying enciphered records re-emits byte for byte).

### Layout selection

exiv2's `nikonArrayIdx` (`third_party/exiv2/src/makernote_int.cpp` lines 874–900) picks the
first row whose version is a prefix of the record's and whose size, where it gives one, is the
record's whole length. `NikonRecordLayout` names the exiv2 configuration and its group
(`tags_int.cpp` lines 111–126):

| Record | Version (length) | Layout / exiv2 group | Enciphered from byte |
| --- | --- | --- | --- |
| `ShotInfo` | `0208` | `ShotInfoD80` / `NikonSiD80` | 4 |
| `ShotInfo` | `0209` | `ShotInfoD40` / `NikonSiD40` | 4 |
| `ShotInfo` | `0210` (5291) | `ShotInfoD300a` / `NikonSiD300a` | 4 |
| `ShotInfo` | `0210` (5303) | `ShotInfoD300b` / `NikonSiD300b` | 4 |
| `ShotInfo` | any other `02*` | `ShotInfo02xx` / `NikonSi02xx` | 4 |
| `ShotInfo` | `01*` | `ShotInfo01xx` / `NikonSi01xx` | plain |
| `ColorBalance` | `0100` | `ColorBalance1` / `NikonCb1` | plain |
| `ColorBalance` | `0102` | `ColorBalance2` / `NikonCb2` | plain |
| `ColorBalance` | `0103` | `ColorBalance3` / `NikonCb3` | plain |
| `ColorBalance` | `0205` | `ColorBalance2a` / `NikonCb2a` | 4 |
| `ColorBalance` | `0209`, `0212`, `0214` | `ColorBalance4` / `NikonCb4` | 284 |
| `ColorBalance` | any other `02*` | `ColorBalance2b` / `NikonCb2b` | 284 |
| `LensData` | `0100` | `LensData1` / `NikonLd1` | plain |
| `LensData` | `0101` | `LensData2` / `NikonLd2` | plain |
| `LensData` | `0201`, `0202`, `0203` | `LensData2` / `NikonLd2` | 4 |
| `LensData` | `0204` | `LensData3` / `NikonLd3` | 4 |
| `LensData` | `0800`, `0801`, `0802` | `LensData4` / `NikonLd4` | 4 |

Any other version selects no layout: `layout()` is `None` and nothing is typed. The cipher runs
from its start byte to the record's end; a record that ends at or before it holds nothing
enciphered and types without a key (exiv2's `size <= start_` check, line 932).

### The record cipher

exiv2's `ncrypt` (`makernote_int.cpp` lines 1069–1110) XORs a keystream over the enciphered
bytes, so the same operation enciphers and deciphers (`NikonCipherKey::apply`). With `serial` and
`count` the key's two numbers: `ci = xlat[0][serial & 0xff]`, `cj = xlat[1][b0 ^ b1 ^ b2 ^ b3]`
for `count`'s four bytes, `ck = 0x60`; then for each byte `cj += ci · ck++` (all modulo 256) and
the byte is XORed with `cj`.

The key is `nikonCrypt`'s (lines 926–965): `count` is `ShutterCount` (`0x00a7`); `serial` is
`SerialNumber` (`0x001d`, the text before its first NUL) read as `stringTo<uint32_t>` reads it — a
C++ `istream`: optional whitespace, an optional sign, decimal digits that fit 32 bits, optional
whitespace, nothing else, a minus sign negating modulo 2³². When it is not such a number, the
body's IFD0 `Model` decides: `0x22` when it contains `D50` (so a D5000 too), `0x60` when it is any
other non-empty text, and no key when it is absent or empty (`Nikon3Tags::cipher_key` takes the
model as an argument, since it lies outside the note).

**Provenance of the substitution tables.** `xlat[0]` and `xlat[1]` (lines 1070–1098) are two
fixed 256-byte tables of Nikon's firmware cipher, transcribed into `cipher.rs` as
`XLAT_SERIAL` / `XLAT_COUNT`. exiv2 is GPL-2.0-or-later, and gamut ships under MIT OR
Apache-2.0 with no GPL reach (`README.md`), so only facts are taken from it, as this directory
takes tag numbers, offsets and types: the tables are a constant of Nikon's format, not exiv2's
expression — the same 512 values are published by every reader that deciphers these records
(dcraw, LibRaw, ExifTool's `Nikon.pm`) — and no exiv2 code is copied; the Rust implements the
algorithm stated above. The differential test is the drift guard:
`every_substitution_table_entry_agrees_with_exiv2` enciphers one record per serial low byte and
per shutter-count XOR, 0–255 each, so a mistranscribed byte in either table deciphers differently
from exiv2's own table.

### The typed fields

Each field is the exiv2 element `Exif.<group>.<Name>` its binary-array definition decodes
(`tiffimage_int.cpp` lines 608–893, `nikonSi*Def`, `nikonCb*Def`, `nikonLd4Def`) under the name
its tag table gives (`nikonmn_int.cpp` lines 1273–1636). `ShotInfo` is read big-endian (its
configurations fix `bigEndian`); `ColorBalance` and `LensData` in the note's own order
(`invalidByteOrder`, inherited from the note).

`NikonShotInfo` (byte offsets):

| Field (accessor) | Type | D80 | D40 | D300a | D300b | `02xx` / `01xx` |
| --- | --- | --- | --- | --- | --- | --- |
| `ShutterCount` (`shutter_count`) | `LONG` | 586 | 582 | 633 | 644 | 630 |
| `FlashLevel` (`flash_level`) | `BYTE` | — | 738 | — | — | — |
| `ISO` (`iso`) | `BYTE` | — | — | 604 | — | 598 |
| `AFFineTuneAdj` (`af_fine_tune_adj`) | `SHORT` | — | — | 721 | 732 | — |
| `ShutterCount1` (`shutter_count1`) | `LONG` | — | — | — | — | 106 |
| `DeletedImageCount` (`deleted_image_count`) | `LONG` | — | — | — | — | 110 |
| `VibrationReduction` (`vibration_reduction`) | `BYTE` | — | — | — | — | 117 |
| `VibrationReduction1` (`vibration_reduction1`) | `BYTE` | — | — | — | — | 130 |
| `ShutterCount2` (`shutter_count2`) | 2 × `UNDEFINED` | — | — | — | — | 343 |
| `VibrationReduction2` (`vibration_reduction2`) | `BYTE` | — | — | — | — | 430 |

exiv2's `NikonSiD300b` table names an `ISO` at 613, but `nikonSi4Def` defines no element there and
the array concatenates gaps, so exiv2 decodes none and neither does the view.

`NikonColorBalance`: one field, the four `SHORT` white-balance levels, keyed
`WB_<order>Levels` with the order `levels_order` returns: `ColorBalance1` at byte 72 (`RBGG`),
`ColorBalance2` at 10, `ColorBalance2a` at 18 and `ColorBalance2b` at 290 (all `RGGB`),
`ColorBalance3` at 20 (`RGBG`), `ColorBalance4` at 294 (`GRBG`). The arrays' unnamed elements
(`Cb2b`/`Cb4`'s 140 unknown `SHORT`s and their enciphered triplet/quintet) stay in `deciphered()`.

`NikonLensData` (byte offsets; the `LensData` arrays do not concatenate gaps, so every named byte
decodes):

| Field (accessor) | Type | `LensData1` | `LensData2` | `LensData3` | `LensData4` |
| --- | --- | --- | --- | --- | --- |
| `ExitPupilPosition` (`exit_pupil_position`) | `BYTE` | — | 4 | 4 | 4 |
| `AFAperture` (`af_aperture`) | `BYTE` | — | 5 | 5 | 5 |
| `FocusPosition` (`focus_position`) | `BYTE` | — | 8 | 8 | 9 |
| `FocusDistance` (`focus_distance`) | `BYTE` | — | 9 | 10 | 11 |
| `FocalLength` (`focal_length`) | `BYTE` | — | 10 | 11 | 12 |
| `LensIDNumber` (`lens_id_number`) | `BYTE` | 6 | 11 | 12 | 13 |
| `LensFStops` (`lens_f_stops`) | `BYTE` | 7 | 12 | 13 | 14 |
| `MinFocalLength` (`min_focal_length`) | `BYTE` | 8 | 13 | 14 | 15 |
| `MaxFocalLength` (`max_focal_length`) | `BYTE` | 9 | 14 | 15 | 16 |
| `MaxApertureAtMinFocal` (`max_aperture_at_min_focal`) | `BYTE` | 10 | 15 | 16 | 17 |
| `MaxApertureAtMaxFocal` (`max_aperture_at_max_focal`) | `BYTE` | 11 | 16 | 17 | 18 |
| `MCUVersion` (`mcu_version`) | `BYTE` | 12 | 17 | 18 | 19 |
| `EffectiveMaxAperture` (`effective_max_aperture`) | `BYTE` | — | 18 | 19 | 20 |
| `LensID` (`lens_id`) | `SHORT` | — | — | — | 48 |
| `MaxAperture` (`max_aperture`) | `SHORT` | — | — | — | 54 |
| `FNumber` (`f_number`) | `SHORT` | — | — | — | 56 |
| `FocalLength2` (`focal_length2`) | `SHORT` | — | — | — | 60 |
| `FocusDistance2` (`focus_distance2`) | `SHORT` | — | — | — | 78 |

Values are raw codes; exiv2's `exif_print` renderings (focal lengths, apertures, lens names) are
not reproduced.

### Where the view refuses and exiv2 does not

Each is a named test in `crates/gamut-exif/tests/nikon_records.rs` or beside the code:

- **No key.** With enciphered bytes and no key (no `ShutterCount`, no `SerialNumber`, or a
  non-numeric serial with no model), exiv2's `nikonCrypt` returns nothing and exiv2 decodes the
  *enciphered* bytes as if plain; the view types nothing (`None`).
- **A truncated field.** exiv2 clips an element at the record's end and decodes the prefix; the
  view returns `None` for any field whose last byte the record lacks.
- **A key field of another shape.** exiv2 takes `ShutterCount`'s first value of any numeric type
  and `SerialNumber`'s text in any type; the view takes them as `shutter_count` and
  `serial_number` read them (a single unsigned integer; ASCII), and otherwise has no key.
- **A `Nikon1` note.** It shares the tag numbers, but exiv2 splits records only out of a `Nikon3`
  note, so a `Nikon1` note's `*_fields` are `None` (its `NikonRecord` still reads).

`tests/nikon_records.rs` holds every layout-selecting version, in both note orders and under two
keys, to exiv2: the layout's `Version` key, and every typed field of the record kind against
exiv2's key of that name — present where exiv2 decodes it, absent where it does not.

Not decoded, and not promised: the interpretation of any value (exiv2's `exif_print` names
`LensType` bits and `ColorSpace` codes; the view returns the numbers), writing or re-enciphering a
record, the other binary arrays exiv2 splits (`VRInfo` `0x001f`, `PictureControl`
`0x0023`, `WorldTime` `0x0024`, `ISOInfo` `0x0025`, `AFInfo` `0x0088`, `FlashInfo` `0x00a8`,
`MultiExposure` `0x00b0`, `AFInfo2` `0x00b7`, `FileInfo` `0x00b8`, `AFTune` `0x00b9`; reachable as
raw bytes through `ifd()`), the `Preview` subdirectory (`0x0011`), and the Nikon Capture tags
(`0x0e00`–`0x0e1e`).

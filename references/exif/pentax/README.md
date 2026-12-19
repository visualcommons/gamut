# Pentax and Ricoh MakerNote (not a specification; issue #984)

Pentax (later Ricoh Imaging) has never published the layout of its `MakerNote` (`0x927C`)
payload. This directory stakes what `gamut-exif`'s Pentax view (`gamut_exif::PentaxMakerNote`) is
held to, before any tag is decoded, as the parent table in
[`../README.md`](../README.md#makernote-dialects-not-a-specification-issue-418) asks of every
vendor. The same view serves Ricoh and the Pentax-built Samsung bodies, which write the Pentax
format.

## Sources

- **exiv2** — `third_party/exiv2/src/pentaxmn_int.cpp` at the pinned submodule commit
  `2cd987a731236037b6b78cbff897d08685a8ef49`: the `PentaxMakerNote::tagInfo_[]` table (from line
  1282) names each tag of the note's IFD and the type exiv2 expects. `tags_int.cpp` lines 146–147
  map both of exiv2's Pentax groups, `PentaxDng` and `Pentax`, to that one table. The same exiv2 is
  what `tooling/exiv2-oracle` builds, so it is both the written source and the differential
  oracle: its `exif_get` reads any `Exif.Pentax.*` key.
- **exiv2's dispatch** — `third_party/exiv2/src/makernote_int.cpp`: lines 118–119 register a
  `Make` starting `PENTAX` or `RICOH` with `newPentaxMn` (line 757), and `newSamsungMn` (line 782)
  sends a Samsung note that opens `AOC\0` there too. `newPentaxMn` takes a note opening
  `PENTAX \0` as `PentaxDngMnHeader` (lines 450–483: IFD at byte 10, offsets from the note's start,
  `baseOffset` returning the note's own offset) and one opening `AOC\0` as `PentaxMnHeader`
  (lines 485–514: IFD at byte 6, offsets from the outer TIFF header). Under the Exif `MakerNote` tag
  both are the `Pentax` group (only a note in DNG's `DNGPrivateData`, tag `0xc634`, is
  `PentaxDng`), so every key here is `Exif.Pentax.*`. Both IFDs carry a next-IFD pointer, which
  exiv2 ignores (`tiffimage_int.cpp` lines 1814 and 1820). These are the two Pentax rows of the
  parent table, which `MakerNoteLayout::detect` resolves (the `Pentax` and `PentaxDng` dialects).
- **ExifTool** — `lib/Image/ExifTool/Pentax.pm` (not vendored; the tag tables are published at
  <https://exiftool.org/TagNames/Pentax.html>). Used only to cross-read a name or the on-disk type
  a body writes where exiv2's table type differs (see *Types* below); no tag here depends on it
  alone.

## What the view decodes

The view reads two dialects: `Pentax` (`AOC\0` + a byte-order mark, IFD at byte 6, offsets from the
TIFF header) and `PentaxDng` (`PENTAX \0` + a byte-order mark, IFD at byte 10, offsets from the
note's start). Each reads in the order its mark names, falling back to the outer order when the
mark is neither `II` nor `MM`; exiv2 ignores the mark and always inherits the outer order (the
divergence the parent table records), so the differential check uses notes whose mark agrees with
the outer stream.

The view keeps every entry of the note's IFD as a `gamut_ifd::Value` (`PentaxMakerNote::ifd`), so
any tag is reachable by number. These twenty-nine have typed accessors; each is checked against
exiv2 tag by tag in `crates/gamut-exif/tests/oracle_pentax.rs`:

| Tag | exiv2 key (`Exif.Pentax.` +) | exiv2 type (`pentaxmn_int.cpp`) | Accessor |
| --- | --- | --- | --- |
| `0x0000` | `Version` | `undefined` (line 1283) | `version` |
| `0x0001` | `Mode` | `unsignedShort` (line 1285) | `mode` |
| `0x0005` | `ModelID` | `unsignedShort` (line 1293) | `model_id` |
| `0x0006` | `Date` | `undefined` (line 1295) | `date` |
| `0x0007` | `Time` | `undefined` (line 1296) | `time` |
| `0x0008` | `Quality` | `unsignedShort` (line 1297) | `quality` |
| `0x0009` | `Size` | `unsignedLong` (line 1299) | `size` |
| `0x000d` | `Focus` | `unsignedLong` (line 1304) | `focus` |
| `0x000e` | `AFPoint` | `unsignedLong` (line 1306) | `af_point` |
| `0x0012` | `ExposureTime` | `unsignedLong` (line 1311) | `exposure_time` |
| `0x0013` | `FNumber` | `unsignedLong` (line 1313) | `f_number` |
| `0x0014` | `ISO` | `unsignedLong` (line 1315) | `iso` |
| `0x0016` | `ExposureCompensation` | `unsignedLong` (line 1318) | `exposure_compensation` |
| `0x0017` | `MeteringMode` | `undefined` (line 1321) | `metering_mode` |
| `0x0019` | `WhiteBalance` | `undefined` (line 1325) | `white_balance` |
| `0x001a` | `WhiteBalanceMode` | `undefined` (line 1327) | `white_balance_mode` |
| `0x001d` | `FocalLength` | `undefined` (line 1333) | `focal_length` |
| `0x001f` | `Saturation` | `undefined` (line 1337) | `saturation` |
| `0x0020` | `Contrast` | `undefined` (line 1339) | `contrast` |
| `0x0021` | `Sharpness` | `undefined` (line 1341) | `sharpness` |
| `0x0029` | `FrameNumber` | `undefined` (line 1357) | `frame_number` |
| `0x0037` | `ColorSpace` | `unsignedShort` (line 1370) | `color_space` |
| `0x003f` | `LensType` | `unsignedByte` (line 1379) | `lens_type` |
| `0x0047` | `Temperature` | `signedByte` (line 1386) | `temperature` |
| `0x004d` | `FlashExposureCompensation` | `signedLong` (line 1393) | `flash_exposure_compensation` |
| `0x004f` | `ImageTone` | `unsignedShort` (line 1396) | `image_tone` |
| `0x0050` | `ColorTemperature` | `unsignedShort` (line 1398) | `color_temperature` |
| `0x005d` | `ShutterCount` | `undefined` (line 1403) | `shutter_count` |
| `0x0229` | `SerialNumber` | `asciiString` (line 1456) | `serial_number` |

Notes on reading them:

- **Types.** exiv2's table type is the type exiv2 *writes* a new entry with; on read it keeps the
  type the entry has, and Pentax bodies write several of these tags with another one: ExifTool's
  `Pentax::Main` table lists `FNumber`, `MeteringMode`, `WhiteBalance` and `Contrast` as `int16u`
  where exiv2 says `unsignedLong` or `undefined`, and `ModelID` as `int32u` where exiv2 says
  `unsignedShort`. So every integer code (`mode` through `frame_number`, `color_space`,
  `image_tone`, `color_temperature`) accepts a single `BYTE`, `SHORT` or `LONG` and returns a
  `u32`, as the Sony view's codes do. The byte arrays (`version`, `date`, `time`,
  `shutter_count`) accept `BYTE` or `UNDEFINED` and come back whole. `lens_type` is a `BYTE`
  array, `flash_exposure_compensation` a single `SLONG`, and `serial_number` text; any other type
  or count reads as `None` and stays in `ifd()`.
- **`Temperature`** is a single signed byte, in °C, and `temperature` returns an `i8` whether the
  body stores it as `SBYTE` or as an unsigned `BYTE`, so `0xF6` reads as −10. exiv2 types the tag
  `signedByte` and relabels a stored `BYTE` as one (`toTypeId` in `tiffcomposite_int.cpp`, line
  1459), but its `DataValue` keeps every 8-bit value as an unsigned byte (`value.cpp`, line 135),
  so `exif_get` reports `246` for that entry; the differential check therefore compares the stored
  byte, not its sign.
- **Raw values.** Nothing is scaled or interpreted: `exposure_time` is in 1/100 000 s, `f_number`
  in tenths, `focal_length` in hundredths of a millimetre, `exposure_compensation` is biased by 50
  (50 is 0 EV), `date` is a big-endian year then month and day, `time` is hour, minute and
  second. `shutter_count` is returned as stored: newer bodies encipher it with `Date` and `Time`,
  which exiv2's `printShutterCount` undoes for display; the view does not.
- **Text** (`SerialNumber`) returns the text before the first NUL, which is what exiv2 reports;
  the raw value with any padding stays in `ifd()`. As for Canon (`../canon/README.md`), a text
  field holding any non-UTF-8 byte is unreadable through `gamut-ifd` and its accessor returns
  `None` where exiv2 still reports the prefix.
- **Offsets** are file-absolute in a `Pentax` note and note-relative in a `PentaxDng` one. A view
  built from the note's bytes alone (`MakerNote::pentax`) reads every value of a `PentaxDng`
  note, and of a `Pentax` note only the values that lie inside the note itself;
  `PentaxMakerNote::read` reads through the whole TIFF stream, as exiv2 does.

Not decoded, and not promised: the interpretation of any value (exiv2's `exif_print` names
`ModelID` codes and lens IDs; the view returns the numbers), `PreviewLength`/`PreviewOffset`
(`0x0003`/`0x0004`, which exiv2 reads as a thumbnail's size and data rather than as plain
values), the binary records exiv2 leaves undecoded (`ShotInfo`, `AEInfo`, `LensInfo`, `FlashInfo`,
`CameraInfo`, `AFInfo`, … `0x0205`–`0x0222`), the Pentax note a DNG carries in `DNGPrivateData`
(issue #1306), and Ricoh's own pre-Pentax notes (`Ricoh\0\0\0`, `RICOH\0II`, …), which exiv2 has no
reader for and which have no layout here, so they stay opaque.

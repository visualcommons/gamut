# Panasonic MakerNote (not a specification; issue #983)

Panasonic has never published the layout of its `MakerNote` (`0x927C`) payload. This directory
stakes what `gamut-exif`'s Panasonic view (`gamut_exif::PanasonicMakerNote`) is held to, before any
tag is decoded, as the parent table in
[`../README.md`](../README.md#makernote-dialects-not-a-specification-issue-418) asks of every
vendor.

## Sources

- **exiv2** — `third_party/exiv2/src/panasonicmn_int.cpp` at the pinned submodule commit
  `2cd987a731236037b6b78cbff897d08685a8ef49`: the `PanasonicMakerNote::tagInfo_[]` table (from
  line 259) names each tag of the note's IFD and the type exiv2 expects; `tags_int.cpp` line 145
  maps it to the `Panasonic` group. The same exiv2 is what `tooling/exiv2-oracle` builds, so it is
  both the written source and the differential oracle: its `exif_get` reads any
  `Exif.Panasonic.*` key.
- **exiv2's dispatch** — `third_party/exiv2/src/makernote_int.cpp`: line 117 registers a `Make`
  starting `Panasonic` with `newPanasonicMn` (line 745), which requires the 12-byte header plus a
  one-entry IFD (14 bytes, "without a next pointer") and builds the IFD with `hasNext = false`.
  `PanasonicMnHeader` (lines 416–448) matches the first 9 bytes, `Panasonic`, and puts the IFD at
  byte 12. The IFD inherits the outer byte order and its value offsets count from the outer TIFF
  header. This is the Panasonic row of the parent table, which `MakerNoteLayout::detect` resolves.
- **ExifTool** — `lib/Image/ExifTool/Panasonic.pm` (not vendored; the tag tables are published at
  <https://exiftool.org/TagNames/Panasonic.html>). Its `MakerNoteLeica10` entry reads the Leica
  D-Lux 7 note (`LEICA CAMERA AG\0`, IFD at byte 18, no next pointer, TIFF-header offsets) with
  the same Panasonic `Main` table (see [`../leica/README.md`](../leica/README.md)). Used only for
  that dialect and to cross-read a name or count; no tag here depends on it alone.

## What the view decodes

The view reads two dialects: `Panasonic` and `Leica10`, the Panasonic-format note of a
Panasonic-built Leica. exiv2 does not read `Leica10` (it registers no Leica maker), so for that
dialect the unit tests are the only check; the tag table is the same.

The view keeps every entry of the note's IFD as a `gamut_ifd::Value` (`PanasonicMakerNote::ifd`),
so any tag is reachable by number. These twenty-four have typed accessors; each is checked against
exiv2 tag by tag in `crates/gamut-exif/tests/oracle_panasonic.rs`:

| Tag | exiv2 key (`Exif.Panasonic.` +) | exiv2 type (`panasonicmn_int.cpp`) | Accessor |
| --- | --- | --- | --- |
| `0x0001` | `Quality` | `unsignedShort` (line 260) | `quality` |
| `0x0002` | `FirmwareVersion` | `undefined` (line 262) | `firmware_version` |
| `0x0003` | `WhiteBalance` | `unsignedShort` (line 264) | `white_balance` |
| `0x0007` | `FocusMode` | `unsignedShort` (line 268) | `focus_mode` |
| `0x000f` | `AFMode` | `unsignedByte` (line 270) | `af_mode` |
| `0x001a` | `ImageStabilization` | `unsignedShort` (line 272) | `image_stabilization` |
| `0x001c` | `Macro` | `unsignedShort` (line 274) | `macro_mode` |
| `0x001f` | `ShootingMode` | `unsignedShort` (line 276) | `shooting_mode` |
| `0x0023` | `WhiteBalanceBias` | `signedShort` (line 284) | `white_balance_bias` |
| `0x0024` | `FlashBias` | `signedShort` (line 286) | `flash_bias` |
| `0x0025` | `InternalSerialNumber` | `undefined` (line 288) | `internal_serial_number` |
| `0x0028` | `ColorEffect` | `unsignedShort` (line 297) | `color_effect` |
| `0x0029` | `TimeSincePowerOn` | `unsignedLong` (line 299) | `time_since_power_on` |
| `0x002b` | `SequenceNumber` | `unsignedLong` (line 304) | `sequence_number` |
| `0x002c` | `Contrast` | `unsignedShort` (line 306) | `contrast` |
| `0x002d` | `NoiseReduction` | `unsignedShort` (line 308) | `noise_reduction` |
| `0x0030` | `Rotation` | `unsignedShort` (line 314) | `rotation` |
| `0x0044` | `ColorTempKelvin` | `unsignedShort` (line 348) | `color_temp_kelvin` |
| `0x004b` | `ImageWidth` | `unsignedLong` (line 360) | `image_width` |
| `0x004c` | `ImageHeight` | `unsignedLong` (line 362) | `image_height` |
| `0x0051` | `LensType` | `asciiString` (line 368) | `lens_type` |
| `0x0052` | `LensSerialNumber` | `asciiString` (line 370) | `lens_serial_number` |
| `0x0089` | `PhotoStyle` | `unsignedShort` (line 412) | `photo_style` |
| `0x8000` | `MakerNoteVersion` | `undefined` (line 447) | `maker_note_version` |

Notes on reading them:

- **Types.** Every accessor returns its value only when the entry has exiv2's type and, for a
  scalar, a count of one. Anything else reads as `None` and stays in `ifd()`. `WhiteBalanceBias`
  and `FlashBias` are the raw `SSHORT` (ExifTool scales them by 1/3 EV); the view does not.
- **`UNDEFINED`** fields (`FirmwareVersion`, `InternalSerialNumber`, `MakerNoteVersion`) and the
  `AFMode` `BYTE` pair come back whole, as stored. `InternalSerialNumber` is text in Panasonic's
  bodies, but exiv2 types it `undefined` and so does the view; the caller decodes it.
- **Text** fields (`LensType`, `LensSerialNumber`) return the text before the first NUL, which is
  what exiv2 reports; the raw value with any padding stays in `ifd()`. As for Canon
  (`../canon/README.md`), stale non-UTF-8 bytes in that padding do not hide the text, and text
  that is itself not UTF-8 reads as `None` where exiv2 still reports its bytes.
- **No next-IFD pointer.** The IFD ends at its last entry (`gamut_ifd::IfdReader::read_ifd_unterminated`);
  the 4 bytes after it are value data or the end of the note, never read as a pointer.
- **Offsets** are file-absolute. A view built from the note's bytes alone (`MakerNote::panasonic`)
  can read only values that lie inside the note itself, while `PanasonicMakerNote::read` reads
  through the whole TIFF stream, as exiv2 does.

Not decoded, and not promised: the interpretation of any value (exiv2's `exif_print` names
`Quality` 2 "High"; the view returns the number), the binary records exiv2 keeps opaque
(`DataDump` `0x0021`, `FaceDetInfo` `0x004e`, `FaceRecInfo` `0x0061`, `PrintIM` `0x0e00`), the
`PanasonicRaw` IFD0 of an RW2 file (`tagInfoRaw_[]`, line 634, outside the `MakerNote` tag), and the
older `LEICA\0\0\0` Panasonic-built Leica notes, which have no layout (`../leica/README.md`).

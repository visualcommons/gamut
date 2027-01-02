# Sigma MakerNote (not a specification; issue #986)

Sigma has never published the layout of its `MakerNote` (`0x927C`) payload. This directory stakes
what `gamut-exif`'s Sigma view (`gamut_exif::SigmaMakerNote`) is held to, before any tag is
decoded, as the parent table in
[`../README.md`](../README.md#makernote-dialects-not-a-specification-issue-418) asks of every
vendor. Foveon-branded files carry the same note under a `FOVEON` signature.

## Sources

- **exiv2** — `third_party/exiv2/src/sigmamn_int.cpp` at the pinned submodule commit
  `2cd987a731236037b6b78cbff897d08685a8ef49`: the `SigmaMakerNote::tagInfo_[]` table (from line
  18) names each tag of the note's IFD and the type exiv2 expects. `tags_int.cpp` line 151 maps
  exiv2's `Sigma` group to that table. The same exiv2 is what `tooling/exiv2-oracle` builds, so it
  is both the written source and the differential oracle: its `exif_get` reads any
  `Exif.Sigma.*` key.
- **exiv2's dispatch** — `third_party/exiv2/src/makernote_int.cpp`: lines 110 and 121 register a
  `Make` starting `FOVEON` or `SIGMA` with `newSigmaMn` (line 802), which asks for the header plus
  an 18-byte IFD and builds a `SigmaMnHeader` (lines 536–569). That header accepts a note whose
  first eight bytes are `SIGMA\0\0\0` or `FOVEON\0\0` (the two version bytes after them are not
  compared), puts the IFD at byte 10, reads it in the outer stream's byte order, and leaves its
  value offsets counting from the outer TIFF header. The IFD carries a next-IFD pointer, which
  exiv2 ignores (`tiffimage_int.cpp` line 1839). This is the `Sigma` row of the parent table,
  which `MakerNoteLayout::detect` resolves (the `Sigma` dialect).
- **ExifTool** — `lib/Image/ExifTool/Sigma.pm` (not vendored; the tag table is published at
  <https://exiftool.org/TagNames/Sigma.html>). Used only to cross-read the on-disk type later
  bodies write where exiv2's table type differs (see *Types* below); no tag here depends on it
  alone.

## What the view decodes

The view reads the one `Sigma` dialect: `SIGMA\0\0\0` or `FOVEON\0\0`, two version bytes, then the
IFD at byte 10 in the outer byte order, with offsets from the TIFF header.

The view keeps every entry of the note's IFD as a `gamut_ifd::Value` (`SigmaMakerNote::ifd`), so
any tag is reachable by number. These twenty-three have typed accessors; each is checked against
exiv2 tag by tag in `crates/gamut-exif/tests/oracle_sigma.rs`:

| Tag | exiv2 key (`Exif.Sigma.` +) | exiv2 type (`sigmamn_int.cpp`) | Accessor |
| --- | --- | --- | --- |
| `0x0002` | `SerialNumber` | `asciiString` (line 19) | `serial_number` |
| `0x0003` | `DriveMode` | `asciiString` (line 21) | `drive_mode` |
| `0x0004` | `ResolutionMode` | `asciiString` (line 23) | `resolution_mode` |
| `0x0005` | `AutofocusMode` | `asciiString` (line 25) | `autofocus_mode` |
| `0x0006` | `FocusSetting` | `asciiString` (line 27) | `focus_setting` |
| `0x0007` | `WhiteBalance` | `asciiString` (line 29) | `white_balance` |
| `0x0008` | `ExposureMode` | `asciiString` (line 31) | `exposure_mode` |
| `0x0009` | `MeteringMode` | `asciiString` (line 33) | `metering_mode` |
| `0x000a` | `LensRange` | `asciiString` (line 35) | `lens_range` |
| `0x000b` | `ColorSpace` | `asciiString` (line 37) | `color_space` |
| `0x000c` | `Exposure` | `asciiString` (line 39) | `exposure` |
| `0x000d` | `Contrast` | `asciiString` (line 41) | `contrast` |
| `0x000e` | `Shadow` | `asciiString` (line 43) | `shadow` |
| `0x000f` | `Highlight` | `asciiString` (line 45) | `highlight` |
| `0x0010` | `Saturation` | `asciiString` (line 47) | `saturation` |
| `0x0011` | `Sharpness` | `asciiString` (line 49) | `sharpness` |
| `0x0012` | `FillLight` | `asciiString` (line 51) | `fill_light` |
| `0x0014` | `ColorAdjustment` | `asciiString` (line 53) | `color_adjustment` |
| `0x0015` | `AdjustmentMode` | `asciiString` (line 55) | `adjustment_mode` |
| `0x0016` | `Quality` | `asciiString` (line 57) | `quality` |
| `0x0017` | `Firmware` | `asciiString` (line 59) | `firmware` |
| `0x0018` | `Software` | `asciiString` (line 61) | `software` |
| `0x0019` | `AutoBracket` | `asciiString` (line 63) | `auto_bracket` |

Notes on reading them:

- **Text, raw.** Every accessor returns the stored text before the first NUL, which is what
  exiv2's `exif_get` reports; the raw value with any padding stays in `ifd()`. Nothing is
  interpreted: exiv2's `exif_print` strips a label such as `Expo:` from `0x000c`–`0x0012`,
  `0x0014` and `0x0016` (`printStripLabel`) and names the first letter of `ExposureMode` and
  `MeteringMode` (`print0x0008`, `print0x0009`); the view returns the text as stored, label
  included. As for Canon (`../canon/README.md`), stale non-UTF-8 bytes in that padding do not
  hide the text, and text that is itself not UTF-8 reads as `None` where exiv2 still reports its
  bytes.
- **Types.** exiv2 types every tag `asciiString`, and the view's accessors accept only `ASCII`.
  ExifTool's `Sigma::Main` table records that later bodies write `0x000c`–`0x0012` as one
  `rational64s` and `0x0014` as three, instead of labelled text. Such an entry is kept in `ifd()`
  as its `SRATIONAL` value and its accessor reads `None`; a numeric accessor for it is not
  promised.
- **Offsets** are file-absolute. A view built from the note's bytes alone (`MakerNote::sigma`)
  reads only the values that lie inside the note itself; `SigmaMakerNote::read` reads through
  the whole TIFF stream, as exiv2 does.

Not decoded, and not promised: the interpretation of any value, the numeric forms of the tags
above, and the tags ExifTool names beyond exiv2's table (`0x001a` on: preview image, lens and
later-body records), which stay reachable by number through `ifd()`.

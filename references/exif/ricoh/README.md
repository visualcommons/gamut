# Ricoh's Pentax-format MakerNote (`RICOH\0` + mark; not a specification; issue #1306)

Ricoh Imaging bodies from the GR III on write a Pentax-format MakerNote under a `RICOH\0` header,
both in Exif tag `0x927C` and straight into a DNG's `DNGPrivateData` (`0xC634`). Ricoh has never
published the layout. This file stakes the header shape `gamut_exif::MakerNoteLayout::detect`
resolves as the `RicohDng` dialect, before any code reads it, as the parent table in
[`../README.md`](../README.md#makernote-dialects-not-a-specification-issue-418) asks of every
dialect. The tags inside it are Pentax's, staked in [`../pentax/README.md`](../pentax/README.md)
and read by the same `PentaxMakerNote` view.

## Sources

- **Adobe's DNG SDK 1.7.1**, vendored as
  [`../../dng/dng_sdk_1_7_1_2611_20260609.zip`](../../dng/): `dng_sdk/source/dng_info.cpp`
  (SHA-256 `300a7f5b…30e8`), `dng_info::ParseDNGPrivateData`. Lines 1955–1966 read the block's
  leading bytes as a NUL-terminated name; line 2029 takes the `RICOH` branch when that name starts
  `RICOH` in any case (`dng_string::StartsWith`, whose `case_sensitive` defaults to `false`:
  `dng_string.h` lines 125–126, `dng_string.cpp` line 1388), so `Ricoh`, `RICOHX` or a `RICOH`
  with no NUL after it take it too. Lines 2044–2065 then require at least 8 bytes, fix the byte order to little-endian
  (`TempBigEndian temp_endian (stream, false)`, line 2056) and parse the IFD at byte 8 as a
  `tcPentaxMakerNote`, with `offsetDelta`, `minOffset` and `maxOffset` set so that a value offset
  `o` reads byte `o` of the private data and every value must lie inside it
  (`ParseMakerNoteIFD`, from line 906). The SDK reads no byte-order mark here.
- **ExifTool** — `lib/Image/ExifTool/Exif.pm` (module version 4.68; not vendored), tag `0xc634`'s
  `MakerNoteRicohPentax` entry ("Ricoh models such as the GR III"), and
  `lib/Image/ExifTool/MakerNotes.pm` (module version 2.20), the `MakerNoteRicohPentax` entry for
  tag `0x927C` ("used by cameras such as the Ricoh GR III"). Both have the condition
  `$$valPt =~ /^RICOH\0(II|MM)/`, the table `Image::ExifTool::Pentax::Main`,
  `Start => '$valuePtr + 8'`, `Base => '$start - 8'` (offsets from the note's own start) and
  `ByteOrder => 'Unknown'` (ExifTool settles the order from the IFD itself). `MakerNotes.pm` lists
  it before `MakerNoteRicoh`, whose case-insensitive `/^(Ricoh|…)/i` would also match: a
  `RICOH\0` note followed by `II` or `MM` is the Pentax format, and any other is Ricoh's own
  pre-Pentax format (`Image::ExifTool::Ricoh::Main`), which has no layout here.
- **exiv2** (`third_party/exiv2` at `2cd987a731236037b6b78cbff897d08685a8ef49`) has no reader for
  this shape: `newPentaxMn` (`src/makernote_int.cpp`, line 757), which a `RICOH` `Make` reaches
  (line 119), knows only `PENTAX \0` and `AOC\0`. exiv2 is therefore no oracle for it, and the
  shape is held by unit tests against the bytes above.

## Layout

| Bytes | Field |
| --- | --- |
| 0–5 | `RICOH\0` |
| 6–7 | `II` or `MM`, the note's byte order |
| 8– | the note's IFD (Pentax's tags), with a next-IFD pointer; value offsets count from byte 0 |

`MakerNoteLayout::detect` resolves this as dialect `RicohDng` for a `Make` naming Pentax, Ricoh or
Samsung (the vendors whose notes are Pentax-format), wherever the note sits: under `0x927C` or as
a DNG's whole `DNGPrivateData` (`MakerNote::from_dng_private_data`, `Exif::dng_maker_note`).
The name follows the `PentaxDng` dialect, which likewise appears under both tags. Because the
offsets count from the note's own start, a view over the note's bytes alone reads every value a
well-formed note holds, whatever `note_at` it is given.

### Where this reader differs

- **The mark is required and followed.** The SDK ignores bytes 6–7 and reads the IFD
  little-endian; ExifTool requires `II` or `MM` there and then detects the order from the IFD.
  Here the header must carry `II` or `MM`, and the IFD is read in the order it names. A body
  that writes `II` (every one the SDK was written for) is read the same by all three. A `RICOH\0MM`
  note is read big-endian here, where the SDK would misread it as little-endian. A `RICOH` block
  without a mark at byte 6 has no layout here, where the SDK reads it as a little-endian Pentax
  IFD: that is ExifTool's rule, and it keeps Ricoh's own pre-Pentax notes, which also open
  `RICOH`, from being read with Pentax's table.
- **The name is matched exactly.** Here the block must open `RICOH\0` byte for byte (ExifTool's
  case-sensitive rule); the SDK's case-insensitive prefix match also takes `Ricoh\0II`,
  `RICOHX…` or a `RICOH` followed by anything, none of which has a layout here. It is kept
  narrow because `MakerNoteLayout::detect` matches the same name under `0x927C`, where Ricoh's
  own pre-Pentax notes open `Ricoh` in either case
  ([`../pentax/README.md`](../pentax/README.md#the-note-in-a-dngs-dngprivatedata-issue-1306)).
- **A one-entry IFD is required**, as for every dialect (`../README.md`): 8 + 14 bytes. The SDK
  asks for 8 bytes before the branch and 14 for the IFD in `ParseMakerNoteIFD`, the same bound.

The shape is checked against a body's own bytes: `third_party/gamut-dng-samples` carries a CC0
in-camera Ricoh GR IIIx DNG whose `DNGPrivateData` opens `RICOH\0II` (issue #1325), read by
`tooling/gamut-dng-real-conformance/tests/dng_maker_note.rs`. No sample there carries the shape
under `0x927C`, which only unit tests hold.

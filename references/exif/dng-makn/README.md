# The MakerNote inside DNG `DNGPrivateData` (`Adobe\0MakN`; issue #989)

When Adobe DNG Converter turns a raw file into a DNG, it drops Exif tag `0x927C` and carries the
raw file's MakerNote in the DNG's `DNGPrivateData` tag (`50740`, `0xC634`, 0th IFD) instead,
inside an Adobe-format record. This directory stakes that record's layout, which
`gamut_exif::MakerNote::from_adobe_makn` and `gamut_exif::Exif::dng_maker_note` read, before the
parent table's vendor views are applied to the note.

## Sources

- **The DNG specification** — [`../../dng/DNG_Spec_1_7_1_0.pdf`](../../dng/), Chapter 4,
  `DNGPrivateData`: tag 50740, type `BYTE`, count the block's length, usage IFD 0. The block "must
  start with a null-terminated ASCII string identifying the data. The first part of this string
  must be the manufacturer's name". The specification states nothing else about Adobe's own
  block. Its other two rules ("All offsets within the private data must be offsets relative to
  the start of the private data", "byte-order independent") are what the `MakN` section works
  around: it keeps the note's original byte order and offset beside it, so that the note's own
  offsets, which are relative to neither, can still be resolved.
- **Adobe's DNG SDK 1.7.1**, Adobe's own reader of the block, vendored as
  [`../../dng/dng_sdk_1_7_1_2611_20260609.zip`](../../dng/). Everything below follows
  `dng_sdk/source/dng_info.cpp` (SHA-256 `300a7f5b…30e8`), `dng_info::ParseDNGPrivateData`:
  - line 2073 stops unless the identifying string is exactly `Adobe`;
  - lines 2076–2097 switch the stream to big-endian and walk sections from byte 6: a 4-byte key,
    a 4-byte length, then the data. A section that runs past the block is refused
    (`ThrowBadFormat`);
  - lines 2125–2170 read a `MakN` section only when its length exceeds 6. They take a 2-byte
    byte-order mark and a 4-byte big-endian `old_offset`, then copy the remaining
    `section_count - 6` bytes into their own stream. That stream is big-endian exactly when the
    mark is `MM`, and its offsets are resolved with `offsetDelta = -old_offset`
    (`ParseMakerNote`, line 1199). So a value offset `o` in the note reads byte
    `o - old_offset` of the note;
  - lines 2533–2542 advance to the next section, past one pad byte after an odd length.
- **ExifTool** — `lib/Image/ExifTool/DNG.pm` (module version 1.25; not vendored),
  `ProcessAdobeData` and `ProcessAdobeMakN`. Its notes for the MakN subroutine read "data has 6
  byte header (2 for byte order and 4 for original offset)". The data walk agrees with the SDK
  (`SetByteOrder('MM'); # always big endian`, `unpack("x${pos}a4N", …)`, and
  `++$pos if $size & 0x01; # (darn padding)`). It rebases the note with
  `$fix = $dataPos + $dirStart - $originalPos`, the same mapping. Its `%AdobeData` notes warn that
  the converter "doesn't properly handle information referenced from inside the maker notes that
  lies outside the original maker notes block". Such values are lost in the DNG. Here they would
  show up as a view's unreadable tags.
- **exiv2** (`third_party/exiv2` at `2cd987a731236037b6b78cbff897d08685a8ef49`) has **no** `MakN`
  reader. `src/tiffimage_int.cpp` line 1442 routes `0xc634` in IFD0 to `newTiffMnEntry`, so the
  block goes to the same make-keyed MakerNote factory as `0x927C`
  (`TiffMnCreator::create`, `src/makernote_int.cpp`). The only shape that factory recognises
  there is Pentax's in-camera `PENTAX \0` note (`newPentaxMn`, line 757). On a Canon DNG it reads
  the `Adobe\0MakN` block as a bare Canon IFD at byte 0: exiv2 0.28.9 on the corpus files below
  reports `Directory Canon with 25665 entries considered invalid` (25665 is `0x6441`, the bytes
  `Ad`). exiv2 is therefore no oracle for this record.

## Layout

All multi-byte fields of the record are big-endian, whatever the DNG's or the note's byte order.

| Bytes | Field |
| --- | --- |
| 0–5 | `Adobe\0`, the identifying string |
| then, repeated | a section: 4-byte key, u32 data length `n`, `n` data bytes, one pad byte if `n` is odd |

A `MakN` section's data:

| Bytes (within the data) | Field |
| --- | --- |
| 0–1 | `II` or `MM`: the byte order of the raw file the note came from |
| 2–5 | u32: the note's offset in that raw file, counted from its TIFF header |
| 6– | the note, byte for byte as it stood at `0x927C`'s value in the raw file |

`from_adobe_makn` returns the note bytes and these two fields as `AdobeMakerNote::byte_order` and
`AdobeMakerNote::original_offset`. A vendor view needs no other change: it takes them as its
`outer` and `note_at` arguments. The note's dialect is resolved as for a `0x927C` note, with the
original byte order standing in for the outer stream's. A file-absolute
(`OffsetBase::TiffHeader`) offset then reads byte `offset - original_offset` of the note, which
is the SDK's `offsetDelta`. A note-relative offset is unaffected by the base.

On a rewrite nothing is rebased. `DNGPrivateData` is an ordinary `BYTE` tag of the 0th IFD, kept
verbatim by the model. The record's offsets name positions in the original raw file, not in the
DNG, so moving the record within the DNG invalidates none of them. The writer's pin for `0x927C`
(issue #263) is not needed for it.

### Where this reader differs

- **A mark that is neither `II` nor `MM` refuses the record.** The SDK reads any mark other than
  `MM` as little-endian, and ExifTool returns without reading (`return 0 unless SetByteOrder(…)`).
  This reader does what ExifTool does: a byte order nothing names is not guessed. A converter that
  wrote either mark is read the same by all three.
- **A section running past the block ends the walk with no note.** The SDK throws, and ExifTool
  stops (`last`) and warns. The answer is the same in each: no note.
- **Only the first `MakN` section with a note in it is read.** The SDK does not stop there: it
  parses every `MakN` section longer than 6 bytes (lines 2125–2170 sit inside the section loop),
  and each `ParseMakerNote` call overwrites whatever fields an earlier one set, so for a block
  with two such sections the SDK's result is the later note's wherever the two notes set the same
  field. This reader returns one `AdobeMakerNote`, so it must pick one, and it takes the first
  because the converter writes one `MakN` section per DNG. The corpus below holds exactly one, and
  no source above describes a block with two. Stopping at the first also means a section after
  it that runs past the block does not cost the note, where the SDK throws. A block that does
  carry two notes reads here as its first.
- **A `MakN` section that is only its 6-byte header is passed over.** This is the SDK's
  `section_count > 6`. ExifTool accepts 6 bytes and then finds no IFD to read.
- **The 18-byte header of a JPEG that Camera Raw converted is not adopted.** ExifTool skips 12
  extra bytes when the note opens `00 00 00 01`, and its own comment says this "won't work in most
  cases" and that "the last 12 bytes of the maker notes will be missing". The SDK has no such
  case. Such a record reads here as its 6-byte header followed by a note that resolves to no
  vendor layout, or to one whose tags are unreadable.

## The corpus

The three `adobe-dng-converter/canon-5d3` files in `third_party/gamut-dng-samples` (CC0-1.0, from
raw.pixls.us) hold the same `DNGPrivateData` value, byte for byte. It is extracted whole into
`crates/gamut-exif/tests/fixtures/`:

| Fixture | Source file (corpus SHA-256) | Value at (file offset) | Length | Fixture SHA-256 |
| --- | --- | --- | --- | --- |
| `canon_5d3_dng_private_data.bin` | `adobe-dng-converter/canon-5d3/lossless.DNG` (`31181167…4a55`) | 7542 | 68560 | `8d507447…fc62` |

`uncompressed.DNG` (`95dc76a2…b2e1`) holds it at 7542 too and `lossy.DNG` (`15932685…64b7`) at
7662. Each DNG is a little-endian TIFF whose header is at file offset 0. Re-extract with
`dd if=FILE of=FIXTURE bs=1 skip=7542 count=68560`. The 0th IFD entry `c634 0001 00010bd0
00001d76` (tag, `BYTE`, count 68560, offset 7542) locates it.

The record is one `MakN` section of 68546 bytes: mark `II`, original offset 996, and a 68540-byte
note. That note is a `Canon` dialect IFD of 42 entries. Read at 996 in little-endian order, every
value offset falls inside the note. `crates/gamut-exif/tests/maker_note_dng_makn.rs` holds the
Canon view to values the converter wrote elsewhere in the same DNG, from the same raw file:

| Canon tag | View reads | Cross-check |
| --- | --- | --- |
| `0x0006` ImageType | `Canon EOS 5D Mark III` | the DNG's `Model` and `UniqueCameraModel` |
| `0x0007` FirmwareVersion | `Firmware Version 1.2.3` | the DNG's XMP `aux:Firmware` `1.2.3` |
| `0x0010` ModelID | `0x80000285` | exiv2's `canonmn_int.cpp` line 341, `EOS 5D Mark III` |
| `0x0095` LensModel | `EF70-200mm f/2.8L IS II USM` | the DNG's `LensModel` |

The 74 bytes of `0x0095` LensModel are the name, NUL padding, and the stale bytes `fd ff 48 cc`. They
are not UTF-8 as a whole, but the text before the first NUL is, so the view reads it
([`../canon/README.md`](../canon/README.md)). Read at the record's own DNG position (7562) instead of
996, `ImageType` is unreadable: the original offset is what places the note.

# Experiment #311: what the decoder security audit found

**Result: every defect below is fixed, and every issue the audit filed is closed.** The checklist and
each crate's standing verdict are in [`docs/security-audit.md`](../../docs/security-audit.md); this
file keeps the defects, the measurements taken before and after each fix, and the superseded survey
counts.

These are audit-time observations, not a benchmark: there is no `run.sh`. The survey and smoke
commands are in the document's "Method" section. Timings are from the
machine each audit ran on, and name their build only where the audit recorded it. The rows as first written, with every per-site argument, are
`docs/security-audit.md` at `2e4044af`.

## Method

The survey ran at `master@a0727765`; the limits column was restated at `master@eb3cd469`, after #1226
moved every decoder onto the workspace's default caps. `unwrap`, `expect`, `panic!` and `unreachable!`
counted zero in every crate. Most defects were found by reading. The 60-second smoke found one, the
gamut-jpeg `Td` panic, and one false report, in the `ifd_read` target's own accounting: an `ASCII`
value with no terminating NUL decodes one byte longer than it is on disk.

## Defects and measurements

| Crate | Issue | Before | After |
|---|---|---|---|
| gamut-png | #1262 | `AbiZlibInflater`'s IHDR-sized buffer could pass `isize::MAX` and panic | bounded by 1032× the IDAT |
| gamut-jpeg | #1263 | `lossless::decode` indexed four Huffman slots with a `Td` nibble of up to 15 and panicked; `jpeg_decode` found it in its first minute of driving the lossless reader | `Td` is refused past 3 (Table B.3) |
| gamut-jpeg | #1263 | block grids, lossless samples (from a 128 MiB scan) and the presented raster were sized by products that wrap or pass `isize::MAX` on a 32-bit target | sized by a checked `buffer_len` |
| gamut-jpeg | #1263 | a progressive coefficient grid was reserved at the SOF2, before any scan data | reserved by the first scan whose bytes could code it |
| gamut-jpeg | #1286, #1322 | a progressive frame's 896 permitted scans each walked the whole block grid, from a 9 KB stream | `max_scans`, and a scan is refused past the blocks its bytes could code |
| gamut-webp | #1264 | a VP8 frame read its partitions past their end as zeros, so a few hundred bytes declaring 16383² reconstructed every macroblock | stops one row past the data, as libwebp does |
| gamut-jxl | #1288 | jxl-rs 0.4.3 zero-filled ~1 GiB for a 12-byte stream's TOC-declared section | capped at the input (jxl 0.8.0); no allocation over 1 MiB |
| gamut-jxl | #1291 | `AbiJxlDecoder` sized its output from the header before the caller's limits | limits checked before any backend runs |
| gamut-av1 | #1267 | an explicit tile grid past 64 × 64 was accepted, up to 512 columns at 32768 wide | refused |
| gamut-av1 | #1267 | `split_tiles` added one to a 4-byte size before comparing it, overflowing a 32-bit `usize` | compares first |
| gamut-av1 | #1310 | the padded `CurrFrame` could wrap or pass `isize::MAX` on a 32-bit target; a tile decoded padding zeros to its end | `planes_fit` refuses the frame; a tile stops at the first overrun superblock |
| gamut-av1 | #1329 | on a 32-bit target with raised limits, superres's upscaled plane (65536 × 16384 coded at half width) and doubling output planes passed `isize::MAX` | held by `planes_fit`; planes reserved whole |
| gamut-heif | #1269 | `clap_offset` overflowed an `i64` for a window 4294967294 wide over an offset denominator of 4294967295 | `i128` |
| gamut-heif | #1311 | item lookup was a linear scan, `O(n²)` in a grid's tiles | sorted index, binary search |
| gamut-heic | #1270 | `AbiHevcDecoder` copied the payload before its limits check; a caller-set bit depth of 248 overflowed `u8` | checked first; saturates |
| gamut-isobmff | #1271 | every `ipma` association cloned its property: 255 associations to one 1 KiB property by each of 5 000 repeated `infe` ids copied 1.3 GB from about 100 KiB | each property parsed once and shared |
| gamut-isobmff | #1271 | an `iloc` extent of zero-width fields bought 65 535 iterations and 1 MiB from six bytes | one extent stands for all |
| gamut-isobmff | #1271 | `C2paSlot::store_range` overflowed near `u64::MAX`; `ImageOverlay::parse` panicked on a `usize::MAX` `reference_count` | saturates; reserves nothing |
| gamut-isobmff | #1313 | a zero `extent_length` read as empty | read as the rest of the container (§8.11.3.3) |
| gamut-tiff | #1261, #1226 | a tiny CCITT strip reserved a zeroed buffer of up to 32 MiB; `decode_strips` and `decode_tiles` reserved the page from the header | output grows as the data decompresses |
| gamut-tiff | #1272 | a band of tiles was decompressed whole before cropping: 26 456 682 bytes held for a 4 KiB page of 16 × 4096 tiles, 8 GiB for a 32768 × 1 RGBA16 page of 1 × 32768 tiles | each tile is cropped as it decompresses |
| gamut-tiff | #1272 | the default limits admit a 2³¹-byte RGBA16 page or tile, a capacity-overflow panic on a 32-bit target; G4 positions cast to `i32` overflowed past a 2³¹-pixel row | refused past `isize::MAX`; positions are `usize` |
| gamut-tiff | #1314 | about 2.5 MB of 2560-pixel make-up codes overflowed a 32-bit `usize` | the sum is held to a limit at every code |
| gamut-core | #1315 | `ImageBuf::zeroed` panicked past `isize::MAX` bytes | returns an error |
| gamut-dng | #1107 | no caller-set limits | `DngDecoder::with_limits` |
| gamut-dng | #1273 | 16 previews naming one Deflate strip decoded 16 full rasters | sub-images share one pool |
| gamut-dng | #1273 | a 4096 × 2 raw in 16 × 1024 tiles held 8 MiB to assemble 16 KiB | each tile is cropped as it decodes |
| gamut-dng | #1273 | a zero `BitsPerSample` sized a raster from no bytes; 65535 samples per pixel multiplied the pixel cap | held to `1..=16` and `1..=5` |
| gamut-dng | #1273 | chunks were copied once per offset naming them; `SubIFDs` offsets a few bytes apart were each walked, with a linear scan per visit | shared ranges of one buffer; a visited set bounded by the file |
| gamut-dng | #1273 | a `ProfileGainTableMap(2)` count of 2³¹ × 2³¹ × 1 wrapped its length to 64 bytes and reserved 2⁶² gains; `gain_at` and `HsvTable::entry` overflowed on caller-set fields | checked |
| gamut-dng | #1273 | `LONG` tags were narrowed with `as`, so `CFARepeatPatternDim = 65538 × 2` read as `2 × 2` | refused |
| gamut-ifd | #1316 (fixed by #1274) | 65 535 tags naming one 10 MB blob copied about 650 GB; 65 536 chained directories could re-parse one run of records | copies held to the input's length |
| gamut-ifd | #1274 | a 786 KB directory of 65 535 descending tags took 0.84 s (release build) | 6 ms |
| gamut-exif | #1274 | a `Leica4` note of 1 000 repeated subdirectory tags (112 KB) read 100 MB; the Olympus view read one directory 15 times and held it 16 times | each distinct offset read once |
| gamut-exif | #1277, #1319 | a 72 006-byte Canon note whose 1 000 entries name one 60 000-byte value copied 60 000 bytes at `note_at = 0` and 60 000 000 at `0xF000_0000` | exactly 72 006 bytes read |
| gamut-exif | #1320 | the writer truncated thumbnail offsets and lengths past 4 GiB | refused |
| gamut-deflate | #1275 | a bomb refused under a 64 KiB cap reserved 130 752 bytes | reserves exactly |
| gamut-icc | #1276 | a 980 140-byte profile whose 40 000 rows name one `ui08` element decoded 20 GB; a 640 160-byte one-`mluc` profile, 4 GB of text | each distinct place decoded once |
| gamut-icc | #1276 | `rcs2` reserved about 1.3 MB before reading it; `text_description_len` wrapped a 32-bit `usize` | checked first |
| gamut-xmp | #1260 | a 180 KB packet of 5 000 nested levels overflowed the stack; past 65 535, quick-xml's `u16` counter | the 257th level is refused |
| gamut-xmp | #1278 | a 112 KB packet naming one 100 000-byte namespace 2 000 times peaked at 395 MB | copies held to 32× the body |
| gamut-xmp | #1278 | at 40 000 names (0.4–1.1 MB), the top-level merge took 2.5 s, the `rdf:Alt` language check 1.1 s, the duplicate-attribute check 3.8 s (on `rdf:Description`, with the merge) and the namespace resolver 2.2 s | 0.39 s for all four at 200 000 names each |
| gamut-iptc | #1279 | `creator_contact_info()` on 40 000 fields (858 KB) took 3.2 s | 15 ms |
| gamut-metadata | #1280, #1321 | `extract` on 40 000 `dc:` attributes (549 KB) beside a one-dataset IIM block took 2.6 s (debug build) | 0.45 s for 200 000 (debug build) |
| gamut-metadata | #1280 | `12345678` then `U+0085` in a `SubSecTime*` value panicked in `String::truncate(10)` | cut at a character boundary |
| gamut-cmm | #1281 | building sRGB → a profile whose three TRCs are one 2^18-entry ramp (525 KB) took 466 ms (release build) | 3 ms |
| gamut-cmm | #1281 | a foreign `Transform` declaring 17 channels panicked, and 0 chunked by zero; `pixels × channels` overflowed a 32-bit target and accepted a short `dst` | counts checked first; pixel counts compared |

## Approaches rejected

Both concern gamut-ifd's copy budget.

- **Refunding a failed read's charge** (the #1277 review's first fix). Every entry of a lenient decode
  could then allocate and zero up to the remaining budget again: a 65 535-entry placed note took 1.83 s
  at 4 MiB values and 18.3 s at 32 MiB, against 3.6 ms before, and 65 535 entries naming one unreadable
  4 096-byte value allocated 268 MB against a 790 KB budget. With the charge kept they allocate 4 096
  bytes in all. The problem it addressed, a value before the note spending an in-note value's budget (a
  94-byte Canon note at 1 000 with a 64-byte value at 900 lost its in-note entry), is solved by denying
  the span through `ReadAt::readable` before it is charged.
- **Counting a partial lenient decode as paid.** A later decode of that offset then copied every value
  uncharged: an `ExifIFD` pointer back to IFD 0 turned a 44 KB file into 40 MB of copies. Charging every
  re-decode instead was refused too, because the audit walk re-decodes a top-level directory that a
  pointer also names.

## Survey counts that moved

Restriction-lint counts at an earlier head against the count the verdict cites. Crates whose counts did
not move are omitted.

| Crate | Index | Arith | Cast | Alloc sites |
|---|---|---|---|---|
| gamut-webp (survey → `d9c1e3df`) | 443 → 509 | 599 → 713 | 137 → 165 | 43 → 48 |
| gamut-riff (→ #1265) | 23 → 1 | 21 → 15 | 10 → 7 | 2 |
| gamut-jxl (→ `9c4a251b`) | 6 → 5 | 16 | 1 → 2 | 7 |
| gamut-av1 (`a0727765` → #1310 → #1329) | 611 → 643 → 773 | 1044 → 1095 (from #1310) | 139 → 137 (from #1310) | 51 → 64 |
| gamut-avif (`a0727765` → `9e8fa70f`) | 23 | 39 → 42 | 9 → 11 | 4 |
| gamut-heif (`a0727765` → `d5ccc293`) | 32 | 84 → 85 | 17 → 18 | 3 |
| gamut-isobmff (`a3fbfa16` → #1271) | 29 → 27 | 15 → 13 | 25 | 13 → 12 |
| gamut-tiff (`a0727765` → `20df0469` → #1272) | 45 → 41 | 105 → 93 → 90 | 32 → 16 (from `20df0469`) | 16 → 13 |
| gamut-dng (`a0727765` → `12716b40`) | 85 → 89 | 88 → 91 | 42 → 33 | 32 → 33 |
| gamut-ifd (`a0727765` → #1274) | 92 → 90 | 73 → 69 | 21 → 18 | 18 → 20 |
| gamut-icc (`a0727765` → #1276) | 29 | 28 → 33 | 36 | 36 |
| gamut-exif (`a0727765` → `91e46e9`) | 6 → 7 | 5 → 7 | 5 | 4 |

Superseded smoke runs: `webp_decode`, 3 954 runs at the survey against 63 882 at #1264; `exif_parse`,
400 324 runs in 61 s at #1277's first round against 408 346 at its last.

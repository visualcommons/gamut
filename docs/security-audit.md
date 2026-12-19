# Decoder security audit

Every gamut decoder accepts bytes an attacker controls. This document is the bar each one is held
to, the method that checks a crate against it, and where each crate stands. It is the checklist
[#311](https://github.com/visualcommons/gamut/issues/311) asks for. The per-crate issues it filed
carry the work, one issue per crate. #311 stays open as their tracker until all of them close.

The audit is **posture**, not proof. The fuzz tier (`tooling/gamut-fuzz`) searches for
counterexamples; this checklist states what a crate must be able to *argue* about every
untrusted-input entry point, with the evidence that settles each claim. A crate passes when every
item below reads **Pass** in its row, each with that evidence.

## The checklist

An **untrusted-input entry point** is any public function that takes file bytes, or a model parsed
from file bytes. A parsed ICC profile or a parsed metadata block counts too: every value in it is
still the writer's choice. `docs/testing.md`'s per-crate table names the entry points in its
"Fuzz entry point" column.

1. **Limits on every untrusted-input entry point.** A decoder that sizes an output from a header
   takes a caller-set `DecodeLimits` (`gamut_core::DecodeLimits`; gamut-heif still defines its
   own, until #1232 adopts the core type). Its default is bounded, and it is checked **against the header before any
   buffer is sized from it**. A parser whose output only borrows from the input, or is bounded
   by the input's length, needs no limit, and its row says why. Structural recursion (IFD trees,
   HEIF derivations, XML nesting) has a fixed depth cap.
2. **No panics on hostile input.** Library code has no `unwrap`, `expect`, `panic!` or
   `unreachable!` (`AGENTS.md` already forbids the first two). Every slice index and every
   `assert!` that input can reach is proven in range by a prior check, cited at the site, or
   rewritten as `get` with a typed error. A stack overflow counts as a panic here, and it is worse
   than one: it aborts the process.
3. **No unbounded allocation.** Every `with_capacity`, `vec![_; n]`, `reserve` and `resize` whose
   size an input influences is bounded by item 1's limit, by the bytes left in the input, or by a
   constant. A reservation sized from a declared count is made only after the count has been
   checked against what the data can actually deliver.
4. **Checked arithmetic on attacker sizes.** Products and sums of declared dimensions, counts,
   offsets and lengths use `checked_*` (or are proven bounded by a prior check), and narrowing
   casts of them use `try_from`. In a release build an overflow does not panic: it **wraps** to a
   small value that passes the very check it should have failed.
5. **`unsafe` posture.** `#![forbid(unsafe_code)]` everywhere, except the six hot-path crates
   that `AGENTS.md` lets `deny` it, with no `#[expect(unsafe_code)]` exception. A crate with an
   `extern "C"` surface also qualifies if that surface stays in its one named module.
6. **A fuzz target and a clean 60-second smoke.** Every entry point is driven by a
   `tooling/gamut-fuzz` target, and each target runs clean for 60 seconds from its committed seeds.

## Method

Items 2–4 start from a mechanical survey. Its counts say **where to look**, not what is wrong.
The lints are Clippy *restriction* lints, and most sites they flag are sound. A per-crate issue
exists to turn each site into a verdict.

```bash
# Items 2 and 4: library code only (`--lib` drops `#[cfg(test)]`).
cargo clippy --lib --all-features -p gamut-<crate> -- -A clippy::all \
  -W clippy::unwrap_used -W clippy::expect_used -W clippy::panic -W clippy::unreachable \
  -W clippy::indexing_slicing -W clippy::arithmetic_side_effects -W clippy::cast_possible_truncation

# Item 3: allocation sites in library code; the survey stops at each file's `#[cfg(test)]`.
rg -n 'with_capacity\(|vec!\[[^\]]*;|\.reserve(_exact)?\(|\.resize\(' crates/gamut-<crate>/src

# Item 5.
rg -n '^#!\[(forbid|deny)\(unsafe_code\)\]' crates/gamut-<crate>/src/lib.rs

# Item 6, one target at a time and never in parallel; see tooling/gamut-fuzz/README.md.
mise run fuzz <target> tooling/gamut-fuzz/state/<target> tooling/gamut-fuzz/corpus/<target> -- -max_total_time=60
```

The allocation scan sees only explicit reservations. It misses a `Vec` that grows through
`push`, `extend` or `collect` in a loop whose bound is a declared count, and such loops are found
only by reading for item 3.

A clean smoke is weak evidence. Sixty seconds from cold explores shallowly, and libFuzzer's
`-max_len` defaults to the largest seed, so a defect that needs a large input is out of its reach.
The defect #1260 needs a 180 KB input to reach a depth of 5 000, and that is how the smoke missed it. Size- and depth-driven
defects are found by reading for items 1–4, and the fuzz tier is not a substitute for that
reading.

## Where each crate stands

The survey ran at `master@a0727765`; the limits column and the defects below were restated at
`master@eb3cd469`, after #1226 moved every decoder onto the workspace's default caps. The full survey for each crate, with its allocation-site
list, is in its issue. "Index", "arith" and "cast" are the `indexing_slicing`,
`arithmetic_side_effects` and `cast_possible_truncation` counts. `unwrap`, `expect`, `panic!` and
`unreachable!` counted **zero** in every crate below, and every crate holds item 5.

| Crate | Issue | Limits (item 1) | Index | Arith | Cast | Alloc sites | Fuzz targets (60 s smoke) |
|---|---|---|---|---|---|---|---|
| `gamut-png` | #1262 | Pass: `check_limits` holds IHDR to `with_limits` before any pixel buffer, and refuses samples or a stream past `isize::MAX` bytes; inflated metadata shares a 16 MiB budget; the report walk takes `DeconstructLimits` | 125, Pass: decode-side slices have lengths `check_limits` fixed (`unfilter_stream`, `unfilter_row`, `unpack_scanlines`, `scatter`) or are fixed-size arrays (chunk header, cHRM, mDCV); the rest are encoder-side | 132, Pass: attacker sizes are `checked_*` products (`native_bytes`, `expected_stream_len`, `decode_canvas`) or bounded by them, and chunk offsets by the input | 11, Pass: decode-side casts are `u32`→`usize`, an index under 256 to `u8`, or an 8-bit average to `u8`; the rest are encoder-side | 29, Pass: pixel buffers are sized only after the IDAT inflated to `check_limits`' length, metadata under its budget, PLTE by the input; `AbiZlibInflater`'s IHDR-sized buffer is now bounded by 1032× the IDAT, and could panic past `isize::MAX` before #1262 | `png_decode` clean (1 230 073 runs in 61 s) |
| `gamut-jpeg` | #1263 | Pass | 204 | 289 | 52 | 32 | `jpeg_decode` clean |
| `gamut-webp` | #1264 | Pass: `check_limits` holds the `VP8 `/`VP8L` header's frame (or, with `with_scaled_size`, the scaled output) to `with_limits` before any frame-sized buffer and before any backend is offered the job; a header that cannot be peeked is one both built-in decoders refuse before allocating. A scaled decode still reconstructs the full frame first, bounded only by the format's 14-bit sides (16384²), `STATUS.md`'s deferred streaming row; `metadata` copies payloads bounded by the input; VP8L recursion is depth 2 | 443, 509 at `d9c1e3df` (the crate grew, #1212's rescaler among it), Pass: decode-side indices are into fixed tables by tree-coded or clamped values (`tokens`, `quant::clamp_q`, the VP8L 4-entry transform set), planes `FrameBuffers::new` sized from the macroblock grid it walks, VP8L buffers of exactly `width × height` (`read_image`), an LZ77 copy whose `dist ≤ i` and `end ≤ num_pixels` are checked first, prefix symbols and colour-cache slots read with `get`, and an `ALPH` plane whose raw length is checked equal to the frame's; the rest are encoder-side | 599, 713 at `d9c1e3df`, Pass: attacker sizes are 14-bit sides (VP8L `read_image` takes a `checked_mul` against 16384²), `checked_add` LZ77 ends, partition sizes bounded by `split_at_checked` and compared with a `BoolDecoder`'s position as a (bytes, bits) pair, never as an `8 × len` bit count that a 32-bit `usize` overflows past 512 MiB, and the byte budget a `u64` product; `w × h × 4` buffers are bounded by that budget, itself at most `usize::MAX` | 137, 165 at `d9c1e3df`, Pass: decode-side casts are channel extraction to `u8`, 14-bit fields to `u16`, `u32`→`usize`, a literal symbol under 256 to `u8`, and a VP8L distance to `u32` after it is held at ≥ 1; the rest are encoder-side | 43, 48 at `d9c1e3df`, Pass: frame buffers are sized after `check_limits`, prefix tables by the alphabet (≤ 2328), the colour cache by its 11-bit cap and the group list by codes the input must carry. VP8L's single-symbol codes let a few bytes code a whole frame, so its raster is bounded by the limits, not the input. Before #1264 a VP8 frame read its partitions past their end as zeros, so a few hundred bytes declaring 16383² reconstructed every macroblock; it now stops where libwebp's `eof_` does, one row past the data | `webp_decode` clean (63 882 runs in 61 s from the committed seeds, against the survey's 3 954), `riff_chunks` clean (4 614 356 runs in 61 s) |
| `gamut-riff` | #1265 | Pass: every reader borrows payloads from the input, and no allocation is sized from a declared size | 23, now 1 (encoder-side, a constructor-held 12-byte header) | 21, now 15, all sound: bounded by the input length, a 24-bit field, or a check the encoder makes first | 10, now 7: all encoder-side, after a range check | 2, both encoder-side; decode `Vec`s grow one per chunk framed | `riff_chunks` clean (5 026 410 runs in 61 s) |
| `gamut-jxl` | #1266 | Pass for the built-in jxl-rs tail; a pushed codec-abi backend's output is sized from the header before the caller's limits are checked (#1291) | 6 | 16 | 1 | 7, Pass: the built-in tail's raster is sized after `check_limits`, the codec-abi output by the fixed `1 << 28`-sample ceiling, the extra-channel list by the parsed header, and the `ffi` sites are encoder-side; jxl-rs's own TOC-declared section reservation, a zero-filled ~1 GiB from a 12-byte stream under jxl 0.4.3, is capped at the input since jxl 0.8.0 (#1288) | `jxl_decode` clean (35 613 runs in 61 s, from cold) |
| `gamut-av1` | #1267 | Pass for `inspect` and `decode`: `validate` holds each frame header's `UpscaledWidth × FrameHeight` and decoded size (every plane, one byte per 8-bit sample) to `with_limits`, and `TileCols × TileRows` to `with_max_tiles` (default 4096), before tile framing and before `decode` sizes `CurrFrame`; `inspect` allocates nothing frame-sized. Sides are at most 2¹⁶ (`frame_width_bits ≤ 16`) and the grid at most 64 × 64 (§6.8.14; an explicit grid past it was accepted before #1267, up to 512 columns at 32768 wide). Partition recursion is depth 5 (64×64 to 4×4) | 643 (611 at `a0727765`; #1013's pixel decode added the rest). Header layer, 18, Pass: the OBU payload is split at an end `checked_add` held to the input, CDEF strengths index `[u8; 8]` by `i < 1 << cdef_bits` (a 2-bit field), `REMAP_LR_TYPE` a 2-bit field, the segmentation arrays their `MAX_SEGMENTS`/`SEG_LVL_MAX` loop bounds, and `decode`'s tile spans `MiRowStarts`/`MiColStarts` by `n / TileCols < TileRows`, since `split_tiles` returns exactly `TileCols × TileRows` tiles. Pixel path, 107 (`decode/tile.rs`, `tile/coeffs.rs`, `predict.rs`, `block.rs`) plus the `transform`/`quant`/`cdf`/`tile` code it reuses: open, #1310 | 1044. Header layer, 74, Pass: attacker sizes are sides of at most 2¹⁶, so superblock counts (≤ 1024), `MiCols` and the superres product stay far inside `u32`, `decoded_bytes` is a `u64` product of them, and an OBU's `obu_size` is a LEB128 the reader holds to 32 bits before a `checked_add`. `split_tiles` added one to a 4-byte `tile_size_minus_1` before comparing it with the payload, which overflows a 32-bit `usize` (wasm32: a debug-build panic, a release-build "empty tile"); since #1267 it compares first. Pixel path, 267: open, #1310 | 139. Header layer, 33, Pass: `f(n) as u8` reads of at most 8 bits, `su(7) as i8` (−64..=63), a segment index under 8 to `u8`, and tile counts (at most one per superblock, ≤ 1024) to `u32`. Pixel path, 30: open, #1310 | 64 (51 at `a0727765`), Pass for every site `decode` reaches: `CurrFrame` and the MI-cell array are sized after `validate`, padded to whole superblocks; above/left contexts are `O(MiCols)`/`O(MiRows)` per tile; per-transform buffers (`coeffs`, `reconstruct`, `predict_intra`, `inverse_transform_2d`) are at most 64 × 64; the tile list is under the tile cap. Entropy coding lets a few bytes of skip blocks code a whole frame, so the raster is bounded by the limits, not the input. Its peak is the 16-bit `CurrFrame` plus the 8-bit output, about 3 bytes per budgeted byte, down from about 5 before #1267 cropped and narrowed in one pass. The rest are encoder-side | `av1_inspect`, extended by #1267 to run `decode` too under a 16 MiB budget, with two lossy seeds: clean (116 545 runs in 61 s from the committed seeds, peak RSS 450 MB) |
| `gamut-avif` | #1268 | Pass: `decode_planar` and both `DecodeImage` impls run under `with_limits`' `DecodeLimits` (gamut-heif's type, until #1232), which gamut-heif holds each `ispe`, canvas and backend frame to before it sizes a buffer (its row, #1269); gamut-avif itself sizes nothing from a header, since the decode side has no built-in AV1 tail (#1298) and a pushed backend sizes its own frame. `AvifContainer::parse` and `metadata` need no limit: segments and `meta` children grow one per box framed, and `av1C`'s `configOBUs` and `full_stream`'s stream are copies bounded by the input. No recursion of its own; the derivation walk's depth cap is gamut-heif's | 23 at `9e8fa70f` and at `a0727765`, 20 outside the `invariants` oracle. Decode side, 2, Pass: `full_stream`'s `raw[0]` and `raw[1..header_len]` when it re-frames a sizeless OBU, in range on any input because `ObuIter` yields `payload` as `raw`'s suffix after the 1- or 2-byte header (cited at the site since #1268). The rest are encoder-side (`clean_alpha`, the encoder, `AbiAv1Encoder`'s three-plane arrays) | 42, 39 at `a0727765` (#1233's `auto_tiling` added 3), 33 outside `invariants`. Decode side, 3, Pass: `full_stream`'s `raw.len() - payload.len()` (the same suffix), its `raw[0] + 0x02` (taken only when that bit is clear, so at most `0xFF`), and `validate_still_payload`'s sequence-header count, at most one per OBU in the input. The rest are encoder-side | 11, 9 at `a0727765` (`auto_tiling` added 2), 10 outside `invariants`. Decode side: none. The rest are encoder-side | 4, Pass: all four are encoder-side (`clean_alpha`'s two, the encoder's two). Read for item 3, the decode side's only growths are `Av1Config::parse`'s `configOBUs` copy and `full_stream`'s appended stream, both bounded by the input (plus two bytes and a LEB128 size per OBU); the audit found no defect in gamut-avif's own code | `avif_parse_decode`, extended by #1268 to run `metadata`, the container and C2PA accessors, and each `av01` item's `sequence_header`, `validate_still_payload` and `full_stream` after the decode-limit law: clean (1 363 175 runs in 61 s from the committed seeds, peak RSS 554 MB). `avif_clean_alpha` (the encoder's cleaner): clean (901 809 runs in 61 s) |
| `gamut-heif` | #1269 | Pass, with its own type: `decode_item_planar`, `decode_item_rgba8` and `decode_item_rgba16` each run one walk under gamut-heif's `DecodeLimits`. That walk holds a coded item's `ispe` to the limits before a backend is invoked, and the frame the backend returns before anything is derived from it. It holds a `grid`'s output before any tile is decoded, and its `columns·tile_w × rows·tile_h` canvas once the first tile fixes the tile size, with every later tile held to that shape. It holds an `iovl` canvas before it is allocated. `max_decoded_items` and `max_derived_items` bound the work of one call, alpha auxiliary included. A pushed backend sizes its own frame from the codestream, so an item with no `ispe`, or one that understates its codestream, is bounded by the backend and not here; gamut-heic's `AbiHevcDecoder` holds the SPS to its limits first (#1270's row). `HeifImage::new` only locates the primary item and sizes nothing. Recursion is capped at `MAX_DERIVATION_DEPTH` (8), with a per-branch cycle check; `signalled_colour`'s `dimg` walk is hop-bounded too | 32 at `d5ccc293` and at `a0727765`, 31 outside the `invariants` oracle, Pass. `primary_index` is `position`'s own result, and `is_miaf_transform_ordered` indexes a `windows(2)` pair. `assemble_grid`'s `tiles[0]` is in range because there are 1..=65536 tiles, one per `dimg` target and held to `rows · columns` (cited at the site since #1269). `assemble_plane`'s tile and sample indices fall inside the canvas `check_grid_canvas` checked, and chroma inside it by ceiling division. `frame_to_rgba` reads planes whose lengths `DecodedFrame::new` fixes against the dimensions and chroma, and `taps` rows under `ceil(h / 2)`. `rotate90_ccw`, `mirror`, `crop_clap` and `composite_over` index buffers of exactly `w × h × 4` at coordinates inside them; the crop window is indexed only after its bounds check, and the composite only after its clip | 84, 85 at `d5ccc293` (84 at `a0727765`), 75 outside `invariants`, Pass. `DecodeLimits::check` is a `u64` product of `u32`s, and `charge` adds one under its cap. Grid counts are at most 256 a side. Full-image lengths are `checked_mul`: `frame_to_rgba`, `overlay`, and since #1269 `assemble_plane`, because `max_pixels` is a caller-set `u64` that can exceed a 32-bit `usize`. Transform and composite coordinates stay inside buffers that already exist. Colour arithmetic is on 16-bit samples in `u32`/`u64`, and the C2PA counts grow by one per box. Before #1269, `clap_offset` computed `(dim − crop)·off_d` in `i64` from `u32`s the file chooses. A window 4294967294 wide with an offset denominator of 4294967295 overflowed it: a debug-build panic, and a wrapped offset in release. It is now computed in `i128` (`clap_offset_holds_a_window_and_denominator_near_u32_max`) | 18 at `d5ccc293` (17 at `a0727765`), 17 outside `invariants`, Pass. Sample narrowings follow `rescale`'s `min(MAX)` or a clamp (`expand_gray`, `unpremultiply`, and `composite_over`'s `out_a ≤ MAX`). Grid counts of at most 256 are cast to `u32`. `i64` offsets are cast to `usize` only after the clap window and the composite clip have checked them non-negative and inside a `u32` side. `Bt601Legacy8`'s `as u8` casts see 8-bit frames only; there, a sample a backend returns past 255 wraps instead of saturating. That gives a wrong colour, never a panic or an out-of-range index | 3, Pass. `try_filled` makes every full-image reservation, sized after the limits check and reserved fallibly. The grid's `Vec::with_capacity(cols * rows)` is at most 65536 tiles, the length of the `dimg` list the input carries. `frame_to_rgba`'s two `w`-sample chroma rows are smaller than the `w × h × 4` buffer already reserved. Read for item 3: tiles held at once cover only the checked canvas, and nested `grid`/`iovl` evaluations keep at most `MAX_DERIVATION_DEPTH` canvases live. An `iovl` declares its canvas, so a few bytes can make a full-size one; its raster is bounded by the limits, not the input. Separately from items 1–4, item lookup is a linear scan, so a grid of `n` distinct tiles costs `O(n²)` lookups (#1311) | `heif_decode_limits` clean (3 922 774 runs in 61 s from the committed seed, peak RSS 429 MB) |
| `gamut-heic` | #1270 | Pass, with the backend's limits deferred to #1312: `decode_planar` and both `DecodeImage` impls run gamut-heif's walk under `with_limits`' `DecodeLimits`, which holds each `ispe`, canvas and backend frame to them before it sizes a buffer (its row, #1269). The one size gamut-heic itself reads from the file is the SPS picture size `AbiHevcDecoder` sizes its planes by: `pic_width_in_luma_samples` and `pic_height_in_luma_samples`, `ue(v)`s up to 2³² − 1, less the conformance window. The adapter holds it to its own `with_limits` (`DecodeLimits::default` unless set) before it reserves a plane, and since #1270 before it copies the payload to Annex-B, so only the SPS's RBSP is allocated ahead of the check (`abi_adapter_holds_the_sps_to_the_limits_before_it_copies_the_payload`, beside `abi_adapter_refuses_an_sps_past_the_default_limits_before_allocating` and `abi_adapter_holds_the_sps_to_the_limits_it_is_given`). `HeifDecoder::with_limits` cannot reach into a pushed adapter, because gamut-heif's `Codestream::decode` passes a backend no limits (#1312): a caller who lowers `HeifDecoder`'s limits must lower the adapter's too, and an adapter left at its default allocates up to 32768 a side and 2²⁸ pixels before the walk holds its frame to the lower limits. `HeifContainer::parse`, `HevcConfig::parse` and the NAL layer size nothing from a header: segments and arrays grow one per box or NAL unit framed, and NAL units are copied or borrowed from the input. No recursion of its own | 8 at `a6327855` and at `a0727765`, Pass. All eight are the `hvcC` `Reader`'s: `take`'s `data[pos..end]` after its `checked_add` and `end ≤ data.len()` check, and the `u8`/`u16`/`u32` readers' indices into the exactly-`n`-byte slice `take` returns (cited at the sites since #1270) | 11 at `a6327855` and at `a0727765`, Pass. `NalUnitIter`'s `pos + len_size` cannot overflow, since `pos ≤ data.len()` and past the first unit `len_size < pos`, and `body_start + len` is `checked_add`ed before it is stored. The SPS crop `sub × (off + off)` sums two `u32`s in `u64` and doubles at most, under 2³⁵; `2 × (8 − sub_layers)` takes a 3-bit field, at least 1; the RBSP zero run is capped at 2; the bit depths add 8 to a 3-bit field when parsed, and since #1270 saturate, since `HevcConfig`'s fields are `pub` and a caller-set 248 overflowed `u8` (`bit_depths_saturate_a_caller_set_field_instead_of_overflowing`). The adapter's chroma length and its two strides are no larger than the luma plane, whose byte count `try_reserve_exact` already accepted (cited at the sites since #1270) | 0 | 2, Pass. `zeroed_plane`'s `try_reserve_exact` and `resize` (`backend.rs:220`) are sized after the limits check and reserved fallibly (`zeroed_plane_refuses_an_impossible_allocation_instead_of_aborting`); `rbsp`'s `with_capacity(body.len())` (`sps.rs:123`) is at most the NAL unit it unescapes. Read for item 3: `HevcConfig::parse` copies each NAL unit out of the record, at least two record bytes per unit, and the Annex-B emitters append at most 2.5× the payload (a four-byte start code for each one-byte prefix and body of at least one byte) and twice the record. Before #1270 `AbiHevcDecoder` made that payload copy before its limits check; it was bounded by the input, and it now follows the check | `heic_container` clean (2 272 441 runs in 61 s from the committed seeds, peak RSS 390 MB). `heic_hvcc`, extended by #1270 to drive `AbiHevcDecoder`'s SPS walk under a 1024-a-side, 2¹⁶-pixel law with three SPS seeds: clean (3 861 753 runs in 61 s, peak RSS 545 MB) |
| `gamut-isobmff` | #1271 | Not applicable | 29 | 15 | 25 | 13 | `isobmff_boxes` clean |
| `gamut-tiff` | #1272 | Pass (item 3 open: #1261) | 45 | 105 | 32 | 16 | `tiff_decode` clean, `ifd_read` clean |
| `gamut-dng` | #1273 | Fail | 85 | 88 | 42 | 32 | `dng_decode` clean, `ifd_read` clean |
| `gamut-ifd` | #1274 | Pass | 92 | 73 | 21 | 18 | `ifd_read` clean, `ifd_read_ledger` clean, `ifd_one_store` clean |
| `gamut-deflate` | #1275 | Pass | 79 | 99 | 20 | 10 | `deflate_inflate_zlib` clean |
| `gamut-icc` | #1276 | Not applicable as a decode budget | 29 | 28 | 36 | 36 | `icc_parse` clean, `cmm_transform` clean |
| `gamut-exif` | #1277 | Not applicable | 6 | 5 | 5 | 4 | `exif_parse` clean |
| `gamut-xmp` | #1278 | Pass (nesting capped at 256: #1260) | 6 | 18 | 0 | 0 | `xmp_parse` clean, `metadata_extract` clean |
| `gamut-iptc` | #1279 | Not applicable | 14 | 19 | 3 | 1 | `iptc_read_irb` clean, `metadata_extract` clean |
| `gamut-metadata` | #1280 | Inherited from the carrier parsers | 0 | 7 | 4 | 0 | `metadata_extract` clean |
| `gamut-cmm` | #1281 | Pass by construction | 201 | 161 | 4 | 17 | `cmm_transform` clean |

**Defects confirmed** by the audit:

- **#1260** — `gamut-xmp`: element nesting was unbounded. A 180 KB packet of 5 000 nested
  `rdf:parseType="Resource"` levels overflowed the stack, and past 65 535 levels quick-xml's
  `u16` nesting counter overflowed. That is fixed: `XmpMeta::parse` refuses the 257th nested
  start tag with `XmpError::NestingTooDeep` before either is at risk.
- `gamut-tiff`: the CCITT strip decoders (`compression/ccitt/mod.rs`, `compression/ccitt/g4.rs`)
  size their output as `width.div_ceil(8) * rows` from the header before decoding a byte, so a
  tiny strip can reserve a zeroed buffer of up to 32 MiB under the default caps. That is bounded
  by item 1's limit but not by what the data can deliver, so it fails item 3; #1261 tracks it.
  The page-level reservation the survey found in `decode_strips` and `decode_tiles` is fixed: a
  page now grows as its strips and tiles decompress, and the header is checked against the limits
  first.
- `gamut-dng`: no caller-set limits, tracked by #1107.
- **#1288** — `gamut-jxl`: jxl-rs 0.4.3 zero-filled a buffer at the section length a frame's TOC
  declares before comparing it with the input, so a 12-byte codestream made both decode paths
  allocate ~1 GiB before reporting truncation. That is fixed by the bump to jxl 0.8.0, which caps
  the reservation at the bytes available; `tests/robustness.rs` holds that stream to no single
  allocation over 1 MiB through `decode_image` and `decode_partial`.
- `gamut-jxl`: with a codec-abi backend pushed, `AbiJxlDecoder` sizes its output from the
  header-declared dimensions before the caller's `DecodeLimits` are checked; #1291 tracks it.

**Out of the audit's scope.** `gamut-core`, `gamut-color`, `gamut-dsp`, `gamut-bitstream` and
`gamut-tonemap` are shared primitives. They take caller-built values, and hostile bytes reach them
only *through* a decoder above, whose targets exercise them. A panic one of those targets finds
in a primitive is fixed in the primitive, as `AGENTS.md`'s "Work moves up the dependency graph"
requires. `gamut-codec-abi` reads no file bytes, only the plain data a registered backend returns.
`gamut-av2` and `gamut-vvc` are stubs. The binary and binding crates (`gamut`, `gamut-cli`,
`gamut-ffi`, `gamut-jxl-sys`) add no parser of their own.

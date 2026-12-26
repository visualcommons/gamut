# gamut-webp — implementation status

The complete component surface a conformant WebP encoder **and** decoder needs, drawn from the WebP
specs (RFC 9649 *WebP Image Format*; the Google *WebP Container*, *WebP Lossless Bitstream*, and
*Compression Techniques* references) and the VP8 spec (RFC 6386 *VP8 Data Format and Decoding
Guide*). Rows are **technical components**, not user features. This is the map for extension: each
module's doc comment cites the same spec section, and a row flips ☐→✅ (with the module
cross-reference) when it ships.

**Public API: stable since 1.0 (#1355).** Further work lands without breaking it; encoder output
bytes are not part of the promise except where a section below freezes them.

gamut is **image-first**: only the intra-frame / key-frame still-image subset of VP8 is in scope —
no inter-frame prediction, motion, or sequence coding. Unlike most of the workspace (encoder-first),
gamut-webp ships a **native decoder** too: the Rust ecosystem's WebP decoders all wrap libwebp,
whose memory-unsafety drove CVEs such as the zero-click CVE-2023-4863, so a `#![forbid(unsafe_code)]`
decoder is worth carrying. The in-crate decoder also doubles as the encoder's tier-2 oracle.

**Status:** ✅ = implemented · ☐ = planned (in scope) · ⊘ = out of scope (tracked for
container-completeness only). **Milestone (M)** is indicative sequencing, not a contract:

- **M0** — ✅ **done**: the RIFF/WebP container (read + write) and the minimal **VP8L lossless**
  still-image path (header, LSB bit I/O, canonical prefix codes, image data with the subtract-green
  transform), 8-bit RGB, simple file format (`RIFF`/`WEBP`/`VP8L`). `WebpEncoder::lossless` + native
  `WebpDecoder`. Verified bit-exact against libwebp (`libwebp-sys`) and against gamut's own decoder.
- **M1** — ✅ **done**: VP8L full — predictor / color / color-indexing transforms, LZ77 backward
  references, color cache, meta prefix codes — bit-exact lossless. The **decoder** reads the entire
  spec (any conformant stream); the **encoder** emits every feature and, since issue #31, chooses
  between candidate encodings of them under the `Effort` ladder.
- **M2** — ✅ **done**: **VP8 lossy** key-frame intra — boolean entropy coder, frame header, intra
  prediction (16×16 DC/V/H/TM, per-4×4 B_PRED, chroma), Y2/WHT + integer 4×4 DCT, dequantization,
  zig-zag token coding, simple + normal loop filters, quantizer segmentation, 1/2/4/8 token
  partitions, per-macroblock skip. BT.601 YCbCr 4:2:0 added to gamut-color. `WebpEncoder::lossy`.
  **Bit-exact against libwebp in both directions** (gamut↔libwebp YUV) plus a malformed-input
  robustness corpus. Rate/entropy tuning under the `Effort` ladder landed with issue #32.
- **M3** — ✅ **done**: Extended container (encode + decode) — `VP8X` feature header + alpha (`ALPH`,
  raw and lossless), simple→extended promotion, RGBA API (`EncodeImage<Rgba8>` / `DecodeImage<Rgba8>`).
  libwebp recovers gamut's exact alpha (at the default alpha quality `100`; below it, the
  level-reduced plane libwebp itself would produce — issue #1206) and gamut recovers libwebp's. Alpha is a flagship still-image
  feature; `VP8X` is its enabler.
- **M4** — Color & metadata (**in scope**, embed on encode + preserve on decode): `ICCP` ICC
  profiles and `EXIF` / `XMP ` metadata are ✅ **done** (issue #302) — `WebpEncoder::with_icc_profile`
  / `with_exif` / `with_xmp` embed the payloads verbatim (promoting a simple file to `VP8X` and
  deriving the feature flags from the chunks present), and `WebpDecoder::metadata` reads them back
  as a `gamut_core::RawMetadata` without decoding pixels; libwebp's own muxer is the oracle in both directions.
  Read-side chunk-order enforcement and unknown-chunk round-trip preservation closed with
  `gamut-riff` v1 (issue #186): `gamut_riff::WebpLayout::parse` is the single container walk behind
  both decode paths, and `WebpEncoder::with_unknown_chunks` re-emits preserved chunks — refusing any
  FourCC `gamut_riff::WebpChunkId` classifies, so no chunk this crate writes itself can also be
  passed through and written twice. The C2PA
  manifest store joined them on the same verbatim terms (issue #445): `WebpEncoder::with_c2pa` /
  `with_c2pa_reserved` embed or reserve it, `encode_with_report` and `gamut_webp::c2pa_span` report
  the byte range a `c2pa.hash.data` assertion excludes (the store is that range less its 8-byte
  chunk header). gamut carries the store and never parses, hashes, signs or validates it; the
  behavioural `c2pa-rs` oracle is `tooling/c2pa-oracle` (`tests/riff_webp.rs`). Typed metadata (issue #510), behind the optional
  `metadata` feature: the facade's `TypedMetadata` reads the `RawMetadata` that
  `WebpDecoder::metadata` returns, and `WebpEncoder` is a `gamut_metadata::MetadataSink`, whose
  `with_metadata` / `with_encoded_metadata` embed a facade `Metadata`, refusing IPTC-IIM and a C2PA
  store as `Unsupported`; exiv2 is the container-level oracle in both directions.
- **M5** — Animation: `ANIM` / `ANMF` — **out of scope** (decision 2026-06-09). Multi-frame
  sequences fall outside the image-first charter and the single-image `gamut_core` traits; WebP
  animation needs no codec work (each frame is an independent keyframe) but does need a non-trait
  multi-frame API. Rows are kept for container-completeness only: encode is not planned, and decode
  is **deferred indefinitely** (decision 2026-12-11,
  [#1211](https://github.com/visualcommons/gamut/issues/1211)) because an animation is closer to
  video than to a still image. `WebpLayout::parse` therefore keeps refusing a file with an `ANIM` or
  `ANMF` chunk as `Unsupported`; neither a first-frame decode nor a frame-selected decode is
  planned. See [Scope decisions](#scope-decisions--non-core-feature-paths).
- **M6** — ✅ **done**: Decoder hardening — the libwebp interop matrix (both directions, including
  decoding cwebp's segmentation / per-segment filter / probability-update / compressed-alpha streams)
  and a malformed / truncated / exhaustive-bit-flip robustness corpus (no panics; typed errors).

The numbering of the two parts mirrors the two reference families: **Part 1** (sections A–F) is the
WebP container + VP8L lossless surface from `references/webp/`; **Part 2** (sections G–N) is the VP8
lossy-intra surface from `references/vp8/`. Section O is the cross-cutting API / oracle / tooling.
Section P is the measured lossless size against libwebp.

---

## Scope decisions — non-core feature paths

The core surface is the single still image (VP8L lossless + VP8 lossy intra, 8-bit RGB). Beyond
that, WebP's RIFF container carries optional chunks; this table records the **scope decision** for
each non-core path (in/out, and encode vs. decode), so the component tables below can be read against
a settled charter rather than a wish-list. `gamut-riff` already recognizes every FourCC involved
(`WebpChunkId`), so these are product-scope calls, not capability gaps.

| Feature path | Chunks | Decision | Encode | Decode | M | Rationale |
| --- | --- | --- | --- | --- | --- | --- |
| Alpha / transparency | VP8L native ARGB; `ALPH` + `VP8X` (lossy) | **In scope** | ✅ | ✅ | M3 | Flagship still-image feature (PNG-parity). VP8L alpha is free in ARGB; lossy alpha needs `ALPH` + `VP8X`. |
| Extended container | `VP8X` | **In scope** | ✅ | ✅ | M3 | Required enabler for lossy alpha, ICC, and metadata. Emitted only when a feature needs it (simple→extended promotion). |
| Color profile | `ICCP` | **In scope** | ✅ embed | ✅ preserve | M4 | Color correctness on wide-gamut images. |
| Metadata | `EXIF`, `XMP ` | **In scope** | ✅ embed | ✅ preserve | M4 | Cheap round-trip passthrough; preserved across decode→encode. |
| C2PA manifest store | `C2PA` | **In scope** | ✅ embed / reserve | ✅ preserve | M4 | Provenance passthrough on the same verbatim terms; C2PA 2.4 §A.3.7 places the chunk; the reported exclusion range follows #445 and conflicts with §18.5.1 (open). Validation is out of scope: `tooling/c2pa-oracle` runs `c2pa-rs` over the output instead. |
| Scaled decode | — (decoder option) | **In scope**, opt-in (maintainer decision, [#1212](https://github.com/visualcommons/gamut/issues/1212)) | ✕ | ✅ | M6 | libvips' `webpload` `scale` shrinks on load through libwebp's `use_scaling`, which makes thumbnailing a large WebP cheap. `WebpDecoder::with_scaled_size(ScaledSize)` ports libwebp's `WebPRescaler` and is byte-identical to libwebp's scaled decode at the same size (`tests/scaled.rs`); `DecodeLimits` then bound the output size, not the file's. Off by default, so a plain decode is unchanged. Resampling in general stays the caller's (or a future shared crate's); this is libwebp's in-decoder rescale only. |
| Animation | `ANIM`, `ANMF` | **Out of scope** (tracked only) | ✕ | deferred indefinitely ([#1211](https://github.com/visualcommons/gamut/issues/1211)) | M5 | Sequence content, against the image-first charter ("no video sequences") and the single-image `gamut_core` traits. Each `ANMF` frame is an independent keyframe — no codec work needed — but assembly requires a non-trait multi-frame API. Decode is deferred indefinitely as closer to video than to a still image (#1211): neither first-frame nor frame-selected decode is planned, and a file with `ANIM`/`ANMF` is refused as `Unsupported`. Rows kept for container-completeness. |

Markers: ✅ shipped · ✕ not planned · *deferred* = possible later, no commitment now.

---

# Part 1 — WebP container & VP8L lossless (`references/webp/`)

## A. Container / file format (RIFF · WebP — RFC 9649 §2; Google *WebP Container*)

Owner: [`gamut-riff`](../gamut-riff).

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| RIFF chunk: FourCC + `uint32` LE size + payload + pad-to-even | RFC 9649 §2.3 | ✅ | M0 |
| WebP file header: `RIFF`/`WEBP` form, back-patched file size | §2.4 | ✅ | M0 |
| chunk reader: iterate/validate chunks, bounds + padding | §2.3/§2.4 | ✅ | M0 |
| simple lossless: wrap `VP8L` payload | §2.6 | ✅ | M0 |
| simple lossy: wrap `VP8 ` payload (note trailing space) | §2.5 | ✅ | M0 |
| chunk routing: identify `VP8 `/`VP8L`/`VP8X` on read | §2.5–§2.7 | ✅ | M0 |
| `VP8X` extended header: feature flags + 24-bit canvas W/H (1-based) | §2.7 | ✅ | M3 |
| `ALPH` alpha chunk: preprocessing/filter/compression + bitstream | §2.7.1.2 | ✅ | M3 |
| simple→extended promotion (emit `VP8X` when a feature needs it) | §2.7 | ✅ | M3 |
| `ICCP` color profile chunk | §2.7.1.4 | ✅ | M4 |
| `EXIF` / `XMP ` metadata chunks | §2.7.1.5 | ✅ | M4 |
| canonical chunk order on **write** (`VP8X`, `ICCP`, image data, `EXIF`, `XMP `, unknown, `C2PA`) | §2.7 | ✅ | M4 |
| chunk ordering enforcement on **read** (reject out-of-order reconstruction chunks) | §2.7 | ✅ | M4 |
| canvas bounds: dimensions in `1..=2^24`, width × height ≤ `2^32 - 1` | §2.7 | ✅ | M4 |
| pad byte MUST be zero; trailing data past *File Size* surfaced | §2.3/§2.4 | ✅ | M4 |
| `ANIM` global animation parameters (bg color, loop count) | §2.7.1.1 | ⊘ | M5 |
| `ANMF` per-frame chunk + frame disposal/blend, canvas assembly | §2.7.1.1 | ⊘ | M5 |
| unknown-chunk passthrough (preserve order) | §2.7.1.6 | ✅ | M4 |
| `C2PA` manifest store, verbatim, as the **last** sub-chunk of the form | C2PA §A.3.7 | ✅ | M4 |
| `c2pa.hash.data` exclusion range: whole chunk, pad byte excluded | #445; conflicts with C2PA §18.5.1 (open) | ✅ | M4 |

## B. VP8L bitstream header (RFC 9649 §3.4; Google *Lossless Bitstream*)

Owner: `gamut-webp/src/vp8l/header.rs`.

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| `0x2f` signature byte | RFC 9649 §3.4 | ✅ | M0 |
| 14-bit width-1 / 14-bit height-1 | §3.4 | ✅ | M0 |
| `alpha_is_used` hint (1 bit) | §3.4 | ✅ | M0 |
| version number (3 bits, must be 0) | §3.4 | ✅ | M0 |

## C. VP8L entropy coding / prefix codes (RFC 9649 §3.7)

Owner: `gamut-webp/src/vp8l/prefix.rs`.

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| canonical prefix (Huffman) code: build from code lengths | RFC 9649 §3.7.2 | ✅ | M0 |
| prefix-code decode (table-driven) — encoder oracle + native decode | §3.7.2 | ✅ | M0 |
| simple-code-length code (1–2 symbols) | §3.7.2 | ✅ | M0 |
| normal code: code-length code lengths + length-coded symbols | §3.7.2 | ✅ | M1 |
| prefix-code group: green+length / red / blue / alpha / distance (5 codes) | §3.7.1 | ✅ | M1 |
| meta prefix codes (entropy-image selecting per-block code groups) | §3.7.3 | ✅ | M1 |

## D. VP8L image data (RFC 9649 §3.6)

Owner: `gamut-webp/src/vp8l/{lz77,color_cache,encoder,decoder}.rs`.

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| literal ARGB pixel coding | RFC 9649 §3.6 | ✅ | M0 |
| scan-order pixel reconstruction | §3.6 | ✅ | M0 |
| LZ77 backward references: length/distance prefix codes | §3.6.2 | ✅ | M1 |
| distance mapping (2-D distance → plane code) | §3.6.2 | ✅ | M1 |
| color cache (hash of recent colors) | §3.6.3 | ✅ | M1 |

## E. VP8L transforms (RFC 9649 §3.5)

Owner: `gamut-webp/src/vp8l/transform.rs`. Transforms are emitted in order and inverted in reverse.

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| subtract-green transform (forward + inverse) | RFC 9649 §3.5 | ✅ | M0 |
| predictor (spatial) transform, 14 modes, block-size image | §3.5 | ✅ | M1 |
| color transform (green→red, green→blue, red→blue) | §3.5 | ✅ | M1 |
| color-indexing (palette) transform + index packing | §3.5 | ✅ | M1 |

## F. VP8L bit I/O (RFC 9649 §3.3)

Owner: `gamut-webp/src/vp8l/bit_io.rs`. **LSB-first**, the opposite order to the MSB-first `f(n)`
fields used by the AV1-family codecs. The reader is the shared `gamut_bitstream::LsbBitReader`
(#1110), re-exported as `bit_io::BitReader`; the writer, used only by this crate's encoder, stays
in-crate.

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| LSB-first `ReadBits(n)` reader (`gamut_bitstream::LsbBitReader`) | RFC 9649 §3.3 | ✅ | M0 |
| LSB-first bit writer (encoder side) | §3.3 | ✅ | M0 |

---

# Part 2 — VP8 lossy intra, key-frame only (`references/vp8/rfc6386.txt`)

## G. Boolean entropy coder (RFC 6386 §7)

Owner: `gamut-webp/src/vp8/bool_coder.rs`. Encoder + decoder; the decoder is production code and
also the encoder's hermetic round-trip oracle (cf. `gamut-bitstream/src/symbol.rs`). This is a
binary arithmetic coder, distinct from AV1's multi-symbol range coder.

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| `BoolDecoder`: 8-bit-probability interval decode (`get_bool`) | RFC 6386 §7.3 | ✅ | M2 |
| `BoolEncoder`: matching interval encode (`put_bool`) | §7.3 | ✅ | M2 |
| literal / signed-literal helpers (prob = 128) | §7.3 | ✅ | M2 |
| tree-coded symbol read/write (§8 tokenization over the bool coder) | §8 | ✅ | M2 |

## H. VP8 frame header (RFC 6386 §9)

Owner: `gamut-webp/src/vp8/header.rs`. Key-frame fields only.

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| uncompressed chunk: frame tag (type/version/show/part0 size) | RFC 6386 §9.1 | ✅ | M2 |
| key-frame start code `0x9d 0x01 0x2a` + 14-bit W/H + scale | §9.1 | ✅ | M2 |
| color space + clamping type | §9.2 | ✅ | M2 |
| segmentation: enable, map updates, per-segment quant/filter | §9.3, §10 | ✅ | M2 |
| loop-filter header: type, level, sharpness, deltas | §9.4 | ✅ | M2 |
| token-partition count + per-partition size offsets | §9.5 | ✅ | M2 |
| truncation refusal: a frame whose control partition or a token partition needs bits past its end is refused after that macroblock row, where libwebp's `eof_` latches ("Premature end-of-file"), and an empty last token partition is refused, as libwebp's `ParsePartitions` does. The last partition may read the zero pad byte after an odd-sized `VP8 ` chunk when the file carries it, as libwebp does, and not when a final chunk omits it. libwebp-differential at every cut length, padded and unpadded (`tests/oracle_truncation.rs`, `vp8::frame::oracle_tests`). Divergence: libwebp decodes a `VP8 ` frame from the rest of the input, so a frame that runs on past its chunk (and pad byte) into a later chunk, or into bytes past the region the RIFF size declares, decodes from those bytes there; gamut refuses it, since those bytes are not the frame's (`tests/oracle_truncation.rs` pins the trailing-byte case) | issue #1264 | ✅ | M6 |
| dequant indices: base + Y1/Y2/UV DC/AC deltas | §9.6 | ✅ | M2 |
| refresh golden/altref/last (key-frame forced) | §9.7, §9.8 | ✅ (n/a still) | M2 |
| DCT coefficient probability updates | §9.9, §13.4 | ✅ | M2 |
| `refresh_entropy_probs` (key-frame remainder) | §9.11 | ✅ | M2 |

## I. VP8 macroblock prediction records (RFC 6386 §11)

Owner: `gamut-webp/src/vp8/prediction.rs` (mode coding) + `vp8/tokens.rs` (mode prob tables).

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| `mb_skip_coeff` per macroblock | RFC 6386 §11.1 | ✅ | M2 |
| luma 16×16 mode: `DC`/`V`/`H`/`TM`/`B_PRED` | §11.2 | ✅ | M2 |
| B_PRED 4×4 subblock modes (10) + neighbor contexts | §11.2, §11.3 | ✅ | M2 |
| chroma 8×8 mode: `DC`/`V`/`H`/`TM` | §11.4 | ✅ | M2 |
| default key-frame mode probability tables | §11.5 | ✅ | M2 |

## J. VP8 intra prediction (RFC 6386 §12)

Owner: `gamut-webp/src/vp8/prediction.rs`.

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| chroma 8×8 prediction (`DC`/`V`/`H`/`TM`) | RFC 6386 §12.2 | ✅ | M2 |
| luma 16×16 prediction (`DC`/`V`/`H`/`TM`) | §12.3 | ✅ | M2 |
| luma 4×4 B_PRED prediction (10 directional/average modes) | §12.3 | ✅ | M2 |
| edge-pixel availability + clamping | §12.2, §12.3 | ✅ | M2 |

## K. VP8 coefficient / token coding (RFC 6386 §13)

Owner: `gamut-webp/src/vp8/tokens.rs`.

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| token tree: zero/one/.../cat1–6/EOB | RFC 6386 §13.2 | ✅ | M2 |
| value decode: extra bits + sign per category | §13.2 | ✅ | M2 |
| context selection (plane, band, neighbor non-zero) | §13.3 | ✅ | M2 |
| per-frame probability updates | §13.4 | ✅ | M2 |
| default coefficient probability tables | §13.5 | ✅ | M2 |

## L. VP8 dequant + inverse transforms + reconstruction (RFC 6386 §14)

Owner: `gamut-webp/src/vp8/transform.rs` + `vp8/quant.rs`. The 4×4 WHT here is **≠ AV1's WHT** in
`gamut-dsp`; VP8 transforms stay in-crate (no second consumer).

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| dequant factor tables (q-index → DC/AC, Y1/Y2/UV) | RFC 6386 §14.1 | ✅ | M2 |
| inverse 4×4 WHT for the Y2 (DC) block | §14.3 | ✅ | M2 |
| inverse 4×4 DCT for luma/chroma subblocks | §14.4 | ✅ | M2 |
| predict + residue summation + clamp to [0,255] | §14.5 | ✅ | M2 |
| forward 4×4 DCT + WHT + quantization (encoder) | §14 (encoder) | ✅ | M2 |

## M. VP8 loop filter (RFC 6386 §15)

Owner: `gamut-webp/src/vp8/loop_filter.rs`.

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| filter geometry: MB + subblock edges, raster order | RFC 6386 §15.1 | ✅ | M2 |
| simple filter | §15.2 | ✅ | M2 |
| normal filter (with high-edge-variance test) | §15.3 | ✅ | M2 |
| per-MB control-parameter derivation (level, limits, segments, mb_lf ref/mode deltas) | §15.4 | ✅ | M2 |

## N. Color / pixel formats

Owner: [`gamut-color`](../gamut-color). VP8L is RGB-native (no YCbCr); VP8 needs BT.601 4:2:0.

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| VP8L: 8-bit RGB / ARGB, identity (no color conversion) | — | ✅ | M0 |
| VP8: **limited-range** BT.601 RGB↔YCbCr + 4:2:0 chroma subsample/upsample (**new** module) | RFC 6386 §14.2; Google *WebP Container* (BT.601) | ✅ | M2 |
| VP8 decode: 4:2:0 chroma upsampled with libwebp's fancy upsampler by default (`ChromaUpsampling::Interpolated`, `gamut_dsp::upsample::libwebp`); `WebpDecoder::with_chroma_upsampling(ChromaUpsampling::Nearest)` replicates. Oracle: RGB and RGBA byte-identical to libwebp's default decode, `Nearest` byte-identical to libwebp `no_fancy_upsampling` | libwebp `src/dsp/upsampling.c`; issue #1016 | ✅ | #1016 |
| alpha-channel plane handling | §2.7.1 (Alpha) | ✅ | M3 |

---

## O. Cross-crate API, oracle & tooling

Owner: [`gamut-webp`](.) + [`gamut-cli`](../gamut-cli).

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| `WebpEncoder` + `gamut_core::EncodeImage` impls (`Rgb8`, `Rgba8`) | gamut-webp | ✅ | M0/M3 |
| `WebpDecoder` + `gamut_core::DecodeImage` impls (`Rgb8`, `Rgba8`) | gamut-webp | ✅ | M0/M3 |
| `WebpConfig` / `WebpMode` native config | gamut-webp | ✅ | M0 |
| container parse + format routing (`VP8L`, `VP8 ` and still `VP8X` decoded; an animation returns `Unsupported`) | RFC 9649 §2 | ✅ | M0 |
| tier-1 oracle: internal forward/inverse round-trips (transforms, coders) | — | ✅ | M0 |
| tier-2 oracle: hermetic native decoder reproduces encoder output | — | ✅ | M0 |
| tier-3 oracle: libwebp differential (enc→libwebp-dec, libwebp-enc→dec) through `tooling/libwebp-oracle`; the YUV-plane half drives the private VP8 frame coder inline in `src/vp8/frame/oracle_tests.rs`, the RGB/RGBA/alpha/metadata half the public API in `tests/oracle.rs` | issue #1163 | ✅ | M0 |
| embedded-metadata API (`WebpDecoder::metadata` → `RawMetadata`; `with_icc_profile`/`with_exif`/`with_xmp`) | issue #302 | ✅ | M4 |
| tier-3 oracle: libwebpmux metadata differential (gamut↔libwebp `ICCP`/`EXIF`/`XMP `, flags + order) | — | ✅ | M4 |
| CLI `gamut convert … .webp` (encode) + `.webp` decode input | gamut-cli | ✅ | M0 |
| codestream backend registries (`WebpCodestreamDecoder`/`WebpCodestreamEncoder`, push order + built-in tails) | issue #275 | ✅ | M6 |
| `gamut-codec-abi` adapters (`AbiWebpDecoder` / `AbiWebpEncoder`, big-endian `VP8_CODEC_ID` / `VP8L_CODEC_ID`) | issue #241 | ✅ | M6 |
| `Vp8Planes`: the seam's VP8 raster, 4:2:0 by construction (`from_planes` builds it from samples; `TryFrom<Planar8>` refuses any other layout), carried by `DecodedWebp::Yuv420` / `WebpRasterRef::Yuv420`, whose `dimensions()` are therefore infallible (breaking: they returned `Result<Dimensions>`) | issue #1128 | ✅ | M6 |
| `Effort` compression ladder (libwebp `method` `0..=6`) on both codestreams. Time, one machine: a lossless 256×256 gradient takes ~7 ms at rung 0, ~197 ms at the default rung 4 and ~390 ms at rung 6; a lossy 768×512 photograph takes about three times as long at rung 4 as at rung 3. The rate rung 4 saves is in the rate–distortion row below | issue #261 | ✅ | M4 |
| decoder resource limits (`with_limits(DecodeLimits)`: the workspace default of 32768 per side and 16384² pixels, issue #1226; an opt-in byte budget at 4 B/px), checked on the `VP8 `/`VP8L` header before allocation and backend dispatch | issue #1025 | ✅ | M6 |
| VP8L candidate-plan search: transform chain, palette order, cache size, grouping, LZ77 depth | issue #31 | ✅ | M4 |
| VP8L histogram clustering (`vp8l/cluster.rs`): from effort 1 up, plans without the colour transform group meta-blocks by estimated bit cost, as libwebp's `VP8LGetHistoImageSymbols` does. On Kodak it takes 4.6% off the default effort's files for about 1.3× its time ([`experiments/1367`](../../experiments/1367/RESULTS.md)). | issue #1367 | ✅ | M4 |
| VP8L LZ77 search (`vp8l/lz77.rs`): the match finder keys a flat run by its colour and remaining length, as libwebp's `VP8LHashChainFill` does, and the clustered plans parse again by the estimated cost of each symbol, as `VP8LBackwardReferencesTraceBackwards` does. From effort 1 up some plans leave out the predictor. The default effort's screenshots are 31% smaller than before and its photographs 0.6%, for about 1.2× the time ([`experiments/1368`](../../experiments/1368/RESULTS.md)) | issue #1368 | ✅ | M4 |
| VP8 two-pass entropy: derived coefficient probabilities + measured skip probability | issue #32 | ✅ | M4 |
| VP8 dead-zone quantizer (issue #32's AC-only one; since issue #1284 libwebp's `kBiasMatrices` biases and `kFreqSharpening`, DC included, at effort 4 and up) | issue #1284 | ✅ | M4 |
| lossy `quality` → base quantizer along libwebp's `QualityToCompression` curve, libwebp-differential at every `0..=100` (SNS off, one segment — `with_sns_strength(0)` since issue #1017) | issue #1204 | ✅ | M4 |
| lossless `quality` (libwebp `quality` under `lossless = 1`): within each effort rung it caps each VP8L candidate's LZ77 chain depth and colour-cache distance from the heuristic, so size is non-increasing in quality as in effort; the default `75` searches every plan of a rung but the refinements only a higher quality reaches. gamut's candidates are its own, so a quality buys libwebp's kind of work, not its bytes. A lossy encode's `ALPH` plane stays at quality `75` rather than libwebp's `8 × method`, which would move the default transparent lossy bytes. CLI: `gamut convert --webp-lossless-quality` (`--quality` sets the lossy quality only) | issue #1240 | ✅ | M4 |
| lossless presets (`LosslessPreset` `Z0..=Z9`, `WebpConfig::with_lossless_preset`): libwebp's `WebPConfigLosslessPreset` / `cwebp -z` effort + quality pairs, libwebp-differential in `tests/oracle.rs`, every level's encode decoded bit-exactly by libwebp. CLI: `gamut convert --webp-lossless-preset` | issue #1240 | ✅ | M4 |
| lossy presets (`LossyPreset` `Default`/`Picture`/`Photo`/`Drawing`/`Icon`/`Text`, `WebpConfig::with_lossy_preset`): libwebp's `WebPConfigPreset` values for `sns_strength`, `filter_strength`, `filter_sharpness` and `segments`, libwebp-differential per preset and quality in `tests/oracle.rs`, where libwebp also decodes every preset's encode to gamut's pixels. Divergence: libwebp's photo preset also enables chroma dithering (`preprocessing` bit 1); gamut has no dithering setting. CLI: `--webp-preset` | issue #1208 | ✅ | M4 |
| near-lossless (`NearLossless`): the VP8L predictor's residual is rounded to multiples of `2^bits`, as libwebp's `NearLossless` does, and less in smooth areas; a plan without a predictor, and a pushed backend, code the image rounded to that grid. Divergences: alpha stays exact, and the smoothness rule is gamut's own ([`experiments/1369`](../../experiments/1369/RESULTS.md)) | issues #261, #1369 | ✅ | M4 |
| lossy alpha quality (`WebpConfig::alpha_quality` / `with_alpha_quality`, libwebp `alpha_quality`): below `100` the `ALPH` plane is level-reduced by a port of libwebp's `QuantizeLevels` (`P = 1`) before filtering; byte-identical to libwebp's quantized plane (inline differential + `tests/oracle.rs`). CLI: `--webp-alpha-quality` | issue #1206 | ✅ | M4 |
| premultiplied decode output (`WebpDecoder::with_premultiplied_output`, libwebp `MODE_rgbA`): an `Rgba8` decode is premultiplied by `gamut_core::convert::premultiply_alpha` (correctly rounded), byte-equal to the straight decode premultiplied (inline, VP8L and `ALPH` alpha); `Rgb8` unaffected. Divergence: libwebp's `MODE_rgbA` truncates its fixed-point product, so its colour can be one below gamut's. Off by default | issue #1241 | ✅ | M4 |
| scaled decode (`WebpDecoder::with_scaled_size(ScaledSize)`, libwebp `use_scaling` / `scaled_width` / `scaled_height`, libvips `webpload` `scale`): a port of libwebp's `WebPRescaler` (`rescaler_utils.c` + `rescaler.c`: box-average shrink, bilinear expand, 32-bit fixed point) in `src/rescale.rs`. VP8 rescales Y, U, V and `ALPH` as separate planes, chroma straight from 4:2:0 (so `with_chroma_upsampling` does not apply), and skips the loop filter when both sides shrink below ¾, as libwebp does; VP8L premultiplies, rescales, and unpremultiplies in libwebp's 24-bit fixed point. `ScaledSize::exact` / `from_width` / `from_height` derive a missing side as libwebp's `WebPRescalerGetScaledDimensions` does (rounded up; sides over `i32::MAX / 2` refused). RGBA byte-identical to libwebp's scaled decode for lossless, lossy and `ALPH` files over shrinks, enlargements, mixed and aspect-derived targets (`tests/scaled.rs`, through `tooling/libwebp-oracle`'s `libwebp_decode_rgba_scaled`). `DecodeLimits` are checked against the **output** size before any frame-sized allocation and before any pushed backend is offered the job (inline test). Divergence: a pushed backend's planes are rescaled as returned, so its loop filter is not skipped (inline test). libwebp quirk kept for byte identity: a plane enlarged vertically with `x_add == 1` rescales to zeros (its `fy_scale = WEBP_RESCALER_FRAC(1, x_add)` truncates to `0`). `x_add` is 1 for a one-column plane kept at one column or widened to two. So a one-column image enlarged vertically to one or two columns zeroes every plane — a lossless image's whole ARGB, alpha included (transparent black, even when opaque), and a lossy image's Y, U, V and `ALPH` alike — and, wider than that, a lossy image one or two pixels wide whose one-column chroma plane is enlarged vertically to at most two chroma columns (an output at most four pixels wide) decodes its correct luma with `U = V = 0`: a wrong colour, not zeros. `tests/scaled.rs` covers each case against libwebp; upstream's, not filed here. Off by default; CLI exposure ☐ | issue #1212 | ✅ | M6 |
| streaming scaled decode: gamut reconstructs the full-size frame, then rescales it, so a scaled decode's transient memory is a full-size decode's (libwebp feeds its rescaler row by row as it decodes, holding only the output and a few rows); the limits bound the output, not that transient. Needs row-wise VP8 (loop filter included) and VP8L emission. Deferred | issue #1212 | ☐ | future |
| decoder threads (`WebpDecoder::with_threads(NonZeroUsize)`, libwebp `use_threads`): accepted and **ignored** — every decode runs on the calling thread; libwebp's threads pipeline the VP8 loop filter behind macroblock parsing, and gamut's VP8 decoder filters the whole frame after reconstruction, so there is no stage to overlap yet. Output cannot depend on it | issue #1241 | ☐ | future |
| encoder threads (`WebpConfig::threads` / `WebpEncoder::with_threads(NonZeroUsize)`, libwebp `thread_level` as a count; default one, nothing spawned): every `VP8L` encode races its rung's candidate plans up to `threads` at a time, and a transparent lossy encode codes its `ALPH` plane on a scoped thread beside the colour; candidates are compared in serial order, so output is byte-identical at every count (inline, all three paths). A lossy `VP8` frame stays single-threaded (no row pipelining, libwebp's `thread_level` there filters in a worker). CLI: `--webp-threads` | issue #1241 | ✅ | M4 |
| `ALPH` filter and storage choice (`WebpConfig::alpha_filter` / `with_alpha_filter`, libwebp `alpha_filtering`; `WebpConfig::alpha_compression` / `with_alpha_compression`, libwebp `alpha_compression`): `AlphaFilter::None` / `Fast` / `Best` try the unfiltered, unfiltered + estimated, or all four RFC 9649 pre-filters and keep the smallest payload; the default `ByEffort` is the effort ladder's pre-#1241 choice byte for byte. `AlphaCompression::Raw` stores the filtered plane uncompressed (`C = 0`). libwebp decodes every setting to the same exact alpha (`tests/oracle.rs`). Divergence: gamut's `Fast` always adds the unfiltered candidate and estimates by least residual magnitude, where libwebp adds it only above `method` 3 or for many colours and uses its own estimator. CLI: `--webp-alpha-filter`, `--webp-alpha-compression` | issue #1241 | ✅ | M4 |
| transparent-colour cleanup (`WebpConfig::exact` / `with_exact`, libwebp `exact`): `Exact::Clean` runs a port of libwebp's `WebPCleanupTransparentArea` on a lossy encode's YUV planes (sample-exact against libwebp, inline differential) and `WebPReplaceTransparentPixels(pic, 0)` on a lossless encode's ARGB (plus the VP8L predictor's residual zeroing, issue #1282, below); `alpha > 0` is never touched. **Default `Exact::ByMode`: clean for lossy** (libwebp's default; breaking — default transparent lossy bytes changed), **preserve for lossless** (departs from libwebp so lossless stays bit-exact, colour under `alpha = 0` included). Visible pixels and size checked against libwebp's decoder in `tests/oracle_exact.rs`. CLI: `--webp-transparent-colour` | issue #1207 | ✅ | M4 |
| sharp-YUV (`WebpConfig::chroma_downsampling` / `with_chroma_downsampling`, libwebp `use_sharp_yuv`): `ChromaDownsampling::Sharp` converts a lossy encode's RGB through gamut-color's port of libwebp's `sharpyuv`, plane-for-plane byte-equal to `WebPPictureSharpARGBToYUVA` (`tests/oracle.rs`); default `Box`, libwebp's default too. Applied at every size, where libwebp skips it below 4 pixels a side. CLI: `--webp-sharp-yuv` | issue #1017 | ✅ | M4 |
| spatial noise shaping (`WebpConfig::sns_strength` / `with_sns_strength`, libwebp `sns_strength`, **default 50**; breaking — default lossy bytes changed): a port of libwebp's macroblock analysis (`analysis_enc.c`: DC/TM source-predicted DCT histograms, k-means into four segments, the fast `method <= 1` path) and `VP8SetSegmentParams` (per-segment quantizer, chroma DC/AC deltas, the merge of segments equal in quantizer and loop-filter level), coded in delta mode with measured segment-map probabilities. Every macroblock's quantizer equals libwebp's for the same planes, quality, method and strength (inline differential over `extra_info`), and libwebp decodes every effort's segmented stream to gamut's pixels (`tests/oracle.rs`). CLI: `--webp-sns-strength` | issue #1017 | ✅ | M4 |
| per-segment loop-filter level (`WebpConfig::filter_strength` / `with_filter_strength`, libwebp `filter_strength`, **default 60**, and `filter_sharpness` / `with_filter_sharpness`, default 0; breaking — default lossy bytes changed): libwebp's `SetupFilterStrength` (`min(ac_step/4, 63) · 5·strength / (256 + beta)`, cutoff 2) per segment over the analysis' complexity `beta`, replacing the `quantizer / 2` heuristic; segments differing only in filter level stay apart as in libwebp, and the frame level is their maximum. libwebp-differential: per-segment quantizer + level and frame level against libwebp's segment header at methods 0-2 (`vp8::analysis` tests), and `(level, sharpness)` with SNS off and one segment (`encoder` tests). Divergence: from method 3 libwebp's `VP8AdjustFilterStrength` can raise a level by an edge statistic of its RD mode search (`max_edge_`), which gamut's search (issue #1284) does not gather, so its levels stay the derived ones. The configured sharpness does not move the level in either encoder — libwebp derives it while its filter header still holds sharpness 0. CLI: `--webp-filter-strength`, `--webp-filter-sharpness` | issue #1205 | ✅ | M4 |
| segment count (`WebpConfig::segments` / `with_segments`, libwebp `segments`, cwebp `-segments`, default 4): the most clusters the analysis' k-means makes; one segment above method 1 skips the chroma susceptibility too, as libwebp's `ResetAllMBInfo` does. Per-macroblock quantizers, all four segment-header slots, chroma deltas and frame level equal libwebp's at 1-3 segments (`vp8::analysis` tests). CLI: `--webp-segments` | issue #1208 | ✅ | M4 |
| autofilter (`WebpConfig::autofilter` / `with_autofilter`, libwebp `autofilter`, cwebp `-af`, libvips `smart_deblock`; default off): loop-filters trial copies of the unfiltered reconstruction (a coarse grid over `0..=63`, then halving refinements around each segment's best) and keeps the per-segment levels with the lowest YUV squared error against the source, starting from — and never measuring worse than — the derived levels; the coded macroblocks do not change. Inline corpus property: YUV PSNR never below the encode without it, and the decoder reconstructs the searched frame. Divergence: libwebp scores by SSIM over interior edges during coding and its result reaches only the segment header; gamut scores the whole filtered frame and also sets a one-segment frame's level. CLI: `--webp-autofilter` | issue #1205 | ✅ | M4 |
| lossy rate control (`WebpConfig::target_size` / `target_psnr` / `passes`, `with_target_size` / `with_target_psnr` / `with_passes`; libwebp `target_size` / `target_PSNR` / `pass`, libvips `target_size` / `passes`): a bracketed secant search over the quality, at most `passes` whole encodes (default 3), keeping the largest file within the byte budget (counted over the whole file) or the smallest reaching the PSNR (libwebp's Y′CbCr `GetPSNR`). Run to completion it lands one quality step from the target (`tests/rate.rs`). Without a target the encoder runs once, unchanged. Divergence: libwebp searches its quantizer on token statistics inside one encode; gamut re-encodes at gamut quality steps. CLI: `--webp-target-size`, `--webp-target-psnr`, `--webp-passes` | issue #1209 | ✅ | M4 |
| rate–distortion mode decision at effort 4 and up (`vp8/rate_distortion.rs`): a port of libwebp's `PickBestIntra16` / `PickBestIntra4` / `PickBestUV` with its Lagrange multipliers, spectral distortion, flatness rules and chroma DC error diffusion, scoring exact token costs under probabilities refreshed as `VP8EncTokenLoop` does; `TrellisQuantizeBlock` on luma at effort 6. **Default lossy bytes changed.** On Kodak at default settings, average BD-rate over SSIMULACRA 2 is −9.9% against the lowest-SAD decision, every image better, and −4.4% against `cwebp -m 4` (+0.4% over PSNR); the per-image record is `experiments/1284`. Divergences: libwebp's `method` 5 adds a final trellis pass that gamut's effort 5 does not, and its `method` 3 already decides by rate and distortion where gamut's effort 3 decides by SAD | issue #1284 | ✅ | M4 |
| control-partition limit (`vp8/mode_limit.rs`): a frame whose modes outgrow the frame tag's 19-bit partition size is coded again with `B_PRED` capped by submode bits, the cap read off the modes that overflowed, and if the whole-block modes alone still overflow (possible past roughly 100 megapixels, at every effort) with one segment, `DC_PRED` only and no skip flags, which fits the largest canvas. A frame that fits keeps its bytes. Divergences: libwebp's `VP8EncTokenLoop` halves the cap (`max_i4_header_bits_`) and reports `VP8_ENC_ERROR_PARTITION0_OVERFLOW` when no cap suffices; its `partition_limit` setting has no counterpart here, since the limit applies itself | issue #1390 | ✅ | M4 |
| VP8L transparent-pixel residual zeroing: when `Exact` resolves to clean for a lossless encode, the built-in VP8L predictor also codes a zero RGB residual for every `alpha = 0` pixel and writes the predicted colour back into its working image, a port of libwebp's `exact = 0` `GetResidual` / `CopyImageWithPrediction` (`predictor_enc.c`), so the transparent colour decodes as the prediction rather than black. Residuals word-for-word equal to libwebp's `VP8LResidualImage` under libwebp's own mode image (inline differential through `tooling/libwebp-oracle`'s `libwebp_predictor_residuals`); visible pixels bit-exact in gamut's and libwebp's decoders, and the noisy transparent fixture no larger than the host-side clear alone (`tests/oracle_exact.rs`, split out of `tests/oracle.rs` by concern for the file-length gate). Divergences: mode selection still scores the source's full residual (scoring the cut one made that fixture larger); a palette plan runs no predictor, and a pushed backend gets only the host-side clear. The lossless default (`Exact::ByMode` → preserve) is unchanged | issue #1282 | ✅ | M4 |
| C API: codestream backend registration (`gamut_webp_decoder_push_backend` / `gamut_webp_encoder_push_backend`) | gamut-ffi | ✅ (#280) | M6 |
| C API: encode and decode entry points | gamut-ffi | ☐ (#242) | future |

---

## P. Lossless size against libwebp (issue #1210)

gamut's lossless and near-lossless files against `cwebp` 1.5.0's at the same level: total bytes over
the 24 Kodak photographs and over the ten [gb82-sc](https://github.com/imazen/codec-corpus)
screenshots (0.4 to 5.6 megapixels). Below 1 gamut is smaller. Regenerate with
`mise run experiment 1368`, whose [results](../../experiments/1368/RESULTS.md) hold the per-image
ratios and the provenance; the near-lossless sizes are from
[`experiments/1369`](../../experiments/1369/RESULTS.md) (`mise run experiment 1369`). The exact
commands and the comparison before #1367 are in
[`experiments/1210`](../../experiments/1210/RESULTS.md). Time is one sample of CPU time on a shared
machine, so only its ratio means anything. The near-lossless times are from before #1369.

| cwebp | gamut | photographs: bytes | CPU time | screenshots: bytes | CPU time |
| --- | --- | ---: | ---: | ---: | ---: |
| `-lossless -m 0` | `--webp-effort 0` | 0.985 | 2.6× | 0.597 | 6.1× |
| `-lossless -m 1` | `--webp-effort 1` | 0.990 | 5.7× | 0.936 | 7.3× |
| `-lossless -m 2` | `--webp-effort 2` | 0.993 | 6.8× | 0.936 | 12.9× |
| `-lossless -m 3` | `--webp-effort 3` | 0.998 | 8.2× | 0.934 | 21.8× |
| `-lossless -m 4` | `--webp-effort 4` | 0.990 | 15.0× | 0.897 | 34.8× |
| `-lossless -m 5` | `--webp-effort 5` | 0.998 | 13.3× | 0.883 | 35.7× |
| `-lossless -m 6` | `--webp-effort 6` | 0.997 | 19.0× | 0.877 | 51.8× |
| `-lossless -z 9` | `--webp-lossless-preset 9` | 1.002 | 1.1× | 0.976 | 11.6× |
| `-near_lossless 80` | `--webp-near-lossless 80` | 0.980 | 16.7× | 0.784 | 27.7× |
| `-near_lossless 60` | `--webp-near-lossless 60` | 0.956 | 15.5× | 0.690 | 28.2× |
| `-near_lossless 40` | `--webp-near-lossless 40` | 0.794 | 15.4× | 0.575 | 28.6× |
| `-near_lossless 20` | `--webp-near-lossless 20` | 0.577 | 14.9× | 0.477 | 27.8× |

- **Photographs: 1.5% smaller to 0.2% larger at every level.** They were 3 to 5% larger until block
  histograms were clustered by cost (#1367).
- **Screenshots: 6 to 12% smaller at levels 1 to 6, and 2% smaller at `-z 9`.** They were 23 to 36%
  larger until the search gained plans without the predictor, a match finder that gets past flat runs
  and a parse by estimated cost (#1368).
- **Near-lossless: photographs are 2% smaller at strength 80 and 4% smaller at 60, at 0 and 0.3 dB less
  PSNR.** They were 15% and 2% larger until the predictor's residual was quantized (#1369). At 40 and
  20 they are 21% and 42% smaller, but at 2 and 4 dB less PSNR. The screenshots are 22 to 52% smaller,
  at 8 to 12 dB less: they are mostly coded without the predictor, from pixels all rounded alike, where
  cwebp leaves smooth areas exact. The largest error is the same everywhere.

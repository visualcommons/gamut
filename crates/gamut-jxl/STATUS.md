# gamut-jxl — JPEG XL implementation status

Tracking GitHub issue [#243](https://github.com/visualcommons/gamut/issues/243): integrate a JPEG XL
**encoder and decoder** into gamut. Unlike every other codec here, gamut-jxl **wraps the format's
reference implementations** rather than implementing the ISO/IEC 18181 bitstream clean-slate —
libjxl for encode, jxl-rs for decode — a deliberate, maintainer-confirmed departure justified in the
crate [README](README.md#why-a-wrapper). The one exception is the opt-in lossless encoder of
`encode-pure` (issue [#1397](https://github.com/visualcommons/gamut/issues/1397)), written here.

**Public API: stable since 1.0 (#1355).** Further work lands without breaking it; encoder output
bytes are not part of the promise except where a section below freezes them.

**Architecture:** encode wraps **libjxl** (`LIBJXL_VERSION`, statically linked via
[`gamut-jxl-sys`](../gamut-jxl-sys); source vendored by the BSD-3-Clause `jpegxl-src`, pinned exactly,
bundled skcms, no lcms2); decode wraps the pure-Rust [`jxl` crate v0.8.0](https://crates.io/crates/jxl)
(jxl-rs). The encoder is available on all targets except `wasm32` without emscripten:
`wasm32-unknown-emscripten` links the emsdk-built libjxl (full encoder), while
`wasm32-unknown-unknown`/`wasm32-wasip*` have no libjxl, since no C/C++ toolchain targets those ABIs:
they decode, and encode losslessly with `encode-pure`.

**Oracle:** that libjxl is both the encode core and the decode **oracle** — the same static
archive exposes a decode surface (via `gamut-jxl-sys`) that the differential tests cross-check the
pure-Rust jxl-rs decoder against (see [Oracle & test regime](#oracle--test-regime)). Because the
encoder itself *is* the reference codec, correctness is anchored on decoders **agreeing** rather than
on a hand-written golden bitstream.

## Implemented (v1 surface)

- **Lossless (Modular).** `JxlEncoder::lossless()` (also `new`/`Default`) → libjxl Modular via
  `SetFrameLossless` + `uses_original_profile`; the decoded image is bit-exact to the input.
- **Lossless without libjxl (issue #1397).** `PureJxlEncoder` (feature `encode-pure`, off by default)
  is a codestream backend in safe Rust, for every target. One Modular frame in 256 × 256 groups:
  YCoCg, the clamped-gradient predictor, a fixed context tree over the channel and two neighbour
  differences, clustered ANS distributions. It codes all eight layouts, every declared bit depth, the
  six `ColorSpec`s and the eight orientations. It declines lossy requests, ICC profiles and any set
  `FrameSettings`. The README states how its files
  compare in size with libjxl's.
- **Lossy (VarDCT / XYB).** `JxlEncoder::lossy(Distance)` → VarDCT in XYB by Butteraugli
  `SetFrameDistance`. `Distance` is a validated newtype over the half-open `(0.0, 25.0]`; `1.0` is
  "visually lossless" and the default. `0.0` (libjxl's lossless sentinel) is rejected so the two
  modes stay structurally distinct.
- **JPEG recompression (jbrd).** `JxlEncoder::recompress_jpeg` losslessly transcodes a JPEG
  codestream via `AddJPEGFrame` + `StoreJPEGMetadata`; the original `.jpg` is reconstructible
  **bit-for-bit** (proven against the libjxl oracle) and the stream still decodes as ordinary
  pixels. Output is always container-framed (the `jbrd` box requires it); only `Effort` and, of the
  `FrameSettings`, the Brotli effort and `JPEG_COMPRESS_BOXES` (`with_jpeg_compress_boxes`, issue
  #1387) apply. libjxl stores the JPEG's EXIF and XMP in `brob` boxes by default; `Off` writes
  plain ones, and the JPEG reconstructs bit for bit either way. gamut sends `JPEG_RECON_LFS = 0`
  (issue #1376): libjxl 0.13.0 marks a 4:4:4 JPEG's DC for smoothing by default, and older libjxl
  decoders then reconstruct different bytes.
- **Effort dial.** `Effort` `Lightning..=Glacier`, mapping libjxl effort `1..=10` (default
  `Squirrel` = 7); `repr(u8)` with the level as discriminant, `#[non_exhaustive]`, and `const`
  `level` / `from_level` (issue #1080). Level 11 ("tectonic plate") is expert-gated and out of scope.
- **No `quality` dial, by design.** The rate knobs are `lossless()`, `lossy(Distance)`,
  `with_effort` and `with_bit_depth` — there is deliberately no `0..=100` quality setting. Distance
  is JPEG XL's native dial and expresses the whole lossy range exactly; a quality scale would be a
  second, lossier spelling of it, and would have to invent a meaning for `0`, which `Distance`
  rejects precisely so lossless stays structurally distinct. `0..=100` quality exists only as the
  `gamut-codec-abi` **wire** mapping (`abi.rs`, a frozen contract: lossless → 100, distance `d` →
  `clamp(100 − round(4·d), 0, 99)`), because that ABI has no distance field to carry.
  `Distance::from_quality` (issue #1242) is a *conversion* onto that dial, not a second one: it
  returns the distance libjxl's `JxlEncoderDistanceFromQuality` (`cjxl -q`) assigns to a JPEG-style
  quality, bit-identical to libjxl (pinned at every quarter step of `0..100` in
  `tests/frame_settings.rs`), and refuses `quality >= 100` — libjxl's lossless sentinel — pointing
  at `JxlEncoder::lossless` instead, as `Distance::new(0.0)` is refused.
- **Modular-mode control (issue #339).** `ModularMode` `Auto`/`VarDct`/`Modular` via `with_modular`,
  mapping libjxl's `JXL_ENC_FRAME_SETTING_MODULAR` values `-1`/`0`/`1`. `Auto` is the default and
  leaves the option **unsent**, so a default encoder's bytes are unchanged. Forcing `VarDct` on a
  lossless encoder is a typed `InvalidInput` rather than a silent no-op: libjxl's `SetLossless`
  overrides the frame setting to modular unconditionally, so the request could not be honoured.
  `ModularMode` is a codestream-level knob, so it reaches pushed backends through `JxlEncodeRequest`;
  the `gamut-codec-abi` adapter has no `EncodeConfig` field for it and therefore **declines** a
  pinned mode (as it already does for colour and orientation) instead of dropping it. It does not
  apply to `recompress_jpeg`, which re-packs the JPEG's own coefficients — a non-default setting is
  ignored there, as the other inapplicable knobs already are.
- **Progression and decoding-speed frame settings (issue #1018).** `FrameSettings` via
  `with_frame_settings` carries libjxl's `PROGRESSIVE_AC` / `QPROGRESSIVE_AC` and `RESPONSIVE`
  (`Toggle` `EncoderDefault`/`Off`/`On`), `PROGRESSIVE_DC` (`ProgressiveDc`
  `EncoderDefault`/`Off`/`OneLevel`/`TwoLevels`) and `DECODING_SPEED` (`DecodingSpeed`
  `EncoderDefault`/`Tier0..=Tier4`). Every field defaults to its encoder-default variant, which
  leaves that option **unsent**, so a default encoder's bytes are unchanged; a set field is
  forwarded as-is and libjxl reconciles the combinations itself (an AC progression turns responsive
  mode on, and on a lossless frame forces the quantization progression). The three enums are
  `repr(u8)` with permanent discriminants. Like `ModularMode`, the settings reach pushed backends
  through `JxlEncodeRequest::frame_settings`, and the `gamut-codec-abi` adapter **declines** any set
  field rather than dropping it. `recompress_jpeg` ignores them, as it does the coding tool.
- **Invisible pixels, Brotli effort and photon noise (issue #1242).** `FrameSettings` also carries
  `KEEP_INVISIBLE` (`with_keep_invisible`, a `Toggle`), `BROTLI_EFFORT` (`with_brotli_effort`,
  `0..=11`; above `11` is a typed `InvalidInput` at encode time) and `PHOTON_NOISE`
  (`with_photon_noise_iso`, a `u32` ISO sent through `JxlEncoderFrameSettingsSetFloatOption`), each
  unsent until set and matched byte for byte against a direct libjxl encode in
  `tests/frame_settings.rs`. Brotli effort only shapes the `jbrd` data and compressed metadata boxes of
  `recompress_jpeg`, the one path besides the pixel encode that forwards it. A non-zero photon-noise
  ISO on a lossless encoder is refused: libjxl signals the noise in a lossless frame too, so the decode would not be bit-exact.
- **Group order, resampling, coding tools and Modular tuning (issue #1359).** `FrameSettings` also
  carries `GROUP_ORDER` (`GroupOrder`) with its centre coordinates, `RESAMPLING` (`Resampling`),
  `NOISE` / `DOTS` / `PATCHES` / `GABORISH` (`Toggle`s), `EPF` (`EdgePreservingFilter`),
  `MODULAR_COLOR_SPACE` (`0..=41`), `MODULAR_GROUP_SIZE` (`ModularGroupSize`), `MODULAR_PREDICTOR`
  (`ModularPredictor`), `MODULAR_NB_PREV_CHANNELS` (`0..=11`) and the float-valued
  `MODULAR_MA_TREE_LEARNING_PERCENT` (`0.0..=100.0`), each unsent until set. A number outside its
  range is a typed `InvalidInput` when encoding, and so are the combinations libjxl fails on or
  decodes inexactly: a centre outside the coded (downsampled) frame, a learning percentage of `0` on
  a lossy encoder, downsampling, an edge-preserving filter or gaborish on a lossless encoder, and
  downsampling an image whose alpha is `AlphaDistance::LOSSLESS`. The centre check counts the factor
  of 2 libjxl picks by itself from distance 10. A lossy image with lossless alpha at distance 10 or more
  is the one case where an unset field is sent: `RESAMPLING` goes out as `1`, so libjxl does not
  downsample the alpha (issue #1370). One failure is left to libjxl's own error: it applies the centre to the frame of
  patches or dots it codes ahead of the image too, so a centre inside the image fails where that
  frame spans several groups and does not reach it. The frame's size depends on the image's content,
  so no check of the settings alone can tell; patches and dots `Off` avoids it. Progressive DC frames
  are not affected: libjxl scales the centre down with them.
- **Alpha distance (issue #1242).** `JxlEncoder::with_alpha_distance(AlphaDistance)` codes alpha at
  its own distance (`JxlEncoderSetExtraChannelDistance`, `cjxl -a`). `AlphaDistance` spans
  `[0.0, 25.0]`, so `AlphaDistance::LOSSLESS` keeps alpha bit-exact under lossy colour
  at every `Distance` (decoded with exact alpha by the libjxl oracle and the built-in decoder). A
  lossy alpha distance on a lossless encoder is a typed `InvalidInput`, because libjxl's lossless frame
  would override it. A layout without alpha ignores the setting. Pushed backends see it as
  `JxlEncodeRequest::alpha_distance`, and the codec-abi adapter declines any set value.
- **Alpha is always kept (issue #1376).** From 0.13.0 libjxl drops a fully opaque alpha channel from a
  lossy image unless told not to. gamut sends `STRIP_ALPHA = 0`, so an RGBA or GrayAlpha input always
  yields a stream with alpha. No setting exposes the stripping yet.
- **Pixel layouts.** 8- and 16-bit **Gray / GrayAlpha / RGB / RGBA** (eight `EncodeImage` /
  `DecodeImage` impls); 16-bit samples handed to libjxl as native-endian bytes.
- **Container framing.** `Container` (`repr(u8)`): a bare codestream (signature `FF 0A`), the ISO BMFF
  `.jxl` container, or `Auto`, the default (issue #1406), which is bare unless Exif/XMP is attached or
  the image needs codestream level 10. libjxl writes the container for level 10 whatever it is asked,
  so an explicit `Codestream` for such an image is a typed `InvalidInput`, ahead of every backend. The
  triggers mirror the pinned libjxl's `VerifyLevelSettings`: more than 12 coded bits when lossless or
  with alpha, a side above 2^18, more than 2^28 pixels, an ICC profile above 2^22 bytes. The profile
  is counted as given, although libjxl drops one that a structured encoding can state from a lossy
  image. Under `Auto` a pushed backend's level-10 codestream is wrapped, with the level stated.
- **Container ownership (issue #1405).** `JxlContainer` writes every container of a pixel encode, on
  `gamut-isobmff`'s `append_box` and on every target: the signature box, `ftyp`, `jxll` for level 10,
  `Exif`, `xml `, then one `jxlc`. libjxl still puts a level-10 image in a container of its own; the
  codestream is taken out of that and wrapped again here. Metadata now comes before the codestream,
  where gamut 1.0 had it after. `recompress_jpeg` stays on libjxl, which writes `jbrd` and its container;
  `jumb`, `brob` and `jxli` boxes are not written.
- **Parts for another encoder (issue #1439).** The `codestream` module, behind `encode-pure`, is what
  `PureJxlEncoder` is written on: the image header with its XYB flag, the table of contents, and a
  Modular sub-stream writer with a caller-supplied context tree. The entropy layer under it is
  `gamut_bitstream::jxl`, whose types this module does not expose, since that crate is 0.x. It writes no
  frame header and no ICC profile, and its trees test six properties and use three
  predictors: zero, the clamped gradient, and the weighted one with its default parameters (issue #1470).
- **Colour signalling.** A fieldless `ColorSpec` (`repr(u8)`, `#[non_exhaustive]`): sRGB (default),
  linear sRGB, **PQ** and **HLG** (BT.2100/D65 structured encodings, HDR-coded `u16` samples),
  **Display P3** and **Adobe RGB** (1998: custom primaries and a gamma of 563/256; issue #1438); or a
  verbatim embedded **ICC profile** through `with_icc_profile(&[u8])` (`SetICCProfile`, with a
  structural gray/RGB pre-check), which replaces the `ColorSpec` while set (issue #1080). Signalling only — the encoder never
  converts pixels. The decoder surfaces embedded ICC bytes via `JxlDecoder::embedded_icc_profile`.
- **Colour reporting** (issue #1388). `JxlInfo::color_encoding` is a `JxlColorEncoding`: `Cicp` (the
  shared `gamut_core::Cicp`, primaries 2 for grayscale), `Custom` for a structured encoding that
  H.273 code points cannot state (custom primaries, an unpaired white point, a pure gamma), with its
  values, `Xyb`, or `Icc`. `JxlInfo` also reports `extra_channels`, `is_cmyk` and `has_gain_map`;
  the depth of the alpha channel is not reported, as jxl-rs 0.8 does not give it.
- **Orientation.** `gamut_core::Orientation` (all eight EXIF values) via `with_orientation`; metadata-only
  (samples stay in coded order, decoders apply the transform).
- **Exif / XMP container boxes.** `with_exif` (raw EXIF; the 4-byte tiff-offset prefix is added
  automatically) and `with_xmp(&[u8])`, written as uncompressed `Exif` / `xml ` boxes; selects the
  container under `Container::Auto` (a typed error under `Container::Codestream`). **Read back** by `JxlDecoder::metadata` →
  the shared `gamut_core::RawMetadata { exif, xmp, icc }` (issue #420; #1080): the crate walks the container's top-level box
  sequence itself (jxl-rs does not expose auxiliary boxes — ledger below), applies the `Exif`
  payload's tiff-header offset, takes the first box of a kind, and reports the codestream ICC profile
  alongside. A Brotli-compressed (`brob`) `Exif`/`xml ` box reads as the box it wraps (issue #1387),
  decompressed by the pure-Rust `brotli-decompressor`. The two may decompress to 16 MiB together, or
  to `DecodeLimits::max_image_bytes` where that is smaller; past it → `Unsupported`.
  `metadata` is strict — a codestream fault fails it even once the boxes are located — so
  `JxlDecoder::metadata_boxes` (#627) is the box-only half: the same walk and refusals, never
  parses the codestream, leaves `icc` as `None` (not consulted), and still returns the `Exif` /
  `xml ` boxes of a file whose codestream is damaged, truncated, or refused.
- **Typed metadata** (issue #420) behind the opt-in **`metadata`** feature (a normal, optional
  dependency on `gamut-metadata`): the facade's own `TypedMetadata` impl on `RawMetadata` reads what
  `JxlDecoder::metadata` located as a `Metadata`, and `JxlEncoder` is a `MetadataSink` (#1080), so
  `with_metadata(&Metadata)` / `with_encoded_metadata(&EncodedMetadata)` and their precedence are the
  facade's, routing EXIF (`Exif\0\0` stripped) and XMP to the boxes and the ICC profile to the
  codestream colour encoding (refused against an explicit `with_color` / `with_icc_profile`, #626;
  a non-UTF-8 XMP packet is refused). IPTC-IIM and C2PA blocks are typed `Unsupported`; a C2PA store is never copied forward (facade
  policy). **Oracle cell not covered:** `tooling/exiv2-oracle` is block-level and in-memory (no
  JPEG XL reader), so "exiv2 reads the boxes out of the `.jxl`" is untested; the box payloads are
  pinned byte-exact by the raw box scan of libjxl's output (below), and the leaf crates pin the
  payloads against exiv2 (#510).
- **Full pixel decode (jxl-rs).** Decodes the entire ISO/IEC 18181-1 pixel surface jxl-rs
  covers — VarDCT and Modular (RCT/palette/squeeze), XYB, splines/patches/noise/spot colours,
  progressive-encoded streams, and both `jxlc`/`jxlp` container framings — reshaping to the
  requested layout through `gamut_core::convert` (issue #268). `crate::convert` now keeps only the
  jxl-specific half — reassembling jxl-rs's native-endian output *bytes* into typed samples — at the
  cost of one extra pass and allocation the previously fused loop avoided.
- **Best-effort decode of truncated streams (issue #256).** `JxlDecoder::decode_partial` decodes an
  incomplete codestream to a `JxlPartialImage`: the best image it supports plus a `JxlPartialReport` — the
  `is_complete()` flag, a `JxlRender` (`HeaderOnly` / `BestEffort` / `Complete`), a completed-pass
  count (always `0` since jxl-rs 0.8, which no longer exposes it; the field is kept so the report's
  shape is stable) and jxl-rs's further-bytes hint. Implemented over jxl-rs `flush_pixels`, at the
  end of the buffer, with jxl-rs's default options. What it yields is bounded by JPEG XL's own
  structure and documented as such: a truncated **VarDCT** stream renders groups with no detail pass
  from the upsampled DC image, so the result is a full-size coarse preview sharpening toward the
  front of the stream; a truncated **Modular** stream renders the groups that arrived exactly and
  leaves the rest zero; an image small enough to be coded as a **single group** (≈256×256 or below)
  is one TOC section, which jxl-rs never partially decodes, so it comes back blank. Truncation
  before the image headers stays `InvalidInput` — there are no dimensions to size a buffer with —
  and so do the truncation points jxl-rs cannot distinguish from corruption. Pinned to the built-in
  tail: the codec-abi seam has no notion of a partial result, so the registry is not consulted, as
  for `info` / `embedded_icc_profile`. It presents through the same `gamut_core::convert` seam, so
  it answers to the same `ConvertPolicy`. The default `DecodeImage` path is unchanged.
- **Decode policies.** Pixel-limit bound (`1 << 28` samples), the fixed ceiling in the built-in
  tail; beneath it, the workspace's `DecodeLimits` set with `JxlDecoder::with_limits` (issue #1026;
  #1080 made the default the workspace's 64 MiB of decoded samples, where it was unbounded; #1226
  replaced it with the workspace's 32768-per-side and 16384²-pixel caps, the byte budget opt-in) are
  checked against the parsed header before any pixel buffer is sized, on both `DecodeImage` and
  `decode_partial`; with a backend added, against the declared header before any backend runs
  (issue #1291) and again against the raster the accepting backend returns. Over a cap → `Unsupported`. The header-only
  accessors `info` / `embedded_icc_profile` / `metadata` do not apply the image caps, since they allocate
  nothing proportional to the dimensions (`metadata` holds decompressed `brob` boxes to the byte
  budget); truncated → `InvalidInput` on the
  default `DecodeImage` path (`decode_partial` above is the opt-in relaxation, and relaxes
  *only* truncation); animation and premultiplied (associated) alpha → `Unsupported` (deliberate
  refusals to guess, additive to relax later). Layout loss (dropping a present alpha channel,
  reducing colour to grayscale, narrowing a stream that declares more bits than the layout holds) is
  refused by default, before any pixel is decoded, and enabled per decoder with
  `JxlDecoder::with_convert_policy`. Under `DepthPolicy::Rescale` the stream decodes at 16 bits and
  `gamut_core::convert` narrows it, rounding to nearest, where jxl-rs would dither (issue #1516). A
  float stream needs `Rescale` for the 16-bit layouts too. Alpha deeper than the colour still narrows
  with it unasked, as jxl-rs 0.8 does not report its depth.
- **Pluggable codestream backends (issue #276).** Both directions are registries over the shared
  `gamut-codec-abi` seam, cut at the **bare `FF 0A` codestream**: `JxlEncoder::with_backend` /
  `JxlDecoder::with_backend` insert a `JxlCodestreamEncoder` / `JxlCodestreamDecoder` ahead of the
  built-in wrappers, which are the implicit **tails**. Push order through `gamut-codec-abi`'s one
  `Registry` (#1080: clones copy the list, a poisoned lock is an error, `Send` is bound at
  insertion); `supports() == false` is the only fall-through, and an accepted-then-failed backend
  propagates whatever its error, a late `Unsupported` or `Status::UNSUPPORTED` included.
  `AbiJxlEncoder` / `AbiJxlDecoder` adapt a
  `gamut_codec_abi::Encoder` / `Decoder` (including a C vtable via `bridge::Foreign*`) onto the same
  door under `JXL_CODEC_ID` (`"jxl "`). The host frames what a backend returns
  (Container ownership, above) and refuses what is not a bare codestream; only `recompress_jpeg`
  skips the registry. Consequently the `encode`/`decode` features now mean
  "**include the built-in tail**", not "enable the direction".
- **WebAssembly.** Decode on every `wasm32` target; **encode on `wasm32-unknown-emscripten`**
  (emsdk-built libjxl, full differential suite in the extended-CI wasm lane).
  `wasm32-unknown-unknown` has no libjxl, a toolchain boundary, and encodes losslessly with
  `encode-pure`.

## Deferred (planned; additive — semver-minor, no surface reshape)

Each is a self-contained follow-up that plugs into the existing wrapper; the one-line note says what
unlocks it.

- **Decode-side colour management (CMS transforms).** The decoder returns samples in the stream's
  own colour encoding (sRGB for an XYB stream with an ICC profile) and surfaces embedded ICC bytes, but applies no ICC transform and no HDR→SDR
  tone mapping (PQ/HLG intensity handling); unlocks with a CMS/tone-mapping stage (see
  `gamut-tonemap`) once jxl-rs's HDR render stages settle (ledger below).
- **JPEG reconstruction on decode.** gamut writes `jbrd` streams whose original JPEG the *libjxl*
  decoder reconstructs bit-for-bit; a pure-Rust reconstruction API is blocked on jxl-rs shipping
  its `jpeg-reconstruction` feature (ledger below).
- **Premultiplied (associated) alpha decode.** Rejected today; unlocks with an un-premultiply step in
  `convert` (deliberately deferred: an integer un-premultiply is an approximate inverse — alpha = 0
  is unrecoverable — so it belongs behind an explicit opt-in, not a silent default).
- **Frame settings beyond those above.** The palette settings (`CHANNEL_COLORS_GLOBAL_PERCENT`,
  `CHANNEL_COLORS_GROUP_PERCENT`, `PALETTE_COLORS`, `LOSSY_PALETTE`), `EXTRA_CHANNEL_RESAMPLING`,
  `ALREADY_DOWNSAMPLED`, `COLOR_TRANSFORM`, the JPEG-recompression settings other than
  `BROTLI_EFFORT` and `JPEG_COMPRESS_BOXES`, the buffering and output modes, and the two heuristics
  switches are not exposed. Each unlocks with its `gamut-jxl-sys` enumerant plus a
  field on `FrameSettings` (issue #1018), which the codec-abi adapter then declines automatically,
  since it compares the settings as a whole.
- **Extra channels beyond alpha.** Depth, thermal, spot, and other extra channels are ignored on
  decode and unsupported on encode; unlocks with a typed extra-channel model.
- **Effort 11 ("tectonic plate").** Expert-gated behind `JxlEncoderAllowExpertOptions`; the `Effort`
  enum caps at 10 by design. It is `#[non_exhaustive]`, so appending the level later is additive,
  not semver-major.
- **A denser `encode-pure`.** It has no palette, LZ77 or weighted predictor, learns no context tree
  and has one speed, so text and graphics cost it most (README). Each is an encoder-side addition
  that leaves the API alone. An embedded ICC profile needs the codestream's ICC coding.
- **`encode-pure` from C.** gamut-ffi forwards the feature but has no function that adds
  `PureJxlEncoder` to an encoder handle.
- **Chunked / streaming decode input.** Partial *output* ships (`decode_partial`, above), but the
  decoder still consumes a whole buffer per call: there is no `feed(&[u8])` entry point that keeps a
  decoder alive across chunks and re-renders as bytes arrive. Unlocks by holding jxl-rs's event
  decoder across calls rather than driving it once. The partial path deliberately keeps jxl-rs's
  default options so a complete stream decodes identically through both entry points; any
  rendering-cadence control belongs with this item and needs a config surface.
- **libjxl tracking.** The pin on `jpegxl-src` is exact and written in two places, `gamut-jxl-sys`'s
  `Cargo.toml` and `build.rs`; a native build where they disagree fails. Bumps are deliberate: they must
  re-verify the FFI declarations against the new headers and re-run the differential suite.

## Out of scope (image-first charter; rejected with a typed error)

Relaxing any of these is additive if the charter ever changes, but none is planned.

- **Animation — encode *and* decode.** gamut implements no multi-frame/sequence coding; an animated
  input stream decodes to `Unsupported("JXL: animated JPEG XL is not supported")`, and no animated
  stream is emitted.
- **Preview frames.** The small embedded preview image is neither produced nor surfaced.
- **CMYK.** Requires an ICC path (JXL has no native CMYK signalling); parsed-but-not-presentable in
  jxl-rs, and out of scope for the encoder.

## jxl-rs spec-coverage ledger (issue #243 deliverable)

jxl-rs 0.8.0 covers essentially the full ISO/IEC 18181-1 **pixel-decode** surface (VarDCT, Modular
incl. RCT/palette/squeeze, XYB, splines/patches/noise, spot colours, ICC incl.
compressed-restricted, CICP, the `jxlc`/`jxlp`/`jxli` container framings, animation, progressive).
The documented gaps, with upstream links. The tracker links were verified 2026-07-11 against
jxl-rs 0.4.3; each gap below was re-checked against the published jxl 0.8.0 source (its
`JxlDecoderOptions`, `Event` and render stages), and where 0.8.0 changed the picture the entry
says so. The upstream issues' own open/closed state has not been re-read since 2026-07-11.

- **No encoder.** jxl-rs ships a decoder only — the reason gamut wraps libjxl for the encode half and
  writes `encode-pure` itself.
- **jbrd JPEG reconstruction.** Bit-exact JPEG-from-jbrd reconstruction is **not yet in a release**:
  it lands with [libjxl/jxl-rs#590](https://github.com/libjxl/jxl-rs/pull/590) (open PR, behind a
  `jpeg-reconstruction` flag, disabled by default). Separately,
  [#513](https://github.com/libjxl/jxl-rs/issues/513) requests using the JXL decoder to decode
  *legacy* JPEG files (a distinct feature; open). gamut's `recompress_jpeg` **encode** side ships
  (libjxl-backed, oracle-verified bit-exact reconstruction); a pure-Rust *decode-side*
  reconstruction API stays blocked on the upstream release. jxl 0.8.0 still has none: it can hand
  back the raw `jbrd` box (`JxlAuxBoxType::JPEG_RECONSTRUCTION_DATA` via `request_aux_boxes`), but
  ships no JPEG reconstruction from it. jxl-rs decodes the *pixels* of jbrd
  streams today (covered by tests).
- **HDR tone-mapping render stage.** Tracked as a WIP item on the render-stage tracking bug
  [#58](https://github.com/libjxl/jxl-rs/issues/58). gamut's tests confirm jxl-rs renders lossy
  XYB back to the embedded PQ encoding, but HDR→SDR tone mapping and general CMS transforms remain
  the reason decode-side colour *management* is deferred. In jxl 0.8.0 `desired_intensity_target`
  exists on `JxlDecoderOptions` but no render stage reads it, and `src/render/stages` has no
  tone-mapping stage.
- **Progressive / preview corners.** Unimplemented progressive types incl. preview frames and
  LfFrame-with-alpha ([#730](https://github.com/libjxl/jxl-rs/issues/730)); `flush_pixels` bugs
  ([#783](https://github.com/libjxl/jxl-rs/issues/783),
  [#771](https://github.com/libjxl/jxl-rs/issues/771)); high memory on progressive lossless
  ([#782](https://github.com/libjxl/jxl-rs/issues/782)). `JxlDecoder::decode_partial` (issue #256) now
  reaches the flush path, so the exposure is worth stating precisely: gamut calls `flush_pixels`
  **exactly once, at end of input**, on a single visible frame. jxl 0.8.0 has no progressive-mode
  option at all (0.4.3's `JxlProgressiveMode` is gone); gamut drives its event decoder with
  `JxlDecoderOptions::default()` plus `sample_limit`, feeding the whole buffer to `process` and
  reading `Event::NeedMoreInput` as truncation. It does not feed input in chunks, and neither
  produces nor requests preview frames (`skip_preview` defaults on in 0.8.0, and gamut emits no
  preview) or animation (`coalescing` defaults on) — so the preview half of #730 and the
  multi-chunk half of #783/#771 are unreachable from gamut-produced streams. What *is* reached is
  the Modular partial-`LfGlobal` branch (0.8.0's `has_partial_lf` in
  `codestream_parser/frame_info.rs`), the one place jxl-rs hands a deliberately incomplete section
  to its bit reader. It is guarded by an all-lengths
  truncation sweep of lossless streams in both framings, plus the whole hostile corpus (junk bodies,
  short prefixes, every single-bit flip over the first 256 bytes) driven through the partial path in
  `tests/robustness.rs`; no panic has been observed. The default `DecodeImage` path never flushes.
- **Container Exif / XMP metadata not exposed.** jxl-rs does not surface the `Exif`/`xml ` box bytes
  ([#674](https://github.com/libjxl/jxl-rs/issues/674)), and its box-header parser is
  `pub(super)`. gamut-jxl therefore locates the boxes with its own top-level box walk
  (`JxlDecoder::metadata`, #420, and its codestream-free half `JxlDecoder::metadata_boxes`, #627);
  this gap dates from 0.4.3. jxl 0.8.0 now exposes the boxes (`request_aux_boxes` with
  `JxlAuxBoxType::EXIF`/`XMP`, read back through `aux_boxes`), so the walk can be replaced; that
  migration is not part of the 0.8.0 bump, and gamut-jxl still uses its own walk.
- **CMYK.** Parsed but not presentable (see Out of scope).

## Oracle & test regime

- **Oracle:** the linked libjxl, reached through the `gamut-jxl-sys` decode bindings (a `tests/common`
  unsafe helper). The `gamut-jxl-sys` `tests/version.rs` holds `JxlEncoderVersion()` /
  `JxlDecoderVersion()` to `LIBJXL_VERSION` so a header/transcription drift is caught.
- **Lossless — three-way bit-exact.** For all eight layouts across a size grid (incl. odd sizes),
  and both container framings at 8 bits (16-bit lossless is always a container): encode with libjxl, decode with jxl-rs, and the result is **bit-exact to
  the source**; the libjxl oracle decode of the same stream agrees, giving a source ⇄ gamut ⇄ libjxl
  three-way match.
- **`encode-pure` — exact in both decoders.** `tests/pure.rs` encodes all eight layouts with
  `PureJxlEncoder`, from 1 × 1 to several groups and two LF groups, with the widest residuals and a
  coded context map; libjxl and jxl-rs both return every sample. Colour encodings and orientations
  read back as they do from libjxl's own streams. The suite also runs with `encode-pure` alone. The
  law behind it is a pinned-seed property here and the fuzz target `jxl_pure_encode`.
- **Lossy — bounded agreement + PSNR floors.** At distances `{0.5, 1.0, 3.0}` on smooth generators,
  the jxl-rs and libjxl decoders agree within **≤ 2** per 8-bit sample / **≤ 514** per 16-bit sample,
  each stays above a **PSNR floor** (≥ 35 dB at distance 1.0), lossy bytes differ from lossless, and a
  larger distance yields a smaller file. (PSNR is content-dependent: distance-1.0 is Butteraugli-, not
  PSNR-, targeted, so the floors use smooth content by design.)
- **Feature grid + robustness.** A differential feature matrix (container × naked, effort extremes,
  16-bit, alpha, grayscale, gray+alpha) plus a large hostile-input corpus (empty,
  short prefixes, systematic truncations, garbage bodies, and bit-flips across the first 256 bytes,
  and the pixel-limit trigger): every case returns a typed `Err`, never a panic. The whole corpus is
  additionally driven through `decode_partial`, where `Ok` is a legitimate outcome and the
  invariant is only *no panic*, plus an all-lengths (step 1) truncation sweep of both framings.
- **Partial decode — anchored on identity, asserted existentially.** There is deliberately **no**
  libjxl differential for truncated renders. libjxl and jxl-rs do not agree on a partial render —
  different group ordering, different DC-upsampling policy, and jxl-rs's willingness to draw from an
  incomplete section is an internal ratio heuristic with no libjxl counterpart — so neither
  bit-exactness nor a bounded difference would survive, and `JxlDecoderFlushImage` is not even
  declared in `gamut-jxl-sys`. Instead `tests/partial.rs` pins **identity**: on a complete stream,
  all eight layouts (and the `codestream_bit_depth` knob) must decode *bit-identically* through
  `decode_partial` and `DecodeImage`, which inherits the three-way oracle chain above without
  duplicating it. Truncation is then asserted only as strongly as jxl-rs promises: dimensions never
  vary, the byte hint is present exactly when incomplete, a header-only render is blank, and — over
  a **whole sweep**, never per-prefix — some truncation renders a real sample. Fixtures are 1024×768
  because a single-group frame has nothing to render partially. No pixel value, threshold length, or
  pass count is pinned; observed coverage is monotone for Modular but *not* for VarDCT, so
  monotonicity would be a false invariant.
- **Coding tool — plumbed, and `Auto` provably inert.** Neither decoder reports whether a stream is
  VarDCT or Modular, so `ModularMode` is pinned the way `Effort` is: forcing Modular must change the
  stream bytes (against both forced VarDCT and libjxl's own choice) while staying decodable by
  jxl-rs *and* the oracle, and a forced-Modular lossy stream must still clear the PSNR floor.
  Conversely `ModularMode::Auto` must be **byte-identical** to an encoder that never named the knob
  — the guard that keeps the option unsent — and lossless + forced VarDCT must be the typed refusal.
- **Frame settings — byte-identical to direct libjxl.** `tests/frame_settings.rs` encodes the
  values of every `FrameSettings` field (every variant of an enum, and the ends of a numeric range),
  and requires gamut's stream to equal byte for byte the one a plain libjxl C-API client produces
  with the same frame setting (`tests/jbrd.rs` does so for `JPEG_COMPRESS_BOXES`). Each setting is also shown to change the stream (so the equality
  cannot pass on a dropped option), fields set together must match too, and the all-default settings
  must match a direct encode that sets nothing. The group-order, resampling, coding-tool and
  Modular-tuning streams are also decoded by the libjxl oracle and the built-in decoder: bit-exact
  when lossless, within 2 steps of each other when lossy. `gamut-jxl-sys`'s own `tests/frame_settings.rs` pins each
  declared option id to the value range libjxl validates for it.
- **jbrd — bit-exact reconstruction.** The vendored baseline-JPEG fixture recompresses and the
  libjxl oracle reconstructs the **original JPEG bytes exactly**; the stream's pixels also decode
  within the lossy agreement bound in both decoders; the EXIF and XMP of a recompressed JPEG read back
  through `JxlDecoder::metadata`; malformed/truncated JPEG inputs are typed
  errors that restore the output buffer.
- **Colour — signal pinned via oracle.** Every `ColorSpec` variant's structured encoding is read
  back field-by-field through `JxlDecoderGetColorAsEncodedProfile`; attached ICC bytes round-trip
  byte-exactly (and suppress the structured encoding); `JxlInfo::color_encoding` reports sRGB, linear
  sRGB, Display P3, PQ and HLG, and the custom values of Adobe RGB, lossless and lossy, for streams
  whose encoding libjxl confirms; a lossy Display P3 or Adobe RGB stream decodes in its own space; a
  lossy stream with an ICC profile is pinned to decode to sRGB; lossless stays bit-exact under every
  built-in spec; lossy XYB+PQ decodes back in the PQ domain at a sane PSNR.
- **Orientation — all eight exercised.** gamut and the oracle decode every EXIF orientation
  bit-identically (display-oriented); the four transposing values swap dimensions; Rotate180 is
  pinned by hand-reversal; explicit Identity is byte-identical to the default stream.
- **Metadata boxes.** Exact `Exif` (tiff-offset prefix included) and `xml ` box payloads pinned by
  a raw box scan; pixels stay bit-exact with boxes present; Codestream+metadata and empty payloads
  are typed errors. Read-back: `JxlDecoder::metadata` returns what `with_exif` / `with_xmp` /
  `with_icc_profile` wrote (`tests/metadata.rs`), the box walk's size forms and hostile-input
  refusals are unit-tested beside it, `brob` expansion at and one past each limit included (as is `metadata_boxes` returning the boxes past a codestream
  `metadata` refuses, and an empty result for a bare codestream), and with the `metadata` feature
  the facade's typed extract → embed → extract equality holds through the container
  (`tests/metadata_facade.rs`).
- **Container choice.** `tests/container.rs` encodes each level-10 trigger with libjxl on both sides of
  its limit (12 and 16 coded bits, a side of 2^18 and one more, a 4 MiB ICC profile and one byte more)
  and requires `Auto` to switch framing exactly there and `Codestream` to refuse exactly there; a
  16-bit `Auto` container decodes bit-exact in both decoders. A lossy image whose 4 MiB-plus profile
  libjxl drops stays bare under `Auto` and is refused under `Codestream`. The 2^28-pixel limit is tested on the
  predicate alone, since libjxl would have to encode an image that size.
- **Container writer.** The same test compares each container with the one libjxl writes for the same
  image, box by box, for level 5 and 10, with and without metadata, lossless and lossy;
  `tests/pure.rs` repeats the read-back in a build without libjxl. Two laws in `src/invariants.rs`,
  that what is written reads back and that a stream decodes the same bare and wrapped, are driven by
  the fuzz targets `jxl_container_write` and `jxl_container_decode`, the first by a property too.
- **Signatures / conversions.** Codestream vs. container signature bytes and the
  gray→RGB / RGBA→RGB / RGB→gray-rejection conversion contracts are pinned.
- **Mutants:** zero unjustified survivors; the only `exclude_re` entries carry strong justifications
  (encoder free choices whose output is unobservable through the decoders).

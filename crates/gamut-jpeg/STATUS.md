# gamut-jpeg — JPEG-1 codec status

Tracking GitHub issue #28: a spec-compliant JPEG-1 (ISO/IEC 10918-1 | ITU-T T.81) still-image
**encoder + decoder**. Delivered as small, individually green phases (each `mise run test`/`lint`/
`fmt-check`/`coverage` ≥80%).

**Public API: stable since 1.0 (#1355).** Further work lands without breaking it; encoder output
bytes are not part of the promise except where a section below freezes them.

**Keystone:** the SOI → APP0(JFIF) → DQT → SOF0 → DHT → SOS → entropy → EOI pipeline with the
baseline sequential DCT Huffman encoder (P1) — libjpeg-turbo now decodes that to the source pixels
within the lossy tolerance (measured across the P3 battery: gray/4:4:4 within **11 codes** at
q ∈ {50,75,90}, **5** at q90; subsampled **> 30 dB** PSNR, **> 34 dB** at q90), and each later phase
adds a process (progressive) or a direction (decode) behind the same marker spine, entropy coder,
and table machinery.

**Oracle:** differential vs **libjpeg-turbo** (a vendored, dev-only static build of 3.2.0 in
`tooling/libjpeg-oracle`, landed in P3), cross-checked against the vendored **T.873 reference
software** (`references/jpeg`, ISO/IEC 10918-7) for spec-exact behaviour. The gate runs both
directions in `tests/oracle.rs`: **encode** (gamut encodes → libjpeg-turbo decodes → matches source
within tolerance) and **decode** (libjpeg-turbo encodes → gamut decodes → matches libjpeg-turbo's
own decode of the same stream, gray/4:4:4 **byte-identical** (asserted as exact equality since
issue #896: the decoder's IDCT is `gamut_dsp::jpeg::inverse_dct8x8_int`, libjpeg-turbo's accurate integer
IDCT bit for bit, where the `f64` reference kernel left up to 3 codes of rounding), and since issue #1016
4:2:2/4:2:0/4:4:0 **byte-identical** too: the default chroma upsampling is libjpeg-turbo's fancy
upsampling, ported exactly into `gamut_dsp::upsample::libjpeg`, and `ChromaUpsampling::Nearest` is held
byte-identical to libjpeg-turbo with fancy upsampling off). The decode gate runs the **sequential**
battery and, from P4, the **progressive** one (libjpeg-turbo's standard 10-scan `jpeg_simple_progression`
script across gray/colour × 4:4:4/4:2:2/4:2:0/4:4:0 × q{40,75,95} × restart{0,2} × optimize{off,on}); the
progressive parity numbers are **identical** to the sequential ones (max-diff **0** in every mode;
before #1016 subsampled modes measured 22.9 dB PSNR under replication), confirming the progressive
coefficients match exactly. From P5 the **encode** gate adds a **progressive
exactness** direction (`tests/oracle.rs`): gamut's SOF2 stream and its baseline stream of the same
image carry the same quantized coefficients, so libjpeg-turbo's decode of each must be **byte-for-byte
identical** — asserted as exact equality (not a tolerance) across the dims × mode × q{40,75,95} ×
restart{0,2} battery. gamut's **own** decoder is held to the same exact bar (`tests/progressive.rs`):
`decode(progressive) == decode(baseline)`. Before P2 the encoder was additionally pinned by byte-exact
micro-goldens hand-derived from T.81 Annex F/K and a structural stream walker; the progressive decoder
adds hand-built minimal streams (DC-then-AC, a successive-approximation pair, an EOBRUN-spanning case,
a DC refinement) checked against sequential twins, plus a scan-ordering validation corpus; the
progressive encoder adds direct §G.1.2 entropy-model unit tests (ZRL boundary, point transform, DC
refinement bit, AC-refinement sign/EOB fold), an exact Annex K.2 optimal-table golden (since #888
in `gamut-bitstream`, which owns the builder), and a
progressive-stream walker (scan script, per-scan DHTs, restart cadence, EOBn-run presence).

## Scope ledger

**In scope** (issue #28, across the phases below):

- Baseline sequential DCT, Huffman, 8-bit (SOF0) **encode**, and extended sequential (SOF1)
  whenever a caller table needs 16-bit entries — grayscale + YCbCr 4:4:4/4:2:2/4:2:0,
  JFIF interchange format (this phase); YCbCr 4:4:0 (luma `1×2`) added by #1014, held by the same
  oracle batteries plus two gates every colour mode shares: libjpeg-turbo's own header parser reads
  back the declared sampling factors, and libjpeg-turbo's decode of gamut's stream stays within
  2 dB PSNR of its decode of its own encode at equal quality (measured worst: 4:2:2 1.33 dB,
  4:4:0 0.41 dB).
- Sequential DCT, Huffman, 8-bit (SOF0 baseline / SOF1 extended) **decode**.
- Progressive DCT, Huffman (SOF2) **decode and encode** (spectral selection + successive
  approximation).
- Restart markers (DRI/RSTn).
- Colour-space handling: JFIF (APP0) and Adobe (APP14) transform flags; CMYK / YCCK **decode**.
- APP-segment metadata (P7): APP1 EXIF + XMP and multi-segment APP2 `ICC_PROFILE`, **read**
  (`JpegDecoder::metadata`, into the workspace's shared `gamut_core::RawMetadata`) and **write**
  (`with_exif`/`with_xmp`/`with_icc_profile`), raw-bytes payloads that feed `gamut-metadata`'s
  `MetadataBlock` directly (the default dependency edge stays jpeg ← core, color, dsp).
- Typed metadata (P14, issue #420) behind the opt-in **`metadata`** feature (a normal, optional
  dependency on `gamut-metadata`): the `RawMetadata` `JpegDecoder::metadata` returns is read
  through the facade's own `TypedMetadata` impl (EXIF = the TIFF stream, `Exif\0\0` stripped;
  XMP = the `xpacket`; ICC = the reassembled profile), and `JpegEncoder` is a `MetadataSink`
  (issue #1083) over its three raw setters, so `with_metadata(&Metadata)` (default
  `MetadataEmbedder`) and `with_encoded_metadata(&EncodedMetadata)` (caller-chosen policies) and
  their precedence are the facade's. IPTC-IIM and C2PA blocks are typed `Unsupported` on the
  encoder (no APP13 / APP11 carriage — both under *Deferred / out of scope* below), and a C2PA
  store is never copied forward (facade policy).
- Pluggable codestream backends (P8, issue #277; reshaped by issue #1083): the
  `JpegCodestreamDecoder` / `JpegCodestreamEncoder` traits, `JpegDecoder::with_backend` /
  `JpegEncoder::with_backend` (by value, `Send` bound at insertion) over `gamut-codec-abi`'s one
  `Registry`, and the `AbiJpegDecoder` / `AbiJpegEncoder` adapters (`get_ref` / `get_mut` /
  `into_inner`) in both directions. `supports() == false` is the only fall-through: a backend that
  accepts and then fails — a codec-abi backend's late `UNSUPPORTED` status included — returns its
  error unchanged.
- Decoder resource guards (P9, issue #306; default-on since issue #1024): `JpegDecoder::new()`
  caps each side at 32768 and the frame at 16384 × 16384 pixels with no byte budget (issue #1226;
  65535 × 65535 and a 64 MiB raster before it), and
  `JpegDecoder::with_limits(DecodeLimits)` overrides them (the workspace's shared limits type,
  issue #1083), enforced before built-in frame allocations and backend selection, while bounding
  sequential DNL-deferred sample-plane growth until the exact height arrives.
- Decoder scan bound (issue #1286): `DecodeLimits::max_scans` caps the scans one frame may carry
  at 500 by default (`DecodeLimits::DEFAULT_MAX_SCANS`, the scan limit libjpeg-turbo's fuzzers
  set through `TJPARAM_SCANLIMIT` / `djpeg -maxscans`). The built-in decoder counts scans as it
  reaches them and refuses the first past the bound as `Unsupported`, before decoding it. Every
  progressive scan walks the component's whole block grid whatever its entropy data holds, so
  without the cap a 9 KB stream of 896 empty scan headers (T.81 §G.1.1.1's per-component maximum)
  cost 896 full-grid passes. **What it stops accepting:** progressive JPEGs with more than 500
  scans, by default — T.81 sets no maximum. No known encoder emits that many (libjpeg's default
  script is about ten scans, jpegtran/mozjpeg scripts tens); `with_max_scans` raises it. A
  sequential frame codes each component once, so it never reaches the default. The cap bounds
  the scan count, not the work; the work bound below holds it to the input.
- Decoder work bound (issue #1322): the progressive decoder refuses, as `InvalidInput` and before
  walking it, a scan whose block walk (the component's block grid, or the interleaved MCU grid
  times `Σ Hi × Vi`) exceeds `8 · entropy bytes · 32 767 / 15` — about 17 476 blocks per byte of
  the scan's entropy-coded data, restart markers included. That is the format's own capacity:
  every DC block costs at least one bit, and an AC block at least one code bit unless an EOB run
  covers it, the cheapest being EOB14's 32 767 blocks for a 1-bit code plus 14 appended bits
  (T.81 §G.1.2.2, Table G.1); refinement scans only add correction bits. So no conformant scan is
  refused, and over a frame, whose scans' entropy data are disjoint, decode work is at most that
  many block visits per input byte. It is no `DecodeLimits` field: the ratio is the spec's, not a
  policy, and `max_scans` stays the count bound. **What it stops accepting:** a progressive scan
  whose entropy data ends at a marker so far short of its blocks that they could not all have been
  coded — a corrupt or spliced file, decoded until now from the `1`-padding the reader supplies
  past a marker. libjpeg-turbo decodes such a scan with its "premature end of data segment"
  warning (`JWRN_HIT_MARKER`) and leaves the remaining blocks as earlier scans left them. The ratio still lets a
  conformant scan of about 240 bytes cover a 16384² component, so callers decoding untrusted
  input still lower the pixel bound or `max_scans` to cap absolute time.
- XYB colour mode (P13, issue #334): `with_color_mode(JpegColorMode::Xyb)` — jpegli-style
  scaled-XYB samples (via `gamut_color::xyb`; stored channels X, Y, B−Y), a no-JFIF-APP0 / Adobe
  APP14 `transform = 0` prologue with component ids `R`,`G`,`B` (either signal alone keeps a
  decoder from applying a YCbCr inverse), and the static vendored `XYB_ICC_PROFILE` embedded so
  any ICC-aware consumer reproduces sRGB. The profile is regenerated and byte-pinned from
  `gamut-icc`+`gamut-color` by an umbrella-layer test (`crates/gamut/tests/xyb_icc.rs`) and
  validated end-to-end against the lcms2 oracle — so the encoder needs no ICC crate at run time.
  `ChromaSubsampling` (gamut-color's shared enum since issue #1083) subsamples B alone (issue #1015), defaulting to jpegli's X 2×2 / Y 2×2 /
  B 1×1, pinned against jpegli's own sampling by `tooling/jpegli-oracle`, whose decoder (plus
  lcms2) reproduces sRGB from gamut's XYB streams; grayscale and caller ICC profiles rejected;
  backends vetoed; progressive/restarts/optimized-tables/custom-tables/RD compose.
- Colour-managed sRGB decode (P17, issue #1015): the opt-in `cmm` feature's
  `JpegDecoder::decode_srgb` applies the embedded ICC profile through `gamut-cmm`'s
  `IccTransform::embedded_to_srgb` (media-relative colorimetric, no black-point compensation —
  that constructor carries the measurement behind the choice), run in place over the decoded
  raster by `transform_in_place` (#1042), so it reads gamut's and jpegli's XYB streams alike, cross-checked against the jpegli +
  lcms2 pipeline. It applies RGB-data profiles only: a GRAY profile on a grayscale stream and a
  CMYK one on a four-component stream are typed `Unsupported`, not yet wired.
- Opt-in mozjpeg progressive scan script (P15, issue #1021):
  `with_process(Process::Progressive(ProgressiveScript::Mozjpeg))` beside the frozen libjpeg
  default; see
  *Progressive scan script (mozjpeg, opt-in)* below.
- Rate–distortion optimized coefficient selection (P12, issue #333): `with_rd_optimization` —
  per-block AC trellis over the exact §F.1.2.2 run/size cost of the typical Annex K.5/K.6 tables
  (a documented rate-proxy free choice that keeps baseline and progressive coefficients
  identical), step-normalized distortion with a tuned dimensionless λ, and per-block adaptive λ
  modulation from block activity relative to the quantization resolution. DC keeps plain rounding
  (DC trellis deferred: a cross-block DP through the §F.1.2.1 predictor and restart resets —
  mozjpeg ships it separately too). Experiment #974 (`experiments/974/RESULTS.md`) measured a
  two-candidate Viterbi DC trellis on the AC trellis's cost model: it moves BD-rate by under 0.1%
  on average and at most 0.26% on any image, so the deferral stands. Experiment #30 measured
  jpegli's non-adaptive AC zero bias as a cheaper alternative. It saves 3–6% on the plain path but
  stays 0.8–1.8% behind this trellis on the same tables, so it is not offered. The same record
  measured libjpeg-turbo's input smoothing (costs rate on clean input) and its ordered
  downsampling bias (negligible): neither ships. Default off (byte-identical); backends vetoed.
- Caller-supplied quantization tables (P11, issue #332): the validated `QuantTables` pair
  (natural order, `u16` entries `1..=65535` by construction) used **verbatim** via
  `JpegEncoder::with_quant_tables`, bypassing — without changing — the frozen quality mapping;
  `QuantTables::annex_k()`/`scaled()` recover the frozen mapping over arbitrary base tables.
  16-bit tables (issue #1231): a table holding any entry above 255 is written with `Pq = 1` and
  makes a sequential frame **SOF1** (extended sequential); every table that fits eight bits stays
  `Pq = 0` under SOF0, and a progressive frame stays SOF2. `QuantTables::scaled_extended()` is
  `cjpeg`'s default (`force_baseline = FALSE`) mapping, which turns the Annex K luma table 16-bit
  from quality 23 down. T.81 §B.2.4.1 asks for `Pq = 0` at 8-bit precision; the libjpeg family
  writes and reads 16-bit tables there regardless, and the encoder follows it. Oracle:
  `scaled_extended(10)`'s DQT tables equal libjpeg-turbo's at quality 10 without `-baseline`
  byte-for-byte, and libjpeg-turbo decodes the stream exactly as gamut does (`tests/oracle.rs`).
  `QuantTables::with_xyb_x` (issue #973) adds an optional third table for the XYB colour mode's
  X channel, emitted at DQT destination `Tq = 2` so X can be quantized apart from Y; without it
  the XYB stream is unchanged (X and Y share destination 0), and other modes ignore it.
  Custom tables pin the encode to the built-in path (a `JpegEncodeRequest` cannot carry them, so
  backends are not consulted — the host-side-veto convention).
- Opt-in optimized baseline Huffman tables (P10, issue #331): `Process::Optimized`, the Annex K.2
  construction the progressive encoder already uses, reached from the sequential path. One
  `JpegEncoder::with_process(Process)` knob selects baseline, optimized baseline or progressive
  (with its scan script), replacing three bool-and-enum setters (issue #1083).
- Lossless process (P18, issue #1083): the `lossless` module, T.81 Annex H (SOF3), moved here from
  `gamut-dng`, whose `Compression = 7` it codes. Decode covers the full process-14 reader envelope
  (predictors 1–7, point transform, per-component tables, restarts) over 2- to 16-bit samples;
  encode is the `LosslessEncoder` builder (issue #1231, replacing the positional
  `lossless::encode`): any Table H.1 `Predictor`, the §A.4 point transform, and a restart
  interval that §H.1.1 requires to be whole lines, with one Annex K.2 table fitted per call; its
  default (predictor 1, no transform, no restarts) is the stream gamut-dng writes, byte-identical
  to the positional function's. Oracle: libjpeg-turbo's SOF3 decoder reads every predictor at
  `Pt = 0..=2`, with and without restarts, back to the (point-transformed) input
  (`tests/oracle.rs`). `LosslessEncoder::with_rgb` (issue #1531) labels three components RGB with
  an Adobe APP14 `transform = 0` and component ids `R`, `G`, `B`, and refuses any other component
  count; the default stays unlabelled. libjpeg-turbo and zune-jpeg read the labelled stream back to
  the exact input. The encoder shares the DCT
  path's magnitude category and additional bits, entropy-coded-segment writer, marker writers and
  DHT emission, and the decoder its `EXTEND`; the decoder keeps its own marker walk, bit reader
  and decode table, because the DCT decoder's reject an over-subscribed `BITS` list and stray
  bytes between segments that this reader accepts. The encoder's output was pinned byte-for-byte
  (length + digest over six shapes) before the move, and the Adobe DNG SDK differential suite came
  with it. It is not a `JpegDecoder` path: its samples are not the 8-bit pixels the DCT decoder
  presents.
- jpegli distance quality control (P19, issue #1243): the opt-in
  `JpegEncoder::with_jpegli(JpegliConfig)`, whose one mandatory value is the distance, swaps the frozen IJG quality mapping for jpegli's own tables (libjxl v0.11.2
  `lib/jpegli/quant.cc`, vendored and hashed in `references/jpegli/`), as `jpegli_set_distance(..,
  force_baseline = TRUE)` (what `cjpegli --distance` calls) builds them. YCbCr gets the
  `kBaseQuantMatrixYCbCr` Y, Cb and Cr tables at destinations 0, 1 and 2, with the 4:2:0
  rescale when Y is 2×2. XYB gets `kBaseQuantMatrixXYB`'s X, Y and B tables at destinations 0, 1
  and 2. Grayscale gets the Annex K luminance table scaled by `DistanceToLinearQuality`, jpegli's
  branch for frames that are neither. Every entry stays in `1..=255`, so a sequential frame stays
  SOF0. `jpegli_quality_to_distance` is jpegli's quality mapping bit for bit, for every `u8`. The
  frozen quality contract stays the default: `with_quality` set afterwards takes the control back,
  caller `QuantTables` override both, and backends are vetoed. `JpegliConfig::new`
  refuses a distance that is not finite and non-negative (`InvalidInput`), so no encode meets one. The tables are `f32` arithmetic over the
  platform's `powf`, as jpegli's are, so unlike the default path they are not promised
  byte-stable across platforms. Oracle (`tests/oracle_distance.rs`): the DQT tables equal those
  `jpegli_set_distance` stores (`tooling/jpegli-oracle`) for grayscale, YCbCr
  4:4:4/4:2:2/4:2:0/4:4:0 and XYB 4:2:0/4:4:4 across 32 distances that straddle every branch of
  jpegli's scaling, plus the distance of every `cjpegli -q` quality. The mapping matches
  `jpegli_quality_to_distance` bit for bit at every `u8`. libjpeg-turbo decodes every
  layout × distance × process to exactly the pixels gamut's own decoder produces. On its own the
  distance sets only the tables; jpegli's coefficients come with adaptive quantization (P21).
- jpegli standard-table mode and PQ/HLG scaling (P20, issue #1252): two `JpegliConfig`
  settings that refine the distance's YCbCr tables as jpegli does. `with_standard_tables(true)` is `jpegli_use_standard_quant_tables` (`cjpegli --std_quant`): YCbCr
  takes the Annex K luminance and chrominance tables scaled by `DistanceToLinearQuality`
  (grayscale's branch) at destinations 0 and 1, Cb and Cr sharing destination 1, with no 4:2:0
  rescale. `with_input_transfer(TransferCharacteristics)` is `jpegli_set_cicp_transfer_function`:
  PQ multiplies the YCbCr global scale by 0.4 and HLG by 0.5, before the 4:2:0 factor, as
  `SetQuantMatrices` orders them; every other code point leaves the tables alone. It only tunes
  the tables and writes nothing to the stream. Like jpegli, neither reaches grayscale or XYB, and
  the transfer does not reach the standard tables. `TransferCharacteristics` is re-exported.
  Oracle (`tests/oracle_distance.rs`): DQT equal to jpegli's (`TableOptions` on
  `tooling/jpegli-oracle`) for every layout × {own, standard} tables × {unspecified, sRGB, PQ,
  HLG} × 14 branch-straddling distances; libjpeg-turbo decodes the YCbCr layouts under each
  option and process exactly as gamut's decoder does.
- jpegli adaptive quantization (P21, issue #1307): the `JpegliConfig`
  setting `with_adaptive_quantization(true)` (`jpegli_enable_adaptive_quantization`, on in `cjpegli`)
  replaces the coefficient stage with jpegli's own: `float` RGB → YCbCr
  (`ExtRGBToYCbCr`), edge-replicating padding to whole iMCUs, `float` box downsampling, jpegli's
  `float` DCT, and quantization against `zero_bias_offset + aq · zero_bias_mul` per coefficient,
  where `aq` is the per-block field `ComputeAdaptiveQuantField` derives from the luma plane
  (pre-erosion, fuzzy erosion, mask/HF/gamma modulation) and the YCbCr zero-bias multipliers mix
  jpegli's LQ/HQ tables by the distance `QuantValsToDistance` infers from the written tables
  (grayscale: 0.5/0.5). Transcribed in `src/encoder/jpegli.rs` and `src/quant/jpegli/zero_bias.rs`
  from libjxl v0.11.2 `lib/jpegli` (`adaptive_quantization.cc`, `dct-inl.h`,
  `color_transform.cc`, `downsample.cc`, `encode_streaming.cc`, vendored and hashed in
  `references/jpegli/`), each Highway lane evaluated as scalar code with `MulAdd` fused and
  `SumOfLanes` in Highway's 256-bit order. Grayscale and YCbCr 4:4:4/4:2:2/4:2:0/4:4:0 under
  every process; the tables are unchanged, and it changes nothing under
  caller tables (pinned exact-byte). XYB is refused (`Unsupported`: jpegli's XYB path takes
  `float` input that gamut's 8-bit XYB planes do not reproduce) and so is a combination with
  `with_rd_optimization` (`InvalidInput`: both choose the coefficients). MCU-padding blocks the
  image does not cover are coded from the replicated edge at the nearest covered luma block's
  strength, where jpegli codes them as a repeat of the previous DC with no AC; both are invisible
  after decode.
  The `float` work makes the opt-in several times the integer path's cost, and its bytes are not
  promised stable across platforms (it relies on `f32::mul_add`, `powf` and IEEE `f32`). Oracle
  (`tests/oracle_distance.rs`): the quantized coefficients, read back with
  `jpegli_read_coefficients` (`tooling/jpegli-oracle`), **equal jpegli's** for grayscale and every
  YCbCr layout at 9 distances straddling the zero-bias mix (1 and 3) and the field's dampening,
  on a partial-MCU 37×29 and a whole 64×48 textured fixture, and under the standard tables and
  PQ/HLG scaling; libjpeg-turbo decodes every layout × process exactly as gamut's decoder does.
  Measured divergence on those fixtures: none, so no residual gap is recorded.

**Deferred / out of scope** (documented, with reasons):

- **A finer-grained (per-scan / entropy-segment) codestream seam.** JPEG-1's marker segments and
  entropy-coded data interleave in one stream (§B.1.1.5), and the Huffman/bit layer is intrinsic to
  the frame structure it codes, so there is no sub-stream boundary a real accelerator consumes:
  nvJPEG, V4L2 stateful/stateless JPEG, and libjpeg-turbo all take the **whole SOI..EOI interchange
  stream**, which is where the P8 seam is drawn. Exposing a per-scan entropy seam would publicize
  the crate's internal DCT-coefficient, quantizer, and Huffman state as public API for zero
  consumers. The accepted consequence is that "the crate owns the container" degenerates, for JPEG,
  to the crate owning **metadata and validation** — APPn EXIF/XMP/ICC stays crate-owned in both
  directions and is patched into backend-produced streams. Not planned.

- **12-bit precision (P=12).** Baseline is 8-bit only; 12-bit sample precision is an extended-DCT
  feature with little real-world corpus. The DCT kernel (`gamut-dsp`) already handles it, so this is
  additive later if demand appears.
- **Arithmetic coding (SOF9/SOF10, DAC).** Patent-era, near-absent in the wild; Huffman covers all
  practical JPEG-1. Not planned.
- **Lossless process (SOF3) through `JpegDecoder` / `JpegEncoder`.** The lossless coder ships as
  the separate `lossless` module (P18); `JpegInfo` / `JpegStreamInfo` still report an SOF3 frame
  as `Unsupported`, and no backend is offered one. Not planned.
- **Hierarchical mode (SOF5–7, DHP, EXP).** No real-world still-image corpus. Not planned.
- **SPIFF and other T.84 extensions; T.872 printing conventions.** Niche container/printing layers
  atop the codec, tracked in `references/jpeg` but not implemented.
- **ExtendedXMP (XMP Part 3 §1.1.3.1).** An XMP packet exceeding the single-APP1 StandardXMP cap
  (65502 bytes, spec-stated) is rejected at encode as `Unsupported`, and ExtendedXMP continuation
  segments (the `xmp/extension/` GUID scheme) are skipped on read. The GUID/MD5 chunking is a
  separate mini-protocol with near-zero write-side demand — real packets are ~2 KB (the spec's own
  observation); additive later if demand appears.
- **APP13 IPTC-IIM (Photoshop 3.0 PSIR).** The legacy IPTC carrier; modern IPTC rides inside XMP
  (which `gamut-metadata` models as the single home). The shared `RawMetadata` has no IPTC-IIM
  field; adding the carrier is an addition there.
- **APP11 C2PA manifest-store carriage (C2PA 2.4 §A.3.1; epic #239, decided in #441).** Deferred
  for want of a normative source, in both directions: the encoder rejects a C2PA block as
  `Unsupported`, and the reader does not locate APP11, so `JpegDecoder::metadata` never yields a
  `MetadataBlock::C2pa`. §A.3.1 places the store in APP11 marker segments "as defined in JPEG XT,
  ISO/IEC 18477-3" and has multiple segments "constructed as per the JPEG 1 standard and ISO
  19566-5:2023, D.2". The vendored C2PA text fixes the `FFEB` marker, the `Lp` length inside the
  exclusion range (§18.5.3) and sequential, contiguous segments — but not the field layout inside
  each segment (`CI` / `En` / `Z` / `LBox` / `TBox`), which lives only in ISO/IEC 19566-5 Annex
  D.2, a paywalled document not vendored under `references/` (see `references/c2pa/README.md`,
  *Not vendored — paywalled*). The `c2pa-rs` reference implementation is **not** a substitute: it
  writes the box instance number `En = 0x0211` with the comment "can be any unique ID", a private
  convention that appears nowhere in the C2PA text, and segmenting against it would bake that
  constant in as though it were spec, against the workspace's *specification as source of truth*
  rule. Un-descoping requires acquiring 19566-5 and transcribing D.2 into `references/c2pa/`; the
  segmentation, APP11 classification (non-C2PA APP11 such as JPEG 360 must stay untouched,
  §15.12.1.2) and exclusion-range scope are recorded in #441. The other carriages under #239 are
  unaffected: PNG, DNG/TIFF and RIFF/WebP need nothing from 19566-5.
- **XYB-tuned quantization tables on the quality path.** Under `with_quality` the XYB mode
  quantizes X/Y with Annex K.1 and the stored B−Y with K.2. That pairing is an honest placeholder,
  because those tables are YCbCr-tuned. jpegli's `kBaseQuantMatrixXYB` ships through
  `with_jpegli` (P19), not as the quality path's default, because the frozen quality contract
  binds the quality path's bytes. Experiment #29 (`experiments/29/RESULTS.md`) measured
  XYB-directed tables through that plumbing. Flat or CSF X/Y tables save 11–12% against this
  pairing at equal sRGB PSNR/SSIM, but no table tried brings XYB near YCbCr 4:2:0 on those
  metrics. The decision waits on a perceptual metric the workspace does not have. A separate,
  coarser X table is expressible through `QuantTables::with_xyb_x` (destination 2, issue #973)
  and is not yet measured by the #29 arm.
- **XYB-mode byte reproducibility.** The XYB sample path is `f64` colour math under gamut-color's
  Tier-1 determinism, so — unlike the frozen default path — XYB output bytes are not
  bit-reproducible across platforms; XYB tests are tolerance/structure based and the vendored ICC
  bytes are static. Not a contract change: the frozen quality/byte contracts bind the default
  path only.
- **jpegli's adaptive quantization in the XYB colour mode.** P21 reproduces it for grayscale and
  YCbCr. jpegli's XYB mode feeds it `float` scaled-XYB samples, while gamut's XYB path rounds them
  to 8-bit planes first, so the field and coefficients would not be jpegli's; the combination is
  refused (`Unsupported`) rather than approximated. Additive later by carrying the XYB planes as
  `float`. jpegli's non-adaptive zero bias (the `kZeroBiasOffsetYCbCrAC` threshold it applies to
  YCbCr with adaptive quantization off) is likewise not offered on its own.
- **Alternate built-in base tables beyond jpegli's (flat, mozjpeg psychovisual).** Every built-in
  constant table is a citation obligation under the `references/` policy. jpegli's are vendored
  and reachable through `with_jpegli` (P19), and no other table set has a vendored source here
  yet. `QuantTables`' inherent constructors are append-only, so other tuned built-ins are additive
  later. Until then callers supply their own bytes. Experiment #29
  (`experiments/29/RESULTS.md`) measured flat and contrast-sensitivity luma tables through
  `with_quant_tables`. They beat Annex K by 12–14% at equal PSNR/SSIM, and by about 20% combined
  with the trellis. Those metrics favour flat tables by construction, so this is not evidence for
  a built-in; that needs a perceptual metric. DC trellis and overshoot deringing need encoder
  internals, so experiment #974 (`experiments/974/RESULTS.md`) measured them as patches of the
  encoder: neither is shipped. The DC trellis is negligible (see the RD entry above). Deringing
  saves 12–16% at equal PSNR on black text on white and is otherwise small, with a 0.7–1.0%
  equal-SSIM loss on one photograph; shipping it would need perceptual-metric evidence and an
  integer formulation of mozjpeg's `f32` curve.
- **CLI metadata passthrough.** `gamut convert` now decodes JPEG input with `JpegDecoder` rather
  than the third-party `image` crate (issue #268), but still through the `DecodeImage` pixel path,
  which carries no APP segments; a passthrough needs the metadata-bearing decode entry point and
  belongs to a broader CLI metadata story, not issue #28.

**Decoder-specific notes:**

- **DNL (define number of lines, §B.2.5).** The **decoder** parses DNL and resolves a *sequential*
  frame with `Y = 0` by decoding MCU rows until the entropy data ends at a marker (the `Y = 0`
  frame's height then arrives in the following DNL). A DNL after a `Y ≠ 0` frame is advisory and
  ignored. The dimension, pixel-count and byte caps derive an MCU-row ceiling before this dynamic decode,
  then the exact resolved height is checked when DNL arrives. The encoder never emits `Y = 0` (it
  always knows its height and writes it in SOF0).
- **Resource-budget accounting.** `DecodeLimits::max_image_bytes` budgets the native 8-bit interleaved
  raster (`width × height × frame components`), independent of chroma subsampling or requested
  `Gray8`/`Rgb8`/`Cmyk8` presentation. It is opt-in: the default sets none (issue #1226; it was
  64 MiB from issue #1024, which refused an ordinary 6000 × 4000 RGB photograph), leaving the
  32768-per-side and 16384 × 16384-pixel caps as the default guard. A frame with a side over 32768
  — which T.81 Table B.2 permits up to 65535 — is refused by default and needs widened limits. SOF
  limits
  run before built-in frame-sized allocation or backend selection; accepted backend output is
  checked again, although the host cannot cap memory internal to an accepted foreign backend.
- **Progressive + `Y = 0` (deferred height) is rejected as `Unsupported`.** The progressive
  coefficient buffers are sized to each component's full block grid before the first scan, so a
  height deferred to a trailing DNL cannot be accommodated without a two-pass scan or dynamically
  growing every component's buffer across all scans — a disproportionate complication for a case the
  libjpeg-turbo oracle (and real-world encoders) never emit. A DNL inside a `Y ≠ 0` progressive
  frame is advisory and ignored, as for sequential.
- **Partial progressive streams render generously** (the libjpeg convention). A progressive frame
  that ends (EOI) before every band is complete is reconstructed from the coefficients delivered so
  far — missing AC bands stay zero, incomplete refinements stay at their coarser approximation —
  **provided every component received its DC first pass** (§G.1.1.1.1); otherwise the frame has no
  baseline and is rejected as `InvalidInput`. A stream truncated mid-scan (EOF with no terminating
  marker) is an `InvalidInput` error, never a panic.
- **Decode speed (issues #169 and #1553).** Median of 50 decodes to RGB in ms, 24 MP streams on one machine, so
  the ratios are the result. "Before" and "now" are either side of #1553, measured in one run:

  | stream | before | now | change | now / zune-jpeg |
  | --- | ---: | ---: | ---: | ---: |
  | `baseline-420` | 190.8 | **139.7** | −26.8% | 1.99 |
  | `baseline-422` | 224.5 | **184.2** | −17.9% | 2.43 |
  | `baseline-444` | 238.3 | **235.2** | −1.3% (too small to claim) | 2.57 |
  | `progressive-420` | 331.8 | **279.5** | −15.8% | 1.66 |

  #1553 vectorised the chroma upsampling (`gamut-dsp`) and the full-range conversion to RGB (`gamut-color`).
  Before it, #169 took 16.7–20.7% off the baseline streams and 10.6% off the progressive one: `gamut-dsp`'s
  integer inverse DCT does eight columns at a time, and the entropy decoder's common path is inlined. The output
  is identical throughout. [`experiments/1553/RESULTS.md`](../../experiments/1553/RESULTS.md) and
  [`experiments/169/RESULTS.md`](../../experiments/169/RESULTS.md) have the method and what did not help.
- **Progressive decode speed (issue #1396).** Progressive decoding is 10.9% faster than before the
  change, and baseline decoding 2.7–3.0% slower, with identical output (24 MP streams, one machine).
  With gamut alone in its process the figures are 11.4% faster and 1.8–2.5% slower. A per-block word
  marks the non-zero AC coefficients, so a refinement scan and the reconstruction skip what is empty,
  and DC coefficients have their own array. The change does not touch the baseline code; its slowdown
  is consistent and its cause is not established. `experiments/1396/RESULTS.md` has every run, the
  first of which missed the 5% bar.
- **Progressive quantization-table binding (§B.2.4.1).** Each component latches its dequantization
  table at its **first** scan; a later DQT redefinition of that destination does not retroactively
  change an already-latched component, matching the reference decoder.
- **Upsampling filter.** T.81 leaves the reconstruction filter open (§A.2 NOTE). The default,
  `ChromaUpsampling::Interpolated`, is what libjpeg-turbo's `djpeg` does by default (#1016): the
  `jdsample.c` triangle filter for components at half the horizontal (h2v1), vertical (h1v2) or both
  (h2v2) resolutions, with libjpeg-turbo's alternating rounding bias and its replication fallback for
  an h2v1/h2v2 component one or two samples wide; every other integer ratio is replicated, as
  libjpeg-turbo does. A non-integer ratio (e.g. 2 of 3, which §A.1.1 permits) is replicated too;
  libjpeg-turbo refuses it (`JERR_FRACT_SAMPLE_NOTIMPL`).
  `JpegDecoder::with_chroma_upsampling(ChromaUpsampling::Nearest)` replicates everything
  (`djpeg -nosmooth`). Both are oracle-gated byte for byte. libjpeg-turbo's DCT-domain scaling is not
  modelled: the decoder always outputs at full size.
- **Trailing bytes after EOI** are ignored (the libjpeg convention).
- **CMYK is presented verbatim** (no Adobe inversion); **YCCK** applies the inverse YCbCr transform to
  the first three channels with `K` passed through (Adobe TN #5116).
- **`JpegDecoder::metadata` stops at the first SOS** (or EOI). The APP1/APP2 metadata conventions place their
  segments before the scan data (XMP Part 3 §1.1.3 requires placement before the first SOF, with
  reader tolerance up to SOS), so no entropy decoding ever runs; segments after the scan are
  unreachable by design.
- **Duplicate EXIF/XMP APP1: first wins** (the libjpeg-family convention). ICC APP2 chunks are
  reassembled by their 1-based index regardless of segment order; an inconsistent chunk sequence
  (index/count out of range, duplicate, mismatched, or missing chunks) is `InvalidInput`.
- **`decode_image_into` reuses the destination.** When the decoded dimensions match the
  destination's, the presentation stage writes into its existing sample storage; otherwise the
  buffer is replaced. When the requested layout is the stream's native one (`Gray8` for one
  component, `Rgb8` for YCbCr/RGB, `Cmyk8` for CMYK/YCCK) the samples are written there directly,
  with no image-sized buffer in between (#905); any other layout is presented natively once and
  converted into the destination by `gamut_core::convert`. Error paths fire before any byte is
  written.

**Encoder-specific notes:**

- **Progressive scan script (frozen).** The progressive encoder (`Process::Progressive`)
  emits libjpeg's `jpeg_simple_progression` script verbatim (transcribed from libjpeg-turbo's
  `jcparam.c`), SemVer-frozen: **grayscale** is 6 scans — DC `Al=1`; luma AC `1–5` `Al=2`; luma AC
  `6–63` `Al=2`; AC refine `Ah=2 Al=1`; DC refine `Ah=1 Al=0`; AC refine `Ah=1 Al=0` — and **YCbCr**
  is the 10-scan colour variant: interleaved DC `Al=1`; Y AC `1–5` `Al=2`; Cr AC `1–63` `Al=1`;
  Cb AC `1–63` `Al=1`; Y AC `6–63` `Al=2`; Y AC refine `Ah=2 Al=1`; interleaved DC refine `Ah=1 Al=0`;
  Cr, Cb, then Y AC refine `Ah=1 Al=0` (Cr before Cb, exactly as libjpeg orders them).
  Experiment #30 (`experiments/30/RESULTS.md`) measured two alternative scripts on the same
  coefficients. mozjpeg's `JCP_MAX_COMPRESSION` script is smaller on average over the qualities
  for every image and configuration tried: by 0.66% (4:2:0), 1.51% (4:4:4) and 0.35% (grey), at
  identical decoded pixels. It is not smaller at every point: at 16 of 294 image x configuration x
  quality points, 15 of them at q70-95, it is equal or up to 0.52% larger. It ships as an
  **opt-in** beside this frozen script (P15 below), not a replacement. jpegli's default script
  loses on small colour images, because each of its 13–15 scans carries its own optimized table
  here.
- **Progressive scan script (mozjpeg, opt-in).** `Process::Progressive(ProgressiveScript::Mozjpeg)`
  emits mozjpeg 4.1.5's `jpeg_simple_progression` under `JCP_MAX_COMPRESSION` with
  `dc_scan_opt_mode = 0`, transcribed from its `jcparam.c` (cited, with its file hash, in
  `references/jpeg/README.md`). mozjpeg chooses between two scripts and so does gamut: **YCbCr**
  is the 9-scan jpgcrush `jpeg_scan_rgb.txt` — interleaved DC `Al=0`; Y AC `1–8` `Al=2`; Cb, Cr AC
  `1–8` `Al=0`; Y AC `9–63` `Al=2`; Y AC refine `Ah=2 Al=1`, `Ah=1 Al=0`; Cb, Cr AC `9–63` `Al=0` —
  and **every other frame** takes the all-purpose `jpeg_scan_bw.txt`: interleaved DC `Al=0`, then
  one scan per component for each of AC `1–8` `Al=2`, AC `9–63` `Al=2`, AC refine `Ah=2 Al=1` and
  AC refine `Ah=1 Al=0` (5 scans for grayscale, 13 for XYB, which is not YCbCr). The frozen libjpeg
  script, by contrast, keys on the component count alone and gives XYB its YCbCr layout; that is
  unchanged. Not shipped: mozjpeg's `optimize_scans` search, of which this fixed script is the
  starting point, and the other `dc_scan_opt_mode` values. While set, backends are vetoed: a
  `JpegEncodeRequest` offered to a backend only ever carries the frozen script.
- **Optimized per-scan Huffman tables (Annex K.2).** The standard Annex K AC tables cannot code a
  progressive AC scan (the `EOBn` run/size bytes are absent), so — like libjpeg, which forces
  `optimize_coding` for progressive — each scan builds its own table(s) from its symbol frequencies
  (a two-pass gather/emit design) via the §K.2 procedure (reserved all-ones pseudo-symbol; 16-bit
  length-limiting). Each scan uses one optimized table at destination 0 for its class (a documented
  free choice; a DC-refinement scan carries no table); this changes only compression density, never
  the decoded coefficients, which are identical to the baseline encoding of the same input.
  **Baseline** takes the same construction only when asked
  (`Process::Optimized`, P10) — its default output stays the Annex K.3–K.6 typical
  tables, byte-identical to before. Unlike progressive it keeps the two luma/chroma destinations the
  SOS already references, so up to four tables are built and emitted in the one DHT segment the
  fixed path writes; a destination the scan never used (chroma in a grayscale frame) is omitted
  rather than emitted empty. The two passes share `encode_scan`, so a counted symbol and an emitted
  symbol cannot diverge; the forward DCT therefore runs twice and no coefficient buffer is retained.
- **EOBRUN cap / correction-bit buffering.** The EOB-run accumulator is forced out at its 15-bit
  maximum (`0x7FFF`, §G.1.2.2); successive-approximation correction bits (§G.1.2.3) are buffered in a
  growable vector and emitted after the `EOBn`/run-size/ZRL symbol they attach to, so the reference's
  fixed-buffer overflow flush is unnecessary.
- **Metadata segment order: APP0, then EXIF APP1, XMP APP1, ICC APP2, before DQT/SOF.** JFIF
  mandates its APP0 first while Exif 3.0 §4.7.2.1 wants its APP1 immediately after SOI and neither
  spec references the other; APP0-then-APP1 is the libjpeg-family convention that XMP Part 3
  §1.1.3 records readers must accept. Sizes are validated before any bytes are written (EXIF
  ≤ 65527, XMP ≤ 65502, ICC ≤ 255 × 65519 with 1-based chunk indices; empty payloads rejected).
  The framing constants are pinned in `references/jpeg/README.md`.

## Phases

| Phase | Spec | Scope | Status |
| ----- | ---- | ----- | ------ |
| P1 | T.81 Annex A/B/C/F/K; T.871 | **Keystone:** scaffold + workspace wiring; marker/syntax layer; baseline SOF0 Huffman **encoder** (gray + YCbCr 4:4:4/4:2:2/4:2:0), Annex K tables, quality scaling, restart intervals, JFIF | ✅ done |
| P2 | T.81 Annex A/B/C/F; T.871; TN #5116 | Sequential SOF0/SOF1 8-bit Huffman **decoder**: full marker/table parsing (DQT 8/16-bit, DHT with Annex C validation, DRI, DNL, APP0/APP14), interleaved + non-interleaved multi-scan entropy decode (§F.2), restart processing, gray/YCbCr/RGB/CMYK/YCCK colour, sample-replication upsampling, `info()` | ✅ done |
| P3 | T.83 / oracle | libjpeg-turbo differential oracle (vendored, dev-only) + round-trip gate (`tests/oracle.rs`, both directions) | ✅ done |
| P4 | T.81 §G | Progressive SOF2 **decode**: spectral selection + successive approximation — per-component i32 coefficient accumulators filled across scans (interleaved DC + single-component AC), first-pass Huffman + EOBn runs (§G.1.2.2), DC/AC successive-approximation refinement (§G.1.2.3), point transform (§A.4), scan-band ordering validation (§G.1.1.1), restarts, dequant+IDCT once at EOI reusing the sequential reconstruction tail | ✅ done |
| P5 | T.81 §G, §K.2 | Progressive SOF2 **encode**: `JpegEncoder::with_progressive(bool)` — the frozen `jpeg_simple_progression` scan script (6-scan gray / 10-scan YCbCr), coefficients materialized once via the shared gather→FDCT→quantize path, two-pass optimized per-scan Huffman tables (Annex K.2, all-ones-reserved, 16-bit length-limited), DC/AC first-pass + successive-approximation refinement with EOBRUN accumulation and the §G.1.2.3 deferred correction-bit protocol, restarts | ✅ done |
| P6 | — | Hardening: CMYK/YCCK + Adobe APP14 (landed with P2), CLI `gamut convert → .jpg` (`--quality`/`--jpeg-subsampling`/`--jpeg-restart-interval`/`--jpeg-progressive`), umbrella `jpeg` feature audit, facade mutants scoping, full-workspace gate re-run | ✅ done |
| P7 | Exif 3.0 §4.7.2; XMP Part 3 §1.1.3; ICC.1:2001-04 Annex B.4 | APP-segment metadata (rawshift requirements, issue #28 follow-up): `metadata()` header-only read of APP1 EXIF/XMP and index-reassembled multi-segment APP2 ICC; `with_exif`/`with_xmp`/`with_icc_profile` encoder builders with pre-write size validation; bidirectional libjpeg-turbo interop (`jpeg_read_icc_profile`/`jpeg_write_icc_profile`/marker capture) and a dev-only `gamut-metadata` `MetadataBlock` round-trip; `decode_image_into` destination reuse | ✅ done |
| P8 | T.81 §B.1.1.5; issue #277 (seam #272) | **Pluggable codestream backends:** the `backend` module — `JpegStreamInfo`/`DecodedJpeg`/`RasterRef`/`JpegEncodeRequest`, the `JpegCodestreamDecoder`/`JpegCodestreamEncoder` traits over the **whole SOI..EOI interchange stream**, push-order backend registries, `JPEG_CODEC_ID`, and the `gamut-codec-abi` adapters both ways. *Superseded in part by P18:* the bespoke `push_backend` `Arc<Mutex<..>>` registries became `gamut-codec-abi`'s `Registry` behind `with_backend`, and the `backend_declined` late-decline sentinel was removed (`supports()` is the only fall-through). APPn metadata + stream validation stay crate-owned: the crate parses the marker layer before consulting a backend and patches its EXIF/XMP/ICC into whatever a backend produces | ✅ done |
| P9 | issue #306, #1024 | **Decoder resource limits:** dimension and native-raster byte builders over bounded defaults (32768 per side and 16384 × 16384 pixels with no byte budget since issue #1226; 65535 × 65535 and 64 MiB before it); checked before built-in frame allocation and backend selection, rechecked on accepted backend output, and converted into a safe sequential DNL MCU-row ceiling | ✅ done |
| P10 | T.81 §K.2; issue #331 | **Optimized baseline Huffman tables:** `JpegEncoder::with_optimized_tables(bool)` — the baseline scan is walked twice through one shared coder (`BaselineCoder::gather`/`::emit`), per-destination symbol histograms drive the §K.2 construction, and the resulting luma/chroma DC+AC tables replace the Annex K.3–K.6 typical ones in the same single DHT segment. Default off, so every previously-encodable configuration stays byte-identical | ✅ done |
| P11 | T.81 §A.3.4, §B.2.4.1; issue #332 | **Caller-supplied quantization tables:** the public `QuantTables` pair — natural order, every entry `1..=255` (`u16` `1..=65535` since issue #1231, a 16-bit table making the frame SOF1) **by construction** (`new` rejects zero, so the encoder never divides by zero and never emits a DQT its own decoder refuses) — used verbatim via `JpegEncoder::with_quant_tables`, with `annex_k()`/`scaled()` recovering the frozen IJG mapping over arbitrary bases. Quality becomes inert while set; the frozen quality contract still governs the default path; backends are vetoed (a `JpegEncodeRequest` cannot carry tables). Alternate built-in base tables deferred (citation obligation) | ✅ done |
| P12 | T.81 §F.1.2, Annex K.5/K.6; issue #333 | **RD-optimized coefficient selection:** the `rd` module's per-block AC trellis — dynamic program over (position, {v, v−1}) nodes with the exact run/size + ZRL + EOB bit cost of the typical AC tables as rate proxy, step-normalized distortion (the quantization table as the perceptual weighting), tuned dimensionless λ (pinned; measured 8.7% battery-wide saving at ≤ 0.35 dB) — plus `TrellisAdaptive` per-block λ modulation `√(energy/Σstep²)` clamped `[¼, 4]`. Opt-in `with_rd_optimization`; DC plain (deferred: cross-block DP through the DC predictor/restarts); default byte-identical; backends vetoed; progressive carries identical coefficients by the shared `quantize_block_rd` seam + configuration-only rate model | ✅ done |
| P13 | Adobe TN #5116; ISO/IEC 18181-1 (XYB, via the vendored CD + pinned libjxl 0.12.0 constants); issue #334 | **XYB colour mode:** `with_color_mode(JpegColorMode::Xyb)` — sRGB → linear (EOTF LUT) → opsin XYB → scaled-XYB u8 planes (X, Y, B−Y) coded 4:4:4 (B-only subsampling by default since issue #1015) under SOI → APP14 `transform=0` → EXIF/XMP → APP2 `XYB_ICC_PROFILE` → DQT, SOF ids `R`,`G`,`B`, X/Y on the luminance table and B−Y on the chrominance table (placeholder pairing, ledgered above). The 768-byte profile (input class, D50 XYZ PCS, `desc`/`cprt`/`wtpt`/`chad`/`A2B0` mAB with a 2×2×2 CLUT + cube-root parametric M curves + the frozen 0.5·XYZ(D50)·OpsinInverse matrix/`B2A0` no-op) is vendored static and umbrella-pinned; the decoder needs zero changes (RGB passthrough via APP14/ids). Differential: libjpeg-turbo decodes + test-side XYB inversion ≥ 40 dB on the battery; lcms2 reproduces sRGB from real samples (worst 25 codes at the documented near-black X amplification, mean 2.46) | ✅ done |
| P14 | issue #420; `gamut-metadata` | **Typed metadata wiring** behind the opt-in `metadata` feature: `JpegMetadata::blocks` / `metadata`, `JpegEncoder::with_metadata` / `with_encoded_metadata`; IPTC-IIM / C2PA typed `Unsupported`; pinned by the typed extract → embed → extract equality through the stream. **Oracle cell not covered:** `tooling/exiv2-oracle` is block-level and in-memory (no JPEG reader), so "exiv2 reads the embedded APP1/APP2 payloads out of the JPEG" is untested; the located bytes are pinned byte-exact against libjpeg-turbo (ICC, `tests/oracle.rs`) and the leaf crates pin the payloads against exiv2 (#510) | ✅ done |
| P15 | T.81 §G; mozjpeg 4.1.5 `jcparam.c`; issue #1021 | **Opt-in mozjpeg progressive scan script:** the fieldless `ProgressiveScript` selector (`Libjpeg = 0` frozen default, `Mozjpeg = 1`) via `JpegEncoder::with_progressive_script` — mozjpeg's `JCP_MAX_COMPRESSION` script with `dc_scan_opt_mode = 0`, its YCbCr/all-purpose choice transcribed (9-scan YCbCr, 5-scan grey, 13-scan XYB). Walker-pinned scan lists, gamut-decoder and libjpeg-turbo `decode(progressive) == decode(baseline)` exactness, backends vetoed; default byte-identical | ✅ done |
| P16 | T.81 §A.2 NOTE; libjpeg-turbo `jdsample.c`; issue #1016 | **Reference chroma upsampling:** the built-in decoder's default `ChromaUpsampling::Interpolated` is libjpeg-turbo's fancy upsampling (h2v1/h1v2/h2v2 triangle filters with the alternating rounding bias and the narrow-component replication fallback, from `gamut_dsp::upsample::libjpeg`); `with_chroma_upsampling(ChromaUpsampling::Nearest)` keeps replication. Oracle: byte-identical to libjpeg-turbo's default decode at 4:2:2/4:2:0/4:4:0 and to `djpeg -nosmooth` under `Nearest` (`tests/oracle.rs`) | ✅ done |
| P17 | libjxl v0.11.2 `lib/jpegli/encode.cc` (`jpegli_set_colorspace`), `lib/extras/enc/jpegli.cc`; issue #1015 | **XYB parity with jpegli:** `with_subsampling` in XYB mode subsamples the stored B−Y plane alone (X/Y carry the ratio as sampling factors, B stays 1×1), so the default 4:2:0 is jpegli's X 2×2 / Y 2×2 / B 1×1 (a released-behaviour change: XYB output was 4:4:4-only); `JpegDecoder::decode_srgb` behind the opt-in `cmm` feature (embedded RGB profile → gamut-icc's built-in sRGB through gamut-cmm, relative colorimetric, no BPC; profile-less streams pass through). Oracle: `tooling/jpegli-oracle` (jpegli from libjxl v0.11.2 via `jpegxl-src` 0.11.4 — 0.12 no longer carries jpegli — encoding the way `cjpegli --xyb` does, libjxl's own XYB profile included); gamut XYB → jpegli + lcms2 and → `decode_srgb` both reproduce the source and each other, and `decode_srgb` reads jpegli's XYB streams. Kodak SSIMULACRA2/size measurements recorded on the delivering pull request (linked from #1015) | ✅ done |
| P18 | T.81 Annex H; issue #1083 (pre-freeze, D11/D3/D7/D8/D10/D21) | **Workspace vocabulary and lossless JPEG:** `gamut_color::ChromaSubsampling` (`Cs440` included) replaces the crate's own enum, `with_process(Process)` replaces three setters, `with_limits(DecodeLimits)` the two limit setters, `JpegDecoder::info` / `metadata` (returning `RawMetadata`) the free functions and `JpegMetadata`, `with_convert_policy` / `with_backend` the bare and `&mut` setters; the backend seam runs on `gamut-codec-abi`'s `Registry` with `supports()` as the only fall-through (the late-decline sentinel is gone), behind `JpegCodestreamDecoder` / `JpegCodestreamEncoder` and the `AbiJpegDecoder` / `AbiJpegEncoder` adapters, all at the crate root; `JpegEncoder` is a `MetadataSink`; `JpegInfo::height` / `JpegStreamInfo::height` are `Option<u32>` (`None` = DNL-deferred). The `lossless` module (SOF3) moved in from `gamut-dng` on the shared entropy layer, output pinned byte-for-byte across the move and the Adobe DNG SDK differential suite with it | ✅ done |
| P19 | libjxl v0.11.2 `lib/jpegli/quant.cc`, `encode.cc` (`references/jpegli/`); issue #1243 | **jpegli distance quality control:** opt-in `JpegEncoder::with_jpegli(JpegliConfig)` writing the tables `jpegli_set_distance(.., TRUE)` builds (YCbCr Y/Cb/Cr at destinations 0/1/2 with the 4:2:0 rescale, XYB X/Y/B at 0/1/2, grayscale on the linearly scaled Annex K luminance table), plus `jpegli_quality_to_distance`; the encoder's per-frame table plan (`frame_quant`) replaces the luma/chroma chokepoints. Oracle: DQT equal to jpegli's across every layout and branch-straddling distance, the mapping bit-equal at every `u8`, libjpeg-turbo decoding every layout × distance × process as gamut does. Default path byte-identical; PQ/HLG scaling and YCbCr standard-table mode followed in P20 (#1252), adaptive quantization deferred (#1307) | ✅ done |
| P20 | libjxl v0.11.2 `lib/jpegli/quant.cc` (`SetQuantMatrices`), `encode.cc` (`jpegli_use_standard_quant_tables`, `jpegli_set_cicp_transfer_function`) (`references/jpegli/`); issue #1252 | **jpegli standard-table mode and PQ/HLG scaling:** opt-in `JpegliConfig::with_standard_tables(bool)` (YCbCr on the linearly scaled Annex K pair, Cb/Cr sharing destination 1) and `with_input_transfer(TransferCharacteristics)` (PQ ×0.4, HLG ×0.5 on the YCbCr global scale), both inert for grayscale/XYB. Oracle: DQT equal to jpegli's across every layout × option × branch-straddling distance; libjpeg-turbo decodes every YCbCr layout × option × process as gamut does. Adaptive quantization split to #1307 | ✅ done |
| P21 | libjxl v0.11.2 `lib/jpegli/adaptive_quantization.cc`, `dct-inl.h`, `color_transform.cc`, `downsample.cc`, `encode_streaming.cc`, `quant.cc` (`references/jpegli/`); issue #1307 | **jpegli adaptive quantization:** opt-in `JpegliConfig::with_adaptive_quantization(bool)` — jpegli's `float` colour conversion, iMCU padding, box downsampling and DCT, quantized against the zero-bias threshold raised per block by `ComputeAdaptiveQuantField`'s luma field, the multipliers mixed by `QuantValsToDistance`. Grayscale and every YCbCr layout and process; XYB refused (`Unsupported`), beside `with_rd_optimization` refused (`InvalidInput`). Oracle: quantized coefficients equal jpegli's (`jpegli_read_coefficients` via `tooling/jpegli-oracle`) across layouts × straddling distances × fixtures, standard tables and PQ/HLG; libjpeg-turbo decodes every layout × process as gamut does. Default path byte-identical | ✅ done |
| P22 | T.81 §B.4, §B.5; TIFF Technical Note 2; issue #1362 | **Abbreviated streams:** `JpegDecoder::with_tables` seeds a decode with a table-specification stream (a TIFF or DNG `JPEGTables` field), `with_color_interpretation(JpegColorInterpretation)` lets the container state the colour space the markers may not, and `decode_native` returns the stream's own component layout; `JpegEncoder::table_specification` and `encode_abbreviated` write the pair, for the baseline process and the YCbCr colour mode, whose tables do not depend on the image. Backends are bypassed while any of them is in force: the seam carries a whole interchange stream. Oracle: each segment in its own stream, the pair decoding exactly as the interchange stream, supersession by the stream's own tables; `gamut-tiff`'s libtiff oracle tests read and write such streams in both directions | ✅ done |

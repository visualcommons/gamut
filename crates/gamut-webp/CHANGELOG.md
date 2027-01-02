# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.0.0](https://github.com/visualcommons/gamut/compare/gamut-webp-v1.0.0...gamut-webp-v2.0.0) - 2027-01-02

### Added

- *(gamut-cli)* expose every gamut-webp encoder option in gamut convert and compare lossless size with cwebp

### Fixed

- [**breaking**] raise the crates that expose gamut-exif or gamut-jxl types ([#1552](https://github.com/visualcommons/gamut/pull/1552))
- *(gamut-webp)* keep an encode a backend cannot be told about built in ([#1513](https://github.com/visualcommons/gamut/pull/1513))
- *(gamut-webp)* encode lossy frames whose modes outgrow the control partition
- *(gamut-webp)* bound the VP8L LZ77 match distance to 2^20 - 120

### Other

- run the affected crates' tests on pull requests ([#1536](https://github.com/visualcommons/gamut/pull/1536))
- trim repeated encodes in the webp, png and avif slow suites ([#1528](https://github.com/visualcommons/gamut/pull/1528))
- cut every crate manifest's comments to one or two lines
- correct stale docs and comments, and remove small leftovers ([#1415](https://github.com/visualcommons/gamut/pull/1415))
- *(gamut-webp)* catch the control-partition fit's surviving mutants
- *(gamut-webp)* quantize the predictor residual for near-lossless
- *(gamut-webp)* shrink lossless screenshots with unpredicted plans and a cost-model parse
- *(gamut-webp)* cluster lossless block histograms by cost

## [1.0.0](https://github.com/visualcommons/gamut/compare/gamut-webp-v0.3.1...gamut-webp-v1.0.0) - 2026-12-25

### Added

- [**breaking**] finalize the codec public APIs and release six crates at 1.0.0
- *(gamut-webp)* add the libwebp lossy presets and a segment-count setting
- *(gamut-webp)* [**breaking**] decide VP8 modes by rate and distortion from effort 4
- *(gamut-webp)* [**breaking**] derive loop-filter levels from libwebp's SetupFilterStrength and add an opt-in autofilter search
- *(gamut-core)* add DecodeLimits::admits_bytes and migrate decoders' byte-budget checks onto it
- *(gamut-core/gamut-jpeg)* bound the scans a frame may carry and refuse progressive JPEGs past it
- *(gamut-webp)* add an opt-in scaled decode matching libwebp's use_scaling
- *(gamut-webp)* add encoder/decoder thread knobs, ALPH filter choice and premultiplied decode
- *(gamut-webp)* add lossy target size, target PSNR and a bounded pass count
- *(gamut-webp)* [**breaking**] segment lossy frames with libwebp's SNS analysis and add libwebp-exact sharp YUV
- *(gamut-webp)* drive the VP8L search with lossless quality and add -z presets
- *(gamut-webp)* [**breaking**] clean colour under transparent pixels like libwebp exact
- *(gamut-core)* [**breaking**] one DecodeLimits for every decoder, defaulting to libavif's dimension and pixel caps
- *(gamut-webp)* level-reduce lossy alpha below a configurable alpha quality
- *(gamut-webp)* [**breaking**] map lossy quality along libwebp's curve
- *(gamut-codec-abi)* [**breaking**] accept a struct_size prefix and carry CICP on ImageDesc
- *(gamut-color, gamut-jpeg, gamut-webp, gamut-avif)* [**breaking**] upsample chroma like each reference decoder by default ([#1044](https://github.com/visualcommons/gamut/pull/1044))
- *(webp)* [**breaking**] add caller-set decoder resource limits ([#1029](https://github.com/visualcommons/gamut/pull/1029))
- *(gamut-metadata)* [**breaking**] wire the facade into png, webp, avif and tiff ([#866](https://github.com/visualcommons/gamut/pull/866))
- *(cli)* [**breaking**] report the C2PA manifest store in gamut inspect for AVIF, WebP, TIFF and DNG ([#718](https://github.com/visualcommons/gamut/pull/718))
- *(webp)* carry the C2PA manifest store in the C2PA chunk
- *(cli)* add --webp-effort and --webp-near-lossless
- *(webp)* fill in the VP8 effort ladder
- *(webp)* add near-lossless preprocessing
- *(webp)* fill in the VP8L effort ladder
- *(webp)* [**breaking**] require an explicit policy for lossy presentation
- *(webp)* add the compression-effort knob
- *(riff)* [**breaking**] enforce reconstruction-chunk order and carry unknown chunks
- *(riff)* [**breaking**] validate the spec's size and canvas bounds
- *(core)* add structured error diagnostics

### Fixed

- *(gamut-webp)* refuse a truncated VP8 frame where libwebp does and record the decoder security audit
- *(gamut-webp)* code the lossy ALPH chunk at the configured effort
- iterate slices in needless_range_loop loops flagged by Clippy 1.100 ([#1170](https://github.com/visualcommons/gamut/pull/1170))
- *(webp)* [**breaking**] ask gamut-riff which chunks it writes rather than listing them
- *(webp)* [**breaking**] refuse a chunk that would displace one of the encoder's own
- *(webp)* guarantee the run-length loop advances
- *(webp)* discard a zero-length LZ77 match instead of looping on it
- *(webp)* [**breaking**] report an oversized VP8 control partition
- *(webp)* widen the probability-cost accumulator to u64
- *(webp)* quantize near-lossless uniformly and never inflate
- *(webp)* make VP8L entropy-group assignment deterministic

### Other

- correct and consolidate the root README and the png, avif, webp and deflate documents
- *(gamut-webp)* zero VP8L predictor residuals under alpha = 0 when cleaning
- *(gamut-webp)* defer animated-WebP decode indefinitely
- *(gamut-bitstream)* share an LSB-first reader with gamut-webp and read tiff LZW/CCITT through BitReader
- share a length-limited Huffman builder in gamut-bitstream and use it for VP8L
- *(gamut-webp)* [**breaking**] carry VP8 rasters as 4:2:0-by-construction Vp8Planes ([#1225](https://github.com/visualcommons/gamut/pull/1225))
- squash mutation survivors in the restructured codec crates ([#1197](https://github.com/visualcommons/gamut/pull/1197))
- *(gamut-webp)* move vp8 frame oracle and robustness tests into child files ([#1192](https://github.com/visualcommons/gamut/pull/1192))
- *(gamut-webp)* [**breaking**] make vp8 private, libwebp oracle in tooling/ ([#1188](https://github.com/visualcommons/gamut/pull/1188))
- *(gamut-webp)* split VP8 frame coder into encoder, decoder and reconstruct modules ([#1166](https://github.com/visualcommons/gamut/pull/1166))
- *(gamut-webp)* [**breaking**] private codec internals, shared limits, metadata and backend seam ([#1164](https://github.com/visualcommons/gamut/pull/1164))
- *(gamut-metadata)* [**breaking**] one MetadataSink for encoders, transparent errors, capability to the umbrella ([#1150](https://github.com/visualcommons/gamut/pull/1150))
- *(gamut-icc)* [**breaking**] named tag table, repr'd header enums, core Cicp/Error, split builtin ([#1146](https://github.com/visualcommons/gamut/pull/1146))
- *(gamut-color)* [**breaking**] one chroma/CICP vocabulary, kernels to gamut-dsp, Color spelling ([#1135](https://github.com/visualcommons/gamut/pull/1135))
- *(gamut-riff)* [**breaking**] split webp.rs by concern and adopt shared C2PA and chunk types ([#1136](https://github.com/visualcommons/gamut/pull/1136))
- correct per-crate prose that contradicts shipped code ([#1127](https://github.com/visualcommons/gamut/pull/1127))
- *(gamut-core)* [**breaking**] opaque Error, private Dimensions fields, shared vocabulary ([#1126](https://github.com/visualcommons/gamut/pull/1126))
- pin encoder metadata-carrier precedence in jpeg, webp, avif and jxl ([#1122](https://github.com/visualcommons/gamut/pull/1122))
- pin backend registry fall-through, clone and poison behaviour ([#1123](https://github.com/visualcommons/gamut/pull/1123))
- bring repository-wide docs in line with the shipped code ([#1114](https://github.com/visualcommons/gamut/pull/1114))
- *(gamut-webp)* mutation survey and its two equivalent sites ([#907](https://github.com/visualcommons/gamut/pull/907))
- release ([#412](https://github.com/visualcommons/gamut/pull/412))
- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))
- *(webp)* correct the C2PA exclusion-span rationale
- *(webp)* band the segmentation fixture across all four segments
- *(webp)* re-attach a #[test] and drop a one-element loop
- *(webp)* pin the entropy image's block-size field
- *(webp)* pin the degenerate histograms, and count used symbols with !=
- *(webp)* mask the LZ77 extra bits instead of subtracting an offset
- *(webp)* write the partition size as little-endian bytes
- *(webp)* reconstruct a macroblock that is both B_PRED and skipped
- *(webp)* write the bool decoder's range doubling as a multiply
- *(webp)* read the partition size as one integer, and pin its high byte
- *(webp)* drop a cache-bits guard the constructor already makes
- *(webp)* size the prefix-code descriptions, and name the trim's floor
- *(webp)* pin the segmented stream, which nothing else could see
- *(webp)* pin the canonical code assignment for a sparse alphabet
- *(webp)* separate the decode and encode poisoning paths
- *(webp)* use is_multiple_of in the break-even search
- *(webp)* pin the deferral's strictness and exclude the equivalent mutants
- *(webp)* pin the deferred parse's tokens, not just that it differs
- *(webp)* drive the lazy parse and cache deltas directly
- *(webp)* add the tiled fixture for the VP8L parse plans
- *(webp)* add the smooth high-quality fixture to the effort pins
- *(webp)* give the effort pins fixtures the decisions are visible in
- *(webp)* pin the effort ladder's output and its boundary decisions
- merge origin/master into feat/261-webp-encoder-knobs
- adopt as_chunks for constant-size slice chunking
- merge origin/master into feat/261-webp-encoder-knobs
- *(webp)* repair two comments the effort work left behind
- close the mutation-testing gaps in the conversion paths
- merge origin/master into feat/268-pixel-conversion
- *(webp)* resolve VP8L distance codes from a table
- *(webp)* route VP8L encoding through a candidate-plan harness
- *(webp)* emit the smallest VP8L prefix-code description
- *(webp)* [**breaking**] future-proof the v1 public API
- *(riff)* ledger the v1 surface and correct the RFC citations

### Added

- *(webp)* lossy presets: `LossyPreset` and `WebpConfig::with_lossy_preset` set the noise-shaping,
  loop-filter and segment knobs libwebp's `WebPConfigPreset` sets (cwebp's `-preset`, libvips'
  `preset`); set a knob afterwards to override it (issue #1208).
- *(webp)* scaled decode: `WebpDecoder::with_scaled_size(ScaledSize)` decodes straight to a scaled
  size (libwebp's `use_scaling`, libvips' `webpload` `scale`) through a port of libwebp's
  `WebPRescaler`, byte-identical to libwebp's scaled decode; the decode limits then bound the
  output size. Off by default (issue #1212).
- *(webp)* `WebpConfig::segments` / `WebpEncoder::with_segments`: the most segments a lossy frame
  is split into, `1..=4` (libwebp's `segments`). The default `4` leaves output unchanged (issue
  #1208).

### Changed

- *(webp)* [**breaking**] **output-changing for every lossy encode:** `WebpConfig::quality` now selects the VP8
  base quantizer along libwebp's `QualityToCompression` curve rather than the linear
  `(100 − quality)·127/100`, so the same `quality` lands on the same base quantizer as libwebp,
  cwebp's `-q` and libvips' `Q` (with SNS off). The two mappings differ across the whole range: at
  the default 75 the index moves from 31 to 26, at 60 from 50 to 33, and every `quality` strictly
  between 0 and 100 now codes at a finer quantizer than before, so a lossy file encoded at an
  unchanged `quality` comes out larger and closer to its source. Lossless encodes are unaffected. To keep the previous
  quantizer, choose the quality that reaches it on the new curve (issue #1204).

## [0.4.0](https://github.com/visualcommons/gamut/compare/gamut-webp-v0.3.1...gamut-webp-v0.4.0) - 2026-10-12

### Added

- *(cli)* [**breaking**] report the C2PA manifest store in gamut inspect for AVIF, WebP, TIFF and DNG ([#718](https://github.com/visualcommons/gamut/pull/718))
- *(webp)* carry the C2PA manifest store in the C2PA chunk
- *(cli)* add --webp-effort and --webp-near-lossless
- *(webp)* fill in the VP8 effort ladder
- *(webp)* add near-lossless preprocessing
- *(webp)* fill in the VP8L effort ladder
- *(webp)* [**breaking**] require an explicit policy for lossy presentation
- *(webp)* add the compression-effort knob
- *(riff)* [**breaking**] enforce reconstruction-chunk order and carry unknown chunks
- *(riff)* [**breaking**] validate the spec's size and canvas bounds
- *(core)* add structured error diagnostics

### Fixed

- *(webp)* [**breaking**] ask gamut-riff which chunks it writes rather than listing them
- *(webp)* [**breaking**] refuse a chunk that would displace one of the encoder's own
- *(webp)* guarantee the run-length loop advances
- *(webp)* discard a zero-length LZ77 match instead of looping on it
- *(webp)* [**breaking**] report an oversized VP8 control partition
- *(webp)* widen the probability-cost accumulator to u64
- *(webp)* quantize near-lossless uniformly and never inflate
- *(webp)* make VP8L entropy-group assignment deterministic

### Other

- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))
- *(webp)* correct the C2PA exclusion-span rationale
- *(webp)* band the segmentation fixture across all four segments
- *(webp)* re-attach a #[test] and drop a one-element loop
- *(webp)* pin the entropy image's block-size field
- *(webp)* pin the degenerate histograms, and count used symbols with !=
- *(webp)* mask the LZ77 extra bits instead of subtracting an offset
- *(webp)* write the partition size as little-endian bytes
- *(webp)* reconstruct a macroblock that is both B_PRED and skipped
- *(webp)* write the bool decoder's range doubling as a multiply
- *(webp)* read the partition size as one integer, and pin its high byte
- *(webp)* drop a cache-bits guard the constructor already makes
- *(webp)* size the prefix-code descriptions, and name the trim's floor
- *(webp)* pin the segmented stream, which nothing else could see
- *(webp)* pin the canonical code assignment for a sparse alphabet
- *(webp)* separate the decode and encode poisoning paths
- *(webp)* use is_multiple_of in the break-even search
- *(webp)* pin the deferral's strictness and exclude the equivalent mutants
- *(webp)* pin the deferred parse's tokens, not just that it differs
- *(webp)* drive the lazy parse and cache deltas directly
- *(webp)* add the tiled fixture for the VP8L parse plans
- *(webp)* add the smooth high-quality fixture to the effort pins
- *(webp)* give the effort pins fixtures the decisions are visible in
- *(webp)* pin the effort ladder's output and its boundary decisions
- merge origin/master into feat/261-webp-encoder-knobs
- adopt as_chunks for constant-size slice chunking
- merge origin/master into feat/261-webp-encoder-knobs
- *(webp)* repair two comments the effort work left behind
- close the mutation-testing gaps in the conversion paths
- merge origin/master into feat/268-pixel-conversion
- *(webp)* resolve VP8L distance codes from a table
- *(webp)* route VP8L encoding through a candidate-plan harness
- *(webp)* emit the smallest VP8L prefix-code description
- *(webp)* [**breaking**] future-proof the v1 public API
- *(riff)* ledger the v1 surface and correct the RFC citations

## [0.3.1](https://github.com/visualcommons/gamut/compare/gamut-webp-v0.3.0...gamut-webp-v0.3.1) - 2026-07-30

### Added

- *(gamut-webp)* read and write the EXIF, XMP, and ICCP metadata chunks

### Other

- record WebP metadata support in STATUS, READMEs, and AGENTS.md
- *(gamut-webp)* pin the metadata chunks against libwebp's muxer

## [0.3.0](https://github.com/justin13888/gamut/compare/gamut-webp-v0.2.0...gamut-webp-v0.3.0) - 2026-07-18

### Added

- *(webp)* decode VP8 mb_lf_adjustments and validate the bitstream version

### Other

- *(dsp)* [**breaking**] namespace the surface into av1, math, and mulaw spec-family modules
- *(tooling)* finish just/lefthook references left from the migration
- apply nightly rustfmt import grouping across the workspace
- *(webp)* retire the equivalent sharpness mutant via an explicit literal
- *(webp)* pin VP8L predictor/prefix correctness; justify remaining equivalents
- *(webp)* pin VP8L transforms and LZ77 codecs; justify encoder free choices
- *(webp)* pin VP8 quantization/header correctness; justify encoder free choices
- *(webp)* close the loop-filter and VP8L decoder mutation survivors
- *(webp)* [**breaking**] narrow the public API surface
- *(webp)* drop inert reserve hints in the ARGB converters
- *(webp)* close surviving mutants in the bool coder and loop filter
- *(webp)* pin B_PRED subblock prediction; drop its dead DC duplicate
- *(webp)* close surviving mutants in transforms, decoder, encoder, alpha
- *(webp)* consolidate redundant lossless oracle tests
- *(webp)* record mb_lf and version conformance in STATUS and README
- *(webp)* document deferred and unsupported features
- *(webp)* correct stale config and decoder documentation
- *(webp)* drop the unused gamut-bitstream dependency
- *(color)* [**breaking**] unify the YCbCr range selector on cicp::ColorRange
- add Divan benchmark harnesses for codec and primitive crates

## [0.2.0](https://github.com/justin13888/gamut/compare/gamut-webp-v0.1.0...gamut-webp-v0.2.0) - 2026-06-12

### Added

- [**breaking**] migrate AVIF and WebP to typed EncodeImage/DecodeImage, drop weakly-typed methods
- *(cli)* lossy + alpha WebP in `gamut convert`; finalize docs
- *(webp)* lossless-compressed alpha (ALPH C=1)
- *(webp)* lossy alpha — raw ALPH chunk, filters, RGBA API
- *(webp)* VP8X extended container header
- *(webp)* per-segment filter levels, libwebp interop, robustness corpus
- *(webp)* per-macroblock skip coding (mb_skip_coeff)
- *(webp)* 1/2/4/8 DCT token partitions
- *(webp)* quantizer segmentation
- *(webp)* normal in-loop deblocking filter
- *(webp)* simple in-loop deblocking filter
- *(webp)* B_PRED per-4x4 luma intra prediction
- *(webp)* whole-block V/H/TM intra prediction with mode selection
- *(webp)* minimal DC-only VP8 lossy pipeline, bit-exact vs libwebp
- *(webp)* implement VP8 key-frame header read/write
- *(webp)* implement VP8 coefficient token coding
- *(webp)* implement VP8 dequantization tables and factors
- *(webp)* implement VP8 4×4 DCT and WHT transforms
- *(webp)* implement VP8 boolean entropy coder and tree coding
- *(webp)* emit multi-group entropy image (meta prefix codes)
- *(webp)* emit LZ77 backward references and color cache
- *(webp)* emit color-indexing (palette) transform
- *(webp)* emit subtract-green, predictor, and color transforms
- *(webp)* implement VP8L encoder (literals + single prefix-code group)
- *(webp)* implement full VP8L lossless decoder
- *(webp)* implement VP8L LZ77 distance mapping and color cache
- *(webp)* implement VP8L inverse transforms (subtract-green, predictor, color, color-indexing)
- *(webp)* implement canonical prefix codes (decode + length-limited encode)
- *(webp)* implement VP8L header read/write
- *(webp)* implement LSB-first VP8L bit reader and writer
- *(webp)* scaffold codec module tree and wire encoder/decoder API

### Fixed

- *(color)* encode WebP lossy as limited-range BT.601 to match libwebp

### Other

- *(webp)* use shared dsp/color scalar primitives
- *(webp)* add VP8L lossless decoder robustness corpus
- *(webp)* pin VP8 decoder against libwebp's forced feature surface
- *(webp)* add realistic + large-image corpus for VP8 lossy oracle
- *(webp)* add realistic + large-image corpus for VP8L lossless oracle
- *(webp)* mark VP8L lossless (M0/M1) implemented across STATUS, docs, and READMEs
- *(webp)* expand libwebp oracle matrix and add decoder robustness corpus
- *(webp)* document scope decisions for non-core features
- *(webp)* add libwebp differential oracle harness
- *(webp)* add two-part implementation STATUS.md and refresh READMEs
- clarify image-first crate boundaries
- Merge pull request #20 from justin13888/docs/crate-readmes
- add structurally consistent README to every crate

# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.0.0](https://github.com/visualcommons/gamut/compare/gamut-jxl-v1.0.0...gamut-jxl-v2.0.0) - 2027-01-02

### Added

- *(gamut-bitstream)* write shorter JPEG XL context maps ([#1540](https://github.com/visualcommons/gamut/pull/1540))
- *(gamut-meridian)* fit all constants together, with tables, transforms and trees to match ([#1486](https://github.com/visualcommons/gamut/pull/1486))
- *(gamut-meridian)* search coefficients and transforms at the coder's prices by default
- *(gamut-jxl)* add the weighted predictor and more tree properties to Modular sub-streams
- *(gamut-jxl)* share the pure encoder's codestream parts
- *(gamut-jxl)* write the container around any encoder's codestream
- *(gamut-jxl)* tell backends the pixel format and size, and signal Display P3 and Adobe RGB
- *(gamut-jxl)* report custom colour, extra channels and gain maps in JxlInfo ([#1422](https://github.com/visualcommons/gamut/pull/1422))
- *(gamut-jxl)* add a pure-Rust lossless encoder behind encode-pure ([#1425](https://github.com/visualcommons/gamut/pull/1425))
- *(gamut-jxl)* report the signalled colour encoding from the header probe
- *(gamut-jxl)* read EXIF and XMP from Brotli-compressed boxes
- *(gamut-jxl)* expose the linked libjxl version as LIBJXL_VERSION
- *(jxl)* expose group order, resampling, modular tuning and coding-tool frame settings

### Fixed

- *(gamut-jxl)* [**breaking**] refuse to narrow a stream unless the policy allows it ([#1545](https://github.com/visualcommons/gamut/pull/1545))
- *(gamut-jxl)* honour the bit depth, alpha policy and ICC check in every combination ([#1515](https://github.com/visualcommons/gamut/pull/1515))
- *(gamut-jxl)* wrap the weighted predictor's errors at 32 bits, as decoders do
- *(gamut-jxl)* [**breaking**] let the image pick the framing, and refuse a bare codestream it cannot have
- *(gamut-jxl)* keep lossless alpha exact from colour distance 10
- *(gamut-jxl)* update libjxl to 0.13.0 and keep opaque alpha

### Other

- cut every crate manifest's comments to one or two lines
- *(gamut-meridian)* record what stage M3 gains
- *(tooling)* record that stage M3 beats libjxl effort 7 on the tuning photographs
- *(gamut-jxl)* check every predictor and tree property against a decoder
- bring the container writer under the first encoder stage
- *(gamut-jxl)* close the gaps a mutation survey found in the shared parts
- *(gamut-jxl)* pin the pure encoder's output by hash
- correct stale docs and comments, and remove small leftovers ([#1415](https://github.com/visualcommons/gamut/pull/1415))
- *(gamut-jxl)* decompress brob boxes in passes the limit bounds
- *(gamut-jxl)* describe how lossless alpha now avoids downsampling

## [1.0.0](https://github.com/visualcommons/gamut/compare/gamut-jxl-v0.5.0...gamut-jxl-v1.0.0) - 2026-12-25

### Added

- [**breaking**] finalize the codec public APIs and release six crates at 1.0.0
- *(gamut-core)* add DecodeLimits::admits_bytes and migrate decoders' byte-budget checks onto it
- *(gamut-jxl)* add alpha distance, quality-to-distance, keep_invisible, Brotli effort and photon noise
- *(gamut-core)* [**breaking**] one DecodeLimits for every decoder, defaulting to libavif's dimension and pixel caps
- *(gamut-codec-abi)* [**breaking**] accept a struct_size prefix and carry CICP on ImageDesc
- *(gamut-jxl)* expose progressive, responsive and decoding-speed frame settings ([#1037](https://github.com/visualcommons/gamut/pull/1037))
- *(gamut-jxl)* let callers cap decode dimensions and bytes ([#1031](https://github.com/visualcommons/gamut/pull/1031))

### Fixed

- *(gamut-jxl)* report a frame-size mismatch inside jxl-rs as invalid input
- *(gamut-jxl)* audit the decode wrapping against the #311 checklist and size the raster only after the frame header
- *(gamut-jxl)* check decode limits against the header before any backend runs
- *(gamut-jxl)* bump jxl to 0.8.0, which caps a TOC-declared section at the input

### Other

- correct AVIF Rgba8 depth, deflate and jxl STATUS, and ffi DESIGN claims
- *(gamut-jxl)* [**breaking**] workspace config enums, metadata setters, limits and backend registry ([#1160](https://github.com/visualcommons/gamut/pull/1160))
- *(gamut-metadata)* [**breaking**] one MetadataSink for encoders, transparent errors, capability to the umbrella ([#1150](https://github.com/visualcommons/gamut/pull/1150))
- *(gamut-icc)* [**breaking**] named tag table, repr'd header enums, core Cicp/Error, split builtin ([#1146](https://github.com/visualcommons/gamut/pull/1146))
- correct per-crate prose that contradicts shipped code ([#1127](https://github.com/visualcommons/gamut/pull/1127))
- *(gamut-core)* [**breaking**] opaque Error, private Dimensions fields, shared vocabulary ([#1126](https://github.com/visualcommons/gamut/pull/1126))
- *(gamut-codec-abi)* [**breaking**] own the backend registry, codec ids and pixel-format tags ([#1125](https://github.com/visualcommons/gamut/pull/1125))
- pin encoder metadata-carrier precedence in jpeg, webp, avif and jxl ([#1122](https://github.com/visualcommons/gamut/pull/1122))
- pin backend registry fall-through, clone and poison behaviour ([#1123](https://github.com/visualcommons/gamut/pull/1123))
- bring repository-wide docs in line with the shipped code ([#1114](https://github.com/visualcommons/gamut/pull/1114))

## [0.5.0](https://github.com/visualcommons/gamut/compare/gamut-jxl-v0.4.0...gamut-jxl-v0.5.0) - 2026-10-12

### Added

- *(jxl)* add a box-only JxlDecoder::metadata_boxes reader that survives a codestream fault ([#778](https://github.com/visualcommons/gamut/pull/778))
- *(gamut-cli)* keep alpha, depth, ICC and Exif when converting to AVIF ([#682](https://github.com/visualcommons/gamut/pull/682))
- *(jxl)* read metadata boxes back and wire the gamut-metadata facade
- *(jxl)* [**breaking**] require an explicit policy for lossy presentation
- *(jxl)* decode truncated codestreams best-effort behind DecodePartialImage
- *(jxl)* expose modular-mode control on the encoder
- *(core)* add structured error diagnostics

### Fixed

- *(jxl)* refuse a metadata ICC profile that conflicts with an explicit ColorSpec ([#751](https://github.com/visualcommons/gamut/pull/751))
- *(jxl)* restore the crate-wide deny(unsafe_code) and its safety section

### Other

- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))
- Merge remote-tracking branch 'origin/master' into feat/420-metadata-facade-wiring
- *(jxl)* drop the chunks_exact_to_as_chunks expectation clippy no longer needs
- *(jxl)* pin with_metadata's serialize-failure path
- *(jxl)* document that a model's ICC replaces the encoder's colour spec
- *(jxl)* pin that an empty container box is walked over, not rejected
- *(jxl)* bound the container box walk's step inside the walk
- *(jxl)* reformat the metadata wiring with the workspace rustfmt
- *(jxl)* separate registry sharing from equality semantics
- adopt as_chunks for constant-size slice chunking
- merge origin/master into feat/268-pixel-conversion
- *(jxl)* pin that colour-as-grayscale is refused before the decode
- close the mutation-testing gaps in the conversion paths
- merge origin/master into feat/268-pixel-conversion
- *(jxl)* record partial decode and answer the encoder-knob question
- *(jxl)* sweep 16-bit-plus-alpha across the encoder-configuration grid
- *(jxl)* sweep truncated streams through the partial decode path
- *(jxl)* fold the raw-frame to ImageBuf tail into one helper
- *(jxl)* rejoin the orphaned decode-side clause in the README
- *(jxl)* record modular-mode control in STATUS and README

## [0.4.0](https://github.com/justin13888/gamut/compare/gamut-jxl-v0.3.0...gamut-jxl-v0.4.0) - 2026-07-20

### Added

- *(jxl)* [**breaking**] make libjxl/jxl-rs pushable backend tails behind push_backend

### Other

- *(jxl)* pin the no-backend refusal messages on every build
- *(jxl)* restate encode/decode feature semantics + record deferred container ownership

## [0.3.0](https://github.com/justin13888/gamut/compare/gamut-jxl-v0.2.0...gamut-jxl-v0.3.0) - 2026-07-18

### Added

- *(jxl)* coded-bit-depth decode and encode, and a header info peek
- *(jxl)* enable the encoder on wasm32-unknown-emscripten
- *(jxl)* Exif and XMP container boxes
- *(jxl)* encoder orientation signalling
- *(jxl)* surface the embedded ICC profile from the decoder
- *(jxl)* [**breaking**] typed color encoding (ICC, linear sRGB, PQ, HLG)
- *(jxl)* implement JPEG bitstream recompression (jbrd)
- *(jxl)* pure-Rust decoder wrapping jxl-rs with DecodeImage impls
- *(jxl)* libjxl-backed encoder with typed lossless/lossy, effort, and container options

### Other

- *(jxl)* retire the timeout-caught mutants
- *(jxl)* move shipped features off the deferred ledger; state the wasm boundary
- *(jxl)* rewrite README for the wrap architecture; add STATUS.md ledger and oracle pin
- *(jxl)* decoder robustness corpus and feature-grid differential matrix

## [0.2.0](https://github.com/justin13888/gamut/compare/gamut-jxl-v0.1.0...gamut-jxl-v0.2.0) - 2026-06-12

### Other

- *(core)* [**breaking**] remove the legacy Encoder/Decoder traits
- Merge pull request #20 from justin13888/docs/crate-readmes
- add structurally consistent README to every crate

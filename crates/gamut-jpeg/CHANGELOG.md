# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.0.0](https://github.com/visualcommons/gamut/compare/gamut-jpeg-v1.0.0...gamut-jpeg-v2.0.0) - 2027-01-02

### Added

- *(gamut-jpeg)* let the lossless encoder label its samples RGB ([#1550](https://github.com/visualcommons/gamut/pull/1550))
- *(tiff,dng)* add JPEG-in-TIFF, separate planes, Group 3 2-D, 4-bit grey and DNG lossy JPEG

### Fixed

- [**breaking**] raise the crates that expose gamut-exif or gamut-jxl types ([#1552](https://github.com/visualcommons/gamut/pull/1552))
- *(gamut-jpeg)* keep the density and refuse what the codec ABI cannot say ([#1514](https://github.com/visualcommons/gamut/pull/1514))

### Other

- *(gamut-dsp,gamut-color)* vectorise JPEG chroma upsampling and colour conversion ([#1555](https://github.com/visualcommons/gamut/pull/1555))
- *(gamut-jpeg)* vectorise the inverse DCT and inline the entropy decoder's common path ([#1554](https://github.com/visualcommons/gamut/pull/1554))
- cut every crate manifest's comments to one or two lines
- correct stale docs and comments, and remove small leftovers ([#1415](https://github.com/visualcommons/gamut/pull/1415))
- *(gamut-jpeg)* decode progressive streams 11% faster

## [1.0.0](https://github.com/visualcommons/gamut/compare/gamut-jpeg-v0.1.0...gamut-jpeg-v1.0.0) - 2026-12-25

### Added

- [**breaking**] finalize the codec public APIs and release six crates at 1.0.0
- *(gamut-core)* add DecodeLimits::admits_bytes and migrate decoders' byte-budget checks onto it
- *(gamut-jpeg)* add jpegli adaptive quantization behind with_adaptive_quantization
- *(gamut-core/gamut-jpeg)* bound the scans a frame may carry and refuse progressive JPEGs past it
- *(gamut-jpeg)* jpegli standard-table mode and PQ/HLG scaling under with_distance
- *(gamut-core)* [**breaking**] one DecodeLimits for every decoder, defaulting to libavif's dimension and pixel caps
- *(gamut-codec-abi)* [**breaking**] accept a struct_size prefix and carry CICP on ImageDesc
- *(gamut-jpeg)* jpegli distance quality control with its quantization tables
- *(gamut-jpeg)* [**breaking**] 16-bit quantization tables and a LosslessEncoder builder
- *(gamut-jpeg)* [**breaking**] XYB parity with jpegli — B-only subsampling and an sRGB decode through gamut-cmm ([#1043](https://github.com/visualcommons/gamut/pull/1043))
- *(gamut-jpeg)* encode 4:4:0 chroma subsampling ([#1028](https://github.com/visualcommons/gamut/pull/1028))
- *(gamut-color, gamut-jpeg, gamut-webp, gamut-avif)* [**breaking**] upsample chroma like each reference decoder by default ([#1044](https://github.com/visualcommons/gamut/pull/1044))
- *(gamut-jpeg)* offer mozjpeg's progressive scan script as an opt-in ([#1030](https://github.com/visualcommons/gamut/pull/1030))
- *(gamut-jpeg)* allow a separate X quantization table in XYB mode ([#998](https://github.com/visualcommons/gamut/pull/998))
- *(gamut-metadata)* [**breaking**] one TypedMetadata trait for the format crates' typed accessors ([#828](https://github.com/visualcommons/gamut/pull/828))
- *(jpeg)* wire the gamut-metadata facade behind a `metadata` feature
- *(jpeg)* add the XYB colour encode path
- *(jpeg)* rate-distortion optimized coefficient selection
- *(jpeg)* route typed presentation through gamut-core convert
- *(jpeg)* accept caller-supplied quantization tables
- *(jpeg)* emit optimized baseline Huffman tables
- *(core)* add structured error diagnostics
- *(gamut-jpeg)* add decoder resource limits

### Fixed

- *(gamut-jpeg)* audit the JPEG decoder against the #311 checklist
- *(gamut-jpeg)* refuse a progressive scan past its entropy data's capacity
- iterate slices in needless_range_loop loops flagged by Clippy 1.100 ([#1170](https://github.com/visualcommons/gamut/pull/1170))
- *(gamut-jpeg)* [**breaking**] bound JpegDecoder::new() by a 64 MiB default raster budget ([#1035](https://github.com/visualcommons/gamut/pull/1035))

### Other

- *(rd-harness)* add the shared rate-distortion toolkit and measure preset_rd and experiment_29 through it
- *(gamut-jpeg)* split decoder, encoder and scan modules by stage ([#1161](https://github.com/visualcommons/gamut/pull/1161))
- *(gamut-jpeg)* [**breaking**] shared chroma, metadata, limits and backend seam; own lossless JPEG ([#1158](https://github.com/visualcommons/gamut/pull/1158))
- *(gamut-cmm)* [**breaking**] growable options, image-typed buffers, no name collisions ([#1153](https://github.com/visualcommons/gamut/pull/1153))
- *(gamut-metadata)* [**breaking**] one MetadataSink for encoders, transparent errors, capability to the umbrella ([#1150](https://github.com/visualcommons/gamut/pull/1150))
- *(gamut-icc)* [**breaking**] named tag table, repr'd header enums, core Cicp/Error, split builtin ([#1146](https://github.com/visualcommons/gamut/pull/1146))
- *(gamut-bitstream)* [**breaking**] mirrored reader/writer verbs and named Huffman types ([#1141](https://github.com/visualcommons/gamut/pull/1141))
- *(gamut-color)* [**breaking**] one chroma/CICP vocabulary, kernels to gamut-dsp, Color spelling ([#1135](https://github.com/visualcommons/gamut/pull/1135))
- correct per-crate prose that contradicts shipped code ([#1127](https://github.com/visualcommons/gamut/pull/1127))
- *(gamut-core)* [**breaking**] opaque Error, private Dimensions fields, shared vocabulary ([#1126](https://github.com/visualcommons/gamut/pull/1126))
- *(gamut-codec-abi)* [**breaking**] own the backend registry, codec ids and pixel-format tags ([#1125](https://github.com/visualcommons/gamut/pull/1125))
- *(dsp)* [**breaking**] name the jpeg DCT kernels like the av1 ones ([#1124](https://github.com/visualcommons/gamut/pull/1124))
- pin encoder metadata-carrier precedence in jpeg, webp, avif and jxl ([#1122](https://github.com/visualcommons/gamut/pull/1122))
- pin backend registry fall-through, clone and poison behaviour ([#1123](https://github.com/visualcommons/gamut/pull/1123))
- bring repository-wide docs in line with the shipped code ([#1114](https://github.com/visualcommons/gamut/pull/1114))
- *(gamut-jpeg)* score experiment #29 with a SSIMULACRA 2 perceptual oracle ([#1038](https://github.com/visualcommons/gamut/pull/1038))
- *(gamut-jpeg)* survey jpegli, libjpeg-turbo and mozjpeg encoder techniques ([#1019](https://github.com/visualcommons/gamut/pull/1019))
- *(gamut-jpeg)* measure DC trellis and overshoot deringing as patch variants ([#999](https://github.com/visualcommons/gamut/pull/999))
- *(gamut-jpeg)* measure alternate and XYB quantization tables ([#975](https://github.com/visualcommons/gamut/pull/975))
- *(gamut-jpeg)* whole-crate mutation survey, and its drifted exclusions' survivors and TIMEOUTs ([#934](https://github.com/visualcommons/gamut/pull/934))
- *(gamut-jpeg)* present the native layout in place and vectorise upsample and YCbCr to RGB ([#906](https://github.com/visualcommons/gamut/pull/906))
- *(gamut-jpeg)* fused Huffman probe and four-byte refill, re-measured against zune-jpeg ([#904](https://github.com/visualcommons/gamut/pull/904))
- *(gamut-dsp)* fixed-point integer IDCT for the JPEG decoder ([#898](https://github.com/visualcommons/gamut/pull/898))
- *(gamut-bitstream)* own the T.81 Annex K.2 Huffman table builder shared with gamut-jpeg ([#899](https://github.com/visualcommons/gamut/pull/899))
- *(gamut-jpeg)* table-driven Huffman decode and row-wise presentation, measured against zune-jpeg ([#895](https://github.com/visualcommons/gamut/pull/895))
- *(gamut-jpeg)* record APP11 C2PA carriage as deferred for want of ISO/IEC 19566-5 ([#821](https://github.com/visualcommons/gamut/pull/821))
- release ([#412](https://github.com/visualcommons/gamut/pull/412))
- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))
- *(jpeg)* reformat the metadata wiring with the workspace rustfmt
- deny unsafe in the hot-path crates instead of forbidding it
- *(jpeg)* name the prefix-free check for the one claim it makes
- adopt as_chunks for constant-size slice chunking
- merge origin/master into feat/268-pixel-conversion
- *(jpeg)* pin the XYB byte count to the appended output
- merge feat/333-jpeg-trellis-adaptive-quant into feat/334-jpeg-xyb-color
- *(jpeg)* kill the RD trellis mutation survivors
- close the mutation-testing gaps in the conversion paths
- merge origin/master into feat/268-pixel-conversion
- *(jpeg)* ledger the RD-optimized coefficient selection
- *(jpeg)* ledger the caller-supplied quantization tables
- *(jpeg)* record the optimized baseline table surface

## [0.1.1](https://github.com/visualcommons/gamut/compare/gamut-jpeg-v0.1.0...gamut-jpeg-v0.1.1) - 2026-10-12

### Added

- *(jpeg)* wire the gamut-metadata facade behind a `metadata` feature
- *(jpeg)* add the XYB colour encode path
- *(jpeg)* rate-distortion optimized coefficient selection
- *(jpeg)* route typed presentation through gamut-core convert
- *(jpeg)* accept caller-supplied quantization tables
- *(jpeg)* emit optimized baseline Huffman tables
- *(core)* add structured error diagnostics
- *(gamut-jpeg)* add decoder resource limits

### Other

- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))
- *(jpeg)* reformat the metadata wiring with the workspace rustfmt
- deny unsafe in the hot-path crates instead of forbidding it
- *(jpeg)* name the prefix-free check for the one claim it makes
- adopt as_chunks for constant-size slice chunking
- merge origin/master into feat/268-pixel-conversion
- *(jpeg)* pin the XYB byte count to the appended output
- merge feat/333-jpeg-trellis-adaptive-quant into feat/334-jpeg-xyb-color
- *(jpeg)* kill the RD trellis mutation survivors
- close the mutation-testing gaps in the conversion paths
- merge origin/master into feat/268-pixel-conversion
- *(jpeg)* ledger the RD-optimized coefficient selection
- *(jpeg)* ledger the caller-supplied quantization tables
- *(jpeg)* record the optimized baseline table surface

## [0.1.0](https://github.com/justin13888/gamut/releases/tag/gamut-jpeg-v0.1.0) - 2026-07-18

### Added

- *(jpeg)* reuse the destination buffer in decode_image_into
- *(jpeg)* embed EXIF/XMP/ICC metadata via encoder builder methods
- *(jpeg)* read APP1/APP2 metadata (EXIF, XMP, multi-segment ICC) via metadata()
- *(jpeg)* close out issue #28 hardening (P6)
- *(jpeg)* add progressive DCT encoding (SOF2)
- *(jpeg)* add progressive DCT decoding (SOF2)
- *(jpeg)* add sequential DCT Huffman decoder (SOF0/SOF1)
- *(jpeg)* add gamut-jpeg with baseline sequential DCT encoder

### Other

- *(jpeg)* kill the surviving P7 metadata boundary mutants
- *(jpeg)* record the APPn metadata phase (P7) in STATUS.md and README
- *(jpeg)* prove APP1/APP2 metadata interop against libjpeg-turbo and the facade
- *(jpeg)* add libjpeg-turbo differential oracle gate

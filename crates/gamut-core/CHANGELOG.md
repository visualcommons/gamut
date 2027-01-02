# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [4.0.1](https://github.com/visualcommons/gamut/compare/gamut-core-v4.0.0...gamut-core-v4.0.1) - 2027-01-02

### Other

- cut every crate manifest's comments to one or two lines
- stop calling the mutation gate blocking in source comments ([#1482](https://github.com/visualcommons/gamut/pull/1482))
- *(gamut-tiff)* decode strips straight into the page and widen samples cheaply

## [4.0.0](https://github.com/visualcommons/gamut/compare/gamut-core-v3.0.0...gamut-core-v4.0.0) - 2026-12-25

### Added

- *(gamut-core)* add DecodeLimits::admits_bytes and migrate decoders' byte-budget checks onto it
- *(gamut-core/gamut-jpeg)* bound the scans a frame may carry and refuse progressive JPEGs past it
- *(gamut-core)* [**breaking**] one DecodeLimits for every decoder, defaulting to libavif's dimension and pixel caps
- *(gamut-tiff)* decode Bilevel and Indexed8 pages natively
- *(gamut-png)* read and write the mDCV and cLLI HDR chunks
- *(gamut-core)* derive serde on every plain-data type

### Fixed

- *(gamut-jpeg)* refuse a progressive scan past its entropy data's capacity
- *(gamut-core)* return an error from ImageBuf::zeroed past isize::MAX bytes
- *(gamut-core)* use color_primaries in the Cicp serde test

### Other

- [**breaking**] unify color spelling, with_* setters and explicit enum repr
- *(gamut-tiff)* [**breaking**] shared IFD layer, configurable limits and the workspace metadata shape ([#1168](https://github.com/visualcommons/gamut/pull/1168))
- *(gamut-png)* [**breaking**] workspace knobs, typed ancillary setters, shared registry and metadata sink ([#1155](https://github.com/visualcommons/gamut/pull/1155))
- *(gamut-color)* [**breaking**] type ChromaSubsampling::factors as Dimensions ([#1145](https://github.com/visualcommons/gamut/pull/1145))
- *(gamut-ifd)* [**breaking**] named-struct returns, one audited reader, core Segment, flat C2PA exports ([#1140](https://github.com/visualcommons/gamut/pull/1140))
- *(gamut-color)* [**breaking**] one chroma/CICP vocabulary, kernels to gamut-dsp, Color spelling ([#1135](https://github.com/visualcommons/gamut/pull/1135))
- correct per-crate prose that contradicts shipped code ([#1127](https://github.com/visualcommons/gamut/pull/1127))
- *(gamut-core)* [**breaking**] opaque Error, private Dimensions fields, shared vocabulary ([#1126](https://github.com/visualcommons/gamut/pull/1126))
- bring repository-wide docs in line with the shipped code ([#1114](https://github.com/visualcommons/gamut/pull/1114))

### Added

- *(gamut-core)* `ContentLightLevel` and `MasteringDisplay`, the HDR static-metadata types, lifted
  from `gamut-isobmff` so every carrier shares one copy
  ([#1244](https://github.com/visualcommons/gamut/issues/1244)). They now also derive `Hash`, and
  `Serialize`/`Deserialize` under the `serde` feature, by field name.

- *(gamut-core)* the `serde` feature now derives `Serialize`/`Deserialize` on every plain-data type,
  not only `ColorModel`: `PixelFormat`, `ErrorKind`, `Orientation`, `Cicp`, `DecodeLimits`,
  `Palette`, `RawMetadata`, `segment::Segment`, and `convert`'s `ConvertPolicy`, `AlphaPolicy`,
  `DepthPolicy` and `LumaPolicy`. Enums go by variant name, structs by field name. `Dimensions`
  serializes as `{"width", "height"}` and deserializes through `Dimensions::new`, so a zero side is
  rejected; `Palette` serializes as `{"rgb", "alpha"}` and deserializes through
  `Palette::with_alpha`, so its entry-count and alpha-length checks hold too. `Error` stays unserializable: it is an
  opaque boxed value with a `source` chain, not plain data.

## [3.0.0](https://github.com/visualcommons/gamut/compare/gamut-core-v2.0.1...gamut-core-v3.0.0) - 2026-10-12

### Added

- *(core)* shared Segment<K> and covers byte-tiling primitive ([#691](https://github.com/visualcommons/gamut/pull/691))
- *(gamut-core)* premultiply and unpremultiply alpha in convert ([#680](https://github.com/visualcommons/gamut/pull/680))
- *(core)* add format-agnostic pixel conversion
- *(core)* add full-range sample widening and narrowing
- *(core)* add fixed-point luma weights to luminance
- *(core)* add structured error diagnostics
- add optional serde support to public enums

### Fixed

- *(gamut-core)* [**breaking**] make PixelFormat::ALL a slice ([#669](https://github.com/visualcommons/gamut/pull/669))

### Other

- give every fuzz-tier law its own failure-path test ([#745](https://github.com/visualcommons/gamut/pull/745))
- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))
- *(core)* drop the redundant must_use on ImageView::rows
- *(fuzz)* apply nightly rustfmt to the new targets
- *(fuzz)* drive the gamut-core and gamut-tonemap laws under libFuzzer
- *(core)* state the conversion engine's contract as executable laws
- close the mutation-testing gaps in the conversion paths
- *(core)* drive convert through the public API

## [2.0.1](https://github.com/justin13888/gamut/compare/gamut-core-v2.0.0...gamut-core-v2.0.1) - 2026-07-20

### Other

- *(gamut-core)* lock PixelFormat and ColorModel discriminants at compile time

## [2.0.0](https://github.com/justin13888/gamut/compare/gamut-core-v1.0.0...gamut-core-v2.0.0) - 2026-07-18

### Added

- *(core)* pin C-compatible layouts for Dimensions and ColorModel
- *(core)* add PixelFormat runtime tag mirroring the sealed Pixel matrix
- *(core)* add Error::Io variant for stream-backed sources

## [0.2.0](https://github.com/justin13888/gamut/compare/gamut-core-v0.1.0...gamut-core-v0.2.0) - 2026-06-12

### Added

- *(core)* add EncodeImage/DecodeImage traits alongside Encoder/Decoder
- *(core)* add ImageRef/ImageBuf branded image buffers
- *(core)* add Pixel/Sample/ColorModel pixel vocabulary
- *(core)* add validated Dimensions constructor and area helpers

### Other

- *(core)* [**breaking**] remove the legacy Encoder/Decoder traits
- Merge pull request #20 from justin13888/docs/crate-readmes
- add structurally consistent README to every crate

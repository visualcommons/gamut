# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0](https://github.com/visualcommons/gamut/compare/gamut-heif-v0.1.0...gamut-heif-v0.2.0) - 2027-01-02

### Added

- *(gamut-heif)* decode ICC-only colr items to RGBA

### Fixed

- *(gamut-isobmff)* [**breaking**] share one payload among items with identical extents ([#1544](https://github.com/visualcommons/gamut/pull/1544))
- *(gamut-heif)* expand limited-range identity-matrix samples ([#1418](https://github.com/visualcommons/gamut/pull/1418))

### Other

- cut every crate manifest's comments to one or two lines
- correct stale docs and comments, and remove small leftovers ([#1415](https://github.com/visualcommons/gamut/pull/1415))

## [0.1.0](https://github.com/visualcommons/gamut/releases/tag/gamut-heif-v0.1.0) - 2026-12-25

### Added

- *(gamut-avif)* decode with gamut-av1 when no backend is pushed
- *(gamut-heif)* [**breaking**] hand codestream backends the caller's decode limits
- *(gamut-core)* add DecodeLimits::admits_bytes and migrate decoders' byte-budget checks onto it
- *(gamut-heif/gamut-avif/gamut-heic)* [**breaking**] adopt gamut_core::DecodeLimits and move the item caps to DecodeOptions
- *(gamut-heif)* [**breaking**] add un-premultiply, ignore-transformations and narrow-to-8-bit decode options and expose them on AvifDecoder and HeifDecoder
- *(gamut-heif,gamut-heic)* carry the colour an HEVC backend reports into the decoded frame and present with it
- *(gamut-png)* read and write the mDCV and cLLI HDR chunks
- *(gamut-heif)* create the shared HEIF/MIAF item and decode layer ([#1148](https://github.com/visualcommons/gamut/pull/1148))

### Fixed

- *(gamut-heif)* present derived items with their inputs' transforms and colr
- *(gamut-heif)* present an iden item with its source's alpha
- *(gamut-isobmff)* [**breaking**] bound the reader's allocations by the input and record the decoder security audit
- *(gamut-heif)* audit the HEIF decoder against the #311 checklist

### Other

- *(gamut-heif)* look items up by id through a sorted index
- [**breaking**] unify color spelling, with_* setters and explicit enum repr
- *(gamut-heic)* [**breaking**] HEVC binding over gamut-heif with a HeifDecoder ([#1178](https://github.com/visualcommons/gamut/pull/1178))
- *(fuzz)* drive gamut-heif's decode-limit law and add its testing.md row ([#1157](https://github.com/visualcommons/gamut/pull/1157))

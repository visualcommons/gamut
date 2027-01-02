# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [3.1.0](https://github.com/visualcommons/gamut/compare/gamut-dsp-v3.0.0...gamut-dsp-v3.1.0) - 2027-01-02

### Added

- *(tiff,dng)* add JPEG-in-TIFF, separate planes, Group 3 2-D, 4-bit grey and DNG lossy JPEG

### Other

- *(gamut-dsp,gamut-color)* vectorise JPEG chroma upsampling and colour conversion ([#1555](https://github.com/visualcommons/gamut/pull/1555))
- *(gamut-jpeg)* vectorise the inverse DCT and inline the entropy decoder's common path ([#1554](https://github.com/visualcommons/gamut/pull/1554))
- speed up the shared colour and transform kernels

## [3.0.0](https://github.com/visualcommons/gamut/compare/gamut-dsp-v2.0.1...gamut-dsp-v3.0.0) - 2026-12-25

### Added

- *(gamut-av1)* decode 128x128 superblocks, segmentation, delta_lf and lossless stills

### Other

- remove the disjoint-bit-lane mutants in the foundation crates ([#1194](https://github.com/visualcommons/gamut/pull/1194))
- *(gamut-color)* [**breaking**] one chroma/CICP vocabulary, kernels to gamut-dsp, Color spelling ([#1135](https://github.com/visualcommons/gamut/pull/1135))
- correct per-crate prose that contradicts shipped code ([#1127](https://github.com/visualcommons/gamut/pull/1127))
- *(dsp)* [**breaking**] name the jpeg DCT kernels like the av1 ones ([#1124](https://github.com/visualcommons/gamut/pull/1124))
- bring repository-wide docs in line with the shipped code ([#1114](https://github.com/visualcommons/gamut/pull/1114))
- *(gamut-dsp)* fixed-point integer IDCT for the JPEG decoder ([#898](https://github.com/visualcommons/gamut/pull/898))

## [2.0.1](https://github.com/visualcommons/gamut/compare/gamut-dsp-v2.0.0...gamut-dsp-v2.0.1) - 2026-10-12

### Other

- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))
- fix STATUS.md drift in gamut-dsp and gamut-avif ([#703](https://github.com/visualcommons/gamut/pull/703))
- deny unsafe in the hot-path crates instead of forbidding it
- *(dsp)* share one deterministic generator across the transform sweeps

## [2.0.0](https://github.com/justin13888/gamut/compare/gamut-dsp-v1.0.0...gamut-dsp-v2.0.0) - 2026-07-18

### Added

- *(dsp)* add JPEG-1 8x8 forward/inverse DCT kernels

### Other

- *(dsp)* trim trailing whitespace in crate docs
- *(gamut-dsp)* [**breaking**] remove mulaw module

## [0.2.1](https://github.com/justin13888/gamut/compare/gamut-dsp-v0.2.0...gamut-dsp-v0.2.1) - 2026-06-12

### Added

- *(dsp)* add mu-law compand and odd-level quantization
- *(dsp)* add shared scalar math primitives
- *(dsp)* add AV1 inverse/forward ADST + identity transforms
- *(dsp)* add AV1 forward/inverse DCT (4/8/16/32/64)

### Other

- Merge pull request #20 from justin13888/docs/crate-readmes
- add structurally consistent README to every crate

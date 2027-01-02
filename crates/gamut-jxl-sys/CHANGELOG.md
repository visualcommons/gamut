# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.0](https://github.com/visualcommons/gamut/compare/gamut-jxl-sys-v0.2.0...gamut-jxl-sys-v0.3.0) - 2027-01-02

### Added

- *(gamut-jxl)* read EXIF and XMP from Brotli-compressed boxes
- *(gamut-jxl)* expose the linked libjxl version as LIBJXL_VERSION
- *(jxl)* expose group order, resampling, modular tuning and coding-tool frame settings

### Fixed

- *(gamut-jxl-sys)* link the C++ runtime on wasm32-unknown-emscripten ([#1487](https://github.com/visualcommons/gamut/pull/1487))
- *(gamut-jxl)* update libjxl to 0.13.0 and keep opaque alpha

### Other

- cut every crate manifest's comments to one or two lines

## [0.2.0](https://github.com/visualcommons/gamut/compare/gamut-jxl-sys-v0.1.1...gamut-jxl-sys-v0.2.0) - 2026-12-25

### Added

- *(gamut-jxl)* add alpha distance, quality-to-distance, keep_invisible, Brotli effort and photon noise
- *(gamut-jxl)* expose progressive, responsive and decoding-speed frame settings ([#1037](https://github.com/visualcommons/gamut/pull/1037))

### Other

- check the MSRV on every pull request against both lockfiles ([#1285](https://github.com/visualcommons/gamut/pull/1285))
- *(gamut-jxl)* [**breaking**] workspace config enums, metadata setters, limits and backend registry ([#1160](https://github.com/visualcommons/gamut/pull/1160))
- bring repository-wide docs in line with the shipped code ([#1114](https://github.com/visualcommons/gamut/pull/1114))

## [0.1.1](https://github.com/visualcommons/gamut/compare/gamut-jxl-sys-v0.1.0...gamut-jxl-sys-v0.1.1) - 2026-10-12

### Added

- *(jxl-sys)* declare the MODULAR frame-setting id

### Fixed

- *(oracles)* bound every native build by the shared parallelism dial
- *(jxl-sys)* stop overriding the caller's cmake build parallelism

### Other

- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))

## [0.1.0](https://github.com/justin13888/gamut/releases/tag/gamut-jxl-sys-v0.1.0) - 2026-07-18

### Added

- *(dng-oracle)* link real libjxl via gamut-jxl-sys; digest and sample-file entry points
- *(jxl)* coded-bit-depth decode and encode, and a header info peek
- *(jxl-sys)* build libjxl for wasm32-unknown-emscripten
- *(jxl-sys)* declare the jbrd, box, and color-oracle FFI surface
- *(jxl-sys)* add gamut-jxl-sys building libjxl 0.12.0 via jpegxl-src

### Other

- fix the wasm JXL lane — recent emsdk pin and growable heap

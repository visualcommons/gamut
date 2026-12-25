# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.0.0](https://github.com/visualcommons/gamut/compare/gamut-codec-abi-v0.1.2...gamut-codec-abi-v1.0.0) - 2026-12-25

### Added

- [**breaking**] finalize the codec public APIs and release six crates at 1.0.0
- *(gamut-codec-abi)* [**breaking**] accept a struct_size prefix and carry CICP on ImageDesc

### Other

- *(gamut-heic)* [**breaking**] HEVC binding over gamut-heif with a HeifDecoder ([#1178](https://github.com/visualcommons/gamut/pull/1178))
- correct per-crate prose that contradicts shipped code ([#1127](https://github.com/visualcommons/gamut/pull/1127))
- *(gamut-codec-abi)* [**breaking**] own the backend registry, codec ids and pixel-format tags ([#1125](https://github.com/visualcommons/gamut/pull/1125))

## [0.1.2](https://github.com/visualcommons/gamut/compare/gamut-codec-abi-v0.1.1...gamut-codec-abi-v0.1.2) - 2026-10-12

### Other

- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))
- *(codec-abi)* cover the borrowed-backend blanket impls
- *(codec-abi)* split the seam's tests by the claim each one pins

## [0.1.1](https://github.com/justin13888/gamut/compare/gamut-codec-abi-v0.1.0...gamut-codec-abi-v0.1.1) - 2026-07-21

### Other

- release

## [0.1.0](https://github.com/justin13888/gamut/releases/tag/gamut-codec-abi-v0.1.0) - 2026-07-20

### Added

- *(gamut-codec-abi)* delegate Decoder and Encoder through mutable references
- *(codec-abi)* add gamut-codec-abi seam crate (contract + vtables + bridges)

### Other

- *(gamut-codec-abi)* pin ABI version and vtable layout with const asserts

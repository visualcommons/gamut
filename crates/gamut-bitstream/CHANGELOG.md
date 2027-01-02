# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.1](https://github.com/visualcommons/gamut/compare/gamut-bitstream-v0.3.0...gamut-bitstream-v0.3.1) - 2027-01-02

### Added

- *(gamut-bitstream)* write shorter JPEG XL context maps ([#1540](https://github.com/visualcommons/gamut/pull/1540))
- *(gamut-meridian)* fit all constants together, with tables, transforms and trees to match ([#1486](https://github.com/visualcommons/gamut/pull/1486))
- *(gamut-meridian)* search for coefficients at the entropy coder's prices, off
- *(gamut-jxl)* share the pure encoder's codestream parts

### Fixed

- *(gamut-bitstream)* write a JPEG XL context map in its shorter form

### Other

- Merge branch 'feat/meridian-m2' into feat/meridian-m3
- *(gamut-bitstream)* pin the length at which a context map changes form
- *(gamut-jxl)* close the gaps a mutation survey found in the shared parts
- *(gamut-bitstream)* read bit fields from a loaded word

## [0.3.0](https://github.com/visualcommons/gamut/compare/gamut-bitstream-v0.2.4...gamut-bitstream-v0.3.0) - 2026-12-25

### Fixed

- *(gamut-av1)* stop overrun tiles, bound the padded frame, and record coefficient-layer security verdicts

### Other

- *(gamut-bitstream)* share an LSB-first reader with gamut-webp and read tiff LZW/CCITT through BitReader
- share a length-limited Huffman builder in gamut-bitstream and use it for VP8L
- *(gamut-bitstream)* state that the crate stays 0.x by design
- *(gamut-bitstream)* [**breaking**] mirrored reader/writer verbs and named Huffman types ([#1141](https://github.com/visualcommons/gamut/pull/1141))
- correct per-crate prose that contradicts shipped code ([#1127](https://github.com/visualcommons/gamut/pull/1127))
- *(gamut-core)* [**breaking**] opaque Error, private Dimensions fields, shared vocabulary ([#1126](https://github.com/visualcommons/gamut/pull/1126))
- bring repository-wide docs in line with the shipped code ([#1114](https://github.com/visualcommons/gamut/pull/1114))
- *(gamut-bitstream)* own the T.81 Annex K.2 Huffman table builder shared with gamut-jpeg ([#899](https://github.com/visualcommons/gamut/pull/899))

## [0.2.4](https://github.com/visualcommons/gamut/compare/gamut-bitstream-v0.2.3...gamut-bitstream-v0.2.4) - 2026-10-12

### Added

- *(bitstream)* add the AV1 bit reader and symbol decoder

### Fixed

- *(bitstream)* compute ns(n) in u64 so n >= 2^31 does not overflow
- *(bitstream)* implement all three of exit_symbol's conformance checks
- *(bitstream)* bound the symbol search by the alphabet, not by the CDF

### Other

- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))
- *(bitstream)* pin read_f's zero padding and retire two hang mutants
- *(bitstream)* cover read_golomb, which nothing exercised
- *(bitstream)* separate the leb128 length rule from the round trip

## [0.2.3](https://github.com/justin13888/gamut/compare/gamut-bitstream-v0.2.2...gamut-bitstream-v0.2.3) - 2026-07-20

### Other

- updated the following local packages: gamut-core

## [0.2.2](https://github.com/justin13888/gamut/compare/gamut-bitstream-v0.2.1...gamut-bitstream-v0.2.2) - 2026-07-18

### Added

- *(gamut-bitstream)* add MSB-first sample bit-packing

### Other

- *(gamut-bitstream)* keep sample-unpack accumulator mutation-testable
- Merge pull request #151 from justin13888/feat/benchmarks
- *(bitstream)* close mutation-testing gaps

## [0.2.1](https://github.com/justin13888/gamut/compare/gamut-bitstream-v0.2.0...gamut-bitstream-v0.2.1) - 2026-06-12

### Added

- *(bitstream)* adaptive CDF update in the symbol coder

### Other

- Merge pull request #20 from justin13888/docs/crate-readmes
- add structurally consistent README to every crate

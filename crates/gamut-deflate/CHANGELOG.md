# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.0.1](https://github.com/visualcommons/gamut/compare/gamut-deflate-v1.0.0...gamut-deflate-v1.0.1) - 2027-01-02

### Other

- cut every crate manifest's comments to one or two lines
- correct stale docs and comments, and remove small leftovers ([#1415](https://github.com/visualcommons/gamut/pull/1415))
- *(gamut-tiff)* decode strips straight into the page and widen samples cheaply
- *(deps)* update quick-xml to 0.43, md-5 to 0.11 and miniz_oxide to 0.9

## [1.0.0](https://github.com/visualcommons/gamut/compare/gamut-deflate-v0.1.1...gamut-deflate-v1.0.0) - 2026-12-25

### Added

- [**breaking**] finalize the codec public APIs and release six crates at 1.0.0

### Fixed

- *(gamut-deflate)* audit the deflate decoder against the #311 checklist

### Other

- correct and consolidate the root README and the png, avif, webp and deflate documents
- share a length-limited Huffman builder in gamut-bitstream and use it for VP8L
- correct AVIF Rgba8 depth, deflate and jxl STATUS, and ffi DESIGN claims
- *(gamut-deflate)* fuzz target for inflate_zlib ([#1184](https://github.com/visualcommons/gamut/pull/1184))
- *(gamut-deflate)* [**breaking**] own the bounded inflate; Copy config ([#1143](https://github.com/visualcommons/gamut/pull/1143))
- correct per-crate prose that contradicts shipped code ([#1127](https://github.com/visualcommons/gamut/pull/1127))
- bring repository-wide docs in line with the shipped code ([#1114](https://github.com/visualcommons/gamut/pull/1114))
- *(mutants)* re-anchor every mutation exclusion and check the anchors in CI ([#1113](https://github.com/visualcommons/gamut/pull/1113))
- *(gamut-png)* re-measure the peak-RSS figures with the Best match cache ([#1002](https://github.com/visualcommons/gamut/pull/1002))
- *(gamut-deflate)* search each optimal-parse span once ([#971](https://github.com/visualcommons/gamut/pull/971))

## [0.1.1](https://github.com/visualcommons/gamut/compare/gamut-deflate-v0.1.0...gamut-deflate-v0.1.1) - 2026-10-12

### Added

- *(deflate)* span the optimal parse instead of disabling it above 1 MiB
- *(deflate)* expose optimal-parse effort via DeflateEncoder::with_effort

### Other

- *(png)* bring gamut-png and gamut-deflate inside the rustdoc and README-doctest gates ([#803](https://github.com/visualcommons/gamut/pull/803))
- *(deflate)* name the optimal-parse limit's memory cost, not a time cost
- *(deflate)* make the README ratio-table claim exact and name the shared walk
- *(deflate)* pin the README lz77.rs row and correct the ramp20k period
- *(deflate)* relax each match length at its own nearest distance
- *(deflate)* drop the always-true guard in front of the prune
- *(deflate)* compare eight bytes per step in the longest-match loop
- *(deflate)* remove five unkillable mutants from the bit packing
- deny unsafe in the hot-path crates instead of forbidding it
- *(deflate)* pin the encoder's output so a silent size regression fails
- *(mutants)* record the failure modes and the one way to run a survey
- *(deflate)* keep the 1 MiB boundary case fast under limit-check mutation
- *(deflate)* document the configurable optimal-parse effort budget
- *(deflate)* pin Level as repr(u8) with explicit discriminants
- *(dng)* record the Deflate codec split and its measurements

## [0.1.0](https://github.com/justin13888/gamut/releases/tag/gamut-deflate-v0.1.0) - 2026-07-18

### Added

- *(gamut-deflate)* stabilize v1 with ratio contract and benches
- *(deflate)* add zopfli-style optimal parse (Level::Best)
- *(deflate)* add cost-driven block splitting (Level::Best)
- *(deflate)* add dynamic-Huffman blocks and lazy matching (Level::Default)
- *(deflate)* add LZ77 matching and length/distance symbol coding
- *(deflate)* add fixed-Huffman blocks with stored-vs-fixed selection
- *(deflate)* scaffold gamut-deflate with stored blocks + zlib oracle

### Other

- reflect the gamut-png decode surface in the workspace README and AGENTS.md
- *(mise)* port justfile recipes to mise tasks

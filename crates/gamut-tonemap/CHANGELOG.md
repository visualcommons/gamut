# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.2.0](https://github.com/visualcommons/gamut/compare/gamut-tonemap-v1.1.0...gamut-tonemap-v1.2.0) - 2027-01-02

### Added

- *(tonemap)* add HdrToSdr, a linearize, map and re-encode helper

### Other

- cut every crate manifest's comments to one or two lines
- stop calling the mutation gate blocking in source comments ([#1482](https://github.com/visualcommons/gamut/pull/1482))

### Added

- *(gamut-tonemap)* RGB-aware tone mapping (#1236). The new `ToneMapper` trait sits beside the
  frozen scalar `ToneCurve`. `CurveToneMapper` applies any curve per channel, from luma, or from
  max-RGB (`ApplyMode`), normalized so `source_peak` maps onto `target_peak`, with ffmpeg
  `tonemap`'s desaturation (`DEFAULT_DESAT = 2.0`) and selectable `gamut_core` luma weights.
  Max-RGB mode is held by a golden test to an `f64` transcription of ffmpeg's `tonemap()`. The
  BT.2390 EETF (#1254) and BT.2446 Method A (#1255) follow as `ToneMapper`s.
- *(gamut-tonemap)* plain-data operator selection (#1103). `ToneOperator` is a fieldless
  `#[repr(u8)]` selector with permanent discriminants (`Linear = 0` … `Drago = 7`); `ToneParams`
  is a `Copy` record of the curve parameter, Drago's bias and every `CurveToneMapper` setting,
  and `ToneParams::mapper` builds a `CurveToneMapper<BuiltinCurve>` through the operators' own
  constructors, mapping bit-for-bit as the direct construction.
- *(gamut-tonemap)* select the BT.2390 EETF through `ToneOperator::Bt2390 = 8` (#1308).
  `ToneParams` gains `target_white` (default 100 cd/m²), `source_black` and `target_black`
  (default `0`) with `with_*` setters, the curve parameter being the source white;
  `BuiltinCurve::Bt2390` wraps the curve, and `ToneParams::mapper` builds `Bt2390::mapper`'s
  Report-option mapper in the record's mode.

### Other

- *(gamut-tonemap)* settle `f32` as the one precision (#1102): document that callers narrow
  `gamut-color`'s `f64` linear values at the `ToneCurve` boundary, and hold every built-in curve
  to an independent `f64` evaluation of its published formula within `8 · f32::EPSILON` relative
  error across the whole `f32` input range, at representative parameters (degenerate admitted
  ones keep only the never-NaN contract); the absolute floor is four subnormal steps, and
  `4 · f32::EPSILON` near zero for `Hable` and `Drago` alone.

## [1.1.0](https://github.com/visualcommons/gamut/compare/gamut-tonemap-v1.0.0...gamut-tonemap-v1.1.0) - 2026-10-12

### Added

- *(tonemap)* state Drago's monotonicity condition instead of promising it
- *(core)* add structured error diagnostics

### Fixed

- *(tonemap)* divide the smaller numerator in ReinhardExtended
- *(tonemap)* reject a Hable white point whose divisor cancels to zero

### Other

- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))
- *(fuzz)* drive the gamut-core and gamut-tonemap laws under libFuzzer
- *(tonemap)* state the ToneCurve contract as executable laws

## [1.0.0](https://github.com/justin13888/gamut/compare/gamut-tonemap-v0.1.2...gamut-tonemap-v1.0.0) - 2026-07-18

### Added

- *(tonemap)* re-export operators at the crate root
- *(tonemap)* add ACES, Hable, Drago, and exposure operators

### Fixed

- *(tonemap)* [**breaking**] reject operator parameters whose derived math degenerates
- *(tonemap)* keep every operator NaN-free across the f32 input range

### Other

- *(tonemap)* release v1.0.0
- *(tonemap)* reshape STATUS.md to the frozen-v1 format
- *(tonemap)* finalize the ToneCurve numeric contract for v1
- *(tonemap)* add STATUS.md and refresh the README for v1
- *(tonemap)* cross-check Reinhard against gamut-color and harden operator tests
- *(tonemap)* [**breaking**] source luminance constants from gamut-core, drop local duplicates
- Merge pull request #151 from justin13888/feat/benchmarks
- *(tonemap)* close mutation-testing gaps

## [0.1.2](https://github.com/justin13888/gamut/compare/gamut-tonemap-v0.1.1...gamut-tonemap-v0.1.2) - 2026-06-12

### Other

- updated the following local packages: gamut-core

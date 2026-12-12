# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0](https://github.com/visualcommons/gamut/releases/tag/gamut-heif-v0.1.0) - 2026-12-12

### Added

- *(gamut-heif,gamut-heic)* carry the colour an HEVC backend reports into the decoded frame and present with it
- *(gamut-png)* read and write the mDCV and cLLI HDR chunks
- *(gamut-heif)* create the shared HEIF/MIAF item and decode layer ([#1148](https://github.com/visualcommons/gamut/pull/1148))

### Other

- [**breaking**] unify color spelling, with_* setters and explicit enum repr
- *(gamut-heic)* [**breaking**] HEVC binding over gamut-heif with a HeifDecoder ([#1178](https://github.com/visualcommons/gamut/pull/1178))
- *(fuzz)* drive gamut-heif's decode-limit law and add its testing.md row ([#1157](https://github.com/visualcommons/gamut/pull/1157))

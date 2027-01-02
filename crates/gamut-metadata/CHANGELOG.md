# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [4.0.0](https://github.com/visualcommons/gamut/compare/gamut-metadata-v3.0.0...gamut-metadata-v4.0.0) - 2027-01-02

### Fixed

- [**breaking**] raise the crates that expose gamut-exif or gamut-jxl types ([#1552](https://github.com/visualcommons/gamut/pull/1552))
- *(gamut-ifd)* read files whose UTF8 fields are not UTF-8 ([#1551](https://github.com/visualcommons/gamut/pull/1551))
- *(gamut-ifd)* read files whose ASCII fields are not UTF-8 ([#1549](https://github.com/visualcommons/gamut/pull/1549))

### Other

- cut every crate manifest's comments to one or two lines

## [3.0.0](https://github.com/visualcommons/gamut/compare/gamut-metadata-v2.0.0...gamut-metadata-v3.0.0) - 2026-12-25

### Added

- *(gamut-metadata)* map CIPA DC-010's rows beyond exiv2, its exifEX targets and OffsetTime zones
- *(gamut-metadata)* map EXIF to XMP and back

### Fixed

- *(gamut-metadata)* audit the metadata facade against the #311 checklist

### Other

- *(gamut-metadata)* defer audio/video metadata until a consumer exists
- split exif_xmp.rs, the gamut-png oracle tests and gamut-tonemap invariants under the file-length limit
- [**breaking**] unify color spelling, with_* setters and explicit enum repr
- *(gamut-jpeg)* [**breaking**] shared chroma, metadata, limits and backend seam; own lossless JPEG ([#1158](https://github.com/visualcommons/gamut/pull/1158))
- *(gamut-metadata)* [**breaking**] one MetadataSink for encoders, transparent errors, capability to the umbrella ([#1150](https://github.com/visualcommons/gamut/pull/1150))
- *(gamut-exif)* [**breaking**] with_* setters, one error type, one path per item ([#1139](https://github.com/visualcommons/gamut/pull/1139))
- *(gamut-iptc)* [**breaking**] one path per namespace, named read sources, split extension.rs ([#1134](https://github.com/visualcommons/gamut/pull/1134))
- *(gamut-xmp)* [**breaking**] parse/to_bytes verbs, with_* setters, sidecar on XmpMeta ([#1131](https://github.com/visualcommons/gamut/pull/1131))
- bring repository-wide docs in line with the shipped code ([#1114](https://github.com/visualcommons/gamut/pull/1114))

## [2.0.0](https://github.com/visualcommons/gamut/compare/gamut-metadata-v1.0.0...gamut-metadata-v2.0.0) - 2026-10-12

### Added

- *(metadata)* add the per-format capability query
- *(metadata)* report provenance from the store and dcterms:provenance
- *(metadata)* add the C2PA manifest store as a fourth carrier
- *(metadata)* [**breaking**] carry downstream typed models in a namespaced extension table

### Fixed

- *(jxl)* refuse a metadata ICC profile that conflicts with an explicit ColorSpec ([#751](https://github.com/visualcommons/gamut/pull/751))
- *(metadata)* trim dcterms:provenance and treat whitespace-only as absent

### Other

- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))
- Merge remote-tracking branch 'origin/feat/449-xmp-dcterms-provenance' into feat/420-metadata-facade-wiring
- *(metadata)* call dcterms:provenance a URI reference, not a URL
- Merge remote-tracking branch 'origin/feat/449-xmp-dcterms-provenance' into feat/420-metadata-facade-wiring
- *(metadata)* say provenance URL is trimmed and whitespace-only is absent
- *(metadata)* record the embedding precedence a present carrier has
- *(metadata)* make the capability ALL constants slices
- *(metadata)* correct two overclaims about the capability table
- *(metadata)* drop the repr and Default from ProvenanceState
- *(metadata)* pin that remove_extension matches on namespace AND key
- *(metadata)* pin each extension-removal claim separately
- *(metadata)* cite the clause that defines the C2PA manifest store
- *(metadata)* state what the C2PA carrier actually guarantees
- *(metadata)* explain the C2PA carrier and the keystone carve-out
- *(metadata)* cover the C2PA carrier and its no-copy-forward policy

## [1.0.0](https://github.com/justin13888/gamut/compare/gamut-metadata-v0.1.1...gamut-metadata-v1.0.0) - 2026-07-18

### Added

- *(metadata)* implement MetadataEmbedder + EncodedMetadata (P3)
- *(metadata)* implement MetadataExtractor (P2) with IPTC->XMP reconciliation (P4 read)
- *(metadata)* add MetadataError and Result

### Fixed

- *(metadata)* transpose the now-fallible EXIF serialization in embed

### Other

- *(metadata)* [**breaking**] forward carrier-native ICC/IPTC errors
- *(gamut-metadata)* release v1.0.0
- *(metadata)* apply workspace nightly rustfmt
- *(metadata)* document the v1 surface; remove STATUS.md
- *(metadata)* round-trip equality keystone + unit coverage
- *(metadata)* [**breaking**] make xmp the sole IPTC home; drop duplicate iptc field
- apply nightly rustfmt import grouping across the workspace
- *(mise)* port justfile recipes to mise tasks

## [0.1.1](https://github.com/justin13888/gamut/compare/gamut-metadata-v0.1.0...gamut-metadata-v0.1.1) - 2026-06-12

### Other

- updated the following local packages: gamut-core, gamut-exif, gamut-icc, gamut-xmp, gamut-iptc

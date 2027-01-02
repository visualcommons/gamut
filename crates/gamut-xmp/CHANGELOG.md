# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [3.0.1](https://github.com/visualcommons/gamut/compare/gamut-xmp-v3.0.0...gamut-xmp-v3.0.1) - 2027-01-02

### Other

- cut every crate manifest's comments to one or two lines
- *(deps)* update quick-xml to 0.43, md-5 to 0.11 and miniz_oxide to 0.9

## [3.0.0](https://github.com/visualcommons/gamut/compare/gamut-xmp-v2.0.0...gamut-xmp-v3.0.0) - 2026-12-25

### Added

- *(gamut-xmp)* add a linear-time bulk XmpMeta::merge with set's semantics
- *(gamut-xmp)* audit the XMP decoder against the #311 checklist

### Fixed

- *(gamut-xmp)* refuse XMP nesting more than 256 elements instead of overflowing the stack

### Other

- *(gamut-xmp)* [**breaking**] parse/to_bytes verbs, with_* setters, sidecar on XmpMeta ([#1131](https://github.com/visualcommons/gamut/pull/1131))
- *(gamut-core)* [**breaking**] opaque Error, private Dimensions fields, shared vocabulary ([#1126](https://github.com/visualcommons/gamut/pull/1126))
- bring repository-wide docs in line with the shipped code ([#1114](https://github.com/visualcommons/gamut/pull/1114))

### Fixed

- *(gamut-xmp)* refuse a packet nesting more than 256 elements with the new
  `XmpError::NestingTooDeep` instead of overflowing the stack (issue #1260). **Narrows the
  reader:** a packet with more than 256 elements open at once, which previously parsed when the
  stack allowed, is now refused; standard-schema XMP stays near a dozen levels.

## [2.0.0](https://github.com/visualcommons/gamut/compare/gamut-xmp-v1.0.0...gamut-xmp-v2.0.0) - 2026-10-12

### Added

- *(xmp)* accept on read the Darwin Core URI XMPCore emits
- *(xmp)* give a sidecar's missing wrapper its own error
- *(xmp)* read and write XMP sidecar files
- *(xmp)* register the twelve schemas exiv2 documents
- *(xmp)* [**breaking**] register the dcterms namespace and open WellKnownNs
- *(core)* add structured error diagnostics

### Fixed

- *(gamut-xmp)* drop nodes whose local name is not an XML NCName on write ([#785](https://github.com/visualcommons/gamut/pull/785))
- *(xmp)* refuse a catenated multi-packet input instead of truncating it ([#725](https://github.com/visualcommons/gamut/pull/725))

### Other

- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))
- *(gamut-xmp)* record that reading keeps the Darwin Core URI a packet declared ([#706](https://github.com/visualcommons/gamut/pull/706))
- *(xmp)* vendor CIPA DC-010-2026 and cite the exifEX URI from it ([#689](https://github.com/visualcommons/gamut/pull/689))
- *(xmp)* attribute the Darwin Core trailing slash to exiv2, not XMPCore
- Merge remote-tracking branch 'origin/feat/449-xmp-dcterms-provenance' into feat/421-xmp-schemas-sidecars
- *(metadata)* call dcterms:provenance a URI reference, not a URL
- *(xmp)* narrow the registry claim to the issue #421 set of exiv2 schemas
- *(xmp)* record that a catenated sidecar keeps only its first packet
- *(xmp)* close from_uri over the alias family exiv2 generates
- *(xmp)* warn on the Darwin Core variant that XMPCore spells its URI differently
- *(xmp)* state where the sidecar rule and the dwc alias diverge
- *(xmp)* check end of input before matching sidecar prolog events
- *(xmp)* separate the set/get round trip from the replacement rule

### Fixed

- *(xmp)* refuse input holding more than one `<?xpacket?>` packet with the new
  `XmpError::MultiplePackets` (carrying the offset of the next packet) instead of reading the first
  and silently dropping the rest; applies to `XmpPacket::scan`, `XmpMeta::from_packet` and
  `XmpSidecar::read` (#562)

## [1.0.0](https://github.com/justin13888/gamut/compare/gamut-xmp-v0.1.1...gamut-xmp-v1.0.0) - 2026-07-18

### Added

- *(xmp)* round out the model with array and removal conveniences
- *(xmp)* [**breaking**] register writer namespace prefixes and finish the namespace surface
- *(xmp)* parse an XmpPacket into the property graph
- *(xmp)* canonical RDF/XML serializer and packet emission
- *(xmp)* cover the remaining standard schemas
- *(xmp)* [**breaking**] parse XMP packets into the property graph
- *(xmp)* [**breaking**] model the URI value and per-item qualifiers, add error type

### Fixed

- *(xmp)* escape control characters and match the trailer end attribute

### Other

- *(xmp)* release v1.0.0
- *(xmp)* exit the reader loop with an explicit EOF check
- *(xmp)* reserve ns<digits> prefixes so synthesis cannot collide
- *(xmp)* document the v1 surface, scope, and intentional skips
- *(xmp)* pin Part 1-3 conformance edge cases against spec and oracle
- *(xmp)* cross-check the serializer against exiv2's Adobe XMPCore
- *(xmp)* add the exiv2 XMP conformance oracle
- *(xmp)* eliminate surviving mutants in the parser and serializer
- *(xmp)* cover reader edge cases and prohibited forms
- *(xmp)* document the v1 public API and settled decisions
- *(xmp)* wrap long lines to satisfy rustfmt
- *(deps)* add quick-xml and thiserror to gamut-xmp

## [0.1.1](https://github.com/justin13888/gamut/compare/gamut-xmp-v0.1.0...gamut-xmp-v0.1.1) - 2026-06-12

### Other

- updated the following local packages: gamut-core

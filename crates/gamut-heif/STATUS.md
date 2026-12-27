# gamut-heif — implementation status

The shared HEIF/MIAF still-image layer (issue #1078). Rows are components; the codec crates
bind onto it — `gamut-avif` with `Av1` (#1085), `gamut-heic` with `Hevc` (#1086).

**Status:** ✅ = implemented · ☐ = deferred · **OOS** = permanently out of scope.

| Component | Spec | Status |
| --- | --- | --- |
| Role-typed item model (`HeifImage`, `HeifItem`, `ItemKind`) | ISO/IEC 23008-12 §6, §9; MIAF §7 | ✅ |
| Alpha / depth auxiliaries (MIAF/CICP and HEVC URNs) | ISO/IEC 23008-12 §6.5.8; MIAF §7.3.5 | ✅ |
| Alpha of a `grid` linked to its tiles rather than to the grid: merged tile by tile on the RGBA surfaces, a tile without one opaque (libheif's reading; libavif then drops every tile's) | ISO/IEC 23008-12 §6.5.8, §6.6.2.3 | ✅ |
| Alpha of an `iden` without its own: its source's, with the source's `prem` (libheif's reading; libavif does not read `iden`), through any nesting of `iden` and `grid` on the RGBA surfaces | ISO/IEC 23008-12 §6.5.8, §6.6.2.1 | ✅ |
| Transforms and `colr` of a derived item's inputs, on the RGBA surfaces: an `iden` applies its source's `clap`/`irot`/`imir` before its own, and a `grid` its tiles' before placing them, on colour and alpha alike; without an `nclx` `colr` of its own each presents with its source's or first tile's (libheif's reading; libavif reads neither from a tile) | ISO/IEC 23008-12 §6.5, §6.6.2.1, §6.6.2.3 | ✅ (#1351) |
| `irot`/`imir` composed into an EXIF `Orientation` | ISO/IEC 23008-12:2022 §6.5 (`imir` §6.5.12) | ✅ |
| Derivation walk (`iden`, `grid`), cycle/depth guard | ISO/IEC 23008-12 §6.6.2 | ✅ |
| `iovl` compositing (RGBA surfaces only) | ISO/IEC 23008-12 §6.6.2.4 | ✅ |
| `gamut_core::DecodeLimits` size bounds (per side and pixel count) and byte budget (each output buffer on its own: a planar frame — a coded item's, a `grid`'s tiled canvas — at two bytes per luma and chroma sample, an RGBA buffer, `iovl` canvas or output of a `grid` with transformed tiles at 4 samples per pixel of the surface's 1- or 2-byte sample; the scan bound is not consulted), `DecodeOptions` work caps, fallible allocation | — | ✅ (#1292 adopted the core type) |
| YCbCr → RGBA8 / RGBA16, matrices 0/1/2/5/6/9, monochrome | ITU-T H.273 §8.3 | ✅ |
| `ChromaUpsampling::Interpolated` (libavif bilinear) / `Nearest` | — | ✅ |
| `clap` crop, `irot`, `imir` on RGBA | ISO/IEC 14496-12 §12.1.4; ISO/IEC 23008-12 §6.5 | ✅ |
| `DecodeOptions` presentation switches: `unpremultiply` (default on, libavif's `alphaPremultiplied = false`), `ignore_transformations` (default off, libheif's `ignore_transformations`) and `narrow_to_8bit` (default off; libavif's `depth = 8` rounding after colour conversion, not libheif's `convert_hdr_to_8bit` per-plane truncation before it) | ISO/IEC 23008-12 (`prem` item reference; `clap`/`irot`/`imir`) | ✅ |
| `iscl` image scaling (`TransformativeProperty` is `#[non_exhaustive]` to admit it) | ISO/IEC 23008-12 (`iscl` property) | ☐ |
| `Codestream` binding over a `gamut_codec_abi::Registry`, its `decode` handed the caller's `DecodeLimits` so a backend can refuse a codestream before it allocates the frame (#1312) | — | ✅ |
| C2PA manifest-store locator and summary | C2PA 2.4 §A.5 | ✅ |
| YCgCo and chromaticity-derived matrices (8, 12, 13, 14) on RGBA | ITU-T H.273 §8.3 | ☐ |
| ICC-only `colr` on the RGBA surfaces: no matrix or range signal, so the item presents as one without a `colr` does — a source's `nclx`, else the backend-reported colour, else the codestream's; the profile stays available through `HeifItem::icc_profile` | ISO/IEC 14496-12 §12.1.5 | ✅ (#1374) |
| Colour conversion through an ICC profile on the RGBA surfaces (needs a CMM) | ISO/IEC 14496-12 §12.1.5 | ☐ |
| Typed metadata (`gamut-metadata` facade) over the item model | — | ☐ — stays in the codec crates |
| Fuzz driver for `invariants::decoding_stays_within_limits` | — | ✅ — `heif_decode_limits` in `tooling/gamut-fuzz` |
| Image sequences (`moov` tracks) | — | OOS — gamut is image-first |
| Coded-picture decode (AV1, HEVC) | — | OOS — the codec crates' backends and built-in tails |

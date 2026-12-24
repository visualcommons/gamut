# gamut-dng

`gamut-dng` is a pure-Rust DNG (Adobe Digital Negative) raw-image **encoder and decoder**.

## Goals

Part of the [gamut](../../README.md) workspace, this crate provides DNG writing (and a matching
raw decoder) that is:

- **Spec-faithful.** Implemented directly from the **DNG 1.7.1.0** specification
  ([`../../references/dng/DNG_Spec_1_7_1_0.pdf`](../../references/dng)) and conformance-checked
  against the **Adobe DNG SDK 1.7.1** as the authoritative oracle.
- **Memory-safe on hostile input.** `#![forbid(unsafe_code)]` — DNG's TIFF-derived, offset-driven
  structure is a classic source of parser exploits, so the decoder is built to be robust against
  malformed IFDs, offset loops, and truncation.
- **Built on shared primitives.** DNG is a profile of TIFF/EP, so its IFD container is the shared
  [`gamut-ifd`](../gamut-ifd) crate (the same spine [`gamut-tiff`](../gamut-tiff) uses), and its
  embedded metadata is not a DNG-local restatement: a DNG's `ExifIFD` *is* an EXIF sub-IFD, so
  `DngMetadata::exif` is [`gamut-exif`](../gamut-exif)'s `Exif` model in every build — the type
  `gamut-tiff`'s `TiffMetadata::exif` and the [`gamut-metadata`](../gamut-metadata) facade hold,
  which the optional `metadata` feature hands it over as. This crate adds only the DNG-specific tags, raw
  photometry, colour calibration, and compression.
- **Permissively licensed**, matching the royalty-free DNG format.

DNG is **natively a still-image** raw format — a good long-term fit for gamut's image-first focus.

## Scope

A full-surface encoder **and** decoder. The decoder returns the stored sensor samples (CFA
mosaic or linear RGB) plus everything else the file carries — typed sub-images (previews,
transparency/semantic masks, depth maps), gain-table maps, the colour profile and metadata, and
every unmodelled field verbatim as typed `RawTag`s. The spec's chapter-5 "raw to linear
reference values" mapping is the explicit opt-in `RawImage::to_linear`. An **Apple ProRAW** DNG
(1.7, JPEG XL, tiled) decodes fully. Full demosaicing and colour rendering are a raw
*processor's* job and stay out of scope, as is *executing* opcodes/gain maps.

## Usage

```rust,ignore
use gamut_dng::{CameraProfile, DngEncoder, RawImage};

// `raw` is a RawImage (CFA mosaic or LinearRaw); `profile` is a CameraProfile.
let mut dng = Vec::new();
DngEncoder::new()
    .encode(&raw, &profile, &mut dng)
    .expect("encode");
```

Decoding is `DngDecoder::new().decode(&bytes)` — see `DecodedDng` for the full surface.

## Status

Implemented and conformance-checked against the Adobe DNG SDK (issue #109); see
[STATUS.md](STATUS.md) for the per-feature phase table.

- **Encode + decode**, both directions Adobe-validated: CFA mosaic and `LinearRaw` photometry;
  **strips and DNG-1.7 tiles**; **uncompressed, Deflate/ZIP (8), lossless JPEG (7), and
  JPEG XL (52546)** compression (Deflate encodes with `gamut-deflate` and inflates with its
  bounded `inflate_zlib` over `miniz_oxide`; JXL decode is pure-Rust jxl-rs, encode is the opt-in
  `jxl-encode` cargo feature over libjxl) with row/column interleave handling; the
  colour-calibration profile (ColorMatrix1/2, CameraCalibration, ForwardMatrix, dual illuminant,
  AnalogBalance, BaselineExposure, profile identity); the full level model (`RawLevels`: the
  BlackLevel repeat pattern with RATIONAL values, `BlackLevelDeltaH/V`, per-plane `WhiteLevel`,
  `LinearizationTable`, `MaskedAreas`), active area, default crop, and 8/10/12/14/16-bit packing;
  typed `OpcodeList1/2/3` containers (parse + pass-through write); an embedded uncompressed RGB
  preview, size-capped or left out (`DngEncoder::with_preview(DngPreview)`, the raw image then
  being IFD 0 itself);
  EXIF/XMP/IPTC/ICC metadata (`DngEncoder::with_dng_metadata`) — the `ExifIFD` carried whole as
  the shared `Exif` model's Exif sub-IFD, the XMP/IPTC-IIM/ICC payloads verbatim, and, with the optional
  `metadata` feature, `gamut-metadata`'s `TypedMetadata` and `MetadataSink` over them; a **C2PA
  manifest store** (C2PA 2.4 §A.3.6, tag 52545) typed on both sides — set with `with_c2pa` and
  written last in the file, or reserved zero-filled with `with_c2pa_reserved`, with `encode`'s
  `DngEncodeReport` returning the two exclusion ranges (§18.5.5) an external signer hashes
  around, and read back as `DecodedDng::c2pa`; classic TIFF and
  **BigTIFF**; the minimal `DNGVersion` and the
  spec's `DNGBackwardVersion` raises computed automatically.
- **Beyond the raw image** (decode): every other image IFD as a typed `SubImage` — previews,
  transparency and **semantic masks** (`SemanticName`/`SemanticInstanceID`/`MaskSubArea`), depth
  maps (`DepthInfo`) — decoded where the scheme is in scope, verbatim chunks otherwise; typed
  **`ProfileGainTableMap`/`ProfileGainTableMap2`** parsing with byte-exact re-serialisation; and
  every unmodelled field surfaced verbatim as a typed `RawTag` (nothing is silently dropped).
- **Colour projection** (decode): the camera-profile colour tags beyond the calibration —
  hue/saturation/value and look tables, `ProfileToneCurve`, `BaselineExposureOffset`, the DNG 1.6
  third calibration set and the reduction matrices — as a typed `ColorProfileInfo`, plus the raw
  IFD's `NoiseProfile` as a typed `NoiseProfile` with its per-plane noise model.
- **Raw digests** — the encoder writes `NewRawImageDigest` (51111), bit-matching the SDK's own
  MD5-over-raw-image computation (`RawImage::new_raw_image_digest`).
- **`RawImage::to_linear`** — the spec's chapter-5 raw-to-linear-reference mapping, differentially
  gated (±1 of 16-bit) against the Adobe SDK's stage-2 image.
- **Lossless JPEG (`Compression = 7`)**, the encoder's default raw compression (predictor 1, as
  the Adobe DNG SDK writes by default), through `gamut-jpeg`'s `lossless` module, which owns
  all of T.81: decode covers the full process-14 reader envelope (predictors 1–7, point
  transform, per-component tables, restart markers; SDK-differential), and the DNG writer
  encodes with `gamut_jpeg::lossless::LosslessEncoder` at the predictor
  `DngCompression::LosslessJpeg(LosslessPredictor)` names (any of T.81 Table H.1's seven, each
  accepted and decoded exactly by the Adobe SDK; `Left`, predictor 1, is the SDK's own choice),
  no point transform and no restarts. Callers who want the SOF3 coder itself (with its point
  transform and restart intervals) use `gamut_jpeg::lossless` directly.
- **Deferred** (ledger in `STATUS.md`): lossy JPEG (34892), JPEG-compressed previews,
  floating-point samples (fp16 JXL rejects with a typed error), the standard opcode *processing*
  library, 4-colour CFA encoding, and writing mask/depth sub-images.

Correctness is pinned with the **Adobe DNG SDK** oracle — gamut-encode → `dng_validate` accepts
the file (raw digest included), the SDK's stage-1 decode matches gamut's own decode
pixel-for-pixel (including tiled JPEG XL), and Adobe's own sample DNGs (JPEG XL, gain maps)
decode in agreement with the SDK — plus the **libtiff** oracle for the TIFF-container/preview
layer and internal encode→decode round-trips on every path.

Those inputs are all synthetic or Adobe-authored, so a separate tier (issue #174) gates the crate
against **files real cameras wrote**: nine CC0 DNGs — Apple ProRAW, Canon via Adobe DNG Converter
in all three compressions, a monochrome Leica, a Leica M10, and a Pentax K-50, Ricoh GR IIIx and
Samsung GX10 written in camera — in the `gamut-dng-samples` submodule, checked for byte
completeness, decode, stored digest, the Adobe stage-2 differential and the preserving rewrite. It
lives outside the workspace so a normal `cargo test` never pulls in ~228 MiB of camera files:

```sh
mise run fetch-dng-samples   # clone the corpus submodule (once)
mise run test-dng-real       # run the real-camera conformance tier
```

## API stability

- Spec-coded enums, report enums and decoder-output structs are `#[non_exhaustive]`, so a new code
  or field is additive. So is `DngMetadata`: build it with `DngMetadata::new()` and its `with_*`
  setters. The exceptions are the output structs `HsvDelta` and `NoiseModel`, `gamut-ifd`'s report
  structs `Conflict` and `SharedSpan`, and the closed enums `ByteOrder` and `LosslessPredictor`:
  adding a field or variant to one of these is a major version.
- The encoder-input data structs `Opcode`, `ProfileGainTableMap`, `RawTag` and `MaskSubArea` keep
  literal construction, so adding a field to one, or changing a field's type, is a major version.
  `GainValues` is exhaustive: its variants are the spec's closed `DataType` set.
- Every type a public signature names is re-exported at the crate root, so a caller needs no direct
  `gamut-ifd`, `gamut-exif` or `gamut-deflate` dependency. The exceptions are `gamut_core`'s `Error`
  and `Result` and, with the `metadata` feature, `gamut_metadata`'s `Result`, its `MetadataError`
  and `Carrier`; the other `gamut-metadata` types are re-exported behind that feature.
- Decoded JPEG XL samples are full-range 16-bit, as the Adobe DNG SDK reads them; the IFD's
  `BitsPerSample` records the codestream's precision. JPEG XL encode takes 16-bit samples only.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).

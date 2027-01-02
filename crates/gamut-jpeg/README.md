# gamut-jpeg

`gamut-jpeg` is a pure-Rust, spec-compliant **JPEG-1** (ISO/IEC 10918-1 | ITU-T T.81) still-image
codec.

## Goals

Part of the [gamut](../../README.md) workspace, this crate reads and writes JPEG-1 images that are:

- **Spec-compliant.** Implemented directly against ITU-T T.81 (the core codec) and T.871 (JFIF),
  with clause citations in the source. Correctness is proven differentially against libjpeg-turbo
  (see Validation).
- **Encoder + decoder.** A baseline sequential and **progressive (SOF2)** DCT Huffman **encoder**
  and a **sequential + progressive decoder** ship together (see [STATUS.md](STATUS.md)).
- **Memory-safe.** 100% safe Rust (`#![deny(unsafe_code)]`).

## Usage

Encode an RGB image to a JFIF stream:

```rust
use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
use gamut_jpeg::{ChromaSubsampling, JpegEncoder};

let (w, h) = (16, 16);
let rgb = vec![0u8; (w * h * 3) as usize];
let image = ImageRef::<Rgb8>::new(&rgb, Dimensions::new(w, h)?)?;
let mut jpeg = Vec::new();
JpegEncoder::new()
    .with_quality(85)
    .with_subsampling(ChromaSubsampling::Cs420)
    .encode_image(image, &mut jpeg)?;
# Ok::<(), gamut_core::Error>(())
```

Decode a JPEG back to pixels (grayscale is replicated across channels; YCbCr/RGB present as RGB;
four-component CMYK/YCCK decode via `Cmyk8`):

```rust
use gamut_core::{DecodeImage, ImageBuf, Rgb8};
use gamut_jpeg::JpegDecoder;

# fn demo(jpeg: &[u8]) -> Result<(), gamut_core::Error> {
let image: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(jpeg)?;
let info = JpegDecoder::new().info(jpeg)?; // dimensions / components / process, without decoding
# let _ = (image, info);
# Ok(())
# }
```

`JpegDecoder::new()` bounds untrusted input by default with the workspace's `DecodeLimits::new()`:
each side up to 32768 and at most 16384 × 16384 pixels (libavif's defaults), with no byte budget.
That refuses a frame with a side between 32769 and the format's 65535 ceiling unless the limits are
widened. An opt-in byte budget, `with_max_image_bytes`, counts the JPEG frame's own components,
independently of the requested presentation type. A frame may carry at most 500 scans
(`with_max_scans`, libjpeg-turbo's fuzzer scan limit), since every progressive scan walks the whole
block grid: a progressive JPEG with more scans is refused by default, though no known encoder
writes one. That caps the scan count, not the work: each admitted scan still walks the grid. A scan
that walks more blocks than its entropy data could code (about 17 476 per byte, T.81 §G.1.2.2's
longest EOB run per its cheapest code) is refused as invalid, so the work stays proportional to the
input, but a few hundred conformant bytes still cover a 16384² grid: untrusted input wants a lower
pixel bound or `max_scans` too. Tighten any of them for your domain:

```rust
# use gamut_core::{DecodeImage, ImageBuf, Rgb8};
# use gamut_jpeg::{DecodeLimits, JpegDecoder};
# fn demo(jpeg: &[u8]) -> Result<(), gamut_core::Error> {
let decoder = JpegDecoder::new().with_limits(
    DecodeLimits::new()
        .with_max_width(16_384)
        .with_max_height(16_384)
        .with_max_image_bytes(16 * 1024 * 1024),
);
let image: ImageBuf<Rgb8> = decoder.decode_image(jpeg)?;
# let _ = image;
# Ok(())
# }
```

### Every quality, effort and thread knob

Quality is either the IJG scale (`with_quality`, 1 to 100) or jpegli's butteraugli distance
(`with_jpegli`); whichever is set last governs. Effort is two independent choices that cost encode
time: the coding `Process` (lossless in the coefficients) and `RdOptimization` (or, under jpegli,
its adaptive quantization). The crate runs on the calling thread and has no thread knob:

```rust
use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8};
use gamut_jpeg::{
    ChromaSubsampling, JpegDecoder, JpegEncoder, JpegliConfig, Process, ProgressiveScript,
    RdOptimization, jpegli_quality_to_distance,
};

let (w, h) = (16, 16);
let rgb: Vec<u8> = (0..w * h * 3).map(|i| (i / 6) as u8).collect();
let image = ImageRef::<Rgb8>::new(&rgb, Dimensions::new(w, h)?)?;

// libjpeg's quality scale, with the slowest and smallest coding this crate has.
let ijg = JpegEncoder::new()
    .with_quality(85)
    .with_subsampling(ChromaSubsampling::Cs420)
    .with_process(Process::Progressive(ProgressiveScript::Mozjpeg))
    .with_rd_optimization(RdOptimization::TrellisAdaptive);

// jpegli's: `cjpegli -q 85`'s distance, tables and adaptive quantization.
let jpegli = JpegEncoder::new()
    .with_jpegli(
        JpegliConfig::new(jpegli_quality_to_distance(85))?.with_adaptive_quantization(true),
    )
    .with_subsampling(ChromaSubsampling::Cs444)
    .with_process(Process::Optimized);

for encoder in [ijg, jpegli] {
    let jpeg = encoder.encode_to_vec(image)?;
    let decoded: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&jpeg)?;
    assert_eq!(decoded.dimensions(), image.dimensions());
}
# Ok::<(), gamut_core::Error>(())
```

Read and write embedded APP-segment metadata — APP1 EXIF, APP1 XMP, and multi-segment APP2 ICC
(the payloads are raw bytes, read back as the workspace's shared `RawMetadata`):

```rust
use gamut_core::{Dimensions, EncodeImage, Gray8, ImageRef};
use gamut_jpeg::{JpegDecoder, JpegEncoder};

# fn demo(tiff: &[u8], icc: &[u8]) -> Result<(), gamut_core::Error> {
let pixels = vec![0u8; 64];
let image = ImageRef::<Gray8>::new(&pixels, Dimensions::new(8, 8)?)?;
let jpeg = JpegEncoder::new()
    .with_exif(tiff)          // "Exif\0\0" + TIFF APP1 (Exif 3.0 §4.7.2)
    .with_icc_profile(icc)    // APP2 ICC_PROFILE chunks (ICC.1 Annex B.4)
    .encode_to_vec(image)?;

let meta = JpegDecoder::new().metadata(&jpeg)?; // header-only walk, no pixel decode
assert_eq!(meta.exif.as_deref(), Some(tiff));
assert_eq!(meta.icc.as_deref(), Some(icc));
# Ok(())
# }
```

## Status

Built incrementally; each phase is conformance-checked against libjpeg-turbo (see
[STATUS.md](STATUS.md)). Shipping now: an **8-bit DCT Huffman encoder** for the baseline sequential
(SOF0) and **progressive (SOF2)** processes, and a **decoder for the sequential and progressive
processes**. The encoder writes grayscale and JFIF YCbCr with 4:4:4 / 4:2:2 / 4:2:0 / 4:4:0
chroma subsampling, standard (Annex K) tables, and optional restart intervals;
`JpegEncoder::with_process(Process::Optimized)` swaps the fixed tables for ones built from the
image's own symbol statistics (Annex K.2) — a few percent smaller, same decoded pixels;
`Process::Progressive(ProgressiveScript::Libjpeg)` selects the progressive process — libjpeg's frozen
`jpeg_simple_progression` scan script with optimized per-scan Huffman tables (Annex K.2), producing
the same coefficients (and thus the same decoded image) as the baseline encoding. The decoder reads
any spec-valid sequential or progressive stream — grayscale, YCbCr, RGB, and CMYK/YCCK (via the JFIF
APP0 / Adobe APP14 hints), interleaved or non-interleaved scans, spectral selection and successive
approximation, restart intervals, and (for sequential frames) DNL-defined heights — and never panics
on malformed input. Progressive frames with a deferred (`Y = 0` / DNL) height are rejected as
unsupported, and a partial progressive stream renders what it has (matching libjpeg).
`JpegDecoder` bounds hostile input by default (32768 per side, 16384 × 16384 pixels, 500 scans), and
`with_limits(DecodeLimits)` tightens or lifts those guards; known SOF geometry is rejected before
frame-sized allocation, and a sequential DNL-deferred height is bounded while its first scan grows.

Embedded metadata ships both ways (P7): `JpegDecoder::metadata` reads APP1 EXIF, APP1 XMP, and multi-segment
APP2 `ICC_PROFILE` payloads without decoding pixels, and the encoder embeds them via
`with_exif`/`with_xmp`/`with_icc_profile` (and, with the `metadata` feature, as a `MetadataSink`)
— validated against libjpeg-turbo's own
`jpeg_read_icc_profile`/`jpeg_write_icc_profile` in both directions. `decode_image_into` reuses
the destination's allocation when dimensions match.

The opt-in **XYB colour mode** (`with_color_mode(JpegColorMode::Xyb)`) follows jpegli: scaled-XYB
samples with the XYB ICC profile embedded, and `with_subsampling` applied to the B channel alone,
so the default is jpegli's own X 2×2 / Y 2×2 / B 1×1 layout. With the optional **`cmm`** feature,
`JpegDecoder::decode_srgb` decodes any RGB-profiled stream — gamut's XYB streams and jpegli's
included — to sRGB `Rgb8` by applying the embedded profile through `gamut-cmm`. jpegli's decoder
reading gamut's XYB streams, and `decode_srgb` reading jpegli's, are cross-checked against a
vendored jpegli (dev-only).

Both directions are **pluggable** (P8): `JpegDecoder::with_backend` / `JpegEncoder::with_backend`
register `JpegCodestreamDecoder` / `JpegCodestreamEncoder` backends — or a `gamut-codec-abi` backend
through the `AbiJpegDecoder` / `AbiJpegEncoder` adapters — tried in push order with the built-in
codec as the implicit tail; `supports() == false` is the only fall-through. The seam is the **whole SOI..EOI interchange stream**, the unit real JPEG engines
(nvJPEG, V4L2 JPEG, libjpeg-turbo) consume, because JPEG's marker layer and entropy-coded data
interleave and expose no useful sub-stream boundary. The stated consequence: for JPEG, "the crate
owns the container" means the crate owns **metadata and validation** — APPn EXIF/XMP/ICC stays
crate-owned in both directions, and the crate patches its metadata into a backend-produced stream.

The **lossless process** (SOF3, T.81 Annex H) ships as the separate `lossless` module —
the `lossless::LosslessEncoder` builder (`cjpeg -lossless psv,Pt`: any of the seven Table H.1
predictors, the point transform, and a restart interval) and `lossless::decode`, over 2- to
16-bit samples, the coder DNG's `Compression = 7` uses — differentially tested against the Adobe
DNG SDK's codec and libjpeg-turbo's SOF3 decoder. The stream names no colour space unless
`LosslessEncoder::with_rgb` labels its three components RGB, which a standalone RGB file needs:
without the label, readers guess, and some guess YCbCr.

Containers that store one image as many JPEG streams share their tables between them (T.81 §B.5, the
`JPEGTables` field of TIFF Technical Note 2). `JpegDecoder::with_tables` and
`with_color_interpretation` read such abbreviated streams, `JpegEncoder::table_specification` and
`encode_abbreviated` write them, and `JpegDecoder::decode_native` returns a stream in the layout its
components describe. `gamut-tiff` and `gamut-dng` are the consumers.

Quantization tables are 16-bit capable: `QuantTables` entries are `u16`, and a table with any
entry above 255 is written with `Pq = 1` under an extended-sequential (SOF1) frame, as libjpeg
does; `QuantTables::scaled_extended` is `cjpeg`'s default (non-`-baseline`) quality mapping.

Out of scope (documented in [STATUS.md](STATUS.md)): a finer per-scan codestream seam, 12-bit
DCT precision, arithmetic coding (SOF9/10), hierarchical (SOF5–7), SPIFF/T.84 extensions, T.872 printing
conventions, ExtendedXMP continuation segments, and APP13 IPTC-IIM.

## Validation

A live differential gate (`tests/oracle.rs`) cross-checks against a vendored, dev-only
**libjpeg-turbo 3.2.0** static build (`tooling/libjpeg-oracle`) in both directions:

- **Encode** — gamut encodes, libjpeg-turbo decodes; the recovered pixels match the source within
  the format's lossy tolerance (measured: gray/4:4:4 within a few codes, subsampled above a PSNR
  floor). This proves gamut emits spec-valid streams the canonical reference decoder reads back.
- **Decode** — libjpeg-turbo encodes (including non-standard optimized Huffman tables and restart
  markers), gamut decodes and matches libjpeg-turbo's own decode of the same stream, isolating
  entropy/dequant/IDCT correctness from lossy encode error.

The byte stream is additionally cross-checked against the vendored T.873 reference software for
spec-exact behaviour. Running the gate builds the C oracle, so the tests need the
`third_party/libjpeg-turbo` submodule checked out and a C toolchain on `PATH`.

## Versioning

This crate's API uses types of other gamut crates, such as `gamut-metadata`'s with the `metadata`
feature, so a breaking release of any of them is a major version here.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).

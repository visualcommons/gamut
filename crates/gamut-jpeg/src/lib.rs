//! `gamut-jpeg` — a spec-compliant **JPEG-1** (ISO/IEC 10918-1 | ITU-T T.81) still-image codec.
//!
//! JPEG-1 codes a continuous-tone image as 8×8 blocks transformed by the discrete cosine transform,
//! quantized, and entropy-coded, wrapped in a marker-delimited stream (SOI, tables, a frame header,
//! scan(s), EOI). This crate is built against the primary specifications, with clause citations in
//! the source:
//!
//! - **ITU-T T.81 | ISO/IEC 10918-1** — the core codec. Annex A (the DCT process: level shift
//!   §A.3.1, FDCT §A.3.3, quantization §A.3.4, DC prediction §A.3.5, zig-zag §A.3.6, MCU
//!   structure §A.2 / interleaving §A.2.3, point transform §A.4); Annex B (compressed-data formats
//!   and markers, incl. the progressive scan-header fields §B.2.3); Annex C (Huffman code
//!   generation); Annex F (§F.1.2 baseline Huffman encoding, §F.2 the `DECODE` / `RECEIVE` /
//!   `EXTEND` decoding procedures); Annex G (the progressive DCT mode: spectral selection and
//!   successive approximation, §G.1.1–G.1.2 encoding models and §G.2 decoding); Annex K (§K.1
//!   quantization, §K.2 optimized Huffman-table construction — mandatory for the progressive
//!   encoder, opt-in for the baseline one — and §K.3–K.6 typical Huffman tables).
//! - **ITU-T T.871 | ISO/IEC 10918-5** — JFIF: the APP0 segment (§10.1) and the full-range BT.601
//!   YCbCr conversion (§7).
//! - **Adobe Technical Note #5116** — the APP14 "Adobe" colour-transform marker (RGB / YCbCr / YCCK).
//! - **Exif 3.0 §4.7.2, XMP Part 3 §1.1.3, ICC.1:2001-04 Annex B.4** — the APP1 EXIF/XMP and
//!   multi-segment APP2 `ICC_PROFILE` metadata conventions (see `references/jpeg`).
//!
//! # Scope
//!
//! This crate is a JPEG **encoder + decoder**. It ships a **baseline (SOF0) sequential and
//! progressive (SOF2) 8-bit DCT Huffman encoder**, and a **decoder for the sequential and
//! progressive processes**. The encoder writes grayscale and JFIF YCbCr with 4:4:4 / 4:2:2 / 4:2:0
//! / 4:4:0 subsampling (the shared [`ChromaSubsampling`]), standard (Annex K) tables — or, with
//! [`Process::Optimized`], tables fitted to the image's own symbol statistics
//! (Annex K.2), a few percent smaller for the same decoded pixels — a quality→quantization mapping
//! (or caller-supplied [`QuantTables`] via [`JpegEncoder::with_quant_tables`], or jpegli's
//! distance-scaled tables via [`JpegEncoder::with_jpegli`], whose [`JpegliConfig`] adds its
//! standard-table mode, PQ/HLG scaling and adaptive quantization), opt-in
//! rate–distortion optimized coefficient selection ([`JpegEncoder::with_rd_optimization`]:
//! per-block AC trellis, optionally with per-block adaptive quantization), an opt-in jpegli-style
//! **XYB colour mode** ([`JpegEncoder::with_color_mode`]: scaled-XYB samples, no JFIF APP0, Adobe
//! APP14 `transform = 0`, component ids `R`,`G`,`B`, and the embedded [`XYB_ICC_PROFILE`] so any
//! ICC-aware decoder reproduces sRGB), and optional restart intervals;
//! [`Process::Progressive`] selects the progressive process (Annex G), which uses
//! libjpeg's frozen `jpeg_simple_progression` scan script (or, opted into with
//! [`ProgressiveScript::Mozjpeg`], mozjpeg's maximum-compression one) with optimized
//! per-scan Huffman tables (Annex K.2) and produces the same quantized coefficients — hence the
//! same decoded image — as the baseline encoding. The [`JpegDecoder`] reads any spec-valid
//! sequential **or progressive** stream — grayscale, YCbCr, RGB, and CMYK/YCCK (via the JFIF APP0 /
//! Adobe APP14 hints), interleaved or non-interleaved scans, spectral selection and successive
//! approximation, restart intervals, and (for sequential frames) DNL-defined heights — presenting
//! it as `Rgb8`, `Gray8`, or `Cmyk8` (with [`gamut_core::DecodeImage::decode_image_into`] reusing
//! the destination's allocation when dimensions match), within the workspace's shared
//! [`DecodeLimits`] ([`JpegDecoder::with_limits`]), whose scan bound refuses a progressive frame
//! of more than 500 scans by default. [`JpegDecoder::info`] reads the frame header alone.
//!
//! Embedded **APP-segment metadata** ships both ways: [`JpegDecoder::metadata`] reads APP1 EXIF,
//! APP1 XMP, and multi-segment APP2 `ICC_PROFILE` payloads into the shared [`RawMetadata`]
//! without decoding pixels, and
//! [`JpegEncoder::with_exif`] / [`JpegEncoder::with_xmp`] / [`JpegEncoder::with_icc_profile`]
//! embed them. The payloads are raw bytes in exactly the form the `gamut-metadata` facade's
//! `MetadataBlock` borrows.
//!
//! With the optional **`metadata`** Cargo feature the same payloads are wired to the facade's typed
//! models: the facade's `TypedMetadata` impl on [`RawMetadata`] parses what
//! [`JpegDecoder::metadata`] read into a unified `Metadata`, and [`JpegEncoder`] is a
//! `MetadataSink`, whose `with_metadata` / `with_encoded_metadata` route each carrier to the raw
//! setters above. The feature is off by default so a plain JPEG consumer never
//! builds the metadata crates; the dependency direction stays `gamut-jpeg → gamut-metadata`.
//!
//! With the optional **`cmm`** Cargo feature, `JpegDecoder::decode_srgb` decodes straight to sRGB
//! `Rgb8` by applying the embedded ICC profile through `gamut-cmm` — the round trip for the XYB
//! colour mode, whose samples mean nothing without their profile, and for any other RGB-profiled
//! stream. Off by default, so a plain consumer never builds the colour-management crates.
//!
//! # Abbreviated streams
//!
//! A container that stores an image as many JPEG streams can write their tables once (T.81 §B.4,
//! §B.5; the `JPEGTables` field of TIFF Technical Note 2). [`JpegDecoder::with_tables`] and
//! [`JpegDecoder::with_color_interpretation`] read such a stream, whose tables and colour space the
//! container states, and [`JpegEncoder::table_specification`] with
//! [`JpegEncoder::encode_abbreviated`] write it. [`JpegDecoder::decode_native`] returns any stream
//! in the layout its components describe, for a caller that must see that layout itself.
//!
//! # Pluggable backends
//!
//! Both directions are pluggable: [`JpegCodestreamDecoder`] and [`JpegCodestreamEncoder`] hand a
//! backend the **whole SOI..EOI interchange stream** — the unit real JPEG engines (nvJPEG, V4L2
//! JPEG, libjpeg-turbo) consume — because JPEG's marker layer and its entropy-coded data interleave
//! and have no sub-stream boundary worth publicizing. The explicit consequence is that "the crate
//! owns the container" degenerates, for JPEG, to the crate owning **metadata and validation**: the
//! crate parses the marker layer into a [`JpegStreamInfo`] before offering a decode, APPn
//! EXIF/XMP/ICC stays crate-owned in both directions, and the crate patches its metadata into a
//! backend-produced stream and checks its frame. Backends are added with
//! [`JpegDecoder::with_backend`] / [`JpegEncoder::with_backend`] and tried in push order, the
//! built-in codec last; `supports() == false` is the only fall-through, and a backend that accepts
//! a job and then fails returns its error unchanged. [`AbiJpegDecoder`] / [`AbiJpegEncoder`] adapt
//! a `gamut-codec-abi` backend (a C one included) to the two traits.
//!
//! # Lossless JPEG
//!
//! The [`lossless`] module is T.81's lossless process (Annex H, SOF3): the predictive,
//! Huffman-coded coder DNG uses for its raw data, sharing this crate's entropy-coded-segment writer,
//! marker writers and Huffman tables. It is a separate entry point — the
//! [`lossless::LosslessEncoder`] builder (any Table H.1 predictor, point transform and restart
//! interval) and [`lossless::decode`], over 2- to 16-bit samples — rather than a [`JpegDecoder`]
//! path: its samples are not the 8-bit pixels the DCT decoder presents.
//!
//! Out of scope (see `STATUS.md`): 12-bit DCT precision, arithmetic coding, the hierarchical
//! process, the SPIFF/T.84/T.872 layers, ExtendedXMP, and APP13 IPTC-IIM.
//!
//! # Oracle
//!
//! Correctness is proven differentially against **libjpeg-turbo** (a vendored, dev-only static
//! build; see `tests/oracle.rs`), cross-checked against the vendored **T.873 reference software**.
//! The gate runs both directions: gamut encodes → libjpeg-turbo decodes → matches the source within
//! the lossy tolerance, and libjpeg-turbo encodes → gamut decodes → matches libjpeg-turbo's own
//! decode of the same stream. The encoder is additionally pinned by byte-exact micro-goldens derived
//! from T.81 Annex F/K and a structural stream walker.
//!
//! # Example
//!
//! ```
//! use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
//! use gamut_jpeg::{ChromaSubsampling, JpegEncoder};
//!
//! let (w, h) = (16, 16);
//! let rgb = vec![0u8; (w * h * 3) as usize];
//! let image = ImageRef::<Rgb8>::new(&rgb, Dimensions::new(w, h)?)?;
//! let mut jpeg = Vec::new();
//! JpegEncoder::new()
//!     .with_quality(85)
//!     .with_subsampling(ChromaSubsampling::Cs420)
//!     .encode_image(image, &mut jpeg)?;
//! assert_eq!(&jpeg[..2], &[0xFF, 0xD8]); // SOI
//! assert_eq!(&jpeg[jpeg.len() - 2..], &[0xFF, 0xD9]); // EOI
//! # Ok::<(), gamut_core::Error>(())
//! ```
// `deny`, not `forbid`, because this crate is on an encode hot path: a measured win may take
// the exception (AGENTS.md, `## Conventions`). None does today — this is 100% safe Rust.
#![deny(unsafe_code)]

// Compiles README.md's code blocks as doctests; exists only while rustdoc collects them.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

pub mod lossless;

mod abbreviated;
mod appmeta;
mod backend;
mod bitwriter;
#[cfg(feature = "cmm")]
mod cmm;
mod decoder;
mod encoder;
mod huffman;
mod marker;
#[cfg(feature = "metadata")]
mod metadata;
mod progressive;
mod quant;
mod rd;
mod scan;
mod syntax;
mod zigzag;

pub use backend::{
    AbiJpegDecoder, AbiJpegEncoder, DecodedJpeg, JPEG_CODEC_ID, JpegCodestreamDecoder,
    JpegCodestreamEncoder, JpegEncodeRequest, JpegStreamInfo, RasterRef,
};
pub use decoder::{JpegColorInterpretation, JpegDecoder, JpegInfo, JpegProcess};
pub use encoder::{
    JpegColorMode, JpegEncoder, JpegliConfig, Process, ProgressiveScript, RdOptimization,
    XYB_ICC_PROFILE,
};
// The shared vocabulary types this crate's signatures take and return, so a caller needs no direct
// dependency on gamut-color or gamut-core to name them.
pub use gamut_color::{ChromaSubsampling, ChromaUpsampling, TransferCharacteristics};
pub use gamut_core::{DecodeLimits, RawMetadata};
// The facade types named in the `metadata`-feature surface, so a caller can spell
// `JpegEncoder::with_metadata` and read a `RawMetadata` as a `Metadata` without a direct
// dependency, and the two traits those methods belong to.
#[cfg(feature = "metadata")]
pub use gamut_metadata::{EncodedMetadata, Metadata, MetadataSink, TypedMetadata};
pub use marker::DensityUnit;
pub use quant::{CHROMINANCE, LUMINANCE, QuantTables, jpegli_quality_to_distance};

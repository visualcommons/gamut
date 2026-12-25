//! `gamut-tiff` — TIFF 6.0 (Tagged Image File Format) image encoder and decoder.
//!
//! TIFF is a *natively still-image* format: its Image File Directory (IFD) / tag structure **is**
//! the container, so this crate needs neither
//! [`gamut_isobmff`](https://crates.io/crates/gamut-isobmff) (AVIF/HEIC) nor
//! [`gamut_riff`](https://crates.io/crates/gamut-riff) (WebP). That IFD container core — the
//! byte-order header, field types/values, the IFD chain, and the offset-driven read/write spine —
//! is the shared [`gamut_ifd`](https://crates.io/crates/gamut-ifd) primitive (also the basis for
//! EXIF); this crate adds the codec on top and re-exports the structural types from its root so its
//! public API is unchanged. It further layers on the shared primitives: [`gamut_core`] (traits /
//! errors / typed pixel formats), [`gamut_bitstream`] (LZW and CCITT bit coding), [`gamut_jpeg`]
//! (JPEG-in-TIFF's streams and shared tables), and
//! [`gamut_deflate`](https://crates.io/crates/gamut-deflate) for Adobe Deflate (its encoder, and
//! the bounded inflate behind its `inflate` feature).
//! The differencing predictor is TIFF-specific and lives in this crate;
//! the deferred colour-space work (YCbCr, CIE L\*a\*b\*) will bring back the `gamut-color` edge
//! additively when it lands (see `STATUS.md`).
//!
//! The encoder and decoder are reachable through the umbrella crate's `tiff` feature. Everything
//! is implemented clean-slate from the TIFF 6.0 specification (`references/tiff/tiff6.pdf`,
//! Adobe/Aldus, Final — June 3 1992), TIFF Technical Note 2 (new-style JPEG), Adobe Photoshop TIFF
//! Technical Note 3 (Deflate), and the
//! BigTIFF extension (`references/tiff/bigtiff.html`) rather than wrapping libtiff.
//!
//! The current major's surface (built in issue #107, first stabilised in issue #187):
//! [`TiffEncoder`] writes 8- and 16-bit grayscale/grey + alpha/RGB/RGBA, 8-bit CMYK, 1-bit bilevel, and 8-bit palette images (as strips or tiles,
//! single- or multi-page, chunky or in separate planes) — uncompressed, PackBits, LZW/Deflate
//! (optionally with the horizontal-differencing [`Predictor`]), JPEG (lossy), or (for bilevel)
//! Modified Huffman / Group 3 / Group 4 fax — and [`TiffDecoder`] reads them all back. Encoding takes a typed [`gamut_core::ImageRef`] via
//! the per-format [`gamut_core::EncodeImage`] impls, and decoding returns a
//! [`gamut_core::ImageBuf`] via [`gamut_core::DecodeImage`]. Both the classic 32-bit container
//! and **BigTIFF** (magic `43`, 64-bit offsets, for files past 4 GiB) are written and read: opt
//! into BigTIFF with [`TiffEncoder::with_variant`]; the decoder detects the variant from the
//! header. [`TiffDecoder::info`] reports a page's declared depth, sample format and layout from
//! tags alone, so a caller can pick a pixel type before paying for a decode — including for pages
//! this crate declines to decode. Sample depths are 1, 4 (grayscale), 8 and 16 bits; the typed impls widen 8-bit
//! samples to 16-bit exactly (`×257`) and, once [`TiffDecoder::with_convert_policy`] permits the loss,
//! narrow 16-bit to 8-bit by the shared engine's rescaling, while signed,
//! IEEE-float and 32-bit samples are refused by name rather than reinterpreted (§19 float support
//! and its Predictor 3 remain deferred). The strict [`deconstruct`] walk additionally accounts
//! every input byte and flags unknown tags and codes for archival triage. Every lossless path is pinned pixel-exact in both
//! directions against libtiff; the deferred colour modes (YCbCr outside JPEG,
//! CIE L\*a\*b\*, …) land additively — see `STATUS.md` for the scope ledger.
//!
//! Embedded metadata — the [`Exif`] model (its 0th-IFD fields of [`IFD0_EXIF_TAGS`] in IFD 0
//! itself, plus the `ExifIFD` and `GPSInfo` sub-IFDs) plus XMP / IPTC-IIM / ICC payloads and the
//! C2PA store a file carries — is [`TiffMetadata`], written by [`TiffEncoder::with_tiff_metadata`] and read by
//! [`TiffDecoder::metadata`]. With the optional **`metadata`** Cargo feature it is also wired to
//! the `gamut-metadata` facade's typed models: [`TiffMetadata`] implements the facade's
//! `TypedMetadata` trait, and [`TiffEncoder`] is the facade's `MetadataSink`, whose
//! `with_metadata` / `with_encoded_metadata` embed a unified `Metadata` through the raw setters
//! ([`TiffEncoder::with_exif`] and its siblings). What of the EXIF model a TIFF cannot hold — its
//! thumbnail, a 0th-IFD field IFD 0 holds as the encoder's own — is left behind and named by
//! [`TiffEncoder::metadata_notices`] rather than refused.
//!
//! TIFF codestreams are permanently backend-less: unlike the other format crates, this crate
//! adds **no** pluggable codestream backend (the IoC seam of #241): gamut's software
//! implementation is always used. (A format crate that does expose its codestream does so through the one shared
//! `gamut-codec-abi` seam: a typed backend trait, a codec-abi adapter, and a push-order registry
//! with the crate's own implementation as the tail.) See `STATUS.md`.
//!
//! ```
//! use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8};
//! use gamut_tiff::{Compression, TiffDecoder, TiffEncoder};
//!
//! let dims = Dimensions::new(2, 2)?;
//! let pixels = vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
//! let image = ImageRef::<Rgb8>::new(&pixels, dims)?;
//!
//! let mut tiff = Vec::new();
//! TiffEncoder::new()
//!     .with_compression(Compression::PackBits)
//!     .encode_image(image, &mut tiff)?;
//!
//! let decoded: ImageBuf<Rgb8> = TiffDecoder::new().decode_image(&tiff)?;
//! assert_eq!(decoded.as_samples(), &pixels[..]);
//! # Ok::<(), gamut_core::Error>(())
//! ```
#![forbid(unsafe_code)]

// Compiles README.md's code blocks as doctests; exists only while rustdoc collects them.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

// Single canonical paths (the gamut-ifd v1 precedent): the implementation modules are private
// and the public surface is the crate-root re-export list below. `tags` is the one deliberate
// exception — a namespaced constants module, mirroring `gamut_ifd::tags`.
pub mod tags;

mod codec;
mod compression;
mod decoder;
mod deconstruct;
mod encoder;
mod ifd;
mod info;
mod jpeg;
mod metadata;
mod palette;
mod planes;
#[cfg(feature = "metadata")]
mod typed;
mod writer;

pub use decoder::{IndexedPage, TiffDecoder};
pub use deconstruct::deconstruct;
pub use encoder::{TiffEncodeReport, TiffEncoder, TiffPixel};
// The core types this crate's own signatures take (`TiffDecoder::with_limits`,
// `TiffDecoder::with_convert_policy`, `TiffEncoder::encode_indexed8`), so a caller needs no direct
// gamut-core dependency.
pub use gamut_core::{DecodeLimits, Palette, convert::ConvertPolicy};
// The effort `TiffEncoder::with_deflate_level` takes, so a caller needs no direct gamut-deflate
// dependency. Aliased because `Level` alone does not say which of this crate's compressions it
// tunes.
pub use gamut_deflate::Level as DeflateLevel;
// `TiffMetadata::exif` is gamut-exif's model, as `gamut-dng`'s is; re-exported with the tag
// vocabulary its accessors take so a caller needs no direct gamut-exif dependency.
pub use gamut_exif::{Exif, ExifTag};
// The tag-value codes are gamut-ifd's, shared with gamut-dng; they are reachable from
// `TiffEncoder` and `TiffInfo`, so they are re-exported for the same reason as the IFD types below.
// Which codes a TIFF page may carry is this crate's own (`ifd`, `compression`).
pub use gamut_ifd::tags::{Compression, PhotometricInterpretation, Predictor, SampleFormat};
// The structural IFD core lives in gamut-ifd; re-export every type reachable from this crate's
// own public items — the byte order and container variant the encoder takes, the directory model
// the Exif carriers hold (`Ifd`, whose accessors return `Field`/`SubIfd`, `Value` and the
// `UnknownValue`/`FieldType` it carries), and `DeconstructReport`'s `SegmentReport`, which exposes
// `Segment`/`SpanKind`/`DataLabel`/`Conflict`/`SharedSpan`, its ranges being
// `core::ops::Range<u64>` — so no direct gamut-ifd dependency is ever needed to name them. The
// deconstruct report itself (`DeconstructReport` and its `Anomaly`/`Severity`/`UnknownTag`/
// `UnknownFieldType` findings) is gamut-ifd's too, shared with gamut-dng. The container's own
// read/write spine is not re-exported: it is gamut-ifd's to expose, and a caller that walks a TIFF
// structurally names that crate.
pub use gamut_ifd::{
    Anomaly, ByteOrder, Conflict, DataLabel, DeconstructReport, Field, FieldType, Ifd, Segment,
    SegmentReport, Severity, SharedSpan, SpanKind, SubIfd, UnknownFieldType, UnknownTag,
    UnknownValue, Value, Variant,
};
// The C2PA surface is gamut-ifd's — §A.3.6 and §18.5.5 are stated once, for this crate and
// `gamut-dng` alike — re-exported under the same names `gamut-dng` uses: the locator
// `c2pa_exclusions` (whose ranges `TiffEncodeReport` also carries) and the non-validating
// `c2pa_summary` report (issue #530), with the types both return.
pub use gamut_ifd::{
    C2PA_NOT_VALIDATED, C2paExclusions, C2paStoreSummary, C2paSummary, C2paUnreadEntry,
    C2paUnreadReason, c2pa_exclusions, c2pa_summary,
};
// The subsampling `TiffEncoder::with_jpeg_subsampling` takes, for the same reason.
pub use gamut_jpeg::ChromaSubsampling;
// The facade types named in the `metadata`-feature signatures, so a caller can spell
// `TiffMetadata::metadata` / `TiffEncoder::with_metadata` without a direct dependency.
#[cfg(feature = "metadata")]
pub use gamut_metadata::{EncodedMetadata, Metadata, MetadataBlock, MetadataSink, TypedMetadata};
pub use info::{ExtraSample, TiffInfo};
pub use metadata::{IFD0_EXIF_TAGS, MetadataNotice, TiffMetadata};

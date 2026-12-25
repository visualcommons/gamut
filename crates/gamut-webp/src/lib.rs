//! WebP image encoder and decoder — an intra-frame VP8/VP8L still-image bitstream wrapped in a
//! RIFF container.
//!
//! The public surface mirrors [`gamut-avif`](https://docs.rs/gamut-avif): a [`WebpEncoder`]
//! implementing [`gamut_core::EncodeImage`] and a [`WebpDecoder`] implementing
//! [`gamut_core::DecodeImage`].
//! The container layer is [`gamut_riff`]; the codec layer is the crate's private `vp8l`
//! (lossless, RFC 9649 §3) and `vp8` (lossy intra, RFC 6386) module trees, whose modules each cite
//! the spec section they implement. The implementation status and milestones are tracked in
//! `STATUS.md`.
//!
//! gamut is image-first, so only the intra/key-frame still-image subset of VP8 is in scope (no
//! inter-frame prediction, motion, or sequences). Both codecs are fully implemented, for
//! [`Rgb8`](gamut_core::Rgb8) and [`Rgba8`](gamut_core::Rgba8) input: **VP8L lossless**
//! (every transform, LZ77, the color cache, meta prefix codes) and **VP8 lossy** key-frame intra
//! (DC/V/H/TM and per-4×4 B_PRED prediction, the simple and normal loop filters, segmentation, 1/2/4/8
//! token partitions, and skip). Transparent lossy images use the extended (`VP8X`) container with an
//! `ALPH` alpha chunk. Every component is validated against libwebp as an oracle in both directions
//! (bit-exact at the YUV-plane level for lossy), plus a malformed-input robustness corpus.
//!
//! # Limitations
//!
//! The crate codes the single still image. Some container features are deliberately deferred or out
//! of scope (see `STATUS.md` for the full matrix):
//!
//! - **Unknown-chunk passthrough** — a chunk whose FourCC the container spec does not define is
//!   ignored on decode, as RFC 9649 §2.7.1.6 asks of readers. Preserving one across a
//!   decode→encode cycle is opt-in and takes two steps: read the [`Chunk`]s with
//!   [`gamut_riff::WebpLayout::parse`] and hand them back via
//!   [`WebpEncoder::with_unknown_chunks`], which refuses any FourCC
//!   [`gamut_riff::WebpChunkId`] classifies rather than emitting that chunk twice. The pixel API
//!   alone does not thread them through.
//! - **Animation** — `ANIM` / `ANMF` multi-frame sequences are out of scope under the image-first
//!   charter. Each frame is an independent key frame, but assembling them needs a non-trait API.
//! - **Lossy quality** — the `0..=100` quality maps onto the VP8 base quantizer along libwebp's
//!   curve, and spatial noise shaping ([`WebpConfig::sns_strength`]) spreads it over up to four
//!   macroblock segments exactly as libwebp does. Quality is a quantizer dial rather than a rate
//!   target; [`Effort`] tunes how hard the encoder looks within that dial, and from
//!   [`Effort::Default`] up it weighs every prediction mode's bits against its distortion as
//!   libwebp does. A rate target is opt-in on top of it: [`WebpConfig::target_size`] (a byte
//!   budget) or [`WebpConfig::target_psnr`] searches the quality over at most
//!   [`WebpConfig::passes`] whole encodes, as libwebp's `target_size` / `target_PSNR` / `pass` do.
//!   Sharp-YUV chroma ([`WebpConfig::chroma_downsampling`]) is opt-in.
//!   [`WebpConfig::with_lossy_preset`] sets the shaping and loop-filter knobs for a kind of image
//!   from a [`LossyPreset`], libwebp's `WebPConfigPreset` table; there is no dithering setting, so
//!   libwebp's dithering under its photo preset has no equivalent.
//! - **Lossless** — reproduces the input exactly, unless [`NearLossless`] preprocessing is
//!   configured (see below); the quality value is the search budget there, not a fidelity dial.
//!
//! # Compression effort and near-lossless
//!
//! [`WebpEncoder::with_effort`] takes an [`Effort`] — libwebp's `method` dial, `0..=6`, defaulting
//! to `4`. It applies to both codestreams, and higher rungs search harder. Lossless stays bit-exact
//! at every rung; lossy keeps its base quantizer, but rungs 4–6 trade distortion for rate, so at a
//! given quality they write a smaller file that usually also scores lower. On the lossless side the
//! rungs race candidate encodings — transform chain, palette ordering, colour-cache size, entropy
//! grouping, LZ77 depth — and keep the smallest; each rung's candidates are a superset of the rung
//! below's, so **output size is non-increasing in effort by construction**. Lossless
//! [`quality`](WebpConfig::quality) is the second dial libwebp ties to the same search: within a
//! rung it caps how deep each candidate's LZ77 parse goes and how far its colour-cache size strays,
//! so size is non-increasing in quality too. The default `75` races every candidate of the rung but
//! the refinements only a higher quality adds.
//! [`WebpConfig::with_lossless_preset`] sets both dials from a [`LosslessPreset`], libwebp's
//! `cwebp -z 0..=9` table. On the lossy side the rungs add 4×4 prediction search, then coefficient
//! probabilities derived from the coded frame and a measured skip probability, then (rung 4, the
//! default) libwebp's rate–distortion mode decision, and at rung 6 trellis quantization.
//!
//! Effort buys size with time. Measured on a 256×256 gradient: lossless takes ~7 ms at rung 0,
//! ~197 ms at the default rung 4 and ~390 ms at rung 6; lossy, on a 768×512
//! photograph, takes about three times as long at rung 4 as at rung 3. Rungs 0–2 are the escape
//! hatch when encode time matters more than bytes.
//!
//! [`WebpEncoder::with_threads`] spends a thread budget on that search — racing a `VP8L`
//! encode's candidate plans concurrently, and coding a transparent lossy image's `ALPH` plane
//! beside its colour — without changing a byte of the output. The default is one thread.
//!
//! [`WebpEncoder::with_near_lossless`] takes a [`NearLossless`] strength on libwebp's scale. It
//! rounds the source's colour channels to a coarser grid **before** lossless coding, so the coded
//! stream is still bit-exact — to that quantized image. Red, green and blue move by at most
//! [`NearLossless::max_deviation`]; alpha is never touched. Turning it on can never make a file
//! larger, because the encoder codes both ways and keeps the smaller.
//!
//! # Alpha quality
//!
//! A transparent lossy image stores its alpha losslessly at the default alpha quality `100`.
//! [`WebpEncoder::with_alpha_quality`] — libwebp's `alpha_quality` — trades that away below it:
//! the `ALPH` plane is reduced to fewer levels before it is filtered and coded, by a port of
//! libwebp's own level quantizer, so the decoded alpha is byte for byte the plane libwebp would
//! produce. See [`WebpConfig::alpha_quality`] for the level mapping and the size trade-off. A
//! lossless encode carries alpha inside its VP8L bitstream and keeps it bit-exact regardless.
//!
//! How the `ALPH` plane is stored is chosen too, without touching the decoded alpha:
//! [`WebpEncoder::with_alpha_filter`] (libwebp's `alpha_filtering`) picks which of the four
//! RFC 9649 pre-filters an [`AlphaFilter`] setting tries, and
//! [`WebpEncoder::with_alpha_compression`] (libwebp's `alpha_compression`) stores the plane raw
//! ([`AlphaCompression::Raw`]) instead of coding it through `VP8L`.
//!
//! On decode, alpha comes back straight, as WebP stores it;
//! [`WebpDecoder::with_premultiplied_output`] (libwebp's `MODE_rgbA`) premultiplies an
//! [`Rgba8`](gamut_core::Rgba8) decode through [`gamut_core::convert::premultiply_alpha`].
//!
//! # Scaled decode
//!
//! [`WebpDecoder::with_scaled_size`] decodes straight to a [`ScaledSize`] — libwebp's
//! `use_scaling`, the path libvips' `webpload` `scale` takes for thumbnails — through a port of
//! libwebp's rescaler, byte-identical to libwebp's scaled decode. The decode limits then bound the
//! output size rather than the file's.
//!
//! # Colour under transparent pixels
//!
//! The RGB of an `alpha = 0` pixel is invisible but still costs bits. [`WebpEncoder::with_exact`]
//! — libwebp's `exact` — chooses whether it is preserved or cleaned before coding. The default,
//! [`Exact::ByMode`], **cleans a lossy encode** (libwebp's default, by a port of its
//! `WebPCleanupTransparentArea`) and **preserves a lossless one**, so lossless stays bit-exact
//! including the invisible colour; [`Exact::Clean`] cleans lossless too (transparent black, then a
//! zero predictor residual, as libwebp does), and [`Exact::Preserve`] keeps it in lossy. Pixels
//! with `alpha > 0` are never touched.
//!
//! # Embedded metadata
//!
//! The three metadata chunks the container defines round-trip **verbatim**: an ICC colour profile
//! (`ICCP`) plus Exif and XMP metadata (`EXIF` / `XMP `). [`WebpEncoder::with_icc_profile`],
//! [`WebpEncoder::with_exif`], and [`WebpEncoder::with_xmp`] embed them — promoting a simple file to
//! the extended (`VP8X`) format, setting the matching feature flags, and emitting the chunks in the
//! spec's canonical order — and [`WebpDecoder::metadata`] reads them back out of any WebP file, as
//! a [`RawMetadata`], without decoding pixels. Payloads are never parsed or reserialized here, so
//! they can be borrowed straight into `gamut-metadata`'s `MetadataBlock` (the still-image
//! [`gamut_core`] traits carry no metadata channel, which is why this is a separate entry point
//! rather than a decode result field).
//!
//! With the optional **`metadata`** Cargo feature the same payloads are wired to the facade's typed
//! models: the facade's `TypedMetadata` reads a [`RawMetadata`] into a unified `Metadata`, and
//! [`WebpEncoder`] is a `MetadataSink`, whose `with_metadata` / `with_encoded_metadata` embed one by
//! routing each carrier to the raw setters above. The feature is off by default; the dependency
//! direction stays `gamut-webp → gamut-metadata`.
//!
//! # C2PA manifest stores
//!
//! A C2PA manifest store rides in a `C2PA` chunk (C2PA 2.4 §A.3.7), carried as opaquely as the three
//! chunks above: gamut never builds, hashes, signs or validates one. [`WebpEncoder::with_c2pa`]
//! embeds a finished store and [`WebpEncoder::with_c2pa_reserved`] leaves room for one that cannot
//! exist yet, because its hard binding digests the finished file. Either way the chunk goes last —
//! §A.3.7 requires it as the last sub-chunk of the `RIFF`/`WEBP` form, behind even the preserved
//! unknown chunks — and no `VP8X` feature flag advertises it, RFC 9649 §2.5 defining no C2PA bit.
//!
//! [`WebpEncoder::encode_with_report`] reports the chunk's byte range in the file it wrote, and
//! [`c2pa_span`] recovers that range from any WebP file. The range is the chunk's whole span, which
//! overlaps the chunk header that C2PA 2.4 §18.5.1 keeps out of a `c2pa.hash.data` exclusion — see
//! [`c2pa_span`] for that open conflict; the store's own bytes are `start + 8..end` of it, and
//! [`c2pa_summary`] reports every `C2PA` chunk with its store's range.
//!
//! A file carries **exactly one** store, and that is enforced rather than assumed: the `C2PA` chunk
//! is refused by [`WebpEncoder::with_unknown_chunks`], never emitted among the preserved chunks by
//! [`gamut_riff::write_extended_preserving`], and `encode_with_report` reads the store back out of
//! its own output and refuses to report a range that does not cover the configured bytes. Without
//! that, a stale `C2PA` chunk carried forward from a reader that did not recognise it would be
//! written first, win every "first chunk of its kind" rule, and be the one a signer excluded.
//!
//! # Pluggable codestream backends
//!
//! The RIFF container and the coded picture are separable: one trait pair —
//! [`WebpCodestreamDecoder`] / [`WebpCodestreamEncoder`], discriminated by [`WebpCodestream`] —
//! routes a raw `VP8 ` / `VP8L` chunk payload to a hardware or alternate software codec, added with
//! [`WebpDecoder::with_backend`] / [`WebpEncoder::with_backend`]. Backends are tried in the order
//! they are added; returning `false` from `supports` is the only way to decline, and a backend
//! that accepts a job and then fails returns its error to the caller unchanged. The crate's own
//! `vp8`/`vp8l` implementations are the implicit tails, so the default behaviour is unchanged.
//! Backends written against the shared [`gamut_codec_abi`] seam (issue #241) plug in through
//! [`AbiWebpDecoder`] / [`AbiWebpEncoder`], which name the two codestreams [`VP8_CODEC_ID`] and
//! [`VP8L_CODEC_ID`].
//!
//! The effort hint rides the typed seam ([`WebpEncodeRequest::effort`]) but deliberately does not
//! cross the codec ABI: it cannot change what a codestream decodes to, so a backend that ignores it
//! is still correct. Near-lossless is applied host-side before dispatch, so a backend simply
//! receives already-quantized pixels.
#![forbid(unsafe_code)]

// Compiles README.md's code blocks as doctests; exists only while rustdoc collects them.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

mod alpha;
mod backend;
mod config;
mod decoder;
mod encoder;
mod metadata;
mod parallel;
mod rate;
mod rescale;
mod transparent;
mod vp8;
mod vp8l;

pub use backend::{
    AbiWebpDecoder, AbiWebpEncoder, DecodedWebp, VP8_CODEC_ID, VP8L_CODEC_ID, Vp8Planes,
    WebpCodestream, WebpCodestreamDecoder, WebpCodestreamEncoder, WebpEncodeRequest, WebpRasterRef,
    WebpStreamInfo,
};
pub use config::{
    AlphaCompression, AlphaFilter, Effort, Exact, LosslessPreset, LossyPreset, NearLossless, Psnr,
    WebpConfig, WebpMode,
};
pub use decoder::WebpDecoder;
pub use encoder::{WebpEncodeReport, WebpEncoder};
// The shared vocabulary types this crate's signatures take and return, so a caller needs no direct
// dependency on gamut-color, gamut-core or gamut-riff to name them.
pub use gamut_color::{ChromaDownsampling, ChromaUpsampling, Planar8};
pub use gamut_core::{DecodeLimits, Dimensions, RawMetadata};
// The facade types named in the `metadata`-feature surface, so a caller can spell
// `WebpEncoder::with_metadata` and read a `RawMetadata` as a `Metadata` without a direct
// dependency, and the two traits those methods belong to.
#[cfg(feature = "metadata")]
pub use gamut_metadata::{EncodedMetadata, Metadata, MetadataSink, TypedMetadata};
pub use gamut_riff::Chunk;
pub use metadata::{
    C2PA_NOT_VALIDATED, C2paChunkPosition, C2paStoreSummary, C2paSummary, C2paUnreadChunk,
    c2pa_span, c2pa_summary,
};
pub use rescale::ScaledSize;

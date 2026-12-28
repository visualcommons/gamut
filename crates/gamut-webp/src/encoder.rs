//! The public WebP encoder: orchestrates color handling, the VP8/VP8L bitstream, and the RIFF
//! container, mirroring the shape of [`gamut_avif::AvifEncoder`](https://docs.rs/gamut-avif).
//!
//! Both the lossless **VP8L** path (see [`crate::vp8l::encoder`]) and the lossy **VP8** path are
//! implemented, via the [`EncodeImage<Rgb8>`](gamut_core::EncodeImage) and `EncodeImage<Rgba8>`
//! impls; transparent lossy images use the extended (`VP8X`) format with an `ALPH` alpha chunk
//! (raw or VP8L-compressed, whichever is smaller, searched at the configured effort and alpha
//! filter, or raw only under [`AlphaCompression::Raw`](crate::AlphaCompression::Raw); lossless at
//! the default alpha quality `100`, level-reduced first below it), as does any image carrying
//! embedded metadata.

use core::num::NonZeroUsize;
use core::ops::Range;
use std::fmt;
use std::sync::{Arc, Mutex};

use gamut_color::{ChromaDownsampling, ColorRange, Planar8};
use gamut_core::{Dimensions, EncodeImage, Error, ImageRef, Pixel, Result, Rgb8, Rgba8};
use gamut_riff::{
    Chunk, FourCc, MetadataChunks, Vp8xHeader, WebpChunkId, write_extended_preserving,
    write_simple_lossless, write_simple_lossy,
};

use crate::alpha::{self, AlphSettings};
use crate::backend::{
    EncoderRegistry, Vp8Planes, WebpCodestream, WebpCodestreamEncoder, WebpEncodeRequest,
    WebpRasterRef, encode_with_backends,
};
use crate::config::{
    AlphaCompression, AlphaFilter, Effort, Exact, NearLossless, Psnr, WebpConfig, WebpMode,
};
use crate::parallel;
use crate::rate::{self, Goal};
use crate::transparent::{cleanup_yuva, clear_transparent_argb};
use crate::vp8::frame::{EncodeOptions, Sns, decode_frame, encode_frame_filtered};
use crate::vp8l::encoder::encode as encode_vp8l;
use crate::vp8l::near_lossless::Allowance;
use crate::vp8l::transform::make_argb;

/// Whether `fourcc` names a chunk that is genuinely *unknown* — the only kind
/// [`WebpEncoder::with_unknown_chunks`] carries through.
///
/// The classification is `gamut-riff`'s and is **asked for, not restated**: [`WebpChunkId::from`]
/// knows every chunk the WebP container defines (RFC 9649 §2.5-§2.7) plus the `C2PA` chunk of
/// C2PA 2.4 §A.3.7, and each of those is one this crate writes itself — from a dedicated setter, or
/// from the image. A hand-written list of them is a copy of that table that drifts the moment
/// `gamut-riff` recognises one more, which is exactly what happened: an eight-name list omitted
/// `ANIM` and `ANMF`, so an animation chunk was accepted and produced a file
/// [`gamut_riff::WebpLayout::parse`] then rejected as out of order.
fn is_unknown_chunk(fourcc: FourCc) -> bool {
    matches!(WebpChunkId::from(fourcc), WebpChunkId::Unknown(_))
}

/// Narrows a C2PA reservation to the `uint32` a RIFF chunk's size field holds (RFC 9649 §2.3).
///
/// Split out of [`WebpEncoder::with_c2pa_reserved`] so the limit can be tested without allocating
/// the 4 GiB it would take to reach it — the same reason `gamut-riff`'s writer splits out its own
/// `chunk_size_field`.
fn reservation_len(len: usize) -> Result<u32> {
    u32::try_from(len).map_err(|_| {
        Error::unsupported(
            env!("CARGO_PKG_NAME"),
            "WebP: C2PA reservation exceeds the uint32 chunk size field",
        )
    })
}

/// The share of a `threads` budget a lossy encode's `ALPH` payload is coded on, beside the colour
/// on the calling thread — every thread but that one — or `None` when the budget is the calling
/// thread alone and nothing is spawned.
///
/// The colour gets one thread because that is all the VP8 coder uses. The `ALPH` plane spends its
/// share racing each `VP8L` encode's candidate plans, so the encode as a whole never runs more
/// than `threads` at once.
fn alpha_share(threads: NonZeroUsize) -> Option<NonZeroUsize> {
    NonZeroUsize::new(threads.get() - 1)
}

/// What the colour half of a lossy encode hands back: the coded `VP8 ` payload when there is no
/// rate target, or else the planes the search codes at each of its qualities, with its target.
enum LossyColour {
    /// The payload coded once at the configured quality.
    Coded(Vec<u8>),
    /// The planes and target of a [`rate::search`].
    Search(Vp8Planes, Goal),
}

/// Encodes 8-bit RGB images to WebP.
///
/// Construct with [`WebpEncoder::new`] (lossless), [`WebpEncoder::lossless`], or
/// [`WebpEncoder::lossy`], then encode via the [`EncodeImage`](gamut_core::EncodeImage) trait.
///
/// Embedded metadata is attached with [`with_exif`](Self::with_exif) / [`with_xmp`](Self::with_xmp)
/// / [`with_icc_profile`](Self::with_icc_profile), which promote the output to the extended (`VP8X`)
/// format automatically. A C2PA manifest store is attached with [`with_c2pa`](Self::with_c2pa) or
/// reserved with [`with_c2pa_reserved`](Self::with_c2pa_reserved), and
/// [`encode_with_report`](Self::encode_with_report) reports where in the finished file it landed.
///
/// The codestream itself may be produced by a pluggable backend added with
/// [`with_backend`](Self::with_backend); with none added (the default) the crate's own
/// `vp8`/`vp8l` encoders run. See the crate docs for the fallback contract.
#[derive(Clone, Default)]
pub struct WebpEncoder {
    /// Encoder configuration (mode + quality).
    config: WebpConfig,
    /// The `EXIF` chunk payload to embed, verbatim.
    exif: Option<Vec<u8>>,
    /// The `XMP ` chunk payload to embed, verbatim.
    xmp: Option<Vec<u8>>,
    /// The `ICCP` chunk payload (ICC colour profile) to embed, verbatim.
    icc: Option<Vec<u8>>,
    /// The `C2PA` chunk payload — a C2PA manifest store, or a reservation of zero bytes to be
    /// filled in once it has been computed over the finished file.
    c2pa: Option<Vec<u8>>,
    /// Unknown chunks to re-emit after the metadata, in the order given (RFC 9649 §2.7.1.6).
    unknown: Vec<(FourCc, Vec<u8>)>,
    /// Pluggable codestream encoders, tried in push order ahead of the built-in tails.
    backends: EncoderRegistry,
}

impl fmt::Debug for WebpEncoder {
    /// Renders the config plus the metadata payloads' byte lengths and the number of installed
    /// backends (a backend need not be `Debug`).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebpEncoder")
            .field("config", &self.config)
            .field("exif", &self.exif.as_ref().map(Vec::len))
            .field("xmp", &self.xmp.as_ref().map(Vec::len))
            .field("icc", &self.icc.as_ref().map(Vec::len))
            .field("c2pa", &self.c2pa.as_ref().map(Vec::len))
            .field("backends", &self.backends.len())
            .finish()
    }
}

impl WebpEncoder {
    /// Creates an encoder with the default configuration (lossless VP8L).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an encoder that produces a lossless VP8L bitstream (the default mode).
    #[must_use]
    pub fn lossless() -> Self {
        Self::default()
    }

    /// Creates an encoder that produces a lossy VP8 bitstream at the given `quality` (`0..=100`).
    #[must_use]
    pub fn lossy(quality: u8) -> Self {
        Self::from_config(WebpConfig {
            mode: WebpMode::Lossy,
            quality,
            ..WebpConfig::default()
        })
    }

    /// Creates an encoder with every knob [`WebpConfig`] holds — mode, quality, effort,
    /// near-lossless strength, alpha quality and [`Exact`] — and no metadata or backends. The
    /// inverse of [`config`](Self::config).
    #[must_use]
    pub fn from_config(config: WebpConfig) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    /// Embeds Exif metadata as an `EXIF` chunk (RFC 9649 §2.7.3), promoting the output to the
    /// extended (`VP8X`) format and setting the Exif feature flag.
    ///
    /// `exif` is stored **verbatim**: a WebP `EXIF` chunk carries the bare payload — unlike a JPEG
    /// APP1 segment, there is no `"Exif\0\0"` signature to add or strip — so [`WebpDecoder::metadata`](crate::WebpDecoder::metadata)
    /// reads back exactly these bytes. Calling this twice keeps the last payload.
    #[must_use]
    pub fn with_exif(mut self, exif: &[u8]) -> Self {
        self.exif = Some(exif.to_vec());
        self
    }

    /// Embeds an XMP packet as an `XMP ` chunk (RFC 9649 §2.7.3), promoting the output to the
    /// extended (`VP8X`) format and setting the XMP feature flag.
    ///
    /// Takes bytes rather than `&str` because a packet may open with a BOM. The payload is stored
    /// verbatim, so [`WebpDecoder::metadata`](crate::WebpDecoder::metadata) reads back exactly these bytes. Calling this twice keeps the
    /// last payload.
    #[must_use]
    pub fn with_xmp(mut self, xmp: &[u8]) -> Self {
        self.xmp = Some(xmp.to_vec());
        self
    }

    /// Embeds an ICC colour profile as an `ICCP` chunk (RFC 9649 §2.7.2), promoting the output to
    /// the extended (`VP8X`) format and setting the ICC feature flag.
    ///
    /// The profile is stored verbatim and placed before the image data, as the spec requires, so
    /// [`WebpDecoder::metadata`](crate::WebpDecoder::metadata) reads back exactly these bytes. With no profile embedded, readers assume
    /// sRGB. Calling this twice keeps the last payload.
    ///
    /// If this crate has another major version, this method will be renamed `with_icc`.
    #[must_use]
    pub fn with_icc_profile(mut self, profile: &[u8]) -> Self {
        self.icc = Some(profile.to_vec());
        self
    }

    /// Embeds a C2PA manifest store as a `C2PA` chunk (C2PA 2.4 §A.3.7), promoting the output to
    /// the extended (`VP8X`) format.
    ///
    /// The store is written **verbatim** and placed as the last sub-chunk of the `RIFF`/`WEBP` form,
    /// which is where §A.3.7 requires it — behind `EXIF`, `XMP ` and any chunk passed to
    /// [`with_unknown_chunks`](Self::with_unknown_chunks). No `VP8X` feature flag advertises it:
    /// RFC 9649 §2.5 defines no C2PA bit, so presence is decided by the chunk alone.
    ///
    /// gamut carries the store; it does not build, hash, sign or validate one — that is a C2PA
    /// implementation's job (`c2pa-rs`). Use [`encode_with_report`](Self::encode_with_report) to
    /// learn the byte range the store's chunk occupies — the exclusion range for a `c2pa.hash.data`
    /// assertion, subject to the §18.5.1 caveat [`WebpEncodeReport::c2pa`] states.
    ///
    /// The last of [`with_c2pa`](Self::with_c2pa) / [`with_c2pa_reserved`](Self::with_c2pa_reserved)
    /// wins; a file carries exactly one store.
    #[must_use]
    pub fn with_c2pa(mut self, store: &[u8]) -> Self {
        self.c2pa = Some(store.to_vec());
        self
    }

    /// Reserves `len` zero bytes for a C2PA manifest store not yet computed.
    ///
    /// A store cannot be handed to the encoder complete, because its hard binding digests the
    /// finished file (C2PA 2.4 §15.12.1.1) — which does not exist until the encoder has run. The
    /// reserve-then-fill flow is three steps:
    ///
    /// 1. encode with the reservation, through
    ///    [`encode_with_report`](Self::encode_with_report), and keep the reported range;
    /// 2. hash the returned file with that **whole** range excluded, and build the store;
    /// 3. encode again with [`with_c2pa`](Self::with_c2pa) and a store of the **same length**, which
    ///    reproduces the same file with the reserved bytes replaced.
    ///
    /// The reservation is `len` bytes exactly — no slack is added — so ask for what the signer says
    /// it needs. A store of any other length would change the RIFF *File Size* field at bytes `4..8`,
    /// which lies outside the reported range and so is hashed, invalidating the hash — which is why
    /// step 3 must match the length rather than merely fit inside it.
    ///
    /// No upper bound is imposed beyond what the container can express: a signer's `reserve_size` is
    /// its own business, and neither `gamut-avif` nor `gamut-png` caps one either.
    ///
    /// The last of [`with_c2pa`](Self::with_c2pa) / [`with_c2pa_reserved`](Self::with_c2pa_reserved)
    /// wins; a file carries exactly one store.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error if `len`
    /// exceeds the `uint32` a RIFF chunk's
    /// size field holds (RFC 9649 §2.3) — the same limit
    /// [`gamut_riff::RiffWriter::write_chunk`] enforces, checked here so the reservation is refused
    /// rather than allocated: `vec![0; len]` panics on a `len` no allocator could serve, and a
    /// library path must return a typed error instead.
    pub fn with_c2pa_reserved(mut self, len: usize) -> Result<Self> {
        reservation_len(len)?;
        self.c2pa = Some(vec![0; len]);
        Ok(self)
    }

    /// Sets the compression [`Effort`] — libwebp's `method` dial, `0..=6`.
    ///
    /// Applies to both modes. Higher effort spends more time searching for a smaller file. A
    /// lossless encode stays bit-exact; at a given [`quality`](WebpConfig::quality) a lossy one
    /// trades distortion for rate from level 4 up (see [`Effort`]). Calling this twice keeps the
    /// last value.
    #[must_use]
    pub fn with_effort(mut self, effort: Effort) -> Self {
        self.config.effort = effort;
        self
    }

    /// Sets (or, with `None`, clears) the near-lossless strength.
    ///
    /// Applies to [`WebpMode::Lossless`] only; a lossy encoder ignores it. The coded stream stays a
    /// conformant VP8L stream of an image whose colour has been quantized to code smaller. Red,
    /// green and blue move by at most [`NearLossless::max_deviation`]; **alpha is never touched**.
    /// Calling this twice keeps the last value.
    #[must_use]
    pub fn with_near_lossless(mut self, near_lossless: Option<NearLossless>) -> Self {
        self.config.near_lossless = near_lossless;
        self
    }

    /// Sets the alpha quality, `0..=100` — libwebp's `alpha_quality` (see
    /// [`WebpConfig::alpha_quality`]). The default `100` stores alpha losslessly; below it a
    /// transparent lossy encode level-reduces its `ALPH` plane first, trading alpha precision for
    /// size. Applies to [`WebpMode::Lossy`] only; a lossless encode keeps alpha bit-exact.
    /// Calling this twice keeps the last value.
    #[must_use]
    pub fn with_alpha_quality(mut self, alpha_quality: u8) -> Self {
        self.config.alpha_quality = alpha_quality;
        self
    }

    /// Sets which pre-filters a transparent lossy encode's `ALPH` plane tries — libwebp's
    /// `alpha_filtering` (see [`AlphaFilter`] for what each setting tries). The default
    /// [`AlphaFilter::ByEffort`] lets the [`Effort`] ladder choose. The decoded alpha is the same
    /// under every setting; only the payload size and the encode time move. Applies to
    /// [`WebpMode::Lossy`] only. Calling this twice keeps the last value.
    #[must_use]
    pub fn with_alpha_filter(mut self, filter: AlphaFilter) -> Self {
        self.config.alpha_filter = filter;
        self
    }

    /// Sets how a transparent lossy encode stores its `ALPH` plane — libwebp's
    /// `alpha_compression`. The default [`AlphaCompression::Lossless`] codes it through `VP8L`;
    /// [`AlphaCompression::Raw`] stores the filtered bytes as they are. Either way the decoded
    /// alpha is exact (at the default [`alpha_quality`](WebpConfig::alpha_quality)). Applies to
    /// [`WebpMode::Lossy`] only. Calling this twice keeps the last value.
    #[must_use]
    pub fn with_alpha_compression(mut self, compression: AlphaCompression) -> Self {
        self.config.alpha_compression = compression;
        self
    }

    /// Sets whether the colour under fully transparent pixels is preserved or cleaned before
    /// coding — libwebp's `exact` (see [`Exact`]). The default [`Exact::ByMode`] cleans a lossy
    /// encode and preserves a lossless one; pixels with `alpha > 0` are never touched.
    #[must_use]
    pub fn with_exact(mut self, exact: Exact) -> Self {
        self.config.exact = exact;
        self
    }

    /// Sets how a lossy encode derives 4:2:0 chroma from RGB: the default
    /// [`ChromaDownsampling::Box`] average, or [`ChromaDownsampling::Sharp`] — libwebp's
    /// sharp-YUV (`cwebp -sharp_yuv`), which keeps sharp colour edges free of chroma halos at
    /// several times the conversion cost. See
    /// [`WebpConfig::chroma_downsampling`](crate::WebpConfig::chroma_downsampling). A lossless
    /// encode ignores it. Calling this twice keeps the last value.
    #[must_use]
    pub fn with_chroma_downsampling(mut self, downsampling: ChromaDownsampling) -> Self {
        self.config.chroma_downsampling = downsampling;
        self
    }

    /// Sets the spatial-noise-shaping strength, `0..=100` (libwebp's `sns_strength`, cwebp's
    /// `-sns`): how far a lossy encode moves each of its up to four macroblock segments'
    /// quantizers from the quality's base. See
    /// [`WebpConfig::sns_strength`](crate::WebpConfig::sns_strength). Values above `100` behave
    /// as `100`. A lossless encode ignores it. Calling this twice keeps the last value.
    #[must_use]
    pub fn with_sns_strength(mut self, strength: u8) -> Self {
        self.config.sns_strength = strength;
        self
    }

    /// Sets the loop-filter strength, `0..=100` (libwebp's `filter_strength`, cwebp's `-f`,
    /// default `60`); `0` turns the loop filter off, unless
    /// [`with_autofilter`](Self::with_autofilter) turns it back on. See
    /// [`WebpConfig::filter_strength`](crate::WebpConfig::filter_strength). Values above `100`
    /// behave as `100`. A lossless encode ignores it. Calling this twice keeps the last value.
    #[must_use]
    pub fn with_filter_strength(mut self, strength: u8) -> Self {
        self.config.filter_strength = strength;
        self
    }

    /// Sets the loop-filter sharpness, `0..=7` (libwebp's `filter_sharpness`, cwebp's
    /// `-sharpness`, default `0`). See
    /// [`WebpConfig::filter_sharpness`](crate::WebpConfig::filter_sharpness). Values above `7`
    /// behave as `7`. A lossless encode ignores it. Calling this twice keeps the last value.
    #[must_use]
    pub fn with_filter_sharpness(mut self, sharpness: u8) -> Self {
        self.config.filter_sharpness = sharpness;
        self
    }

    /// Sets the most segments a lossy frame's macroblocks are split into, `1..=4` (libwebp's
    /// `segments`, cwebp's `-segments`, default `4`). See
    /// [`WebpConfig::segments`](crate::WebpConfig::segments). `0` behaves as `1` and values above
    /// `4` as `4`. A lossless encode ignores it. Calling this twice keeps the last value.
    #[must_use]
    pub fn with_segments(mut self, segments: u8) -> Self {
        self.config.segments = segments;
        self
    }

    /// Turns the loop-filter level search on or off (libwebp's `autofilter`, cwebp's `-af`,
    /// libvips' `smart_deblock`; default off): a lossy encode then picks each segment's level by
    /// measuring the filtered frame against the source, never measuring worse than the derived
    /// levels.
    /// See [`WebpConfig::autofilter`](crate::WebpConfig::autofilter). A lossless encode ignores
    /// it. Calling this twice keeps the last value.
    #[must_use]
    pub fn with_autofilter(mut self, autofilter: bool) -> Self {
        self.config.autofilter = autofilter;
        self
    }

    /// Sets (or, with `None`, clears) a byte budget for the whole file — libwebp's `target_size`
    /// (cwebp's `-size`). A lossy encode then searches its quality over at most
    /// [`passes`](WebpConfig::passes) encodes for the largest file that fits; see
    /// [`WebpConfig::target_size`]. A lossless encode ignores it. Calling this twice keeps the
    /// last value.
    #[must_use]
    pub fn with_target_size(mut self, bytes: Option<u32>) -> Self {
        self.config.target_size = bytes;
        self
    }

    /// Sets (or, with `None`, clears) a PSNR target — libwebp's `target_PSNR` (cwebp's `-psnr`).
    /// A lossy encode then searches its quality over at most [`passes`](WebpConfig::passes)
    /// encodes for the smallest file that reaches it; see [`WebpConfig::target_psnr`]. Ignored
    /// when a [`target_size`](Self::with_target_size) is set, and by a lossless encode. Calling
    /// this twice keeps the last value.
    #[must_use]
    pub fn with_target_psnr(mut self, psnr: Option<Psnr>) -> Self {
        self.config.target_psnr = psnr;
        self
    }

    /// Sets the most encodes a rate-target search may run — libwebp's `pass`, libvips' `passes`
    /// (default `3`; `0` behaves as `1`). See [`WebpConfig::passes`]. Without a target it is
    /// unused. Calling this twice keeps the last value.
    #[must_use]
    pub fn with_passes(mut self, passes: u8) -> Self {
        self.config.passes = passes;
        self
    }

    /// Caps the threads an encode may use at `threads` — the workspace's thread type, as
    /// [`gamut_avif::AvifEncoder::with_threads`](https://docs.rs/gamut-avif) takes it, so
    /// [`std::thread::available_parallelism`] passes straight in for every core the machine
    /// reports. libwebp's `thread_level` is the on/off form of the same knob. The default is one:
    /// an encoder without this call spawns no thread.
    ///
    /// **The output does not depend on it.** Every thread count codes exactly the bytes one thread
    /// does, so this is purely a time-for-memory control. What runs in parallel:
    ///
    /// - A `VP8L` encode — a lossless image, and each lossless-compressed `ALPH` candidate — races
    ///   its effort rung's candidate plans (transform chain, palette order, colour cache, grouping,
    ///   LZ77 parse) up to `threads` at a time, and compares them in the order one thread does.
    ///   This is libwebp's own use of threads in a lossless encode, which tries its candidate
    ///   configurations concurrently.
    /// - A transparent lossy encode codes its `ALPH` plane on a scoped thread, on the rest of the
    ///   budget, while the colour is converted and coded on the calling thread — as libwebp codes
    ///   alpha in a worker beside the colour. With a [rate target](Self::with_target_size), the
    ///   search's passes start once the `ALPH` payload they measure is ready.
    ///
    /// A lossy `VP8` frame is coded on one thread, so an opaque lossy encode does not get faster.
    /// Each concurrent candidate holds its own coded copy of the image, so peak memory grows with
    /// the count. A thread the platform refuses to spawn has its work done on the calling thread
    /// instead: running out of threads costs time, never the encode, which is also how a `wasm32`
    /// target without threads runs everything serially. A [backend](Self::with_backend) always
    /// runs on the calling thread. Calling this twice keeps the last value.
    #[must_use]
    pub fn with_threads(mut self, threads: NonZeroUsize) -> Self {
        self.config.threads = threads;
        self
    }

    /// Encodes the lossless codestream, near-lossless when configured.
    ///
    /// With a strength set, the image is coded **both ways** and the smaller result kept. That
    /// guard exists because quantization is not unconditionally a win: a gentle setting can shift
    /// every value without meaningfully shrinking the residual alphabet, costing a few bytes rather
    /// than saving them. Keeping the smaller makes the knob monotone from the caller's point of
    /// view — turning it on can never inflate a file — at the cost of one extra encode on a path
    /// that is opt-in anyway.
    ///
    /// A pluggable codestream backend receives already-rounded pixels and needs no knob of its own.
    /// The built-in encoder builds its palette from those too, since rounding is precisely what can
    /// drop an image under the 256-colour threshold and make the palette path available.
    fn encode_lossless(&self, argb: &[u32], dims: Dimensions) -> Result<Vec<u8>> {
        let exact = self.encode_vp8l_codestream(argb, dims, None)?;
        let Some(strength) = self.config.near_lossless else {
            return Ok(exact);
        };
        let allowance = Allowance::new(argb, dims, strength.bits());
        let candidate = self.encode_vp8l_codestream(argb, dims, Some(&allowance))?;
        // The container pads a chunk to an even length, so a lone byte saved makes no smaller file.
        let padded = |payload: &[u8]| payload.len().next_multiple_of(2);
        Ok(if padded(&candidate) < padded(&exact) {
            candidate
        } else {
            exact
        })
    }

    /// Re-emits `chunks` whose FourCC the container spec does not define, after the metadata and in
    /// the order given — what RFC 9649 §2.7.1.6 asks of writers: "writers SHOULD preserve them in
    /// their original order".
    ///
    /// Pair with [`gamut_riff::WebpLayout::parse`], whose `unknown` field yields exactly this list
    /// from a file that was read, to carry an application's private chunks through a
    /// decode/re-encode cycle instead of dropping them. Any unknown chunk promotes the output to
    /// the extended (`VP8X`) format, since only that format has a place to put one. Calling this
    /// twice keeps the last list.
    ///
    /// This is the only setter that takes a FourCC from the caller rather than just a payload, so it
    /// is the only one with an invalid input to reject — which is why it is fallible where the rest
    /// of the builder is not.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `chunks` names any chunk the WebP
    /// container defines (RFC 9649 §2.5-§2.7) or the `C2PA` chunk of C2PA 2.4 §A.3.7 — that is,
    /// anything [`gamut_riff::WebpChunkId`] classifies as something other than
    /// [`Unknown`](gamut_riff::WebpChunkId::Unknown). Each is written by this crate itself, from a
    /// dedicated setter or from the image, so passing one through would emit it twice and the
    /// pass-through copy would win: `gamut-riff`'s readers take the *first* of a repeated chunk. The
    /// error names the offending FourCC in its detail, escaping any non-printable byte.
    /// Use [`with_icc_profile`](Self::with_icc_profile), [`with_exif`](Self::with_exif),
    /// [`with_xmp`](Self::with_xmp) or [`with_c2pa`](Self::with_c2pa) instead.
    pub fn with_unknown_chunks(mut self, chunks: &[Chunk<'_>]) -> Result<Self> {
        if let Some(chunk) = chunks.iter().find(|chunk| !is_unknown_chunk(chunk.fourcc)) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "WebP: this chunk is written by the encoder itself and cannot be passed through as \
                 an unknown chunk",
            )
            .with_detail(format!("{}", chunk.fourcc)));
        }
        self.unknown = chunks
            .iter()
            .map(|chunk| (chunk.fourcc, chunk.payload.to_vec()))
            .collect();
        Ok(self)
    }

    /// Adds a codestream encoder backend, returning the updated encoder so calls chain.
    ///
    /// Backends are tried in the order they are added, ahead of the built-in `vp8`/`vp8l`
    /// encoders, which remain the implicit tails and cannot be removed. A backend declines a job
    /// by returning `false` from [`supports`](WebpCodestreamEncoder::supports); once it accepts,
    /// its error propagates unchanged and no other encoder is tried.
    ///
    /// A backend is told the quality and the effort. A lossy encode with a noise-shaping, segment or
    /// loop-filter setting changed from its default, a [`LossyPreset`](crate::LossyPreset) included,
    /// skips the backends and uses the built-in encoder, because a [`WebpEncodeRequest`] cannot carry
    /// those settings.
    ///
    /// Cloning a `WebpEncoder` copies its backend list: the clone shares the backend instances
    /// already added (the same objects, and the same interior state), but a backend added to one
    /// afterwards is not seen by the other.
    #[must_use]
    pub fn with_backend(mut self, backend: impl WebpCodestreamEncoder + Send + 'static) -> Self {
        self.backends.push(Arc::new(Mutex::new(backend)));
        self
    }

    /// Encodes the lossless codestream for `argb`, via a backend when one accepts, else the
    /// built-in VP8L encoder. A backend is given the rounded image of a near-lossless `allowance`;
    /// the built-in encoder takes the allowance itself, to spend inside its predictor.
    fn encode_vp8l_codestream(
        &self,
        argb: &[u32],
        dims: Dimensions,
        allowance: Option<&Allowance>,
    ) -> Result<Vec<u8>> {
        let req = WebpEncodeRequest::new(WebpCodestream::Vp8l, dims, self.config.quality)
            .with_effort(self.config.effort);
        let raster = WebpRasterRef::Argb {
            dimensions: dims,
            pixels: allowance.map_or(argb, |allowance| &allowance.rounded),
        };
        match encode_with_backends(&self.backends, &req, &raster)? {
            Some(payload) => Ok(payload),
            None => encode_vp8l(
                argb,
                dims,
                self.config.effort,
                self.config.quality,
                self.config.threads,
                // Cleaning also zeroes the predictor's colour residual under `alpha = 0`, as
                // libwebp's `exact = 0` does on top of its host-side clear. A pushed backend gets
                // only the host-side clear, already applied to `argb`.
                self.config.exact.preserves(self.config.mode),
                allowance,
            ),
        }
    }

    /// The rate target a lossy encode searches for, if any: a byte budget takes precedence over a
    /// PSNR target, as in libwebp.
    fn goal(&self) -> Option<Goal> {
        match (self.config.target_size, self.config.target_psnr) {
            (Some(bytes), _) => Some(Goal::Size(bytes)),
            (None, psnr) => psnr.map(|psnr| Goal::Psnr(psnr.db())),
        }
    }

    /// Encodes the lossy file for the RGB image `rgb`: converts it to the planes VP8 codes, codes
    /// them, and wraps the `VP8 ` payload — with an `ALPH` chunk coded from `alpha` when that is
    /// `Some` — into the finished file. `clean_under` is [`vp8_planes`](Self::vp8_planes)'.
    ///
    /// With no [`target_size`](WebpConfig::target_size) or [`target_psnr`](WebpConfig::target_psnr)
    /// that is one encode at the configured quality. With one, it is the bounded quality search of
    /// [`rate::search`], each pass a whole encode and wrap, so a size budget is measured on the
    /// finished file.
    ///
    /// The `ALPH` payload does not depend on the colour, so it is coded once, beside the colour
    /// ([`alph_beside`](Self::alph_beside)): with a thread to spare, on its own thread while this
    /// one converts the planes and — without a target — codes them. A rate search needs the
    /// payload's size for every pass, so its passes wait for it.
    fn encode_lossy_file(
        &self,
        rgb: ImageRef<'_, Rgb8>,
        clean_under: Option<&[u8]>,
        alpha: Option<&[u8]>,
    ) -> Result<Vec<u8>> {
        let dims = rgb.dimensions();
        let colour = || -> Result<LossyColour> {
            let yuv = self.vp8_planes(rgb, clean_under)?;
            Ok(match self.goal() {
                None => LossyColour::Coded(self.encode_vp8_codestream(&yuv, self.config.quality)?),
                Some(goal) => LossyColour::Search(yuv, goal),
            })
        };
        // The alpha's error is the one reported when both fail, as when it was coded first.
        let (alph, colour) = match alpha {
            None => (None, colour()),
            Some(plane) => {
                let (alph, colour) = self.alph_beside(plane, dims, colour);
                (Some(alph?), colour)
            }
        };
        let wrap = |vp8: &[u8]| {
            self.wrap(
                dims,
                WebpCodestream::Vp8,
                vp8,
                alph.as_deref(),
                alph.is_some(),
            )
        };
        let (yuv, goal) = match colour? {
            LossyColour::Coded(vp8) => return wrap(&vp8),
            LossyColour::Search(yuv, goal) => (yuv, goal),
        };
        rate::search(goal, self.config.quality, self.config.passes, |quality| {
            let payload = self.encode_vp8_codestream(&yuv, quality)?;
            let file = wrap(&payload)?;
            let value = match goal {
                // A RIFF file's length fits its `uint32` size field, so `f64` holds it exactly.
                Goal::Size(_) => file.len() as f64,
                Goal::Psnr(_) => {
                    rate::psnr(yuv.planes(), decode_frame(&payload)?.to_yuv420()?.planes())
                }
            };
            Ok((file, value))
        })
    }

    /// Codes the `ALPH` payload for the `width × height` alpha `plane` of `dims` while `colour`
    /// runs, returning both results.
    ///
    /// With a [thread budget](Self::with_threads) of two or more the payload is coded on a scoped
    /// thread on [`alpha_share`] of the budget, while `colour` — which may reach a codestream
    /// backend — keeps the calling thread. With one, the payload is coded first and `colour` after,
    /// on the calling thread. The payload is the same either way.
    fn alph_beside<C>(
        &self,
        plane: &[u8],
        dims: Dimensions,
        colour: impl FnOnce() -> C,
    ) -> (Result<Vec<u8>>, C) {
        let config = self.config;
        let alph = |threads| {
            // The configured effort reaches the alpha coder too: rungs 5-6 search every `ALPH`
            // pre-filter, which a default-effort call here would never reach. The alpha quality
            // decides whether the plane is level-reduced first.
            alpha::write_alph(
                plane,
                dims.width() as usize,
                dims.height() as usize,
                AlphSettings {
                    effort: config.effort,
                    quality: config.alpha_quality,
                    filter: config.alpha_filter,
                    compression: config.alpha_compression,
                    threads,
                },
            )
        };
        match alpha_share(config.threads) {
            Some(share) => parallel::join(&|| alph(share), colour),
            None => (alph(NonZeroUsize::MIN), colour()),
        }
    }

    /// Converts the RGB image `rgb` to the planes the lossy codestream codes.
    ///
    /// WebP/VP8 is limited-range BT.601 4:2:0 (what libwebp and browsers decode; see
    /// [`ColorRange`]), so this is the one place the colour conversion happens for both RGB and
    /// RGBA input. `clean_under` is the alpha plane whose `alpha = 0` samples have their colour
    /// cleaned after that conversion (libwebp's `WebPCleanupTransparentArea`), or `None` to code the
    /// colour as given. Cleaning is host-side, so a backend receives the cleaned planes.
    fn vp8_planes(&self, rgb: ImageRef<'_, Rgb8>, clean_under: Option<&[u8]>) -> Result<Vp8Planes> {
        // `from_rgb8_bt601` builds 4:2:0 planes by contract, which `try_from` re-checks.
        let planar =
            Planar8::from_rgb8_bt601(rgb, ColorRange::Limited, self.config.chroma_downsampling);
        match clean_under {
            None => Vp8Planes::try_from(planar),
            Some(alpha) => {
                let dims = rgb.dimensions();
                let mut planes = planar.planes().map(<[u8]>::to_vec);
                cleanup_yuva(
                    &mut planes,
                    alpha,
                    dims.width() as usize,
                    dims.height() as usize,
                );
                Vp8Planes::from_planes(dims, planes)
            }
        }
    }

    /// Whether a VP8 setting is configured that a [`WebpEncodeRequest`] cannot carry. A backend would
    /// drop it without knowing, so such an encode stays with the built-in encoder.
    fn tunes_vp8(&self) -> bool {
        let settings = |config: &WebpConfig| {
            (
                config.sns_strength,
                config.filter_strength,
                config.filter_sharpness,
                config.segments,
                config.autofilter,
            )
        };
        settings(&self.config) != settings(&WebpConfig::default())
    }

    /// Encodes the lossy codestream for `yuv` at `quality`, via a backend when one accepts, else
    /// the built-in VP8 encoder.
    fn encode_vp8_codestream(&self, yuv: &Vp8Planes, quality: u8) -> Result<Vec<u8>> {
        let req = WebpEncodeRequest::new(WebpCodestream::Vp8, yuv.dimensions(), quality)
            .with_effort(self.config.effort);
        let raster = WebpRasterRef::Yuv420(yuv);
        let offered = if self.tunes_vp8() {
            None
        } else {
            encode_with_backends(&self.backends, &req, &raster)?
        };
        match offered {
            Some(payload) => Ok(payload),
            None => {
                let opts = EncodeOptions {
                    effort: self.config.effort,
                    filter_strength: self.config.filter_strength,
                    filter_sharpness: self.config.filter_sharpness,
                    segments: self.config.segments,
                    autofilter: self.config.autofilter,
                    ..EncodeOptions::default()
                };
                let sns = Sns {
                    quality,
                    strength: self.config.sns_strength,
                };
                Ok(encode_frame_filtered(yuv, sns, opts)?.0)
            }
        }
    }

    /// Returns the encoder's configuration.
    #[must_use]
    pub fn config(&self) -> WebpConfig {
        self.config
    }

    /// Borrows the configured metadata payloads for the container writer.
    fn metadata_chunks(&self) -> MetadataChunks<'_> {
        MetadataChunks {
            icc: self.icc.as_deref(),
            exif: self.exif.as_deref(),
            xmp: self.xmp.as_deref(),
            c2pa: self.c2pa.as_deref(),
        }
    }

    /// Wraps a coded `bitstream` in a WebP file (RFC 9649 §2.5-§2.7).
    ///
    /// With nothing that needs the extended format — no metadata and no separate `ALPH` chunk — this
    /// is the simple format: the `RIFF`/`WEBP` header plus the lone `VP8 `/`VP8L` chunk. Otherwise
    /// the file is promoted to extended, and the chunks go out in the spec's canonical order:
    /// `VP8X`, `ICCP`, `ALPH`, the bitstream, `EXIF`, `XMP `, the preserved unknown chunks, and last
    /// of all `C2PA` (C2PA 2.4 §A.3.7).
    ///
    /// `has_alpha` records transparency for the `VP8X` feature flag independently of `alph`, because
    /// a `VP8L` bitstream carries its own alpha and so needs no `ALPH` chunk.
    ///
    /// # Errors
    ///
    /// Propagates the container writer's rejection of a canvas or a payload the RIFF/WebP fields
    /// cannot express (RFC 9649 §2.3, §2.4, §2.7).
    fn wrap(
        &self,
        dims: Dimensions,
        codestream: WebpCodestream,
        bitstream: &[u8],
        alph: Option<&[u8]>,
        has_alpha: bool,
    ) -> Result<Vec<u8>> {
        let metadata = self.metadata_chunks();
        if metadata.is_empty() && alph.is_none() && self.unknown.is_empty() {
            return match codestream {
                WebpCodestream::Vp8 => write_simple_lossy(bitstream),
                WebpCodestream::Vp8l => write_simple_lossless(bitstream),
            };
        }
        let mut image_data: Vec<Chunk<'_>> = Vec::with_capacity(2);
        if let Some(alph) = alph {
            image_data.push(Chunk {
                fourcc: FourCc::ALPH,
                payload: alph,
            });
        }
        image_data.push(Chunk {
            fourcc: match codestream {
                WebpCodestream::Vp8 => FourCc::VP8,
                WebpCodestream::Vp8l => FourCc::VP8L,
            },
            payload: bitstream,
        });
        let header = Vp8xHeader {
            alpha: has_alpha,
            canvas_width: dims.width(),
            canvas_height: dims.height(),
            ..Default::default()
        };
        let unknown: Vec<Chunk<'_>> = self
            .unknown
            .iter()
            .map(|(fourcc, payload)| Chunk {
                fourcc: *fourcc,
                payload,
            })
            .collect();
        write_extended_preserving(&header, &metadata, &image_data, &unknown)
    }

    /// Encodes interleaved 8-bit RGB `pixels` (row-major) of `dims`, appending the WebP file to
    /// `out`. Backs the [`EncodeImage<Rgb8>`] impl; the buffer is already validated by [`ImageRef`].
    fn encode_rgb8_inner(
        &self,
        pixels: &[u8],
        dims: Dimensions,
        out: &mut Vec<u8>,
    ) -> Result<usize> {
        let file = match self.config.mode {
            WebpMode::Lossless => {
                let argb: Vec<u32> = pixels
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|p| make_argb(0xff, p[0], p[1], p[2]))
                    .collect();
                let bitstream = self.encode_lossless(&argb, dims)?;
                self.wrap(dims, WebpCodestream::Vp8l, &bitstream, None, false)
            }
            WebpMode::Lossy => self.encode_lossy_file(ImageRef::new(pixels, dims)?, None, None),
        }?;
        let written = file.len();
        out.extend_from_slice(&file);
        Ok(written)
    }

    /// Encodes interleaved 8-bit RGBA `pixels` (row-major) of `dims`, appending the WebP file to
    /// `out`. A fully opaque image with no metadata produces a simple file; a transparent one uses
    /// the extended (`VP8X`) format with an `ALPH` alpha chunk (lossy color; lossless at alpha
    /// quality `100`) or in-bitstream alpha (lossless). Backs the [`EncodeImage<Rgba8>`] impl; the
    /// buffer is already validated by [`ImageRef`].
    fn encode_rgba8_inner(
        &self,
        pixels: &[u8],
        dims: Dimensions,
        out: &mut Vec<u8>,
    ) -> Result<usize> {
        let transparent = pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0xff);
        let preserve = self.config.exact.preserves(self.config.mode);
        let file = match self.config.mode {
            WebpMode::Lossless => {
                let mut argb: Vec<u32> = pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| make_argb(p[3], p[0], p[1], p[2]))
                    .collect();
                if !preserve {
                    clear_transparent_argb(&mut argb);
                }
                let bitstream = self.encode_lossless(&argb, dims)?;
                // A VP8L bitstream carries its own alpha, so there is no `ALPH` chunk — but an
                // extended file must still advertise the transparency in its `VP8X` header.
                self.wrap(dims, WebpCodestream::Vp8l, &bitstream, None, transparent)
            }
            WebpMode::Lossy => {
                let rgb: Vec<u8> = pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
                let alpha: Vec<u8> = pixels.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
                // The colour is cleaned under the source alpha, before `ALPH` level reduction, as
                // libwebp cleans before it codes (and so quantizes) the alpha plane. An opaque
                // image is not special-cased: the cleanup finds nothing to clean there.
                let clean_under = (!preserve).then_some(alpha.as_slice());
                // Only a transparent image carries an `ALPH` chunk; the chunk does not depend on
                // the colour quality, so a rate search codes it once.
                self.encode_lossy_file(
                    ImageRef::new(&rgb, dims)?,
                    clean_under,
                    transparent.then_some(alpha.as_slice()),
                )
            }
        }?;
        let written = file.len();
        out.extend_from_slice(&file);
        Ok(written)
    }
}

/// Where the things an encode *placed* ended up in the file it produced.
///
/// Returned by [`WebpEncoder::encode_with_report`]. Construct nothing here — the encoder fills it
/// in. Marked `#[non_exhaustive]` so a later revision can report a further region without a
/// breaking change.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct WebpEncodeReport {
    /// The number of bytes appended to the output — the whole WebP file.
    pub len: usize,
    /// The byte range the `C2PA` chunk occupies, as offsets from the first byte of this WebP file
    /// (not of the output buffer it was appended to), or `None` when no manifest store was
    /// configured.
    ///
    /// The range covers the chunk's **whole** span — the four identifier bytes, the four-byte size
    /// field and the payload — as [`gamut_riff::c2pa_span`] reports it; that function's docs state
    /// the span's two limits: it does not let a hash survive a store resize (the RIFF *File Size*
    /// field at bytes `4..8` changes too and is hashed), and it overlaps the chunk header, which
    /// C2PA 2.4 §18.5.1 forbids a data-hash exclusion to do (the §18.5.1 range is
    /// `start + 8..end`). The RIFF pad byte that follows an odd-length store (RFC 9649 §2.3) is
    /// outside the range; it is framing the container adds, not store.
    pub c2pa: Option<Range<u64>>,
}

impl WebpEncoder {
    /// Encodes `image`, appending it to `out` as [`EncodeImage::encode_image`] does, and reports
    /// how many bytes the file took and where the encoder placed what it was asked to place.
    ///
    /// The bytes are exactly the bytes [`EncodeImage::encode_image`] produces for the same encoder
    /// and image — this is the same code path, not a second one — so the report can be taken as a
    /// description of any file this encoder writes. It is a separate entry point because the
    /// object-safe `EncodeImage` seam carries no channel for one. The report's offsets count from
    /// the first byte of this file, not of `out`.
    ///
    /// # Errors
    ///
    /// As [`EncodeImage::encode_image`], plus an
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the
    /// `C2PA` chunk read back out of the finished file is not the store that was configured. That
    /// check is what makes the reported range trustworthy: a range is only returned once the bytes
    /// inside it have been confirmed to be the caller's own store, so a signer can never be handed a
    /// span over somebody else's.
    ///
    /// That last error is **defence in depth** and no caller should expect to observe it: no input
    /// this API accepts can make the encoder write a `C2PA` chunk that is not the configured store —
    /// [`with_unknown_chunks`](Self::with_unknown_chunks) refuses one and
    /// [`gamut_riff::write_extended_preserving`] gives the configured store the slot. It is kept as
    /// a live check rather than a `debug_assert!` because this is a signing path, where a release
    /// build is exactly where the protection is worth its one walk of the chunk list.
    ///
    /// # Example
    ///
    /// ```
    /// use gamut_core::{Dimensions, ImageRef, Rgb8};
    /// use gamut_webp::WebpEncoder;
    ///
    /// let pixels = [10u8, 20, 30];
    /// let image = ImageRef::<Rgb8>::new(&pixels, Dimensions::new(1, 1)?)?;
    /// let mut file = Vec::new();
    /// let report = WebpEncoder::lossless()
    ///     .with_c2pa_reserved(64)?
    ///     .encode_with_report(image, &mut file)?;
    ///
    /// assert_eq!(report.len, file.len());
    /// let span = report.c2pa.expect("a store was reserved");
    /// let start = usize::try_from(span.start)?;
    /// assert_eq!(&file[start..start + 4], b"C2PA");
    /// assert_eq!(span.end - span.start, 8 + 64);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn encode_with_report<P: Pixel>(
        &self,
        image: ImageRef<'_, P>,
        out: &mut Vec<u8>,
    ) -> Result<WebpEncodeReport>
    where
        Self: EncodeImage<P>,
    {
        let start = out.len();
        let len = self.encode_image(image, out)?;
        let file = &out[start..];
        // The range is read back out of the finished bytes with the very locator the read side uses
        // (`gamut_riff::c2pa_span`), so a writer and a reader can never disagree about it. Reading
        // the payload back through the *other* reader as well turns that into a checked claim: the
        // range is returned only once the bytes inside it are known to be the configured store, so
        // a stray `C2PA` chunk could never make the report name somebody else's bytes.
        let c2pa = gamut_riff::c2pa_span(file)?;
        if MetadataChunks::read(file)?.c2pa != self.c2pa.as_deref() {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "WebP: the C2PA chunk in the encoder's own output is not the configured store",
            ));
        }
        Ok(WebpEncodeReport { len, c2pa })
    }
}

impl EncodeImage<Rgb8> for WebpEncoder {
    fn encode_image(&self, image: ImageRef<'_, Rgb8>, out: &mut Vec<u8>) -> Result<usize> {
        self.encode_rgb8_inner(image.as_samples(), image.dimensions(), out)
    }
}

impl EncodeImage<Rgba8> for WebpEncoder {
    fn encode_image(&self, image: ImageRef<'_, Rgba8>, out: &mut Vec<u8>) -> Result<usize> {
        self.encode_rgba8_inner(image.as_samples(), image.dimensions(), out)
    }
}

#[cfg(test)]
mod tests {
    use gamut_core::{DecodeImage, ErrorKind, ImageBuf};

    use super::*;
    use crate::LossyPreset;

    fn dims(w: u32, h: u32) -> Dimensions {
        Dimensions::new(w, h).unwrap()
    }

    #[test]
    fn constructors_select_mode() {
        assert_eq!(WebpEncoder::new().config().mode, WebpMode::Lossless);
        assert_eq!(WebpEncoder::lossless().config().mode, WebpMode::Lossless);
        let lossy = WebpEncoder::lossy(40);
        assert_eq!(lossy.config().mode, WebpMode::Lossy);
        assert_eq!(lossy.config().quality, 40);
    }

    #[test]
    fn from_config_takes_every_knob() {
        let config = WebpConfig {
            mode: WebpMode::Lossy,
            quality: 33,
            effort: Effort::Fast,
            near_lossless: NearLossless::from_libwebp_strength(40),
            alpha_quality: 41,
            alpha_filter: AlphaFilter::Best,
            alpha_compression: AlphaCompression::Raw,
            exact: Exact::Clean,
            chroma_downsampling: ChromaDownsampling::Sharp,
            sns_strength: 7,
            filter_strength: 9,
            filter_sharpness: 4,
            segments: 3,
            autofilter: true,
            target_size: Some(1234),
            target_psnr: Psnr::from_db(38.5),
            passes: 9,
            threads: NonZeroUsize::new(5).unwrap(),
        };
        assert_eq!(WebpEncoder::from_config(config).config(), config);
    }

    #[test]
    fn rate_setters_set_their_knobs_and_the_last_call_wins() {
        let base = WebpEncoder::lossy(40);
        let enc = base
            .clone()
            .with_target_size(Some(10))
            .with_target_size(Some(20))
            .with_target_psnr(Psnr::from_db(30.0))
            .with_target_psnr(Psnr::from_db(31.0))
            .with_passes(5)
            .with_passes(6);
        let got = enc.config();
        assert_eq!(
            (got.target_size, got.target_psnr, got.passes),
            (Some(20), Psnr::from_db(31.0), 6)
        );
        assert_eq!(
            WebpConfig {
                target_size: None,
                target_psnr: None,
                passes: 3,
                ..got
            },
            base.config(),
            "no other knob moves"
        );
        let cleared = enc.with_target_size(None).with_target_psnr(None).config();
        assert_eq!((cleared.target_size, cleared.target_psnr), (None, None));
    }

    /// A textured 48×40 RGBA image whose alpha has a transparent corner.
    fn textured_rgba() -> (Vec<u8>, Dimensions) {
        let (w, h) = (48u32, 40u32);
        let pixels = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let n = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) >> 7;
                [
                    (x * 5 + n % 23) as u8,
                    (y * 6 + n % 31) as u8,
                    ((x ^ y) * 3) as u8,
                    if x < 8 && y < 8 { 0 } else { 255 },
                ]
            })
            .collect();
        (pixels, dims(w, h))
    }

    fn encode_rgba(encoder: &WebpEncoder, pixels: &[u8], d: Dimensions) -> Vec<u8> {
        let mut out = Vec::new();
        EncodeImage::<Rgba8>::encode_image(encoder, ImageRef::new(pixels, d).unwrap(), &mut out)
            .unwrap();
        out
    }

    /// The PSNR libwebp's `target_PSNR` measures, of a lossy file against the planes `encoder`
    /// codes for `pixels`: read back through the frame decoder, as the search measures it.
    fn file_psnr(encoder: &WebpEncoder, pixels: &[u8], d: Dimensions, file: &[u8]) -> f64 {
        let rgb: Vec<u8> = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        let alpha: Vec<u8> = pixels.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        let source = encoder
            .vp8_planes(ImageRef::new(&rgb, d).unwrap(), Some(&alpha))
            .unwrap();
        let layout = gamut_riff::WebpLayout::parse(file).unwrap();
        let (_, payload) = layout.bitstream.unwrap();
        rate::psnr(
            source.planes(),
            decode_frame(payload).unwrap().to_yuv420().unwrap().planes(),
        )
    }

    /// Near-lossless hands a backend that accepts the job the rounded pixels, and leaves the
    /// built-in tail to quantize inside its predictor when the backend declines.
    #[test]
    fn near_lossless_rounds_for_a_backend_and_not_for_the_tail_behind_one() {
        let rgb: Vec<u8> = (0..64u8 * 3).map(|i| i.wrapping_mul(37)).collect();
        let d = dims(8, 8);
        let strength = NearLossless::from_libwebp_strength(20).unwrap();
        let encoder = WebpEncoder::lossless().with_near_lossless(Some(strength));
        let encode = |encoder: &WebpEncoder| {
            let mut out = Vec::new();
            encoder
                .encode_image(ImageRef::<Rgb8>::new(&rgb, d).unwrap(), &mut out)
                .unwrap();
            out
        };

        let seen = Arc::new(Mutex::new(Vec::new()));
        let _ = encode(
            &encoder
                .clone()
                .with_backend(ArgbRecorder(Arc::clone(&seen))),
        );
        let source: Vec<u32> = rgb
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| make_argb(0xff, p[0], p[1], p[2]))
            .collect();
        let rounded = Allowance::new(&source, d, strength.bits()).rounded;
        assert_ne!(rounded, source);
        assert_eq!(*seen.lock().unwrap(), [source, rounded]);

        let declining = encoder.clone().with_backend(QualityRecorder::default());
        assert_eq!(encode(&declining), encode(&encoder));
    }

    /// Accepts every job, records the pixels it is handed and answers with no codestream.
    struct ArgbRecorder(Arc<Mutex<Vec<Vec<u32>>>>);

    impl WebpCodestreamEncoder for ArgbRecorder {
        fn supports(&mut self, _: &WebpEncodeRequest) -> bool {
            true
        }

        fn encode(&mut self, _: &WebpEncodeRequest, raster: &WebpRasterRef<'_>) -> Result<Vec<u8>> {
            if let WebpRasterRef::Argb { pixels, .. } = raster {
                self.0.lock().unwrap().push(pixels.to_vec());
            }
            Ok(Vec::new())
        }
    }

    /// Records the quality of every encode request and declines it, so the built-in tail codes it.
    #[derive(Clone, Default)]
    struct QualityRecorder(Arc<Mutex<Vec<u8>>>);

    impl WebpCodestreamEncoder for QualityRecorder {
        fn supports(&mut self, req: &WebpEncodeRequest) -> bool {
            self.0.lock().unwrap().push(req.quality());
            false
        }

        fn encode(&mut self, _: &WebpEncodeRequest, _: &WebpRasterRef<'_>) -> Result<Vec<u8>> {
            unreachable!("declined in supports")
        }
    }

    /// A PSNR search over the real encoder keeps the smallest file that reaches the target among
    /// the qualities it tried, and closes its bracket: the lowest reaching quality tried has the
    /// quality below it tried and falling short. The `ALPH` chunk rides along in every pass, coded
    /// once.
    #[test]
    fn a_psnr_target_keeps_the_smallest_reaching_file_it_tried() {
        let (pixels, d) = textured_rgba();
        let files: Vec<Vec<u8>> = (0..=100u8)
            .map(|q| encode_rgba(&WebpEncoder::lossy(q), &pixels, d))
            .collect();
        let psnrs: Vec<f64> = files
            .iter()
            .map(|f| file_psnr(&WebpEncoder::lossy(75), &pixels, d, f))
            .collect();
        // Targets reached in the interior of the quality range, rounded down to the type's
        // hundredths so the quality they come from reaches them.
        for from in [20usize, 50, 80] {
            let target = Psnr::from_hundredths((psnrs[from] * 100.0).floor() as u16);
            let recorder = QualityRecorder::default();
            let file = encode_rgba(
                &WebpEncoder::lossy(75)
                    .with_target_psnr(Some(target))
                    .with_passes(u8::MAX)
                    .with_backend(recorder.clone()),
                &pixels,
                d,
            );
            let tried: Vec<usize> = recorder
                .0
                .lock()
                .unwrap()
                .iter()
                .map(|&q| q.into())
                .collect();
            let reached: Vec<usize> = tried
                .iter()
                .copied()
                .filter(|&q| psnrs[q] >= target.db())
                .collect();
            let q = *reached.iter().min().expect("a tried quality reaches it");
            assert!(q <= from, "{target:?}: q {q}");
            assert!(
                q == 0 || (tried.contains(&(q - 1)) && psnrs[q - 1] < target.db()),
                "{target:?} at q {q}, tried {tried:?}"
            );
            let smallest = reached.iter().map(|&q| files[q].len()).min();
            assert_eq!(Some(file.len()), smallest, "{target:?}, tried {tried:?}");
            assert!(files.contains(&file), "{target:?}: one quality's encode");
            assert!(
                gamut_riff::WebpLayout::parse(&file).unwrap().alph.is_some(),
                "the alpha rides along"
            );
        }
    }

    /// With both targets set the size budget wins, as in libwebp.
    #[test]
    fn a_size_target_takes_precedence_over_a_psnr_target() {
        let (pixels, d) = textured_rgba();
        let size_only = WebpEncoder::lossy(75)
            .with_target_size(Some(900))
            .with_passes(8);
        let both = size_only.clone().with_target_psnr(Psnr::from_db(45.0));
        assert_eq!(
            encode_rgba(&both, &pixels, d),
            encode_rgba(&size_only, &pixels, d)
        );
    }

    #[test]
    fn with_chroma_downsampling_sets_the_knob_and_the_last_call_wins() {
        assert_eq!(
            WebpEncoder::lossy(40).config().chroma_downsampling,
            ChromaDownsampling::Box
        );
        let enc = WebpEncoder::lossy(40)
            .with_chroma_downsampling(ChromaDownsampling::Box)
            .with_chroma_downsampling(ChromaDownsampling::Sharp);
        assert_eq!(enc.config().chroma_downsampling, ChromaDownsampling::Sharp);
    }

    /// A backend that records the planes it is handed and then fails the job, so the test sees
    /// exactly what the lossy path converted to without decoding anything.
    struct PlaneRecorder(Arc<Mutex<Vec<Vec<u8>>>>);

    impl WebpCodestreamEncoder for PlaneRecorder {
        fn supports(&mut self, _req: &WebpEncodeRequest) -> bool {
            true
        }

        fn encode(
            &mut self,
            _req: &WebpEncodeRequest,
            raster: &WebpRasterRef<'_>,
        ) -> Result<Vec<u8>> {
            if let WebpRasterRef::Yuv420(yuv) = raster {
                *self.0.lock().unwrap() = yuv.planes().map(<[u8]>::to_vec).to_vec();
            }
            Err(Error::unsupported("test", "recorded"))
        }
    }

    /// The lossy path converts with the configured downsampling: the planes a backend receives
    /// are gamut-color's for that choice, and on hard colour edges the two choices differ.
    #[test]
    fn lossy_converts_with_the_configured_chroma_downsampling() {
        let (w, h) = (9u32, 6u32);
        let rgb: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                if (i % w + i / w) % 2 == 0 {
                    [255, 0, 40]
                } else {
                    [0, 200, 255]
                }
            })
            .collect();
        let image = ImageRef::<Rgb8>::new(&rgb, dims(w, h)).unwrap();
        let planes_for = |downsampling| {
            let seen = Arc::new(Mutex::new(Vec::new()));
            let enc = WebpEncoder::lossy(80)
                .with_chroma_downsampling(downsampling)
                .with_backend(PlaneRecorder(Arc::clone(&seen)));
            assert!(enc.encode_image(image, &mut Vec::new()).is_err());
            let expected = Planar8::from_rgb8_bt601(image, ColorRange::Limited, downsampling);
            let planes = seen.lock().unwrap().clone();
            assert_eq!(
                planes,
                expected.planes().map(<[u8]>::to_vec),
                "{downsampling:?}"
            );
            planes
        };
        assert_ne!(
            planes_for(ChromaDownsampling::Box),
            planes_for(ChromaDownsampling::Sharp)
        );
    }

    /// The built-in lossy path runs spatial noise shaping at the configured strength: on a frame
    /// whose top macroblock row is flat and bottom row textured, the default strength declares
    /// segments with distinct quantizers and a map, and strength 0 declares none. The quantizer
    /// values themselves are the analysis module's, pinned against libwebp there.
    #[test]
    fn lossy_frames_are_segmented_at_the_configured_strength_and_count() {
        use crate::vp8::bool_coder::BoolDecoder;
        use crate::vp8::header::{self, Segmentation, UNCOMPRESSED_CHUNK_LEN};

        let (w, h) = (32u32, 32u32);
        let rgb: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                if y < 16 {
                    [120; 3]
                } else {
                    [((x * 97 + y * 61) % 251) as u8, ((x * 13) % 256) as u8, 40]
                }
            })
            .collect();
        let segmentation = |enc: WebpEncoder| -> Segmentation {
            let mut out = Vec::new();
            enc.encode_image(ImageRef::<Rgb8>::new(&rgb, dims(w, h)).unwrap(), &mut out)
                .unwrap();
            // A simple file: the `RIFF` header, then the `VP8 ` chunk header, then its payload.
            assert_eq!(&out[12..16], b"VP8 ");
            let vp8 = &out[20..];
            let chunk = header::read_uncompressed_chunk(vp8).unwrap();
            let part0_end = UNCOMPRESSED_CHUNK_LEN + chunk.first_partition_size as usize;
            let mut modes = BoolDecoder::new(&vp8[UNCOMPRESSED_CHUNK_LEN..part0_end]);
            header::read_frame_header(&chunk, &mut modes).0.segmentation
        };
        let shaped = segmentation(WebpEncoder::lossy(75));
        assert!(shaped.enabled && shaped.update_map && !shaped.abs_delta);
        assert_eq!(
            shaped.quantizer[0], 0,
            "deltas are against segment 0, the frame's base"
        );
        assert!(shaped.quantizer[1..].iter().any(|&d| d != 0));
        // SNS off leaves one quantizer, but segments still differ in loop-filter level (issue
        // #1205), as libwebp keeps them; with the filter off too they merge into one.
        let unshaped = segmentation(WebpEncoder::lossy(75).with_sns_strength(0));
        assert!(unshaped.enabled);
        assert_eq!(unshaped.quantizer, [0; 4]);
        assert!(unshaped.filter_strength.iter().any(|&d| d != 0));
        let unfiltered = WebpEncoder::lossy(75)
            .with_sns_strength(0)
            .with_filter_strength(0);
        assert!(!segmentation(unfiltered).enabled);
        // The configured count reaches the frame too: one segment turns segmentation off.
        assert!(!segmentation(WebpEncoder::lossy(75).with_segments(1)).enabled);
    }

    /// The configured knobs reach the lossy coder: with the filter off by strength, the autofilter
    /// finds a level on blocky coarse-quality content, and sharpness lands in the header.
    #[test]
    fn filter_config_reaches_the_frame_header() {
        use libwebp_oracle::fixtures::photo_like_rgba;

        let rgba = photo_like_rgba(64, 48, 3);
        let header = |enc: WebpEncoder| {
            let mut out = Vec::new();
            enc.encode_image(
                ImageRef::<Rgba8>::new(&rgba, dims(64, 48)).unwrap(),
                &mut out,
            )
            .expect("encode");
            vp8_frame_header(&out).loop_filter
        };
        let off = WebpEncoder::lossy(10)
            .with_sns_strength(0)
            .with_filter_strength(0)
            .with_filter_sharpness(5);
        let plain = header(off.clone());
        assert_eq!((plain.level, plain.sharpness), (0, 5));
        assert!(header(off.with_autofilter(true)).level > 0);
    }

    #[test]
    fn filter_knobs_set_the_config_and_the_last_call_wins() {
        let enc = WebpEncoder::lossy(40)
            .with_filter_strength(10)
            .with_filter_strength(30)
            .with_filter_sharpness(2)
            .with_filter_sharpness(6)
            .with_autofilter(true)
            .with_autofilter(false)
            .with_autofilter(true);
        assert_eq!(
            (enc.config().filter_strength, enc.config().filter_sharpness),
            (30, 6)
        );
        assert!(enc.config().autofilter);
        assert!(!WebpEncoder::lossy(40).config().autofilter);
    }

    #[test]
    fn with_sns_strength_sets_the_knob_and_the_last_call_wins() {
        assert_eq!(WebpEncoder::lossy(40).config().sns_strength, 50);
        let enc = WebpEncoder::lossy(40)
            .with_sns_strength(0)
            .with_sns_strength(80);
        assert_eq!(enc.config().sns_strength, 80);
    }

    #[test]
    fn with_segments_sets_the_knob_and_the_last_call_wins() {
        assert_eq!(WebpEncoder::lossy(40).config().segments, 4);
        let enc = WebpEncoder::lossy(40).with_segments(1).with_segments(3);
        assert_eq!(enc.config().segments, 3);
    }

    #[test]
    fn with_exact_sets_the_knob_and_the_last_call_wins() {
        assert_eq!(WebpEncoder::lossy(40).config().exact, Exact::ByMode);
        let enc = WebpEncoder::lossless()
            .with_exact(Exact::Clean)
            .with_exact(Exact::Preserve);
        assert_eq!(enc.config().exact, Exact::Preserve);
    }

    #[test]
    fn with_alpha_quality_sets_the_knob_and_the_last_call_wins() {
        assert_eq!(WebpEncoder::lossy(40).config().alpha_quality, 100);
        let enc = WebpEncoder::lossy(40)
            .with_alpha_quality(10)
            .with_alpha_quality(55);
        assert_eq!(enc.config().alpha_quality, 55);
        assert_eq!(enc.config().quality, 40, "colour quality is untouched");
    }

    /// The lossy RGBA path hands the configured alpha quality to the `ALPH` coder: at `0` the plane
    /// is level-reduced to two values and the header's pre-processing field (bits 4-5, RFC 9649
    /// §2.7.1) says so; at the default `100` it is untouched and stored exactly.
    #[test]
    fn lossy_rgba_codes_alph_at_the_configured_alpha_quality() {
        let (w, h) = (16u32, 16u32);
        let rgba: Vec<u8> = (0..(w * h) as usize)
            .flat_map(|i| [0x40, 0x80, 0xc0, (i % 256) as u8])
            .collect();
        let src_alpha: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        let encode = |enc: WebpEncoder| -> (u8, Vec<u8>) {
            let mut file = Vec::new();
            enc.encode_image(
                ImageRef::<Rgba8>::new(&rgba, dims(w, h)).unwrap(),
                &mut file,
            )
            .expect("rgba encode");
            let header = gamut_riff::WebpLayout::parse(&file)
                .expect("own output parses")
                .alph
                .expect("transparent lossy output carries ALPH")[0];
            let decoded: ImageBuf<Rgba8> = crate::WebpDecoder::new()
                .decode_image(&file)
                .expect("rgba decode");
            let alpha = decoded
                .as_samples()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[3])
                .collect();
            (header, alpha)
        };

        let (header, alpha) = encode(WebpEncoder::lossy(75).with_alpha_quality(0));
        assert_eq!(header >> 4 & 0x03, 1, "P = 1: level reduction");
        let mut levels = alpha.clone();
        levels.sort_unstable();
        levels.dedup();
        assert_eq!(levels, [0, 255], "quality 0 keeps only the two extremes");

        let (header, alpha) = encode(WebpEncoder::lossy(75));
        assert_eq!(header >> 4 & 0x03, 0, "P = 0 at the default alpha quality");
        assert_eq!(alpha, src_alpha, "alpha quality 100 stores alpha exactly");
    }

    /// A lossless encode carries alpha inside its VP8L bitstream, never through `ALPH`, so the alpha
    /// quality cannot reach it: alpha stays bit-exact.
    #[test]
    fn lossless_rgba_ignores_alpha_quality() {
        let (w, h) = (16u32, 16u32);
        let rgba: Vec<u8> = (0..(w * h) as usize)
            .flat_map(|i| [0x40, 0x80, 0xc0, (i % 256) as u8])
            .collect();
        let mut file = Vec::new();
        WebpEncoder::lossless()
            .with_alpha_quality(0)
            .encode_image(
                ImageRef::<Rgba8>::new(&rgba, dims(w, h)).unwrap(),
                &mut file,
            )
            .expect("rgba encode");
        let decoded: ImageBuf<Rgba8> = crate::WebpDecoder::new()
            .decode_image(&file)
            .expect("rgba decode");
        assert_eq!(decoded.as_samples(), rgba.as_slice());
    }

    #[test]
    fn with_effort_sets_the_knob_without_disturbing_the_mode() {
        // Effort is orthogonal to mode and quality: setting it must not perturb either, and the
        // last call wins.
        assert_eq!(WebpEncoder::new().config().effort, Effort::Default);
        let enc = WebpEncoder::lossy(40)
            .with_effort(Effort::Slowest)
            .with_effort(Effort::Fastest);
        assert_eq!(enc.config().effort, Effort::Fastest);
        assert_eq!(enc.config().mode, WebpMode::Lossy);
        assert_eq!(enc.config().quality, 40);
        assert_eq!(
            WebpEncoder::lossless()
                .with_effort(Effort::Slower)
                .config()
                .effort,
            Effort::Slower
        );
    }

    /// Kills a dropped `self.config.effort` at the lossy RGBA path's `ALPH` call (#1203): rungs 5-6
    /// search every `ALPH` pre-filter, rung 4 codes with none. On a wrapping linear ramp a
    /// pre-filter wins outright, so only an encoder that passes its effort through gets a non-`None`
    /// filter (`ALPH` header bits 2-3, RFC 9649 §2.7.1) and the smaller payload at rung 6.
    #[test]
    fn lossy_rgba_codes_alph_at_the_configured_effort() {
        let (w, h) = (32usize, 32usize);
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| [0x40, 0x80, 0xc0, ((i % w) * 7 + (i / w) * 13) as u8])
            .collect();
        let alph_at = |effort: Effort| -> Vec<u8> {
            let mut file = Vec::new();
            WebpEncoder::lossy(75)
                .with_effort(effort)
                .encode_image(
                    ImageRef::<Rgba8>::new(&rgba, dims(w as u32, h as u32)).unwrap(),
                    &mut file,
                )
                .expect("rgba encode");
            gamut_riff::WebpLayout::parse(&file)
                .expect("own output parses")
                .alph
                .expect("transparent lossy output carries ALPH")
                .to_vec()
        };
        let rung4 = alph_at(Effort::Default);
        let rung6 = alph_at(Effort::Slowest);
        assert_eq!((rung4[0] >> 2) & 0x03, 0, "rung 4 searches no pre-filter");
        assert_ne!(
            (rung6[0] >> 2) & 0x03,
            0,
            "rung 6 must find the winning pre-filter"
        );
        assert!(
            rung6.len() < rung4.len(),
            "rung 6 ALPH ({} B) must undercut rung 4 ({} B)",
            rung6.len(),
            rung4.len()
        );
    }

    fn threads(n: usize) -> NonZeroUsize {
        NonZeroUsize::new(n).unwrap()
    }

    #[test]
    fn the_thread_budget_reaches_both_codestreams() {
        let (pixels, d) = textured_rgba();
        for encoder in [WebpEncoder::lossy(60), WebpEncoder::lossless()] {
            let spawned = |n| {
                parallel::SPAWNS.set(0);
                encode_rgba(&encoder.clone().with_threads(threads(n)), &pixels, d);
                parallel::SPAWNS.get()
            };
            assert_eq!(spawned(1), 0);
            assert!(spawned(4) > 0, "{:?}", encoder.config().mode);
        }
    }

    #[test]
    fn a_lossy_preset_reaches_the_loop_filter() {
        let (pixels, d) = textured_rgba();
        let filter = |preset| {
            let config = WebpConfig::default().with_lossy_preset(preset);
            loop_filter(&encode_rgba(&WebpEncoder::from_config(config), &pixels, d))
        };
        assert_eq!(filter(LossyPreset::Drawing).1, 6);
        assert_eq!(filter(LossyPreset::Icon), (0, 0));
        assert!(filter(LossyPreset::Default).0 > 0);
    }

    #[test]
    fn with_threads_sets_the_knob_and_the_last_call_wins() {
        let base = WebpEncoder::lossy(40);
        let got = base
            .clone()
            .with_threads(threads(4))
            .with_threads(threads(3))
            .config();
        assert_eq!(got.threads, threads(3));
        assert_eq!(
            WebpConfig {
                threads: NonZeroUsize::MIN,
                ..got
            },
            base.config(),
            "no other knob moves"
        );
    }

    /// The `ALPH` coder gets every thread but the calling one, and with one thread there is no
    /// share to spawn.
    #[test]
    fn alpha_share_is_every_thread_but_the_callers() {
        assert_eq!(alpha_share(NonZeroUsize::MIN), None);
        assert_eq!(alpha_share(threads(2)), Some(threads(1)));
        assert_eq!(alpha_share(threads(8)), Some(threads(7)));
    }

    /// Every thread count codes the bytes one thread does (issue #1241), on each path the budget
    /// reaches: lossless RGB and RGBA (the `VP8L` plan race, with near-lossless's second encode),
    /// and transparent lossy, at the default effort and at the top rung where the `ALPH` coder
    /// races all four filters, with and without a size target.
    #[test]
    fn output_is_the_same_at_every_thread_count() {
        let (pixels, d) = textured_rgba();
        let rgb: Vec<u8> = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        let encoders = [
            WebpEncoder::lossless(),
            WebpEncoder::lossless()
                .with_effort(Effort::Slowest)
                .with_near_lossless(NearLossless::from_libwebp_strength(60)),
            WebpEncoder::lossy(60),
            WebpEncoder::lossy(60).with_effort(Effort::Slowest),
            WebpEncoder::lossy(60).with_target_size(Some(1500)),
        ];
        for (i, encoder) in encoders.iter().enumerate() {
            let encode = |n: usize| {
                let enc = encoder.clone().with_threads(threads(n));
                let mut rgb_file = Vec::new();
                enc.encode_image(ImageRef::<Rgb8>::new(&rgb, d).unwrap(), &mut rgb_file)
                    .expect("rgb encode");
                (rgb_file, encode_rgba(&enc, &pixels, d))
            };
            let one = encode(1);
            for n in [2, 3, 8] {
                assert_eq!(encode(n), one, "encoder {i} at {n} threads");
            }
        }
    }

    /// Records the thread every encode request is offered on, and declines it.
    #[derive(Clone, Default)]
    struct ThreadRecorder(Arc<Mutex<Vec<std::thread::ThreadId>>>);

    impl WebpCodestreamEncoder for ThreadRecorder {
        fn supports(&mut self, _req: &WebpEncodeRequest) -> bool {
            self.0.lock().unwrap().push(std::thread::current().id());
            false
        }

        fn encode(&mut self, _: &WebpEncodeRequest, _: &WebpRasterRef<'_>) -> Result<Vec<u8>> {
            unreachable!("declined in supports")
        }
    }

    /// A backend is only ever offered a job on the calling thread, whatever the budget: the
    /// colour of a transparent lossy encode stays there while its `ALPH` plane is coded beside it.
    #[test]
    fn backends_are_offered_jobs_on_the_calling_thread_only() {
        let (pixels, d) = textured_rgba();
        for encoder in [WebpEncoder::lossy(60), WebpEncoder::lossless()] {
            let recorder = ThreadRecorder::default();
            let _ = encode_rgba(
                &encoder
                    .with_threads(threads(4))
                    .with_backend(recorder.clone()),
                &pixels,
                d,
            );
            let seen = recorder.0.lock().unwrap().clone();
            assert!(!seen.is_empty(), "the backend was offered the job");
            assert!(seen.iter().all(|&id| id == std::thread::current().id()));
        }
    }

    #[test]
    fn alpha_filter_and_compression_setters_set_their_knobs_and_the_last_call_wins() {
        let base = WebpEncoder::lossy(40);
        let enc = base
            .clone()
            .with_alpha_filter(AlphaFilter::Best)
            .with_alpha_filter(AlphaFilter::None)
            .with_alpha_compression(AlphaCompression::Raw);
        let got = enc.config();
        assert_eq!(
            (got.alpha_filter, got.alpha_compression),
            (AlphaFilter::None, AlphaCompression::Raw)
        );
        assert_eq!(
            WebpConfig {
                alpha_filter: AlphaFilter::ByEffort,
                alpha_compression: AlphaCompression::Lossless,
                ..got
            },
            base.config(),
            "no other knob moves"
        );
        assert_eq!(
            enc.with_alpha_compression(AlphaCompression::Lossless)
                .config()
                .alpha_compression,
            AlphaCompression::Lossless
        );
    }

    /// The lossy RGBA path hands the configured alpha filter and compression to the `ALPH` coder:
    /// on the wrapping ramp a pre-filter wins, so `Best` stores a filtered compressed plane, `None`
    /// an unfiltered one, and `Raw` an uncompressed one (`ALPH` header bits 2-3 and 0-1, RFC 9649
    /// §2.7.1) — all of which decode to the source alpha.
    #[test]
    fn lossy_rgba_codes_alph_with_the_configured_filter_and_compression() {
        let (w, h) = (32usize, 32usize);
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| [0x40, 0x80, 0xc0, ((i % w) * 7 + (i / w) * 13) as u8])
            .collect();
        let alph_of = |enc: WebpEncoder| -> u8 {
            let mut file = Vec::new();
            enc.encode_image(
                ImageRef::<Rgba8>::new(&rgba, dims(w as u32, h as u32)).unwrap(),
                &mut file,
            )
            .expect("rgba encode");
            let decoded: ImageBuf<Rgba8> = crate::WebpDecoder::new()
                .decode_image(&file)
                .expect("rgba decode");
            assert_eq!(decoded.as_samples().as_chunks::<4>().0.len(), w * h);
            for (got, want) in decoded.as_samples().chunks(4).zip(rgba.chunks(4)) {
                assert_eq!(got[3], want[3], "alpha is exact");
            }
            gamut_riff::WebpLayout::parse(&file)
                .expect("own output parses")
                .alph
                .expect("transparent lossy output carries ALPH")[0]
        };
        let best = alph_of(WebpEncoder::lossy(75).with_alpha_filter(AlphaFilter::Best));
        assert_eq!(best & 0x03, 1, "lossless storage");
        assert_ne!((best >> 2) & 0x03, 0, "Best finds the winning pre-filter");
        let none = alph_of(WebpEncoder::lossy(75).with_alpha_filter(AlphaFilter::None));
        assert_eq!(none & 0x0f, 0x01, "None stores the plane unfiltered");
        let raw = alph_of(WebpEncoder::lossy(75).with_alpha_compression(AlphaCompression::Raw));
        assert_eq!(raw & 0x03, 0, "Raw stores the plane uncompressed");
    }

    #[test]
    fn rejects_mismatched_buffer_length() {
        // Validation now lives at the ImageRef boundary, before the encoder is even called.
        assert!(ImageRef::<Rgb8>::new(&[0u8; 10], dims(2, 2)).is_err());
    }

    #[test]
    fn lossless_encodes_a_valid_webp_file() {
        // A solid 2x2 RGB image encodes to a RIFF/WebP file that the gamut decoder reads back
        // bit-exactly (the round-trip is the lossless guarantee).
        let mut out = Vec::new();
        let rgb = [0x10, 0x20, 0x30].repeat(4);
        let written = WebpEncoder::lossless()
            .encode_image(ImageRef::<Rgb8>::new(&rgb, dims(2, 2)).unwrap(), &mut out)
            .expect("encode");
        assert_eq!(written, out.len());
        assert_eq!(&out[0..4], b"RIFF");

        let decoded: ImageBuf<Rgb8> = crate::WebpDecoder::new()
            .decode_image(&out)
            .expect("decode");
        assert_eq!(decoded.dimensions(), dims(2, 2));
        assert_eq!(decoded.as_samples(), rgb.as_slice());
    }

    #[test]
    fn lossy_encodes_a_decodable_webp_file() {
        // Lossy now produces a RIFF/WebP the native decoder reads back to RGB of the right shape (the
        // pixels are lossy, so only structure is checked here; bit-exactness is the libwebp oracle).
        let mut out = Vec::new();
        let rgb = [40u8, 80, 120].repeat(16 * 16);
        let written = WebpEncoder::lossy(60)
            .encode_image(ImageRef::<Rgb8>::new(&rgb, dims(16, 16)).unwrap(), &mut out)
            .expect("lossy encode");
        assert_eq!(written, out.len());
        assert_eq!(&out[0..4], b"RIFF");
        let decoded: ImageBuf<Rgb8> = crate::WebpDecoder::new()
            .decode_image(&out)
            .expect("decode");
        assert_eq!(decoded.dimensions(), dims(16, 16));
        assert_eq!(decoded.as_samples().len(), 16 * 16 * 3);
    }

    #[test]
    fn lossy_rgba_round_trips_alpha_exactly() {
        // Transparent content: at the default alpha quality `100` the alpha is stored losslessly
        // (raw `ALPH`), so it round-trips
        // bit-exactly through the extended container; only the color is lossy.
        let (w, h) = (32u32, 24u32);
        let rgba: Vec<u8> = (0..(w * h) as usize)
            .flat_map(|i| {
                let (x, y) = (i as u32 % w, i as u32 / w);
                [
                    (x * 7) as u8,
                    (y * 9) as u8,
                    (x ^ y) as u8,
                    ((x * 5 + y * 3) & 0xff) as u8,
                ]
            })
            .collect();
        let mut file = Vec::new();
        WebpEncoder::lossy(75)
            .encode_image(
                ImageRef::<Rgba8>::new(&rgba, dims(w, h)).unwrap(),
                &mut file,
            )
            .expect("rgba encode");
        assert_eq!(&file[0..4], b"RIFF");

        let decoded: ImageBuf<Rgba8> = crate::WebpDecoder::new()
            .decode_image(&file)
            .expect("rgba decode");
        assert_eq!(decoded.dimensions(), dims(w, h));
        let dec_alpha: Vec<u8> = decoded
            .as_samples()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[3])
            .collect();
        let src_alpha: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        assert_eq!(dec_alpha, src_alpha, "alpha must round-trip losslessly");
    }

    #[test]
    fn opaque_rgba_uses_the_simple_lossy_format() {
        use gamut_riff::{RiffReader, WebpChunkId};
        let rgba = [120u8, 60, 200, 0xff].repeat(16 * 16);
        let mut file = Vec::new();
        WebpEncoder::lossy(60)
            .encode_image(
                ImageRef::<Rgba8>::new(&rgba, dims(16, 16)).unwrap(),
                &mut file,
            )
            .expect("rgba encode");
        // A fully-opaque image carries no alpha overhead — just a single `VP8 ` chunk.
        let ids: Vec<_> = RiffReader::new(&file)
            .unwrap()
            .map(|c| WebpChunkId::from(c.unwrap().fourcc))
            .collect();
        assert_eq!(ids, vec![WebpChunkId::Vp8]);
    }

    /// The base quantizer index (`y_ac_qi`, RFC 6386 §9.6) in the frame header of the `VP8 ` chunk
    /// of the WebP file `file`.
    fn base_q_index(file: &[u8]) -> u8 {
        vp8_frame_header(file).quant.y_ac
    }

    /// The frame header of the `VP8 ` chunk of the WebP file `file`.
    fn vp8_frame_header(file: &[u8]) -> crate::vp8::header::Vp8FrameHeader {
        use gamut_riff::{RiffReader, WebpChunkId};

        use crate::vp8::bool_coder::BoolDecoder;
        use crate::vp8::header::{
            UNCOMPRESSED_CHUNK_LEN, read_frame_header, read_uncompressed_chunk,
        };

        let vp8 = RiffReader::new(file)
            .unwrap()
            .filter_map(Result::ok)
            .find(|c| matches!(WebpChunkId::from(c.fourcc), WebpChunkId::Vp8))
            .expect("a lossy file carries a VP8 chunk")
            .payload;
        let chunk = read_uncompressed_chunk(vp8).unwrap();
        let part0_end = UNCOMPRESSED_CHUNK_LEN + chunk.first_partition_size as usize;
        let mut dec = BoolDecoder::new(&vp8[UNCOMPRESSED_CHUNK_LEN..part0_end]);
        read_frame_header(&chunk, &mut dec).0
    }

    #[test]
    fn quality_matches_libwebp_base_quantizer_without_sns() {
        // Differential against libwebp (issue #1204): with SNS off and one segment, libwebp's frame
        // header carries `QualityToCompression(quality)` unmodulated as its base quantizer, so the
        // same `quality` must put the same index in gamut's header at every `0..=100` once
        // gamut's SNS is off too (`with_sns_strength(0)`, which also settles on one segment).
        use libwebp_oracle::fixtures::photo_like_rgba;
        use libwebp_oracle::{LibwebpLossyConfig, libwebp_encode_lossy_rgba_config};

        let (w, h) = (16u32, 16u32);
        let rgba = photo_like_rgba(w, h, 0x00c0_ffee);
        for quality in 0u8..=100 {
            let libwebp = libwebp_encode_lossy_rgba_config(
                &rgba,
                w,
                h,
                &LibwebpLossyConfig {
                    quality: f32::from(quality),
                    filter_type: 1,
                    segments: 1,
                    method: 4,
                    filter_strength: 60,
                    filter_sharpness: 0,
                    sns_strength: 0,
                },
            );
            let mut gamut = Vec::new();
            WebpEncoder::lossy(quality)
                .with_sns_strength(0)
                .encode_image(
                    ImageRef::<Rgba8>::new(&rgba, dims(w, h)).unwrap(),
                    &mut gamut,
                )
                .expect("encode");
            assert_eq!(
                base_q_index(&gamut),
                base_q_index(&libwebp),
                "base quantizer at quality {quality}"
            );
        }
    }

    /// The frame header's loop-filter `(level, sharpness)` of a lossy WebP file.
    fn loop_filter(file: &[u8]) -> (u8, u8) {
        let lf = vp8_frame_header(file).loop_filter;
        (lf.level, lf.sharpness)
    }

    #[test]
    fn filter_level_and_sharpness_match_libwebp_without_sns() {
        // Differential against libwebp (issue #1205): with SNS off and one segment, libwebp's
        // frame header carries `SetupFilterStrength`'s level for the base quantizer, the
        // `filter_strength` and complexity `beta = 0`, and the configured `filter_sharpness`, so
        // the same quality, strength and sharpness must put the same pair in gamut's header.
        // Method 2: from method 3 libwebp may raise the level by an edge statistic of its RD mode
        // search (`VP8AdjustFilterStrength`), which gamut has no equivalent of. One macroblock is
        // one segment in gamut at SNS 0 whatever the filter strength.
        use libwebp_oracle::fixtures::photo_like_rgba;
        use libwebp_oracle::{LibwebpLossyConfig, libwebp_encode_lossy_rgba_config};

        let (w, h) = (16u32, 16u32);
        let rgba = photo_like_rgba(w, h, 0x00c0_ffee);
        for quality in (0u8..=100).step_by(3) {
            for (strength, sharpness) in [(60u8, 0u8), (0, 5), (20, 7), (100, 3), (45, 1)] {
                let libwebp = libwebp_encode_lossy_rgba_config(
                    &rgba,
                    w,
                    h,
                    &LibwebpLossyConfig {
                        quality: f32::from(quality),
                        filter_type: 1,
                        segments: 1,
                        method: 2,
                        filter_strength: i32::from(strength),
                        filter_sharpness: i32::from(sharpness),
                        sns_strength: 0,
                    },
                );
                let mut gamut = Vec::new();
                WebpEncoder::lossy(quality)
                    .with_effort(Effort::Fast)
                    .with_sns_strength(0)
                    .with_filter_strength(strength)
                    .with_filter_sharpness(sharpness)
                    .encode_image(
                        ImageRef::<Rgba8>::new(&rgba, dims(w, h)).unwrap(),
                        &mut gamut,
                    )
                    .expect("encode");
                assert_eq!(
                    loop_filter(&gamut),
                    loop_filter(&libwebp),
                    "quality {quality}, strength {strength}, sharpness {sharpness}"
                );
            }
        }
    }

    #[test]
    fn transparent_lossy_sets_the_vp8x_alpha_flag() {
        use gamut_riff::{RiffReader, Vp8xHeader, WebpChunkId};
        // A transparent lossy image is wrapped in an extended (VP8X) file whose feature header must
        // advertise alpha, so conformant decoders know to read the ALPH chunk.
        let rgba: Vec<u8> = (0..16 * 16u32)
            .flat_map(|i| [10u8, 20, 30, (i & 0x7f) as u8])
            .collect();
        let mut file = Vec::new();
        WebpEncoder::lossy(60)
            .encode_image(
                ImageRef::<Rgba8>::new(&rgba, dims(16, 16)).unwrap(),
                &mut file,
            )
            .expect("encode");
        let vp8x = RiffReader::new(&file)
            .unwrap()
            .filter_map(Result::ok)
            .find(|c| matches!(WebpChunkId::from(c.fourcc), WebpChunkId::Vp8x))
            .expect("transparent lossy must emit a VP8X chunk");
        assert!(
            Vp8xHeader::parse(vp8x.payload).unwrap().alpha,
            "VP8X must advertise alpha for a transparent image"
        );
    }

    #[test]
    fn encode_image_is_object_safe() {
        let mut out = Vec::new();
        let rgb = [7u8, 8, 9];
        let enc: &dyn EncodeImage<Rgb8> = &WebpEncoder::new();
        let written = enc
            .encode_image(ImageRef::<Rgb8>::new(&rgb, dims(1, 1)).unwrap(), &mut out)
            .expect("encode via trait");
        assert_eq!(written, out.len());
        assert_eq!(&out[0..4], b"RIFF");
    }

    /// The reservation is `len` zero bytes exactly — no slack, no framing. A signer sizes its store
    /// against this number, so a reservation that were merely "at least `len`" would be useless.
    #[test]
    fn with_c2pa_reserved_is_exactly_len_zero_bytes() {
        assert_eq!(
            WebpEncoder::lossless().with_c2pa_reserved(0).unwrap().c2pa,
            Some(vec![])
        );
        assert_eq!(
            WebpEncoder::lossless().with_c2pa_reserved(5).unwrap().c2pa,
            Some(vec![0, 0, 0, 0, 0])
        );
        assert_eq!(
            WebpEncoder::lossless().c2pa,
            None,
            "unconfigured by default"
        );
    }

    /// The reservation limit is the RIFF chunk size field itself, admitted right up to its ceiling
    /// and refused one past it. Testing the narrowing function rather than the builder is what makes
    /// the boundary reachable at all: pinning it through `with_c2pa_reserved` would mean allocating
    /// 4 GiB to watch the accepted side succeed.
    #[test]
    fn a_reservation_is_narrowed_to_the_uint32_size_field() {
        assert_eq!(reservation_len(0).expect("empty"), 0);
        assert_eq!(
            reservation_len(u32::MAX as usize).expect("the ceiling is admitted"),
            u32::MAX
        );
        // One past the ceiling is only expressible where `usize` is wider than `u32`; on a 32-bit
        // target (wasm32) no `usize` can exceed it, so there is nothing to refuse.
        if let Ok(past) = usize::try_from(u64::from(u32::MAX) + 1) {
            let err = reservation_len(past).expect_err("one past the ceiling is refused");
            assert_eq!(err.kind(), ErrorKind::Unsupported);
            assert!(err.to_string().contains("uint32 chunk size field"), "{err}");
        }
    }

    /// And the builder refuses such a length instead of reaching `vec![0; len]`, which panics with
    /// "capacity overflow" on a length no allocator can serve — CLAUDE.md forbids a panic on a
    /// library path.
    #[test]
    fn with_c2pa_reserved_refuses_a_length_it_cannot_represent() {
        let Ok(too_big) = usize::try_from(u64::from(u32::MAX) + 1) else {
            return; // 32-bit target: unreachable, as above.
        };
        let err = WebpEncoder::lossless()
            .with_c2pa_reserved(too_big)
            .expect_err("a reservation past the uint32 size field is refused");
        assert_eq!(err.kind(), ErrorKind::Unsupported);
    }

    fn chunk(fourcc: FourCc, payload: &[u8]) -> Chunk<'_> {
        Chunk { fourcc, payload }
    }

    /// Every FourCC `gamut-riff` classifies is refused, so the mistake is caught at the call that
    /// made it rather than resolved silently in favour of the pass-through copy.
    ///
    /// `ANIM` and `ANMF` are in the list deliberately. A hand-written table of "chunks with their
    /// own setter" left them out, and the encoder then accepted an `ANIM` chunk and wrote a file
    /// `WebpLayout::parse` refuses as having its reconstruction chunks out of order — an encoder
    /// steered into producing a file it cannot read back.
    #[test]
    fn with_unknown_chunks_refuses_every_chunk_the_container_defines() {
        let classified = [
            FourCc::VP8X,
            FourCc::VP8,
            FourCc::VP8L,
            FourCc::ALPH,
            FourCc::ICCP,
            FourCc::EXIF,
            FourCc::XMP,
            FourCc::ANIM,
            FourCc::ANMF,
            FourCc::C2PA,
        ];
        for reserved in classified {
            let err = WebpEncoder::lossless()
                .with_unknown_chunks(&[chunk(reserved, b"payload")])
                .err()
                .unwrap_or_else(|| panic!("{reserved} must be refused"));
            assert_eq!(err.kind(), ErrorKind::InvalidInput, "{reserved}");
            assert!(
                err.to_string().contains(&reserved.to_string()),
                "{reserved}: the error names the offending FourCC, got {err}"
            );
        }
        // A genuinely unknown FourCC is still accepted, and the check does not depend on position.
        let private = FourCc::from(*b"XYZW");
        let ok = WebpEncoder::lossless()
            .with_unknown_chunks(&[chunk(private, b"payload")])
            .expect("a private chunk is accepted");
        assert_eq!(ok.unknown, vec![(private, b"payload".to_vec())]);
        assert!(
            WebpEncoder::lossless()
                .with_unknown_chunks(&[chunk(private, b"a"), chunk(FourCc::C2PA, b"b")])
                .is_err(),
            "a reserved FourCC is refused wherever it sits in the list"
        );
    }

    /// A file carries exactly one store, so the two setters share one slot and the last call wins —
    /// including when the two kinds are mixed, which is the case a per-setter "last wins" would miss.
    #[test]
    fn the_last_c2pa_call_wins_whichever_kind_it_is() {
        assert_eq!(
            WebpEncoder::lossless()
                .with_c2pa(b"first")
                .with_c2pa(b"second")
                .c2pa,
            Some(b"second".to_vec())
        );
        assert_eq!(
            WebpEncoder::lossless()
                .with_c2pa_reserved(4)
                .unwrap()
                .with_c2pa(b"store")
                .c2pa,
            Some(b"store".to_vec())
        );
        assert_eq!(
            WebpEncoder::lossless()
                .with_c2pa(b"store")
                .with_c2pa_reserved(2)
                .unwrap()
                .c2pa,
            Some(vec![0, 0])
        );
    }

    /// The debug rendering names the store by length only: a manifest store is large and is not
    /// something a log should spill.
    #[test]
    fn debug_reports_the_store_length_not_its_bytes() {
        let rendered = format!("{:?}", WebpEncoder::lossless().with_c2pa(b"a store"));
        assert!(rendered.contains("c2pa: Some(7)"), "{rendered}");
        assert!(!rendered.contains("a store"), "{rendered}");
    }

    /// `encode_with_report` is `encode_image` plus a report — not a second encoding path — and it
    /// reports nothing when nothing was placed.
    #[test]
    fn encode_with_report_is_encode_image_plus_a_report() {
        let rgb = [0x10, 0x20, 0x30].repeat(4);
        let encoder = WebpEncoder::lossless();
        let image = || ImageRef::<Rgb8>::new(&rgb, dims(2, 2)).unwrap();

        let mut expected = Vec::new();
        encoder
            .encode_image(image(), &mut expected)
            .expect("encode");
        let (file, report) = reported(&encoder, image());
        assert_eq!(file, expected);
        assert_eq!(report.len, expected.len());
        assert_eq!(report.c2pa, None, "no store was configured");
    }

    /// Like `encode_image`, the report form appends; its length and range describe the appended
    /// file alone, so a caller writing several files into one buffer gets each file's own offsets.
    #[test]
    fn encode_with_report_appends_and_counts_from_its_own_file() {
        let rgb = [4u8, 5, 6].repeat(4);
        let encoder = WebpEncoder::lossless().with_c2pa(b"store");
        let (alone, alone_report) =
            reported(&encoder, ImageRef::<Rgb8>::new(&rgb, dims(2, 2)).unwrap());
        let mut out = b"prefix".to_vec();
        let report = encoder
            .encode_with_report(ImageRef::<Rgb8>::new(&rgb, dims(2, 2)).unwrap(), &mut out)
            .expect("encode");
        assert_eq!(&out[..6], b"prefix");
        assert_eq!(&out[6..], alone.as_slice());
        assert_eq!(report, alone_report);
    }

    /// Encodes `image` through `encode_with_report` into a fresh buffer, checking the reported
    /// length against it.
    fn reported(encoder: &WebpEncoder, image: ImageRef<'_, Rgb8>) -> (Vec<u8>, WebpEncodeReport) {
        let mut file = Vec::new();
        let report = encoder
            .encode_with_report(image, &mut file)
            .expect("encode");
        assert_eq!(report.len, file.len());
        (file, report)
    }

    /// The reported `C2PA` range, as indices into the encoded file.
    fn span(report: &WebpEncodeReport) -> Range<usize> {
        let span = report.c2pa.clone().expect("a store was configured");
        span.start as usize..span.end as usize
    }

    /// The reported range is the chunk's whole span (as #445 specifies): identifier, size field and
    /// payload, with the RIFF pad byte of an odd-length store left outside it.
    #[test]
    fn encode_with_report_names_the_whole_chunk_and_not_its_pad_byte() {
        let store = b"an odd-length manifest store!!"; // sized to an odd length below
        let store = &store[..29];
        assert_eq!(store.len() % 2, 1, "the fixture must exercise the pad byte");
        let rgb = [9u8, 8, 7].repeat(4);
        let (file, report) = reported(
            &WebpEncoder::lossless().with_c2pa(store),
            ImageRef::<Rgb8>::new(&rgb, dims(2, 2)).unwrap(),
        );

        let span = span(&report);
        assert_eq!(&file[span.start..span.start + 4], b"C2PA", "identifier");
        assert_eq!(
            &file[span.start + 4..span.start + 8],
            &(store.len() as u32).to_le_bytes(),
            "size field"
        );
        assert_eq!(&file[span.start + 8..span.end], store, "payload");
        assert_eq!(span.end, file.len() - 1, "the pad byte is outside the span");
        assert_eq!(
            file[file.len() - 1],
            0,
            "RFC 9649 §2.3: the pad byte is zero"
        );
    }

    /// The reported range is only handed back once the bytes inside it have been confirmed to be the
    /// configured store, so a signer can never be given a span over somebody else's bytes. The
    /// encoder cannot be made to write a second `C2PA` chunk — `with_unknown_chunks` refuses one and
    /// `write_extended_preserving` filters one — so this pins the checked claim from the inside: for
    /// every store the encoder accepts, the span it reports contains exactly that store.
    #[test]
    fn the_reported_span_always_contains_the_configured_store() {
        let rgb = [1u8, 2, 3].repeat(4);
        for store in [&b""[..], &b"x"[..], &b"even"[..], &[0xff; 64][..]] {
            let (file, report) = reported(
                &WebpEncoder::lossless().with_c2pa(store),
                ImageRef::<Rgb8>::new(&rgb, dims(2, 2)).unwrap(),
            );
            let span = span(&report);
            assert_eq!(span.len(), 8 + store.len(), "{store:?}: whole-chunk span");
            assert_eq!(&file[span.start + 8..span.end], store, "{store:?}: payload");
            assert_eq!(
                MetadataChunks::read(&file).unwrap().c2pa,
                Some(store),
                "{store:?}: and the reader agrees"
            );
        }
    }

    /// The reserve-then-fill flow only works if filling a reservation disturbs nothing else: two
    /// equal-length stores must give two files that differ in exactly the reported span, so a hash
    /// taken with that span excluded survives the substitution.
    #[test]
    fn filling_a_reservation_changes_only_the_reported_span() {
        let rgb = [3u8, 5, 7].repeat(9);
        let image = || ImageRef::<Rgb8>::new(&rgb, dims(3, 3)).unwrap();
        let encode = |store: &[u8]| reported(&WebpEncoder::lossless().with_c2pa(store), image());

        let (reserved, report) = reported(
            &WebpEncoder::lossless().with_c2pa_reserved(8).unwrap(),
            image(),
        );
        let (first, first_report) = encode(b"11111111");
        let (second, second_report) = encode(b"22222222");

        assert_eq!(first_report.c2pa, report.c2pa);
        assert_eq!(second_report.c2pa, report.c2pa);
        let span = span(&report);
        assert_eq!(first.len(), reserved.len());
        assert_eq!(second.len(), reserved.len());
        for (label, filled) in [
            ("reserved", &reserved),
            ("first", &first),
            ("second", &second),
        ] {
            assert_eq!(
                filled[..span.start],
                reserved[..span.start],
                "{label}: before"
            );
            assert_eq!(filled[span.end..], reserved[span.end..], "{label}: after");
        }
        assert_eq!(
            &reserved[span.start + 8..span.end],
            &[0; 8],
            "the reservation is zeros"
        );
        assert_ne!(first[span.clone()], second[span], "the stores differ");
    }
}

//! The public WebP decoder: parses the RIFF container and routes to the VP8/VP8L bitstream decoder.
//!
//! Container parsing and format routing are implemented (via [`gamut_riff`]). The lossless **VP8L**
//! and lossy **VP8** bitstreams are decoded natively; an extended **VP8X** file is parsed and its
//! inner bitstream decoded. Decoding to [`Rgba8`](gamut_core::Rgba8) applies a lossy file's `ALPH`
//! alpha chunk and preserves a VP8L stream's own alpha.
//!
//! Every typed decode runs one container traversal producing the file's *native* layout, then hands
//! it to [`gamut_core::convert`] — so WebP applies the same widening and narrowing rules as every
//! other gamut decoder. Decoding a genuinely transparent file to [`Rgb8`](gamut_core::Rgb8) would
//! discard the alpha channel, so it is refused unless
//! [`WebpDecoder::with_convert_policy`] permits it.
//!
//! Every decode is bounded by caller-set resource limits ([`WebpDecoder::with_limits`]), checked
//! against the bitstream's own header before any frame-sized allocation and before any backend is
//! offered the job.
//!
//! A lossy bitstream's 4:2:0 chroma is reconstructed with libwebp's fancy upsampler by default
//! ([`ChromaUpsampling::Interpolated`], via [`gamut_dsp::upsample::libwebp`]). With the
//! libwebp-exact YUV→RGB inverse that makes the RGB byte-identical to `dwebp`'s default decode,
//! which the crate's oracle tests pin. [`WebpDecoder::with_chroma_upsampling`] selects
//! [`ChromaUpsampling::Nearest`] (`dwebp -nofancy`).
//!
//! [`WebpDecoder::with_scaled_size`] decodes to a smaller (or larger) size through
//! the `rescale` module's port of libwebp's rescaler, byte-identical to libwebp's scaled decode.
//!
//! Alpha is presented straight (unassociated), as WebP stores it, unless
//! [`WebpDecoder::with_premultiplied_output`] asks for it premultiplied, which
//! [`gamut_core::convert::premultiply_alpha`] then does.

use core::num::NonZeroUsize;
use std::fmt;
use std::sync::{Arc, Mutex};

use gamut_color::{ChromaUpsampling, ColorRange};
use gamut_core::convert::{ConvertPolicy, RawImage, convert_from_raw, premultiply_alpha};
use gamut_core::{
    DecodeImage, DecodeLimits, Dimensions, Error, ImageBuf, Pixel, PixelFormat, RawMetadata,
    Result, Rgb8, Rgba8,
};
use gamut_riff::{MetadataChunks, WebpChunkId, WebpLayout};

use crate::alpha;
use crate::backend::{
    DecodedWebp, DecoderRegistry, Vp8Planes, WebpCodestream, WebpCodestreamDecoder, WebpStreamInfo,
    decode_with_backends, peek_dimensions,
};
use crate::rescale::{self, ScaledSize, bypasses_loop_filter};
use crate::vp8::frame::pad_byte_follows;
use crate::vp8l::decoder::{argb_to_rgb8, argb_to_rgba8, decode as decode_vp8l};

/// Bytes the budget charges per pixel: the 8-bit RGBA frame, the widest layout a WebP decodes to and
/// the size of the VP8L decoder's own ARGB working buffer.
const BUDGET_BYTES_PER_PIXEL: u64 = 4;

/// Decodes a WebP file to interleaved 8-bit RGB ([`Rgb8`]) or RGBA ([`Rgba8`]).
///
/// gamut ships its own decoder because every WebP decoder in the Rust ecosystem ultimately wraps
/// libwebp; a `#![forbid(unsafe_code)]` decoder removes that crate's memory-unsafety exposure.
/// The codestream itself may be decoded by a pluggable backend added with
/// [`with_backend`](Self::with_backend) — a hardware VP8 decoder, say; with none added (the
/// default) the crate's own `vp8`/`vp8l` decoders run. See the crate docs for the fallback
/// contract.
///
/// # Resource limits
///
/// A WebP's few header bytes can declare a 16384×16384 frame — 1 GiB of RGBA — so the decoder
/// bounds what it will decode with a [`DecodeLimits`] ([`with_limits`](Self::with_limits)). The
/// default is the workspace's [`DecodeLimits::new`] — 32768 per side and 16384 × 16384 pixels, no
/// byte budget — which admits every frame the format can declare (VP8L codes each side in 14 bits,
/// RFC 9649 §3.2, so no side exceeds 16384); set a byte budget, or tighten the dimension caps, when
/// the application knows its domain. Every bound is checked against the
/// `VP8 ` key-frame or `VP8L` header before any frame-sized allocation, and before any
/// [backend](Self::with_backend) is offered the job; a file over any limit is refused with an
/// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error. With a
/// [scaled size](Self::with_scaled_size) the limits bound the scaled output instead.
#[derive(Clone)]
pub struct WebpDecoder {
    /// Pluggable codestream decoders, tried in push order ahead of the built-in tails.
    backends: DecoderRegistry,
    /// Which lossy layout conversions a typed decode may perform.
    policy: ConvertPolicy,
    /// The resource bounds a decode enforces.
    limits: DecodeLimits,
    /// How a lossy bitstream's 4:2:0 chroma is reconstructed.
    upsampling: ChromaUpsampling,
    /// Whether an alpha-carrying layout is presented with premultiplied (associated) alpha.
    premultiplied: bool,
    /// The output size of a scaled decode, or `None` to decode at the file's own size.
    scaled: Option<ScaledSize>,
}

impl Default for WebpDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for WebpDecoder {
    /// Renders the number of installed backends (a backend need not be `Debug`) and the limits.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebpDecoder")
            .field("backends", &self.backends.len())
            .field("limits", &self.limits)
            .field("upsampling", &self.upsampling)
            .field("premultiplied", &self.premultiplied)
            .field("scaled", &self.scaled)
            .finish_non_exhaustive()
    }
}

impl WebpDecoder {
    /// Creates a decoder with the default configuration: no backends, the lossless
    /// [`ConvertPolicy`], the workspace's default [`DecodeLimits`] (no byte budget),
    /// [`ChromaUpsampling::Interpolated`], unpremultiplied (straight) alpha, and no scaling.
    #[must_use]
    pub fn new() -> Self {
        Self {
            backends: DecoderRegistry::new(),
            policy: ConvertPolicy::default(),
            limits: DecodeLimits::new(),
            upsampling: ChromaUpsampling::default(),
            premultiplied: false,
            scaled: None,
        }
    }

    /// Decodes to `size` instead of the file's own dimensions — libwebp's `use_scaling` with
    /// `scaled_width` / `scaled_height`, libvips' `webpload` `scale`, `dwebp -scale`. Off by
    /// default. (Not to be confused with the encoder's
    /// [`with_target_size`](crate::WebpEncoder::with_target_size), a file-size budget in bytes.)
    ///
    /// The picture is resampled by a port of libwebp's `WebPRescaler` (box-averaging to shrink,
    /// bilinear to enlarge), and the result is **byte-identical to libwebp's scaled decode** at the
    /// same size, which the crate's oracle tests pin. libwebp's scaled path differs from its
    /// full-size one, and so does this decode:
    ///
    /// - A lossy image's 4:2:0 chroma is rescaled straight to the output size, so
    ///   [`with_chroma_upsampling`](Self::with_chroma_upsampling) does not apply. When both sides
    ///   shrink below three quarters of the original, the VP8 loop filter is skipped, as libwebp
    ///   skips it (the averaging would erase its effect); a pushed [backend](Self::with_backend)
    ///   decodes the codestream as it always does, so its output is rescaled as it comes.
    /// - A lossless image is rescaled with premultiplied alpha, so the colour of a transparent pixel
    ///   does not bleed into its neighbours.
    ///
    /// The [limits](Self::with_limits) bound the **output** size: the dimension caps and byte budget
    /// are checked against the scaled dimensions, before any frame-sized allocation, so a caller can
    /// make a thumbnail of an image whose full size its limits refuse. The decoder still
    /// reconstructs the full-size frame before rescaling it (libwebp rescales row by row as it
    /// decodes), so a scaled decode's transient memory is that of a full-size decode; see
    /// `STATUS.md`. The scaled size must not exceed `i32::MAX / 2` on either side, libwebp's own
    /// bound.
    ///
    /// # Example
    ///
    /// ```
    /// use core::num::NonZeroU32;
    /// use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8};
    /// use gamut_webp::{ScaledSize, WebpDecoder, WebpEncoder};
    ///
    /// let pixels = vec![200u8; 64 * 48 * 3];
    /// let image = ImageRef::<Rgb8>::new(&pixels, Dimensions::new(64, 48)?)?;
    /// let mut file = Vec::new();
    /// WebpEncoder::lossless().encode_image(image, &mut file)?;
    ///
    /// let width = NonZeroU32::new(16).expect("non-zero");
    /// let thumb: ImageBuf<Rgb8> = WebpDecoder::new()
    ///     .with_scaled_size(ScaledSize::from_width(width))
    ///     .decode_image(&file)?;
    /// assert_eq!(thumb.dimensions(), Dimensions::new(16, 12)?);
    /// # Ok::<(), gamut_core::Error>(())
    /// ```
    #[must_use]
    pub fn with_scaled_size(mut self, size: ScaledSize) -> Self {
        self.scaled = Some(size);
        self
    }

    /// The dimensions a decode of a `source`-sized frame produces: `source` itself, or the
    /// [scaled size](Self::with_scaled_size) resolved against it.
    fn output_dimensions(&self, source: Dimensions) -> Result<Dimensions> {
        self.scaled
            .map_or(Ok(source), |target| target.resolve(source))
    }

    /// Accepts a thread budget, for symmetry with
    /// [`WebpEncoder::with_threads`](crate::WebpEncoder::with_threads) and libwebp's
    /// `use_threads`, and **currently ignores it**: every decode runs on the calling thread,
    /// whatever the count. The decoded pixels never depend on it, now or once it is honoured.
    ///
    /// libwebp's decoder threads only pipeline a lossy frame's loop filter behind its
    /// macroblock parsing, row by row; gamut's VP8 decoder reconstructs a whole frame before it
    /// filters, so there is no second stage to overlap yet. The setting is accepted rather than
    /// absent so a caller can pass one budget to both directions and gain from it when it lands;
    /// `STATUS.md` tracks it.
    #[must_use]
    pub fn with_threads(self, threads: NonZeroUsize) -> Self {
        let _ = threads;
        self
    }

    /// Presents alpha-carrying output with premultiplied (associated) alpha when `premultiplied`
    /// is `true` — libwebp's `MODE_rgbA` — instead of the straight alpha WebP stores. Off by
    /// default.
    ///
    /// Each colour sample of a [`Rgba8`] decode becomes `round(colour × alpha / 255)` by
    /// [`gamut_core::convert::premultiply_alpha`], the one place gamut premultiplies, so a fully
    /// transparent pixel decodes to transparent black and an opaque one is unchanged. That is the
    /// correctly rounded product; libwebp's `MODE_rgbA` uses a fixed-point multiply that truncates
    /// instead, so its premultiplied colour can sit one below gamut's. Premultiplying discards
    /// colour precision under partial alpha — see `premultiply_alpha` — and a [`Rgb8`] decode,
    /// which carries no alpha, is unaffected.
    #[must_use]
    pub fn with_premultiplied_output(mut self, premultiplied: bool) -> Self {
        self.premultiplied = premultiplied;
        self
    }

    /// Sets the resource bounds ([`DecodeLimits`]) the decoder enforces; a frame over any of them is
    /// refused with an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error before
    /// any allocation.
    ///
    /// The default, [`DecodeLimits::new`], caps each side at 32768 and the frame at 16384 × 16384
    /// pixels, and sets no byte budget. A byte budget charges the frame at **four bytes per
    /// pixel** (`width × height × 4`, the 8-bit RGBA frame) whatever the file turns out to hold:
    /// whether a lossless image is opaque is known only after it is decoded, and the limit has to
    /// be decided from the header alone. So a budget admits the same frames whether they are later
    /// presented as [`Rgb8`] or [`Rgba8`].
    #[must_use]
    pub fn with_limits(mut self, limits: DecodeLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Enforces the dimension, pixel-count and byte-budget limits against the frame a codestream
    /// header declares.
    fn check_limits(&self, dims: Dimensions) -> Result<()> {
        if !self.limits.admits_dimensions(dims.width(), dims.height()) {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "WebP: image exceeds the dimension limit",
            ));
        }
        // Two `u32` sides times four cannot overflow `u64`, and `usize` widens into `u64` losslessly
        // on every target Rust supports, so the comparison is exact.
        let bytes = u64::from(dims.width()) * u64::from(dims.height()) * BUDGET_BYTES_PER_PIXEL;
        if bytes > self.limits.max_image_bytes() as u64 {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "WebP: image exceeds the size limit",
            ));
        }
        Ok(())
    }

    /// Adds a codestream decoder backend, returning the updated decoder so calls chain.
    ///
    /// Backends are tried in the order they are added, ahead of the built-in `vp8`/`vp8l`
    /// decoders, which remain the implicit tails and cannot be removed. A backend declines a job
    /// by returning `false` from [`supports`](WebpCodestreamDecoder::supports); once it accepts,
    /// its error propagates unchanged and no other decoder is tried.
    ///
    /// Cloning a `WebpDecoder` copies its backend list: the clone shares the backend instances
    /// already added (the same objects, and the same interior state), but a backend added to one
    /// afterwards is not seen by the other.
    #[must_use]
    pub fn with_backend(mut self, backend: impl WebpCodestreamDecoder + Send + 'static) -> Self {
        self.backends.push(Arc::new(Mutex::new(backend)));
        self
    }

    /// Decodes one codestream `payload` through the registry, falling back to the built-in decoder
    /// when every backend declines (or when the codestream header cannot even be peeked, in which
    /// case the built-in decoder reports the parse error).
    ///
    /// The resource limits are enforced here, on the output size the peeked header gives, ahead of
    /// every decoder. A header that cannot be peeked is one both built-in decoders reject while
    /// reading it — [`peek_dimensions`] runs their own header readers — so it never reaches a
    /// frame-sized allocation unchecked.
    /// `padded` is [`pad_byte_follows`] for a VP8 `payload`, `false` for VP8L.
    fn decode_codestream(
        &self,
        codestream: WebpCodestream,
        payload: &[u8],
        padded: bool,
    ) -> Result<DecodedWebp> {
        let peeked = peek_dimensions(codestream, payload);
        let mut loop_filter = true;
        if let Some(dims) = peeked {
            let output = self.output_dimensions(dims)?;
            self.check_limits(output)?;
            loop_filter = !bypasses_loop_filter(dims, output);
            if let Some(raster) = decode_with_backends(
                &self.backends,
                &WebpStreamInfo::new(codestream, dims),
                payload,
            )? {
                return Ok(raster);
            }
        }
        match codestream {
            WebpCodestream::Vp8 => Ok(DecodedWebp::Yuv420(
                crate::vp8::frame::decode_frame_with_loop_filter(payload, padded, loop_filter)?
                    .to_yuv420()?,
            )),
            WebpCodestream::Vp8l => {
                let (dimensions, pixels) = decode_vp8l(payload)?;
                Ok(DecodedWebp::Argb { dimensions, pixels })
            }
        }
    }

    /// Unwraps a lossless decode result, which is ARGB by construction (the registry rejects a
    /// backend that returns the other variant).
    fn expect_argb(raster: DecodedWebp) -> Result<(Dimensions, Vec<u32>)> {
        match raster {
            DecodedWebp::Argb { dimensions, pixels } => Ok((dimensions, pixels)),
            DecodedWebp::Yuv420(_) => Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "WebP: VP8L decode produced a YUV raster",
            )),
        }
    }

    /// Unwraps a lossy decode result, which is YUV by construction (the registry rejects a backend
    /// that returns the other variant). Its planes are 4:2:0 by construction too: every way a
    /// pushed backend can build a [`Vp8Planes`] fixes or checks the layout.
    fn expect_yuv(raster: DecodedWebp) -> Result<Vp8Planes> {
        match raster {
            DecodedWebp::Yuv420(yuv) => Ok(yuv),
            DecodedWebp::Argb { .. } => Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "WebP: VP8 decode produced an ARGB raster",
            )),
        }
    }

    /// Selects which lossy conversions a typed decode may perform.
    ///
    /// Defaults to [`ConvertPolicy::lossless`], under which a file that genuinely carries
    /// transparency cannot be decoded as [`Rgb8`]. A file whose alpha is entirely opaque still
    /// decodes as [`Rgb8`], because discarding an all-opaque alpha channel loses nothing.
    #[must_use]
    pub fn with_convert_policy(mut self, policy: ConvertPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Selects how a lossy (VP8) bitstream's 4:2:0 chroma is reconstructed before conversion to
    /// RGB, whichever decoder produced the planes.
    ///
    /// Defaults to [`ChromaUpsampling::Interpolated`], libwebp's fancy upsampler: the output is
    /// byte-identical to `dwebp`'s default decode. [`ChromaUpsampling::Nearest`] replicates each
    /// chroma sample across its 2×2 block (`dwebp -nofancy`). Lossless (VP8L) images carry no
    /// subsampled chroma and are unaffected.
    #[must_use]
    pub fn with_chroma_upsampling(mut self, upsampling: ChromaUpsampling) -> Self {
        self.upsampling = upsampling;
        self
    }

    /// Reads a WebP file's embedded metadata chunks without decoding any pixels.
    ///
    /// Walks the top-level RIFF chunks and copies out the three metadata payloads verbatim: the
    /// `EXIF` chunk's bare TIFF stream (a WebP file stores no `"Exif\0\0"` signature, unlike a JPEG
    /// APP1 segment) and the `XMP ` packet (RFC 9649 §2.7.3), and the `ICCP` colour profile
    /// (§2.7.2; absent means sRGB is assumed). The spec permits at most one chunk of each kind and
    /// lets readers keep only the first, which is what this does; the `VP8X` feature flags are
    /// advisory, so a payload is surfaced because its chunk is present rather than because a flag
    /// advertises it. A simple (single-bitstream) file, which cannot conformantly carry metadata,
    /// yields [`RawMetadata::default`].
    ///
    /// Payloads are never parsed or re-serialized, so each is byte-for-byte the one a writer
    /// embedded and can be borrowed straight into `gamut-metadata`'s `MetadataBlock`; with the
    /// `metadata` feature, the facade's `TypedMetadata` reads the returned value directly. A C2PA
    /// manifest store is not metadata in this sense: [`c2pa_span`](crate::c2pa_span) and
    /// [`c2pa_summary`](crate::c2pa_summary) locate it. The limits do not apply: no pixels are
    /// decoded.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if `data`
    /// is not a valid RIFF/WebP file, or if a chunk's declared size runs past the end of the data.
    ///
    /// # Example
    ///
    /// ```
    /// use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
    /// use gamut_webp::{RawMetadata, WebpDecoder, WebpEncoder};
    ///
    /// let icc = b"opaque ICC profile bytes";
    /// let pixels = [10u8, 20, 30];
    /// let image = ImageRef::<Rgb8>::new(&pixels, Dimensions::new(1, 1)?)?;
    /// let mut file = Vec::new();
    /// WebpEncoder::lossless().encode_image(image, &mut file)?;
    /// assert_eq!(WebpDecoder::new().metadata(&file)?, RawMetadata::default());
    ///
    /// file.clear();
    /// WebpEncoder::lossless()
    ///     .with_icc_profile(icc)
    ///     .encode_image(image, &mut file)?;
    /// let meta = WebpDecoder::new().metadata(&file)?;
    /// assert_eq!(meta.icc.as_deref(), Some(icc.as_slice()));
    /// # Ok::<(), gamut_core::Error>(())
    /// ```
    pub fn metadata(&self, data: &[u8]) -> Result<RawMetadata> {
        let chunks = MetadataChunks::read(data)?;
        let mut meta = RawMetadata::default();
        meta.exif = chunks.exif.map(<[u8]>::to_vec);
        meta.xmp = chunks.xmp.map(<[u8]>::to_vec);
        meta.icc = chunks.icc.map(<[u8]>::to_vec);
        Ok(meta)
    }

    /// Sorts the container's chunks and locates the image bitstream.
    ///
    /// [`WebpLayout::parse`] is the single container walk behind the pixel path: it validates the
    /// `VP8X` header, enforces the spec's reconstruction-chunk order, and hands back the `ALPH` and
    /// bitstream payloads (RFC 9649 §2.7).
    fn layout(data: &[u8]) -> Result<(WebpLayout<'_>, WebpCodestream, &[u8])> {
        let layout = WebpLayout::parse(data)?;
        let (id, payload) = layout.bitstream.ok_or_else(|| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "WebP: no VP8/VP8L bitstream chunk")
        })?;
        let codestream = match id {
            WebpChunkId::Vp8l => WebpCodestream::Vp8l,
            _ => WebpCodestream::Vp8,
        };
        Ok((layout, codestream, payload))
    }

    /// Decodes the WebP file in `data` to the interleaved 8-bit layout it natively carries,
    /// returning the samples with the [`PixelFormat`] describing them.
    ///
    /// One decode serves every typed request: a lossy `VP8` bitstream becomes RGB, gaining an alpha
    /// channel only when an `ALPH` chunk supplies one, and a lossless `VP8L` bitstream becomes RGBA
    /// unless every pixel is opaque. Reporting `Rgb8` for a fully opaque image is what keeps the
    /// common "decode this WebP as RGB" request lossless rather than making it depend on a policy.
    fn decode_native(&self, data: &[u8]) -> Result<(Dimensions, PixelFormat, Vec<u8>)> {
        let (layout, codestream, payload) = Self::layout(data)?;
        match codestream {
            WebpCodestream::Vp8l => {
                let raster = self.decode_codestream(WebpCodestream::Vp8l, payload, false)?;
                let (source, mut argb) = Self::expect_argb(raster)?;
                let dims = self.output_dimensions(source)?;
                if self.scaled.is_some() {
                    argb = rescale::rescale_argb(&argb, source, dims);
                }
                let mut out = Vec::new();
                // A VP8L stream always codes an alpha channel, but most images are fully opaque;
                // reporting those as RGB keeps an `Rgb8` request lossless.
                let format = if argb.iter().all(|&p| (p >> 24) as u8 == 0xff) {
                    argb_to_rgb8(&argb, &mut out);
                    PixelFormat::Rgb8
                } else {
                    argb_to_rgba8(&argb, &mut out);
                    PixelFormat::Rgba8
                };
                Ok((dims, format, out))
            }
            WebpCodestream::Vp8 => {
                let padded = pad_byte_follows(data, layout.trailing_bytes, payload);
                let raster = self.decode_codestream(WebpCodestream::Vp8, payload, padded)?;
                let yuv = Self::expect_yuv(raster)?;
                let source = yuv.dimensions();
                let dims = self.output_dimensions(source)?;
                // WebP/VP8 is limited-range BT.601; decode with the matching inverse.
                let rgb = if self.scaled.is_some() {
                    rescale::rescale_yuv420_to_rgb8(yuv.planes(), source, dims)
                } else {
                    yuv.as_planar()
                        .to_rgb8_bt601(ColorRange::Limited, self.upsampling)?
                };
                // A lossy bitstream carries no alpha of its own: it exists only when the extended
                // container supplies an `ALPH` chunk.
                let Some(payload) = layout.alph else {
                    return Ok((dims, PixelFormat::Rgb8, rgb));
                };
                let (src_w, src_h) = (source.width() as usize, source.height() as usize);
                let mut alpha = alpha::read_alph(payload, src_w, src_h)?;
                let (w, h) = (dims.width() as usize, dims.height() as usize);
                if self.scaled.is_some() {
                    alpha = rescale::rescale_plane(&alpha, (src_w, src_h), (w, h), 1);
                }
                let mut out = Vec::with_capacity(w * h * 4);
                for (px, &a) in rgb.as_chunks::<3>().0.iter().zip(alpha.iter()) {
                    out.extend_from_slice(&[px[0], px[1], px[2], a]);
                }
                Ok((dims, PixelFormat::Rgba8, out))
            }
        }
    }

    /// Decodes `data` and presents it as pixel layout `P`, premultiplying its alpha when
    /// [`with_premultiplied_output`](Self::with_premultiplied_output) asks (a layout without alpha
    /// is left as it is).
    fn present<P: Pixel<Sample = u8>>(&self, data: &[u8]) -> Result<ImageBuf<P>> {
        let (dims, format, pixels) = self.decode_native(data)?;
        let mut image = convert_from_raw(RawImage::new(&pixels, format, dims)?, self.policy)?;
        if self.premultiplied {
            premultiply_alpha(&mut image);
        }
        Ok(image)
    }
}

impl DecodeImage<Rgb8> for WebpDecoder {
    /// An opaque file decodes straight to RGB. One that genuinely carries transparency needs an
    /// [`AlphaPolicy`](gamut_core::convert::AlphaPolicy) -- see [`WebpDecoder::with_convert_policy`].
    fn decode_image(&self, data: &[u8]) -> Result<ImageBuf<Rgb8>> {
        self.present(data)
    }
}

impl DecodeImage<Rgba8> for WebpDecoder {
    /// A file without transparency gains an opaque alpha channel; one with an `ALPH` chunk or a
    /// VP8L alpha channel keeps it.
    fn decode_image(&self, data: &[u8]) -> Result<ImageBuf<Rgba8>> {
        self.present(data)
    }
}

#[cfg(test)]
mod tests {
    use core::num::NonZeroU32;

    use gamut_riff::{FourCc, RiffReader, RiffWriter, write_simple_lossless, write_simple_lossy};

    use super::*;
    use crate::vp8l::bit_io::BitWriter;
    use crate::vp8l::header::Vp8lHeader;
    use crate::vp8l::prefix::write_simple_prefix_code;

    /// Builds a simple-lossless WebP file holding a solid-color `width`×`height` VP8L image.
    fn solid_lossless_webp(width: u32, height: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
        let mut w = BitWriter::new();
        Vp8lHeader::from_dimensions(Dimensions::new(width, height).unwrap(), false)
            .unwrap()
            .write(&mut w);
        w.write_bits(0, 1); // no transforms
        w.write_bits(0, 1); // no color cache
        w.write_bits(0, 1); // single meta prefix code
        write_simple_prefix_code(&mut w, &[u16::from(g)]);
        write_simple_prefix_code(&mut w, &[u16::from(r)]);
        write_simple_prefix_code(&mut w, &[u16::from(b)]);
        write_simple_prefix_code(&mut w, &[0xff]); // alpha (opaque)
        write_simple_prefix_code(&mut w, &[0]); // distance (unused)
        write_simple_lossless(&w.finish()).unwrap()
    }

    #[test]
    fn debug_renders_the_backend_count_the_limits_and_the_upsampling() {
        let decoder = WebpDecoder::new()
            .with_limits(
                DecodeLimits::new()
                    .with_max_width(3)
                    .with_max_height(5)
                    .with_max_pixels(6)
                    .with_max_image_bytes(7),
            )
            .with_chroma_upsampling(ChromaUpsampling::Nearest)
            .with_premultiplied_output(true)
            .with_scaled_size(ScaledSize::exact(Dimensions::new(2, 1).unwrap()));
        assert_eq!(
            format!("{decoder:?}"),
            "WebpDecoder { backends: 0, limits: DecodeLimits { max_width: 3, max_height: 5, \
             max_pixels: 6, max_image_bytes: 7, max_scans: 500 }, upsampling: Nearest, premultiplied: true, \
             scaled: Some(ScaledSize { width: 2, height: 1 }), .. }"
        );
        assert!(
            !WebpDecoder::new().premultiplied,
            "straight alpha by default"
        );
        assert_eq!(WebpDecoder::new().scaled, None, "no scaling by default");
    }

    /// With a scaled size the limits bound the output: a frame whose full size every limit
    /// refuses decodes to a thumbnail inside them, and a scaled size over them is refused before
    /// any decoder runs.
    #[test]
    fn a_scaled_size_moves_the_limits_to_the_output() {
        let file = solid_lossless_webp(40, 30, 0x12, 0x34, 0x56);
        let thumb_limits = DecodeLimits::new()
            .with_max_width(4)
            .with_max_height(3)
            .with_max_pixels(12)
            .with_max_image_bytes(48);
        let full: Result<ImageBuf<Rgb8>> = WebpDecoder::new()
            .with_limits(thumb_limits)
            .decode_image(&file);
        assert!(full.is_err(), "the full 40x30 frame is over every limit");
        let thumb: ImageBuf<Rgb8> = WebpDecoder::new()
            .with_limits(thumb_limits)
            .with_scaled_size(ScaledSize::exact(Dimensions::new(4, 3).unwrap()))
            .decode_image(&file)
            .unwrap();
        assert_eq!(thumb.dimensions(), Dimensions::new(4, 3).unwrap());
        assert_eq!(thumb.as_samples(), [0x12, 0x34, 0x56].repeat(12).as_slice());
        let over: Result<ImageBuf<Rgb8>> = WebpDecoder::new()
            .with_limits(thumb_limits)
            .with_scaled_size(ScaledSize::exact(Dimensions::new(4, 4).unwrap()))
            .decode_image(&file);
        assert!(matches!(
            over,
            Err(error) if error.kind() == gamut_core::ErrorKind::Unsupported
        ));
    }

    /// A scaled size beyond the rescaler's range is refused on the decode path too, not only by
    /// `ScaledSize::resolve`.
    #[test]
    fn an_out_of_range_scaled_size_is_refused() {
        let file = solid_lossless_webp(2, 2, 1, 2, 3);
        let huge = NonZeroU32::new(u32::MAX).unwrap();
        let got: Result<ImageBuf<Rgb8>> = WebpDecoder::new()
            .with_limits(
                DecodeLimits::new()
                    .with_max_width(u32::MAX)
                    .with_max_height(u32::MAX),
            )
            .with_scaled_size(ScaledSize::from_width(huge))
            .decode_image(&file);
        assert!(matches!(
            got,
            Err(error) if error.kind() == gamut_core::ErrorKind::Unsupported
        ));
    }

    /// A pushed VP8 backend that counts the jobs it is offered and decodes each with the built-in
    /// frame decoder, loop filter always on, as a backend that knows nothing of scaling would.
    struct FilteringVp8Backend(Arc<std::sync::atomic::AtomicUsize>);

    impl WebpCodestreamDecoder for FilteringVp8Backend {
        fn supports(&mut self, info: &WebpStreamInfo) -> bool {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            info.codestream() == WebpCodestream::Vp8
        }

        fn decode(&mut self, _info: &WebpStreamInfo, payload: &[u8]) -> Result<DecodedWebp> {
            let frame = crate::vp8::frame::decode_frame_with_loop_filter(payload, false, true)?;
            Ok(DecodedWebp::Yuv420(frame.to_yuv420()?))
        }
    }

    /// A 64×48 lossy file with fine detail at a low quality, so its loop filter moves pixels.
    fn textured_lossy_webp() -> Vec<u8> {
        use gamut_core::{EncodeImage, ImageRef};
        let (w, h) = (64u32, 48u32);
        let rgb: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [
                    ((x * 37) ^ (y * 11)) as u8,
                    (x * y) as u8,
                    (x * 5 + y * 23) as u8,
                ]
            })
            .collect();
        let mut file = Vec::new();
        crate::WebpEncoder::lossy(20)
            .encode_image(
                ImageRef::<Rgb8>::new(&rgb, Dimensions::new(w, h).unwrap()).unwrap(),
                &mut file,
            )
            .unwrap();
        file
    }

    /// With a scaled size the limits are checked against the output before any pushed backend is
    /// offered the job: a scaled size over them reaches no backend, one inside them does.
    #[test]
    fn a_scaled_size_over_the_limits_reaches_no_backend() {
        let file = textured_lossy_webp();
        let offered = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let decoder = WebpDecoder::new()
            .with_limits(DecodeLimits::new().with_max_width(16).with_max_height(12))
            .with_backend(FilteringVp8Backend(Arc::clone(&offered)));
        let over: Result<ImageBuf<Rgb8>> = decoder
            .clone()
            .with_scaled_size(ScaledSize::exact(Dimensions::new(17, 12).unwrap()))
            .decode_image(&file);
        assert!(matches!(
            over,
            Err(error) if error.kind() == gamut_core::ErrorKind::Unsupported
        ));
        assert_eq!(offered.load(std::sync::atomic::Ordering::Relaxed), 0);
        let thumb: ImageBuf<Rgb8> = decoder
            .with_scaled_size(ScaledSize::exact(Dimensions::new(16, 12).unwrap()))
            .decode_image(&file)
            .unwrap();
        assert_eq!(thumb.dimensions(), Dimensions::new(16, 12).unwrap());
        assert_eq!(offered.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    /// A pushed backend's VP8 planes are rescaled as it returns them: its loop filter stays on
    /// even where a shrink below three quarters makes the built-in decoder skip it, which is the
    /// divergence `STATUS.md` records.
    #[test]
    fn a_backend_s_planes_are_rescaled_with_its_loop_filter() {
        let file = textured_lossy_webp();
        let (_, _, payload) = WebpDecoder::layout(&file).unwrap();
        let filtered = crate::vp8::frame::decode_frame_with_loop_filter(payload, false, true)
            .unwrap()
            .to_yuv420()
            .unwrap();
        let (source, output) = (filtered.dimensions(), Dimensions::new(16, 12).unwrap());
        assert!(
            bypasses_loop_filter(source, output),
            "the fixture shrinks below 3/4"
        );
        let want = rescale::rescale_yuv420_to_rgb8(filtered.planes(), source, output);
        let scaled = ScaledSize::exact(output);
        let got: ImageBuf<Rgb8> = WebpDecoder::new()
            .with_backend(FilteringVp8Backend(Arc::default()))
            .with_scaled_size(scaled)
            .decode_image(&file)
            .unwrap();
        assert_eq!(got.as_samples(), want.as_slice());
        let built_in: ImageBuf<Rgb8> = WebpDecoder::new()
            .with_scaled_size(scaled)
            .decode_image(&file)
            .unwrap();
        assert_ne!(
            built_in.as_samples(),
            want.as_slice(),
            "the built-in decoder skips the filter the backend applied"
        );
    }

    /// The thread budget is accepted and, for now, changes nothing: every other setting survives
    /// it.
    #[test]
    fn with_threads_keeps_every_other_setting() {
        let decoder = WebpDecoder::new()
            .with_limits(DecodeLimits::new().with_max_width(9))
            .with_chroma_upsampling(ChromaUpsampling::Nearest)
            .with_premultiplied_output(true);
        let threaded = decoder.clone().with_threads(NonZeroUsize::new(4).unwrap());
        assert_eq!(format!("{threaded:?}"), format!("{decoder:?}"));
    }

    /// Encodes a 23×17 RGBA image whose alpha sweeps every value, with colour that is not already
    /// premultiplied, through `encoder`.
    fn sweeping_alpha_file(encoder: &crate::WebpEncoder) -> Vec<u8> {
        use gamut_core::{EncodeImage, ImageRef};
        let (w, h) = (23u32, 17u32);
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| [200, (i * 3) as u8, 77, (i * 5 % 256) as u8])
            .collect();
        let mut file = Vec::new();
        encoder
            .encode_image(
                ImageRef::<Rgba8>::new(&rgba, Dimensions::new(w, h).unwrap()).unwrap(),
                &mut file,
            )
            .unwrap();
        file
    }

    /// Premultiplied output is the straight decode put through `gamut_core`'s
    /// `premultiply_alpha`, byte for byte, for alpha carried in a lossless `VP8L` stream and in a
    /// lossy file's `ALPH` chunk alike — and it actually moves the colour of this image.
    #[test]
    fn premultiplied_output_is_the_straight_decode_premultiplied() {
        for encoder in [
            crate::WebpEncoder::lossless(),
            crate::WebpEncoder::lossy(80),
        ] {
            let file = sweeping_alpha_file(&encoder);
            let mut want: ImageBuf<Rgba8> = WebpDecoder::new().decode_image(&file).unwrap();
            let straight = want.clone();
            premultiply_alpha(&mut want);
            let got: ImageBuf<Rgba8> = WebpDecoder::new()
                .with_premultiplied_output(true)
                .decode_image(&file)
                .unwrap();
            assert_eq!(got, want);
            assert_ne!(
                got, straight,
                "the fixture's colour is not premultiplied already"
            );
            let off: ImageBuf<Rgba8> = WebpDecoder::new()
                .with_premultiplied_output(true)
                .with_premultiplied_output(false)
                .decode_image(&file)
                .unwrap();
            assert_eq!(off, straight, "the last call wins");
        }
    }

    /// An `Rgb8` decode has no alpha to associate, so premultiplication leaves it alone — even when
    /// a policy drops a real alpha channel on the way.
    #[test]
    fn premultiplied_output_leaves_rgb_untouched() {
        use gamut_core::convert::AlphaPolicy;
        let file = sweeping_alpha_file(&crate::WebpEncoder::lossless());
        let policy = ConvertPolicy::lossless().with_alpha(AlphaPolicy::Drop);
        let straight: ImageBuf<Rgb8> = WebpDecoder::new()
            .with_convert_policy(policy)
            .decode_image(&file)
            .unwrap();
        let premultiplied: ImageBuf<Rgb8> = WebpDecoder::new()
            .with_convert_policy(policy)
            .with_premultiplied_output(true)
            .decode_image(&file)
            .unwrap();
        assert_eq!(premultiplied, straight);
    }

    #[test]
    fn default_limits_are_the_workspace_default() {
        assert_eq!(WebpDecoder::new().limits, DecodeLimits::new());
    }

    #[test]
    fn metadata_copies_the_three_payloads_and_not_the_store() {
        use gamut_riff::{Chunk, Vp8xHeader, write_extended_preserving};
        let vp8l = RiffReader::new(&solid_lossless_webp(1, 1, 1, 2, 3))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .payload
            .to_vec();
        let chunks = MetadataChunks {
            icc: Some(b"icc"),
            exif: Some(b"II*\0"),
            xmp: Some(b"<x/>"),
            c2pa: Some(b"\0\0\0\x08jumb"),
        };
        let header = Vp8xHeader {
            canvas_width: 1,
            canvas_height: 1,
            ..Default::default()
        };
        let file = write_extended_preserving(
            &header,
            &chunks,
            &[Chunk {
                fourcc: FourCc::VP8L,
                payload: &vp8l,
            }],
            &[],
        )
        .unwrap();
        let meta = WebpDecoder::new().metadata(&file).unwrap();
        assert_eq!(meta.exif.as_deref(), Some(&b"II*\0"[..]));
        assert_eq!(meta.xmp.as_deref(), Some(&b"<x/>"[..]));
        assert_eq!(meta.icc.as_deref(), Some(&b"icc"[..]));
        assert_eq!(
            WebpDecoder::new()
                .metadata(&solid_lossless_webp(1, 1, 1, 2, 3))
                .unwrap(),
            RawMetadata::default()
        );
        assert!(WebpDecoder::new().metadata(b"not a webp").is_err());
    }

    #[test]
    fn decodes_lossless_container_to_rgb8() {
        let file = solid_lossless_webp(2, 2, 0x12, 0x34, 0x56);
        let got: ImageBuf<Rgb8> = WebpDecoder::new().decode_image(&file).unwrap();
        assert_eq!(got.dimensions(), Dimensions::new(2, 2).unwrap());
        assert_eq!(got.as_samples(), [0x12, 0x34, 0x56].repeat(4).as_slice());
    }

    #[test]
    fn routes_lossy_container_to_vp8() {
        // A `VP8 ` chunk reaches the VP8 decoder, which rejects this malformed (non-key-frame, 3-byte)
        // payload rather than panicking.
        let file = write_simple_lossy(&[0x9d, 0x01, 0x2a]).unwrap();
        let got: Result<ImageBuf<Rgb8>> = WebpDecoder::new().decode_image(&file);
        assert!(got.is_err());
    }

    #[test]
    fn decodes_extended_container_with_inner_bitstream() {
        use gamut_riff::{Chunk, Vp8xHeader, write_extended};
        // A VP8X feature header followed by a VP8L bitstream decodes to the inner image (the alpha
        // flag's `ALPH` chunk is handled in a later milestone).
        let inner = solid_lossless_webp(2, 2, 0x11, 0x22, 0x33);
        let vp8l = RiffReader::new(&inner)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .payload
            .to_vec();
        let header = Vp8xHeader {
            canvas_width: 2,
            canvas_height: 2,
            ..Default::default()
        };
        let file = write_extended(
            &header,
            &[Chunk {
                fourcc: FourCc::VP8L,
                payload: &vp8l,
            }],
        )
        .unwrap();
        let got: ImageBuf<Rgb8> = WebpDecoder::new()
            .decode_image(&file)
            .expect("decode VP8X file");
        assert_eq!(got.dimensions(), Dimensions::new(2, 2).unwrap());
        assert_eq!(got.as_samples(), [0x11, 0x22, 0x33].repeat(4).as_slice());
    }

    #[test]
    fn rejects_extended_container_without_bitstream() {
        // A VP8X header with no following bitstream chunk has nothing to decode.
        let header = gamut_riff::Vp8xHeader {
            canvas_width: 4,
            canvas_height: 4,
            ..Default::default()
        };
        let file = gamut_riff::write_extended(&header, &[]).unwrap();
        let got: Result<ImageBuf<Rgb8>> = WebpDecoder::new().decode_image(&file);
        assert!(matches!(
            got,
            Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
        ));
    }

    #[test]
    fn skips_leading_metadata_then_decodes_bitstream() {
        // A leading metadata chunk must be skipped; the VP8L chunk that follows is decoded.
        let vp8l = {
            let full = solid_lossless_webp(1, 1, 9, 8, 7);
            // Extract just the VP8L chunk payload from the simple-lossless file.
            RiffReader::new(&full)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .payload
                .to_vec()
        };
        let mut w = RiffWriter::new();
        w.write_chunk(FourCc::ICCP, &[1, 2, 3, 4]).unwrap();
        w.write_chunk(FourCc::VP8L, &vp8l).unwrap();
        let file = w.finish().unwrap();
        let got: ImageBuf<Rgb8> = WebpDecoder::new().decode_image(&file).unwrap();
        assert_eq!(got.dimensions(), Dimensions::new(1, 1).unwrap());
        assert_eq!(got.as_samples(), [9, 8, 7].as_slice());
    }

    #[test]
    fn errors_when_no_bitstream_chunk() {
        let mut w = RiffWriter::new();
        w.write_chunk(FourCc::EXIF, &[0xee; 6]).unwrap();
        let file = w.finish().unwrap();
        let err: Result<ImageBuf<Rgb8>> = WebpDecoder::new().decode_image(&file);
        assert!(matches!(
            err,
            Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
        ));
    }

    #[test]
    fn rejects_non_riff_data() {
        let err: Result<ImageBuf<Rgb8>> = WebpDecoder::new().decode_image(b"not a webp");
        assert!(matches!(
            err,
            Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
        ));
    }

    #[test]
    fn decodes_lossless_container_to_rgba8() {
        // A VP8L file decoded to RGBA carries the stream's own alpha (opaque here). Pins the VP8L arm
        // of the RGBA decoder, which deleting would route to "no bitstream".
        let file = solid_lossless_webp(2, 2, 0x12, 0x34, 0x56);
        let got: ImageBuf<Rgba8> = WebpDecoder::new().decode_image(&file).unwrap();
        assert_eq!(got.dimensions(), Dimensions::new(2, 2).unwrap());
        assert_eq!(
            got.as_samples(),
            [0x12, 0x34, 0x56, 0xff].repeat(4).as_slice()
        );
    }

    #[test]
    fn rejects_malformed_vp8x_header() {
        // A VP8X chunk with a too-short payload (a valid one is 10 bytes) is malformed: the decoder
        // must parse-and-reject it, not silently skip to the inner bitstream. Pins the VP8X arm of
        // both the RGB and RGBA paths.
        let inner = solid_lossless_webp(2, 2, 1, 2, 3);
        let vp8l = RiffReader::new(&inner)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .payload
            .to_vec();
        let mut w = RiffWriter::new();
        w.write_chunk(FourCc::VP8X, &[0u8; 4]).unwrap();
        w.write_chunk(FourCc::VP8L, &vp8l).unwrap();
        let file = w.finish().unwrap();
        let rgb: Result<ImageBuf<Rgb8>> = WebpDecoder::new().decode_image(&file);
        assert!(
            rgb.is_err(),
            "RGB decode must reject a malformed VP8X header"
        );
        let rgba: Result<ImageBuf<Rgba8>> = WebpDecoder::new().decode_image(&file);
        assert!(
            rgba.is_err(),
            "RGBA decode must reject a malformed VP8X header"
        );
    }
}

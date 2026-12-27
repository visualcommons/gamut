//! The AVIF decode surface: [`Av1`], AVIF's binding into the shared HEIF pipeline, and
//! [`AvifDecoder`], the [`DecodeImage`] entry point that runs a file's primary item through it.
//!
//! Everything around the coded picture — the item model, the `grid`/`iden`/`iovl` derivations,
//! the [`DecodeLimits`] size bounds and the work caps, YCbCr → RGB, alpha and the `clap`/`irot`/`imir`
//! transforms — is `gamut-heif`'s. What is AVIF's is the coded `av01` item: its `av1C`
//! configuration ([`Av1Config`]), the AVIF still-image payload constraints
//! ([`Av1Config::validate_still_payload`]), the colour its AV1 sequence header signals, and the
//! [`Av1CodestreamDecoder`] backends — then `gamut-av1`'s own decoder — that decode it.

use std::fmt;
use std::sync::{Arc, Mutex};

use gamut_av1::SequenceHeader;
use gamut_color::{BitDepth, ChromaSubsampling, ChromaUpsampling};
use gamut_core::convert::{AlphaPolicy, ConvertPolicy, DepthPolicy, convert};
use gamut_core::{
    Cicp, DecodeImage, Error, ImageBuf, RawMetadata, Result, Rgb8, Rgb16, Rgba8, Rgba16,
};
use gamut_heif::{
    AlphaChroma, Codestream, DecodeLimits, DecodeOptions, DecodedFrame, HeifImage, HeifItem,
    ItemKind,
};
use gamut_isobmff::{ColourInformation, IsoBmffImage};

use crate::av1c::Av1Config;
use crate::backend::{Av1CodestreamDecoder, DecoderRegistry, decode_software};
#[cfg(doc)]
use crate::container::AvifContainer;
use crate::container::sequence_header;

/// AVIF's binding into the shared HEIF decode pipeline: the `av01` coded item, its `av1C`
/// configuration, its [`Av1CodestreamDecoder`] backends and, behind them, `gamut-av1`'s
/// [`Av1Decoder`](gamut_av1::Av1Decoder) as the built-in tail.
///
/// Never instantiated — it names the codec as a type parameter of `gamut-heif`'s surfaces, which
/// decode **any** item of a parsed file, where [`AvifDecoder`] decodes the primary one:
///
/// ```
/// use std::sync::{Arc, Mutex};
///
/// use gamut_avif::{
///     Av1, Av1CodestreamDecoder, Av1Config, AvifContainer, AvifEncoder, DecodeLimits, DecodeOptions,
/// };
/// use gamut_codec_abi::Registry;
/// use gamut_color::ChromaSubsampling;
/// use gamut_core::{Dimensions, EncodeImage, ImageRef, Result, Rgb8};
/// use gamut_heif::DecodedFrame;
///
/// /// A stand-in for a real AV1 decoder: a mid-grey frame of the configured layout.
/// struct Grey;
/// impl Av1CodestreamDecoder for Grey {
///     fn supports(&mut self, _config: &Av1Config) -> bool {
///         true
///     }
///     fn decode_still(&mut self, config: &Av1Config, _payload: &[u8], _limits: DecodeLimits) -> Result<DecodedFrame> {
///         let size = Dimensions::new(2, 2)?;
///         let chroma = config.chroma_subsampling();
///         let (cw, ch) = chroma.chroma_dimensions(2, 2);
///         let c = vec![128; (cw * ch) as usize];
///         DecodedFrame::new(size, 8, chroma, vec![128; 4], c.clone(), c)
///     }
/// }
///
/// let pixels = [0u8; 2 * 2 * 3];
/// let file = AvifEncoder::new().encode_to_vec(ImageRef::<Rgb8>::new(&pixels, Dimensions::new(2, 2)?)?)?;
/// let container = AvifContainer::parse(&file)?;
/// let image = container.image();
///
/// let mut backends: Registry<dyn Av1CodestreamDecoder + Send> = Registry::new();
/// backends.push(Arc::new(Mutex::new(Grey)));
/// let frame = image.decode_item_planar::<Av1>(image.primary_item().id(), &backends, DecodeOptions::default())?;
/// assert_eq!((frame.width(), frame.height(), frame.chroma()), (2, 2, ChromaSubsampling::Cs444));
/// # Ok::<(), gamut_core::Error>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Av1 {}

impl Codestream for Av1 {
    type Config = Av1Config;
    type Backend = dyn Av1CodestreamDecoder + Send;
    const ORIGIN: &'static str = env!("CARGO_PKG_NAME");
    const CONFIGURATION_BOX: [u8; 4] = *b"av1C";
    /// Real-world AVIF alpha items are routinely coded 4:2:0 or 4:4:4 with meaningless chroma, and
    /// libavif reads only their luma; so does this crate.
    const ALPHA: AlphaChroma = AlphaChroma::Any;

    fn is_coded_item(item_type: &[u8; 4]) -> bool {
        item_type == b"av01"
    }

    fn parse_config(data: &[u8]) -> Result<Av1Config> {
        Av1Config::parse(data)
    }

    fn validate_still_payload(config: &Av1Config, payload: &[u8]) -> Result<()> {
        config.validate_still_payload(payload)
    }

    /// The `color_config()` of the AV1 sequence header the item is coded under (AVIF v1.2.0
    /// §2.2.1): the payload's, else `configOBUs`'.
    fn signalled_colour(config: &Av1Config, payload: &[u8]) -> Result<Cicp> {
        Ok(config.sequence_header(payload)?.color.cicp)
    }

    fn supports(backend: &mut Self::Backend, config: &Av1Config) -> bool {
        backend.supports(config)
    }

    fn decode(
        backend: &mut Self::Backend,
        config: &Av1Config,
        payload: &[u8],
        limits: DecodeLimits,
    ) -> Result<DecodedFrame> {
        backend.decode_still(config, payload, limits)
    }

    /// Decodes with `gamut-av1`'s [`Av1Decoder`](gamut_av1::Av1Decoder), under `limits`.
    fn decode_tail(
        config: &Av1Config,
        payload: &[u8],
        limits: DecodeLimits,
    ) -> Result<DecodedFrame> {
        decode_software(config, payload, limits)
    }
}

/// Decodes an AVIF file's primary image — to [`Rgb8`], [`Rgb16`], [`Rgba8`] or [`Rgba16`]
/// through [`DecodeImage`], or to its planar samples through [`decode_planar`](Self::decode_planar) — in pure Rust, or with
/// the AV1 codestream decoded by the [`Av1CodestreamDecoder`] backends added with
/// [`with_backend`](Self::with_backend).
///
/// The container, the item derivations and the presentation are decoded by `gamut-heif`; only the
/// coded AV1 picture is handed to a backend (dav1d, a platform hardware decoder, …). A decoder
/// with no backend — or whose every backend declines the item — decodes it with `gamut-av1`'s
/// [`Av1Decoder`](gamut_av1::Av1Decoder), which refuses a coding tool it does not reconstruct
/// ([`Av1Decoder::decode`](gamut_av1::Av1Decoder::decode) lists them) with its own
/// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error naming the tool.
///
/// ```
/// use gamut_avif::{AvifDecoder, AvifEncoder};
/// use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8, Rgba8};
///
/// let pixels = [255, 0, 0, 0, 255, 0];
/// let image = ImageRef::<Rgb8>::new(&pixels, Dimensions::new(2, 1)?)?;
/// let avif = AvifEncoder::lossless().encode_to_vec(image)?;
///
/// let decoded: ImageBuf<Rgba8> = AvifDecoder::new().decode_image(&avif)?;
/// assert_eq!(decoded.as_samples(), [255, 0, 0, 255, 0, 255, 0, 255]);
/// # Ok::<(), gamut_core::Error>(())
/// ```
///
/// [`Rgba8`] presents 8-bit coded frames (a deeper frame is refused with
/// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) unless
/// [`with_narrow_to_8bit`](Self::with_narrow_to_8bit) opts into narrowing it) and [`Rgba16`] any
/// coded depth scaled to the full 16-bit range; both apply the item's colour, alpha (colour
/// declared premultiplied is un-premultiplied, as libavif does, unless
/// [`with_unpremultiply`](Self::with_unpremultiply) turns that off), `iovl` compositing and
/// `clap`/`irot`/`imir` (skipped under
/// [`with_ignore_transformations`](Self::with_ignore_transformations)).
///
/// [`Rgb8`] and [`Rgb16`] are the same presentation without its alpha channel. An image that is
/// opaque throughout loses nothing by that; one with real transparency is refused with
/// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) unless
/// [`with_convert_policy`](Self::with_convert_policy) says whether to drop the alpha or composite
/// over a background.
///
/// # Resource limits
///
/// Every surface decodes under [`DecodeLimits`] ([`with_limits`](Self::with_limits)) — libavif's
/// default dimension and pixel caps, checked against each `grid`/`iovl` canvas and `ispe` before
/// the buffer it sizes is allocated, and against each frame a backend returns before anything is
/// derived from it — plus per-call caps on backend decodes and derived-item evaluations
/// ([`with_item_limits`](Self::with_item_limits)), so a hostile file is refused with a typed error
/// rather than exhausting memory or time.
///
/// A backend allocates its frame itself, so it is handed the limits too, and is expected to hold
/// the frame size its codestream states to them before it allocates
/// ([`Av1CodestreamDecoder::decode_still`]).
///
/// # Cloning shares backends
///
/// Backends are held behind [`Arc`]`<`[`Mutex`]`<…>>`, so a clone drives **the same** backend
/// objects, while a backend added to one afterwards is not seen by the other.
#[derive(Clone)]
pub struct AvifDecoder {
    /// The codestream decoders, tried in the order they were added.
    backends: DecoderRegistry,
    /// The limits, chroma upsampling and presentation switches every decode runs under.
    options: DecodeOptions,
    /// Which lossy conversions a typed decode may perform.
    policy: ConvertPolicy,
}

impl Default for AvifDecoder {
    /// [`AvifDecoder::new`].
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for AvifDecoder {
    /// Renders the number of backends (a backend need not be `Debug`), the options and the
    /// policy.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AvifDecoder")
            .field("backends", &self.backends.len())
            .field("options", &self.options)
            .field("policy", &self.policy)
            .finish()
    }
}

impl AvifDecoder {
    /// A decoder with no backend but the built-in `gamut-av1` tail, the default [`DecodeLimits`], and
    /// [`ChromaUpsampling::Interpolated`] (libavif's default conversion).
    #[must_use]
    pub fn new() -> Self {
        Self {
            backends: DecoderRegistry::new(),
            options: DecodeOptions::default(),
            policy: ConvertPolicy::lossless(),
        }
    }

    /// Adds an [`Av1CodestreamDecoder`] backend. Backends are tried in the order they are added;
    /// [`supports`](Av1CodestreamDecoder::supports) returning `false` is the only fall-through,
    /// and a backend that accepts an item and then fails returns its error unchanged.
    ///
    /// `Send` is required here, where the backend is inserted, not by the trait.
    #[must_use]
    pub fn with_backend(mut self, backend: impl Av1CodestreamDecoder + Send + 'static) -> Self {
        self.backends.push(Arc::new(Mutex::new(backend)));
        self
    }

    /// Replaces the image-size limits every decode runs under. Of [`DecodeLimits`], the side and
    /// pixel-count bounds and the byte budget apply — each output buffer held to the budget on
    /// its own, its bytes counted as [`DecodeOptions`](gamut_heif::DecodeOptions) documents — and
    /// the scan bound is not consulted. Every backend is handed these limits with the codestream.
    #[must_use]
    pub fn with_limits(mut self, limits: DecodeLimits) -> Self {
        self.options = self.options.with_limits(limits);
        self
    }

    /// Replaces the work caps every decode runs under: at most `max_decoded_items` backend
    /// decodes and `max_derived_items` `grid`/`iden`/`iovl` evaluations per call
    /// ([`DecodeOptions::with_item_limits`]; defaults 131072 and 1024).
    #[must_use]
    pub fn with_item_limits(mut self, max_decoded_items: u32, max_derived_items: u32) -> Self {
        self.options = self
            .options
            .with_item_limits(max_decoded_items, max_derived_items);
        self
    }

    /// Selects how 4:2:0 and 4:2:2 chroma is reconstructed before colour conversion on the RGBA
    /// surfaces. The default is [`ChromaUpsampling::Interpolated`], libavif's.
    #[must_use]
    pub fn with_chroma_upsampling(mut self, upsampling: ChromaUpsampling) -> Self {
        self.options = self.options.with_chroma_upsampling(upsampling);
        self
    }

    /// Selects whether colour the file declares premultiplied (a `prem` reference to its alpha)
    /// is divided back out by that alpha on the RGBA surfaces. The default is `true`, libavif's
    /// (`alphaPremultiplied = false`); `false` returns the colour as coded
    /// ([`DecodeOptions::unpremultiply`]).
    #[must_use]
    pub fn with_unpremultiply(mut self, unpremultiply: bool) -> Self {
        self.options = self.options.with_unpremultiply(unpremultiply);
        self
    }

    /// Selects whether the RGBA surfaces skip `clap`/`irot`/`imir`, presenting the image as
    /// decoded — libheif's `ignore_transformations`. The default is `false`
    /// ([`DecodeOptions::ignore_transformations`]).
    #[must_use]
    pub fn with_ignore_transformations(mut self, ignore_transformations: bool) -> Self {
        self.options = self
            .options
            .with_ignore_transformations(ignore_transformations);
        self
    }

    /// Selects whether [`Rgba8`] narrows a frame coded deeper than 8 bits (round-to-nearest, as
    /// libavif's `depth = 8` conversion does) instead of refusing it. The default is `false`
    /// ([`DecodeOptions::narrow_to_8bit`]).
    #[must_use]
    pub fn with_narrow_to_8bit(mut self, narrow_to_8bit: bool) -> Self {
        self.options = self.options.with_narrow_to_8bit(narrow_to_8bit);
        self
    }

    /// Selects which lossy conversions a typed decode may perform.
    ///
    /// Defaults to [`ConvertPolicy::lossless`], under which an image that genuinely carries
    /// transparency cannot be decoded as [`Rgb8`] or [`Rgb16`]; its alpha policy says how to lose
    /// the channel instead. A policy that permits [`DepthPolicy::Rescale`] also lets the 8-bit
    /// layouts narrow a deeper frame, as [`with_narrow_to_8bit`](Self::with_narrow_to_8bit) does.
    #[must_use]
    pub fn with_convert_policy(mut self, policy: ConvertPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Decodes the primary item to its planar frame — native bit depth and chroma, with `grid`
    /// and `iden` derivations resolved but no colour conversion, alpha, `clap`, `irot` or `imir`:
    /// the surface for a caller with its own colour pipeline.
    ///
    /// # Errors
    ///
    /// Any error [`AvifContainer::parse`] would return for `data`; the error of the backend that
    /// accepted a coded item, or of the built-in [`Av1Decoder`](gamut_av1::Av1Decoder) when none
    /// did, unchanged; and the pipeline's refusals —
    /// derivation cycles, a limit from [`with_limits`](Self::with_limits) or
    /// [`with_item_limits`](Self::with_item_limits), a malformed `av1C` or a payload outside the
    /// AVIF still-image constraints.
    pub fn decode_planar(&self, data: &[u8]) -> Result<DecodedFrame> {
        let image = Self::parse(data)?;
        image.decode_item_planar::<Av1>(image.primary_item().id(), &self.backends, self.options)
    }

    /// The EXIF, XMP and ICC payloads the file carries for its primary item, verbatim: the `Exif`
    /// item's TIFF stream (its `exif_tiff_header_offset` applied), the XMP `mime` item's packet
    /// and the primary item's ICC `colr` profile, each present only when the file carries it.
    /// AVIF has no IPTC-IIM item type, and its C2PA store is a top-level box
    /// ([`AvifContainer::c2pa_slot`]), not an item, so neither is among them. No backend is
    /// involved.
    /// This is [`HeifImage::primary_metadata`] over the parsed file.
    ///
    /// # Errors
    ///
    /// Any error [`AvifContainer::parse`] would return for `data`, and any
    /// [`HeifImage::primary_metadata`] returns: an
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error when the `Exif`
    /// item's offset field is short or points past the payload, and
    /// [`gamut_heif::ENCODED_XMP`] when the XMP item declares a `content_encoding`.
    pub fn metadata(&self, data: &[u8]) -> Result<RawMetadata> {
        Self::parse(data)?.primary_metadata::<Av1>()
    }

    /// What the file's boxes and AV1 sequence headers say about its primary image and the alpha of
    /// it, without decoding any pixels. No backend is involved.
    ///
    /// A derived image is described by the coded one it is made from: the source of an `iden`, the
    /// first tile of a `grid`, the first input of an `iovl`.
    ///
    /// # Errors
    ///
    /// Any error [`AvifContainer::parse`] would return for `data` but those of its byte accounting,
    /// an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for a derivation
    /// that names no item or does not end, and the errors of [`AvifContainer::av1_sequence_header`]
    /// for a coded item reached.
    pub fn info(&self, data: &[u8]) -> Result<AvifInfo> {
        let image = Self::parse(data)?;
        let primary = lineage(&image, image.primary_item())?;
        let header = coded_header(&primary)?;
        // The alpha is that of the first item on the way down to have one, as in decoding.
        let alpha = primary
            .iter()
            .find_map(|item| image.alpha_auxiliary_of(item.id()));
        let alpha_bit_depth = match alpha {
            Some(alpha) => Some(coded_header(&lineage(&image, alpha)?)?.color.bit_depth),
            None => None,
        };
        let nclx = primary
            .iter()
            .find_map(|item| match item.presentation_colour() {
                Some(ColourInformation::Nclx(cicp)) => Some(*cicp),
                _ => None,
            });
        Ok(AvifInfo {
            bit_depth: header.color.bit_depth,
            monochrome: header.color.subsampling == ChromaSubsampling::Cs400,
            alpha_bit_depth,
            premultiplied: primary.iter().any(|item| image.is_premultiplied(item.id())),
            cicp: nclx.unwrap_or(header.color.cicp),
            icc_profile: primary
                .iter()
                .find_map(|item| item.icc_profile())
                .map(<[u8]>::to_vec),
            has_gain_map: image.items().any(|item| {
                item.kind() == ItemKind::Unknown(*b"tmap")
                    || item.auxiliary_type() == Some(APPLE_GAIN_MAP)
            }),
        })
    }

    /// The policy an RGB decode converts under: the caller's, except that a wholly `opaque` alpha
    /// channel carries nothing to lose and is dropped under every policy.
    fn rgb_policy(&self, opaque: bool) -> ConvertPolicy {
        if opaque {
            self.policy.with_alpha(AlphaPolicy::Drop)
        } else {
            self.policy
        }
    }

    /// The semantic view of `data` — the parse [`AvifContainer::parse`] starts with, without its
    /// byte-accounting walk, which no decode reads.
    fn parse(data: &[u8]) -> Result<HeifImage> {
        HeifImage::new(IsoBmffImage::parse(data)?)
    }
}

/// What [`AvifDecoder::info`] reads about a file without decoding it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvifInfo {
    /// The bit depth the colour samples are coded at.
    pub bit_depth: BitDepth,
    /// Whether the image is coded without chroma, so that decoded pixels are grey.
    pub monochrome: bool,
    /// The bit depth of the alpha auxiliary, which may differ from that of the colour, or `None`
    /// where the image has none. For a `grid` whose tiles have alpha of their own, that of the
    /// first tile.
    pub alpha_bit_depth: Option<BitDepth>,
    /// Whether the colour is declared multiplied by alpha ([`HeifImage::is_premultiplied`]). The
    /// RGBA surfaces divide it back out unless [`AvifDecoder::with_unpremultiply`] turns that off.
    pub premultiplied: bool,
    /// The colour the RGBA surfaces convert with: the `nclx` `colr` property, or else what the AV1
    /// sequence header signals. A backend that reports a colour of its own is not consulted.
    pub cicp: Cicp,
    /// The ICC profile, which describes the decoded RGB where there is one.
    pub icc_profile: Option<Vec<u8>>,
    /// Whether the file holds a gain map, as ISO 21496-1 stores it (a `tmap` item) or as Apple
    /// does (an auxiliary image). Decoding does not apply it.
    pub has_gain_map: bool,
}

/// The `aux_type` of the gain map in Apple's HDR photos.
const APPLE_GAIN_MAP: &str = "urn:com:apple:photo:2020:aux:hdrgainmap";

/// `item`, the first item it is derived from, and so on down to the coded one.
fn lineage<'a>(image: &'a HeifImage, item: HeifItem<'a>) -> Result<Vec<HeifItem<'a>>> {
    let mut lineage = vec![item];
    let mut item = item;
    while matches!(
        item.kind(),
        ItemKind::Grid | ItemKind::Identity | ItemKind::Overlay
    ) {
        let source = item.derivation_target_ids().first();
        item = source
            .and_then(|&id| image.item(id))
            // A chain without a cycle is no longer than the file has items.
            .filter(|_| lineage.len() < image.as_isobmff().items.len())
            .ok_or_else(|| {
                Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "AVIF: a derived item does not lead to a coded one",
                )
            })?;
        lineage.push(item);
    }
    Ok(lineage)
}

/// The sequence header of the coded item that ends `lineage`, which is never empty.
fn coded_header(lineage: &[HeifItem<'_>]) -> Result<SequenceHeader> {
    sequence_header(lineage[lineage.len() - 1])
}

impl DecodeImage<Rgba8> for AvifDecoder {
    /// Decodes the primary item to 8-bit RGBA; a frame coded deeper than 8 bits is refused unless
    /// [`AvifDecoder::with_narrow_to_8bit`] is set.
    fn decode_image(&self, data: &[u8]) -> Result<ImageBuf<Rgba8>> {
        let image = Self::parse(data)?;
        let narrow = self.options.narrow_to_8bit || self.policy.depth() == DepthPolicy::Rescale;
        let options = self.options.with_narrow_to_8bit(narrow);
        image.decode_item_rgba8::<Av1>(image.primary_item().id(), &self.backends, options)
    }
}

impl DecodeImage<Rgb8> for AvifDecoder {
    /// Decodes the primary item to 8-bit RGB: the [`Rgba8`] decode with its alpha channel removed
    /// as [`AvifDecoder::with_convert_policy`] allows.
    fn decode_image(&self, data: &[u8]) -> Result<ImageBuf<Rgb8>> {
        let rgba: ImageBuf<Rgba8> = self.decode_image(data)?;
        let (pixels, _) = rgba.as_samples().as_chunks::<4>();
        let opaque = pixels.iter().all(|pixel| pixel[3] == u8::MAX);
        convert(rgba.as_ref(), self.rgb_policy(opaque))
    }
}

impl DecodeImage<Rgb16> for AvifDecoder {
    /// Decodes the primary item to 16-bit RGB: the [`Rgba16`] decode with its alpha channel
    /// removed as [`AvifDecoder::with_convert_policy`] allows.
    fn decode_image(&self, data: &[u8]) -> Result<ImageBuf<Rgb16>> {
        let rgba: ImageBuf<Rgba16> = self.decode_image(data)?;
        let (pixels, _) = rgba.as_samples().as_chunks::<4>();
        let opaque = pixels.iter().all(|pixel| pixel[3] == u16::MAX);
        convert(rgba.as_ref(), self.rgb_policy(opaque))
    }
}

impl DecodeImage<Rgba16> for AvifDecoder {
    /// Decodes the primary item to 16-bit RGBA, any coded depth scaled to the full 16-bit range.
    fn decode_image(&self, data: &[u8]) -> Result<ImageBuf<Rgba16>> {
        let image = Self::parse(data)?;
        image.decode_item_rgba16::<Av1>(image.primary_item().id(), &self.backends, self.options)
    }
}

#[cfg(test)]
mod tests {
    use gamut_color::ChromaSubsampling;
    use gamut_core::{Dimensions, EncodeImage, ErrorKind, ImageRef};
    use gamut_isobmff::PropertyKind;

    use super::*;
    use crate::{AvifContainer, AvifEncoder};

    /// A backend returning a flat frame of the configured layout at `level`, and counting calls.
    struct Flat {
        level: u16,
        accept: bool,
    }

    impl Av1CodestreamDecoder for Flat {
        fn supports(&mut self, _config: &Av1Config) -> bool {
            self.accept
        }

        fn decode_still(
            &mut self,
            config: &Av1Config,
            payload: &[u8],
            _limits: DecodeLimits,
        ) -> Result<DecodedFrame> {
            let header = config.sequence_header(payload)?;
            let (w, h) = (header.max_frame_width, header.max_frame_height);
            let chroma = config.chroma_subsampling();
            let (cw, ch) = chroma.chroma_dimensions(w, h);
            let c = vec![self.level; (cw * ch) as usize];
            DecodedFrame::new(
                Dimensions::new(w, h)?,
                config.bit_depth(),
                chroma,
                vec![self.level; (w * h) as usize],
                c.clone(),
                c,
            )
        }
    }

    fn file() -> Vec<u8> {
        let pixels = [7u8; 3 * 2 * 3];
        AvifEncoder::new()
            .encode_to_vec(ImageRef::<Rgb8>::new(&pixels, Dimensions::new(3, 2).unwrap()).unwrap())
            .unwrap()
    }

    #[test]
    fn the_binding_claims_only_av01_items() {
        assert!(Av1::is_coded_item(b"av01"));
        for other in [b"hvc1", b"hev1", b"vvc1", b"vvi1"] {
            assert!(!Av1::is_coded_item(other));
        }
    }

    #[test]
    fn the_binding_reads_the_sequence_header_colour() {
        let file = file();
        let container = AvifContainer::parse(&file).unwrap();
        let item = container.image().primary_item().as_isobmff_item().clone();
        let (_, av1c) = container
            .image()
            .primary_item()
            .codec_configuration()
            .unwrap();
        let config = Av1::parse_config(av1c).unwrap();
        Av1::validate_still_payload(&config, &item.payload).unwrap();
        // Lossless: BT.709 / sRGB / identity, full range — the §5.5.2 sRGB shortcut.
        let cicp = Av1::signalled_colour(&config, &item.payload).unwrap();
        assert_eq!(
            (
                cicp.color_primaries,
                cicp.transfer_characteristics,
                cicp.matrix_coefficients,
                cicp.full_range
            ),
            (1, 13, 0, true)
        );
    }

    #[test]
    fn decodes_the_primary_through_the_first_accepting_backend() {
        let decoder = AvifDecoder::new()
            .with_backend(Flat {
                level: 1,
                accept: false,
            })
            .with_backend(Flat {
                level: 9,
                accept: true,
            });
        let frame = decoder.decode_planar(&file()).unwrap();
        assert_eq!((frame.width(), frame.height()), (3, 2));
        assert_eq!(frame.chroma(), ChromaSubsampling::Cs444);
        assert!(frame.y().iter().all(|&s| s == 9));
        let rgba: ImageBuf<Rgba8> = decoder.decode_image(&file()).unwrap();
        assert_eq!((rgba.width(), rgba.height()), (3, 2));
        // Identity matrix, flat 9: every channel 9, opaque.
        assert_eq!(&rgba.as_samples()[..4], &[9, 9, 9, 255]);
        let rgba16: ImageBuf<Rgba16> = decoder.decode_image(&file()).unwrap();
        assert_eq!(rgba16.as_samples()[3], u16::MAX);
        assert_eq!(rgba16.as_samples()[0], 9 * 257);
    }

    /// A lossless 2×1 file whose first pixel is opaque and whose second has `alpha`.
    fn rgba_file(alpha: u8) -> Vec<u8> {
        let pixels = [10, 20, 30, 255, 40, 50, 60, alpha];
        let image = ImageRef::<Rgba8>::new(&pixels, Dimensions::new(2, 1).unwrap()).unwrap();
        AvifEncoder::lossless().encode_to_vec(image).unwrap()
    }

    #[test]
    fn rgb_decodes_an_opaque_image_without_a_policy() {
        let file = rgba_file(255);
        let rgb: ImageBuf<Rgb8> = AvifDecoder::new().decode_image(&file).unwrap();
        assert_eq!(rgb.as_samples(), [10, 20, 30, 40, 50, 60]);
        let rgb16: ImageBuf<Rgb16> = AvifDecoder::new().decode_image(&file).unwrap();
        assert_eq!(
            rgb16.as_samples(),
            [10, 20, 30, 40, 50, 60].map(|s: u16| s * 257)
        );
    }

    #[test]
    fn the_convert_policy_decides_what_rgb_does_with_real_alpha() {
        let file = rgba_file(0);
        let refused = AvifDecoder::new();
        let kind = DecodeImage::<Rgb8>::decode_image(&refused, &file).map_err(|e| e.kind());
        assert_eq!(kind.unwrap_err(), ErrorKind::Unsupported);
        let kind = DecodeImage::<Rgb16>::decode_image(&refused, &file).map_err(|e| e.kind());
        assert_eq!(kind.unwrap_err(), ErrorKind::Unsupported);

        // Composited over white, the transparent pixel is the background.
        let over_white = AvifDecoder::new().with_convert_policy(
            ConvertPolicy::lossless()
                .with_alpha(AlphaPolicy::CompositeOver)
                .with_background([u16::MAX; 3]),
        );
        let rgb: ImageBuf<Rgb8> = over_white.decode_image(&file).unwrap();
        assert_eq!(rgb.as_samples(), [10, 20, 30, 255, 255, 255]);
        let rgb16: ImageBuf<Rgb16> = over_white.decode_image(&file).unwrap();
        assert_eq!(rgb16.as_samples()[3..], [u16::MAX; 3]);
    }

    #[test]
    fn a_policy_that_rescales_lets_the_8_bit_layouts_narrow() {
        let pixels = [0u16, 32_768, 65_535];
        let image = ImageRef::<Rgb16>::new(&pixels, Dimensions::new(1, 1).unwrap()).unwrap();
        let file = AvifEncoder::lossless().encode_to_vec(image).unwrap();
        let decode =
            |decoder: AvifDecoder| -> Result<ImageBuf<Rgb8>> { decoder.decode_image(&file) };
        assert_eq!(
            decode(AvifDecoder::new()).unwrap_err().kind(),
            ErrorKind::Unsupported
        );
        let by_policy = decode(
            AvifDecoder::new()
                .with_convert_policy(ConvertPolicy::lossless().with_depth(DepthPolicy::Rescale)),
        )
        .unwrap();
        let by_option = decode(AvifDecoder::new().with_narrow_to_8bit(true)).unwrap();
        assert_eq!(by_policy.as_samples(), by_option.as_samples());
    }

    #[test]
    fn an_item_no_backend_accepts_decodes_through_the_built_in_tail() {
        // Lossless identity 4:4:4 codes G, B, R as given, so each plane is known exactly.
        let pixels: Vec<u8> = (0..3 * 2 * 3).map(|i| i * 13).collect();
        let file = AvifEncoder::lossless()
            .encode_to_vec(ImageRef::<Rgb8>::new(&pixels, Dimensions::new(3, 2).unwrap()).unwrap())
            .unwrap();
        let channel = |c: usize| -> Vec<u16> {
            let samples = pixels.iter().skip(c).step_by(3);
            samples.map(|&s| u16::from(s)).collect()
        };
        let declined = AvifDecoder::new().with_backend(Flat {
            level: 0,
            accept: false,
        });
        for decoder in [AvifDecoder::new(), declined] {
            let frame = decoder.decode_planar(&file).unwrap();
            assert_eq!((frame.width(), frame.height()), (3, 2));
            assert_eq!(
                (frame.bit_depth(), frame.chroma()),
                (8, ChromaSubsampling::Cs444)
            );
            assert_eq!(frame.y(), channel(1));
            assert_eq!(frame.cb(), channel(2));
            assert_eq!(frame.cr(), channel(0));
        }
    }

    #[test]
    fn the_built_in_tail_holds_the_codestreams_own_size_to_the_limits() {
        // With no `ispe`, only the sequence header states the 3 × 2 size, so the refusal has to be
        // `gamut-av1`'s: the walk's own check runs after the frame is already allocated.
        let mut image = IsoBmffImage::parse(&file()).unwrap();
        for item in &mut image.items {
            item.properties
                .retain(|p| !matches!(*p.kind, PropertyKind::ImageSpatialExtents { .. }));
        }
        let bytes = image.to_bytes().unwrap();
        let limited = |width| {
            AvifDecoder::new()
                .with_limits(DecodeLimits::new().with_max_width(width))
                .decode_planar(&bytes)
        };
        assert_eq!(limited(3).unwrap().width(), 3);
        let err = limited(2).unwrap_err();
        assert_eq!(
            (err.kind(), err.origin()),
            (ErrorKind::Unsupported, Some("gamut-av1"))
        );
    }

    #[test]
    fn the_limits_and_upsampling_reach_the_pipeline() {
        let decoder = AvifDecoder::new()
            .with_backend(Flat {
                level: 1,
                accept: true,
            })
            .with_limits(DecodeLimits::new().with_max_width(2))
            .with_chroma_upsampling(ChromaUpsampling::Nearest);
        assert_eq!(
            decoder.options.limits,
            DecodeLimits::new().with_max_width(2)
        );
        assert_eq!(decoder.options.chroma_upsampling, ChromaUpsampling::Nearest);
        let err = decoder.decode_planar(&file()).unwrap_err();
        assert_eq!(err.static_message(), Some(gamut_heif::DIMENSION_LIMIT));
        let rgba: Result<ImageBuf<Rgba8>> = decoder.decode_image(&file());
        assert_eq!(
            rgba.unwrap_err().static_message(),
            Some(gamut_heif::DIMENSION_LIMIT)
        );
        let rgba16: Result<ImageBuf<Rgba16>> = decoder.decode_image(&file());
        assert_eq!(
            rgba16.unwrap_err().static_message(),
            Some(gamut_heif::DIMENSION_LIMIT)
        );
    }

    #[test]
    fn the_work_caps_reach_the_pipeline() {
        let decoder = AvifDecoder::new()
            .with_backend(Flat {
                level: 1,
                accept: true,
            })
            .with_item_limits(0, 7);
        assert_eq!(
            (
                decoder.options.max_decoded_items,
                decoder.options.max_derived_items
            ),
            (0, 7)
        );
        let err = decoder.decode_planar(&file()).unwrap_err();
        assert_eq!(err.static_message(), Some(gamut_heif::DECODED_ITEM_LIMIT));
    }

    #[test]
    fn the_presentation_switches_default_to_libavifs_and_reach_the_options() {
        let options = AvifDecoder::new().options;
        assert_eq!(
            (
                options.unpremultiply,
                options.ignore_transformations,
                options.narrow_to_8bit
            ),
            (true, false, false)
        );
        let options = AvifDecoder::new()
            .with_unpremultiply(false)
            .with_ignore_transformations(true)
            .with_narrow_to_8bit(true)
            .options;
        assert_eq!(
            (
                options.unpremultiply,
                options.ignore_transformations,
                options.narrow_to_8bit
            ),
            (false, true, true)
        );
    }

    /// The pinned-seed driver of `invariants::decoding_stays_within_limits` over generated
    /// coded, `grid` and `iovl` files; the fuzz tier's `avif_parse_decode` drives the same law
    /// over arbitrary bytes.
    mod limits_law {
        use gamut_isobmff::{
            ImageGrid, ImageOverlay, IsoBmffImage, Item, ItemReference, OverlayOffset, Property,
            PropertyKind,
        };
        use proptest::collection;
        use proptest::prelude::{Strategy, prop_assert_eq, prop_oneof, proptest};
        use proptest::test_runner::{Config, RngSeed};

        use crate::invariants::decoding_stays_within_limits;
        use crate::{DecodeLimits, DecodeOptions};

        /// Monochrome 8-bit `av1C`, matching [`SEQUENCE_HEADER`].
        const AV1C: [u8; 4] = [0x81, 0x00, 0x1C, 0x00];
        /// A reduced-still-picture sequence header OBU: 8-bit monochrome, no colour description.
        const SEQUENCE_HEADER: [u8; 6] = [0x0A, 0x04, 0x18, 0x00, 0x30, 0x11];
        /// The looser run's limits: well past anything generated here.
        const CEILING: DecodeLimits = square(1024, 1 << 20);

        /// Limits bounding each side at `side` and the pixel count at `pixels`.
        const fn square(side: u32, pixels: u64) -> DecodeLimits {
            DecodeLimits::new()
                .with_max_width(side)
                .with_max_height(side)
                .with_max_pixels(pixels)
        }

        /// The workspace property-test configuration (`docs/testing.md`): pinned seed, bounded
        /// shrinking, no failure persistence.
        fn config() -> Config {
            Config {
                cases: 512,
                max_shrink_iters: 2048,
                max_shrink_time: 10_000,
                rng_seed: RngSeed::Fixed(0x6761_6D75_745F_6C69),
                failure_persistence: None,
                ..Config::default()
            }
        }

        fn item(id: u32, item_type: [u8; 4], hidden: bool) -> Item {
            Item::new(id, item_type).with_hidden(hidden)
        }

        /// A coded item the stub decodes to `(1 + w % 16) × (1 + h % 16)`, optionally declaring
        /// `ispe`.
        fn coded(id: u32, (w, h): (u8, u8), ispe: Option<(u32, u32)>, hidden: bool) -> Item {
            let mut properties = vec![Property::new(
                true,
                PropertyKind::CodecConfiguration {
                    kind: *b"av1C",
                    data: AV1C.to_vec(),
                },
            )];
            if let Some((width, height)) = ispe {
                properties.push(Property::new(
                    false,
                    PropertyKind::ImageSpatialExtents { width, height },
                ));
            }
            let mut payload = SEQUENCE_HEADER.to_vec();
            payload.extend_from_slice(&[0x32, 0x03, 0xAA, w, h]);
            item(id, *b"av01", hidden)
                .with_properties(properties)
                .with_payload(payload)
        }

        fn derived(id: u32, item_type: [u8; 4], payload: Vec<u8>, sources: &[u32]) -> Item {
            item(id, item_type, false)
                .with_references(vec![ItemReference::new(*b"dimg", sources.to_vec())])
                .with_payload(payload)
        }

        fn file(items: Vec<Item>) -> Vec<u8> {
            IsoBmffImage::new(*b"avif", vec![*b"avif", *b"mif1", *b"miaf"], 1, items)
                .to_bytes()
                .expect("the generated model is writable")
        }

        #[test]
        fn info_follows_derivations_to_the_coded_item() {
            let info = |items| crate::AvifDecoder::new().info(&file(items));
            let coded = || coded(3, (3, 4), None, true);
            let direct = info(vec![derived(1, *b"iden", vec![], &[3]), coded()]).unwrap();
            let nested = vec![
                derived(1, *b"iden", vec![], &[2]),
                derived(2, *b"iden", vec![], &[3]),
                coded(),
            ];
            assert_eq!(info(nested).unwrap(), direct);
            for sources in [&[1][..], &[9], &[]] {
                let error = info(vec![derived(1, *b"iden", vec![], sources), coded()]).unwrap_err();
                assert_eq!(
                    error.kind(),
                    gamut_core::ErrorKind::InvalidInput,
                    "{sources:?}"
                );
            }
        }

        fn frame_bytes() -> impl Strategy<Value = (u8, u8)> {
            (0u8..=255, 0u8..=255)
        }

        fn coded_file() -> impl Strategy<Value = Vec<u8>> {
            let ispe = proptest::option::of((1u32..=48, 1u32..=48));
            (frame_bytes(), ispe).prop_map(|(frame, ispe)| file(vec![coded(1, frame, ispe, false)]))
        }

        fn grid_file() -> impl Strategy<Value = Vec<u8>> {
            (1u16..=3, 1u16..=3, frame_bytes(), 1u32..=48, 1u32..=48).prop_map(
                |(rows, columns, frame, ow, oh)| {
                    let tiles: Vec<u32> = (2..2 + u32::from(rows * columns)).collect();
                    let payload = ImageGrid {
                        rows,
                        columns,
                        output_width: ow,
                        output_height: oh,
                    }
                    .to_bytes()
                    .expect("a generated grid is encodable");
                    let mut items = vec![derived(1, *b"grid", payload, &tiles)];
                    items.extend(tiles.iter().map(|&id| coded(id, frame, None, true)));
                    file(items)
                },
            )
        }

        fn overlay_file() -> impl Strategy<Value = Vec<u8>> {
            let input = (frame_bytes(), -8i32..=40, -8i32..=40);
            (1u32..=48, 1u32..=48, collection::vec(input, 1..=3)).prop_map(|(ow, oh, inputs)| {
                let ids: Vec<u32> = (2..2 + inputs.len() as u32).collect();
                let payload = ImageOverlay {
                    canvas_fill_value: [1000, 2000, 3000, 65535],
                    output_width: ow,
                    output_height: oh,
                    offsets: inputs
                        .iter()
                        .map(|&(_, horizontal, vertical)| OverlayOffset {
                            horizontal,
                            vertical,
                        })
                        .collect(),
                }
                .to_bytes()
                .expect("a generated overlay is encodable");
                let mut items = vec![derived(1, *b"iovl", payload, &ids)];
                items.extend(
                    ids.iter()
                        .zip(&inputs)
                        .map(|(&id, &(frame, _, _))| coded(id, frame, None, true)),
                );
                file(items)
            })
        }

        /// The property is vacuous if the generated files never decode: pin that one of each
        /// shape does, at the size the stub and the derivation give it.
        #[test]
        fn the_generated_files_decode() {
            use gamut_core::DecodeImage;

            use crate::AvifDecoder;
            use crate::invariants::StubDecoder;

            let sizes = |bytes: Vec<u8>| {
                let rgba: gamut_core::ImageBuf<gamut_core::Rgba16> = AvifDecoder::new()
                    .with_backend(StubDecoder)
                    .with_limits(CEILING)
                    .decode_image(&bytes)
                    .unwrap();
                (rgba.width(), rgba.height())
            };
            assert_eq!(sizes(file(vec![coded(1, (3, 4), None, false)])), (4, 5));
            let grid = ImageGrid {
                rows: 1,
                columns: 2,
                output_width: 7,
                output_height: 5,
            };
            assert_eq!(
                sizes(file(vec![
                    derived(1, *b"grid", grid.to_bytes().unwrap(), &[2, 3]),
                    coded(2, (3, 4), None, true),
                    coded(3, (3, 4), None, true),
                ])),
                (7, 5)
            );
            let overlay = ImageOverlay {
                canvas_fill_value: [0; 4],
                output_width: 9,
                output_height: 2,
                offsets: vec![OverlayOffset {
                    horizontal: 0,
                    vertical: 0,
                }],
            };
            assert_eq!(
                sizes(file(vec![
                    derived(1, *b"iovl", overlay.to_bytes().unwrap(), &[2]),
                    coded(2, (3, 4), None, true),
                ])),
                (9, 2)
            );
        }

        proptest! {
            #![proptest_config(config())]

            #[test]
            fn decoding_never_returns_an_image_past_its_limits(
                bytes in prop_oneof![coded_file(), grid_file(), overlay_file()],
                max_dimension in 1u32..=40,
                max_pixels in 1u64..=1600,
            ) {
                let options = DecodeOptions::default().with_limits(square(max_dimension, max_pixels));
                let ceiling = DecodeOptions::default().with_limits(CEILING);
                prop_assert_eq!(decoding_stays_within_limits(&bytes, options, ceiling), Ok(()));
            }
        }
    }

    /// `metadata` forwards to `HeifImage::primary_metadata`, which gamut-heif tests; this pins
    /// the forwarding against a profile `AvifEncoder` wrote.
    mod raw_metadata {
        use super::*;

        #[test]
        fn the_primary_items_icc_profile_is_read() {
            let file = AvifEncoder::new()
                .with_icc_profile(b"profile")
                .encode_to_vec(
                    ImageRef::<Rgb8>::new(&[0; 3], Dimensions::new(1, 1).unwrap()).unwrap(),
                )
                .unwrap();
            let raw = AvifDecoder::new().metadata(&file).unwrap();
            assert_eq!(raw.icc.as_deref(), Some(&b"profile"[..]));
        }
    }

    #[test]
    fn debug_counts_backends() {
        let decoder = AvifDecoder::new().with_backend(Flat {
            level: 0,
            accept: true,
        });
        assert!(format!("{decoder:?}").contains("backends: 1"));
    }
}

//! The budget a decode runs under — the workspace's [`DecodeLimits`] plus the container work caps
//! of [`DecodeOptions`] — and how it presents.

use gamut_color::{ChromaSubsampling, ChromaUpsampling};
use gamut_core::{DecodeLimits, Error, Result};

/// The message of the error [`check_dimensions`] raises for a width past
/// [`DecodeLimits::max_width`] or a height past [`DecodeLimits::max_height`].
pub const DIMENSION_LIMIT: &str =
    "HEIF: image width or height exceeds DecodeLimits::max_width/max_height";

/// The message of the error [`check_dimensions`] raises for a pixel count past
/// [`DecodeLimits::max_pixels`].
pub const PIXEL_LIMIT: &str = "HEIF: image pixel count exceeds DecodeLimits::max_pixels";

/// The message of the error the decode surfaces raise for an output buffer past
/// [`DecodeLimits::max_image_bytes`] — see [`DecodeOptions`] for what a byte counts as.
pub const BYTE_LIMIT: &str = "HEIF: decode buffer exceeds DecodeLimits::max_image_bytes";

/// The message of the error the decode surfaces raise for a coded-item decode past
/// [`DecodeOptions::max_decoded_items`].
pub const DECODED_ITEM_LIMIT: &str =
    "HEIF: coded-item decodes exceed DecodeOptions::max_decoded_items";

/// The message of the error the decode surfaces raise for a derived-item evaluation past
/// [`DecodeOptions::max_derived_items`].
pub const DERIVED_ITEM_LIMIT: &str =
    "HEIF: derived-item evaluations exceed DecodeOptions::max_derived_items";

/// Refuses a `width × height` image past `limits`' dimensional bounds, under `origin` — the check
/// the pipeline makes before every buffer it sizes from the file, for a codestream backend that
/// sizes its own buffers from the codestream to make before it allocates them.
///
/// The bounds are [`DecodeLimits::admits_dimensions`]'s: each side against its own bound, and the
/// pixel count against [`DecodeLimits::max_pixels`]. Neither the byte budget
/// ([`DecodeLimits::max_image_bytes`]) nor the scan bound ([`DecodeLimits::max_scans`]) is
/// consulted here: a byte depends on the buffer's sample layout, which [`check_planar_bytes`]
/// charges for a planar frame and the RGBA surfaces for their own buffers (see
/// [`DecodeOptions`]), and HEIF has no scan structure.
///
/// # Errors
///
/// An [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error under `origin`:
/// [`DIMENSION_LIMIT`] when `width` exceeds [`DecodeLimits::max_width`] or `height`
/// [`DecodeLimits::max_height`], else [`PIXEL_LIMIT`] when `width × height` exceeds
/// [`DecodeLimits::max_pixels`].
pub fn check_dimensions(
    limits: DecodeLimits,
    width: u32,
    height: u32,
    origin: &'static str,
) -> Result<()> {
    if limits.admits_dimensions(width, height) {
        return Ok(());
    }
    // A zero side has no pixels, so each side asked alone meets only its own bound.
    let sides_fit = limits.admits_dimensions(width, 0) && limits.admits_dimensions(0, height);
    let message = if sides_fit {
        PIXEL_LIMIT
    } else {
        DIMENSION_LIMIT
    };
    Err(Error::unsupported(origin, message))
}

/// Refuses a `width × height` planar frame of `chroma` past `limits`'
/// [`max_image_bytes`](DecodeLimits::max_image_bytes), under `origin` — the check the pipeline
/// makes on every planar frame, for a codestream backend to make beside [`check_dimensions`]
/// before it allocates its planes.
///
/// The bytes are those of a [`DecodedFrame`](crate::DecodedFrame): every sample of the luma plane
/// and both chroma planes at two bytes each, whatever the coded bit depth. Only the byte budget is
/// consulted here.
///
/// # Errors
///
/// An [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error under `origin` with
/// [`BYTE_LIMIT`] when the frame is past the budget, or when its byte count overflows `usize`,
/// which no budget admits. An accepted frame's sample and byte counts therefore fit `usize`.
pub fn check_planar_bytes(
    limits: DecodeLimits,
    width: u32,
    height: u32,
    chroma: ChromaSubsampling,
    origin: &'static str,
) -> Result<()> {
    let samples = planar_samples(width, height, chroma);
    check_bytes(limits, samples, size_of::<u16>(), origin)
}

/// Options for the decode surfaces: the [`DecodeLimits`] and work caps the decode runs under, the
/// [`ChromaUpsampling`] the RGBA conversion uses, and three presentation switches modelled on the
/// reference decoders' own — libavif's `avifRGBImage` and libheif's `heif_decoding_options`.
///
/// **Size.** Every buffer the decode surfaces allocate is sized by numbers in the file: a `grid`
/// or `iovl` declares its output canvas, an `ispe` declares a coded item's size, and a codec
/// backend returns a frame whose size the codestream chose. A hostile file can therefore ask for
/// a 65535 × 65535 overlay — 16 GiB of 8-bit RGBA — with a few dozen bytes. [`limits`](Self::limits)
/// is checked ([`check_dimensions`]) against the declared size before the buffer exists, so such
/// a file is refused with a typed error rather than serviced.
///
/// What is checked, on all three surfaces (planar, RGBA8, RGBA16):
///
/// - a coded item's `ispe`, before the backend is invoked, and the frame the backend returns,
///   before anything is derived from it;
/// - a `grid`'s output size, before any tile is decoded, and its tiled canvas
///   (`columns·tile_width × rows·tile_height` — the samples the tiles hold before the crop) once
///   the first tile fixes the tile size;
/// - an `iovl`'s output canvas, before it is allocated.
///
/// A `grid` the RGBA surfaces assemble from **transformed tiles** — one with a `clap`, `imir` or
/// turning `irot` on a tile, or on an item a tile is derived from, unless
/// [`ignore_transformations`](Self::ignore_transformations) is set — takes its tile size from the
/// first tile *after* those transforms, so its tiled canvas is checked at that size. Each tile's
/// own frame is still checked as decoded, before them.
///
/// **Bytes.** [`max_image_bytes`](DecodeLimits::max_image_bytes) holds each output buffer the
/// decode sizes from the image to the budget **on its own** (they are not summed), counting the
/// bytes that buffer occupies in memory:
///
/// - a planar frame — the coded item's frame the backend returns, and the tiled canvas of a `grid`
///   without transformed tiles (whose tiles the decode holds together) once the first tile fixes
///   its size and layout — is every sample of its luma plane and both chroma planes at two bytes
///   each, the `u16` sample of [`DecodedFrame`](crate::DecodedFrame), whatever the coded bit
///   depth: a `W × H` 4:2:0 frame is
///   `2 · (W·H + 2·⌈W/2⌉·⌈H/2⌉)` bytes, a monochrome one `2·W·H`;
/// - the RGBA buffer a frame is presented into, before the colour conversion, and an `iovl`'s
///   canvas, before it is allocated, are `4 · W · H` samples at the surface's sample size — one
///   byte on the RGBA8 surface, two on RGBA16;
/// - a `grid` of transformed tiles has no planar canvas. Its tiles are decoded, presented and
///   placed one at a time, so what is charged is each tile's own buffers, as above and at its size
///   before its transforms, and the RGBA buffer of the grid's *output* size they are placed in,
///   once the first tile is presented. The tiled canvas is not charged: it is never held.
///
/// The transformative properties never grow an RGBA buffer, so their outputs need no charge of
/// their own; transient conversion scratch (upsampled chroma rows) is not charged. The budget is
/// unbounded by default.
///
/// The caps apply to the image *as decoded*, before its `clap`/`irot`/`imir` — for a `grid` of
/// transformed tiles, before the grid's own but after its tiles'. None of those can grow the pixel
/// count; a quarter-turn `irot` swaps the axes, so under unequal
/// [`max_width`](DecodeLimits::max_width) and [`max_height`](DecodeLimits::max_height) the
/// presented width is held to the height bound and the presented height to the width bound — the
/// buffers allocated are the same size either way. Each refusal is
/// an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error — the file may be
/// well-formed, it is this decoder's budget that declines it — whose message is one of
/// [`DIMENSION_LIMIT`], [`PIXEL_LIMIT`], [`BYTE_LIMIT`], [`DECODED_ITEM_LIMIT`] and
/// [`DERIVED_ITEM_LIMIT`].
///
/// Separately from these caps, every full-image buffer the pipeline allocates is reserved
/// fallibly: an allocation the system refuses is an
/// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error too, never an abort.
///
/// **Work.** The size caps bound each image, not how many a file makes the pipeline produce: a
/// derivation may name one item many times (a `grid`'s `dimg` list may repeat a tile, and a `grid`
/// or `iovl` may reference another derived item), so a few nested references multiply into an
/// exponential number of evaluations from a small file, every one of them within the size caps.
/// Two counts therefore bound one top-level call (alpha auxiliary included):
/// [`max_decoded_items`](Self::max_decoded_items) caps the backend decodes and
/// [`max_derived_items`](Self::max_derived_items) the `grid`/`iden`/`iovl` evaluations. An item is
/// counted each time it is evaluated, not once per file, so a repeated reference costs what it
/// does. The refusal is raised *before* the call or evaluation it would exceed, so with the size
/// caps the work of one call is at most `max_decoded_items + max_derived_items` images, each
/// within the caps above.
///
/// The size defaults are libavif's (`AVIF_DEFAULT_IMAGE_DIMENSION_LIMIT` and
/// `AVIF_DEFAULT_IMAGE_SIZE_LIMIT`). The work defaults are sized so that no file libavif decodes
/// is refused for its count: libavif requires a `grid`'s tiles to be coded items and supports no
/// `iovl`, so the most it decodes for one still is a full `grid` plus a full alpha `grid` — 2 ×
/// 256 × 256 coded tiles, the `grid` payload's 8-bit `rows_minus_one`/`columns_minus_one`
/// (ISO/IEC 23008-12 §6.6.2.3.2) being what bounds a grid at 256 × 256. The derived default, 1024,
/// is far above the two `grid`s libavif evaluates; what it stops accepting are files only this
/// crate's wider derivation support reaches, such as a `grid` of more than 1023 `iden` tiles. The
/// work caps sit here rather than on [`DecodeLimits`] because they bound the container's
/// derivation graph, not the size of any image: [`DecodeLimits`] is the one image-size shape every
/// gamut decoder shares.
///
/// **Presentation.** [`DecodeOptions::default`] holds the default limits and work caps,
/// [`ChromaUpsampling::Interpolated`]
/// (libavif's bilinear filter), un-premultiplied colour (libavif's `alphaPremultiplied = false`),
/// the transformative properties applied (libheif's `ignore_transformations = false`) and no
/// narrowing of a deeper frame onto the 8-bit surface (libavif's and libheif's default). A codec
/// crate whose reference decoder presents otherwise starts from its own default — HEIC presents
/// with [`ChromaUpsampling::Nearest`] and with `prem` colour as coded, as libheif does. The struct is `#[non_exhaustive]`; build it from
/// the default with the `with_*` methods.
///
/// The chroma upsampling and the three switches act on the RGBA surfaces only: the planar surface
/// ([`HeifImage::decode_item_planar`](crate::HeifImage::decode_item_planar)) consults the limits
/// and the work caps and returns the coded samples as decoded, whatever the rest say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct DecodeOptions {
    /// The image-size bounds the decode runs under. Default [`DecodeLimits::default`]: libavif's
    /// 32768 per side and 16384 × 16384 pixels.
    pub limits: DecodeLimits,
    /// The most backend decodes one top-level call makes. Default 131072 (2 × 256 × 256: a full
    /// `grid` and a full alpha `grid`).
    pub max_decoded_items: u32,
    /// The most derived-item (`grid`/`iden`/`iovl`) evaluations one top-level call makes.
    /// Default 1024.
    pub max_derived_items: u32,
    /// How 4:2:0 and 4:2:2 chroma is reconstructed before colour conversion. Default
    /// [`ChromaUpsampling::Interpolated`].
    pub chroma_upsampling: ChromaUpsampling,
    /// Whether colour an item declares premultiplied (a `prem` reference to its alpha) is divided
    /// back out by that alpha, so the surface always carries unassociated alpha. Default `true`,
    /// libavif's: `false` returns the colour as coded, and the caller reads
    /// [`HeifImage::is_premultiplied`](crate::HeifImage::is_premultiplied) to interpret it.
    pub unpremultiply: bool,
    /// Whether the `clap`/`irot`/`imir` transformative properties are skipped, presenting the
    /// image as decoded — libheif's `ignore_transformations`. Default `false`.
    pub ignore_transformations: bool,
    /// Whether the 8-bit surface narrows a frame coded deeper than 8 bits instead of refusing it.
    /// Default `false`: narrowing loses precision, so it is opted into. The narrowing is
    /// libavif's `depth = 8` conversion — the colour converted at the coded depth, then rounded to
    /// nearest onto `0..=255` — not libheif's `convert_hdr_to_8bit`, which truncates each coded
    /// plane (`in >> shift`) before colour conversion, so the two can differ by a code value or
    /// more.
    pub narrow_to_8bit: bool,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self {
            limits: DecodeLimits::new(),
            max_decoded_items: 2 * 256 * 256,
            max_derived_items: 1024,
            chroma_upsampling: ChromaUpsampling::Interpolated,
            unpremultiply: true,
            ignore_transformations: false,
            narrow_to_8bit: false,
        }
    }
}

impl DecodeOptions {
    /// These options with the limits replaced.
    #[must_use]
    pub const fn with_limits(self, limits: DecodeLimits) -> Self {
        Self { limits, ..self }
    }

    /// These options with the work caps replaced: at most `max_decoded_items` backend decodes
    /// ([`max_decoded_items`](Self::max_decoded_items)) and `max_derived_items` derived-item
    /// evaluations ([`max_derived_items`](Self::max_derived_items)) per top-level call.
    #[must_use]
    pub const fn with_item_limits(self, max_decoded_items: u32, max_derived_items: u32) -> Self {
        Self {
            max_decoded_items,
            max_derived_items,
            ..self
        }
    }

    /// These options with the chroma upsampling replaced.
    #[must_use]
    pub const fn with_chroma_upsampling(self, chroma_upsampling: ChromaUpsampling) -> Self {
        Self {
            chroma_upsampling,
            ..self
        }
    }

    /// These options with [`unpremultiply`](Self::unpremultiply) replaced.
    #[must_use]
    pub const fn with_unpremultiply(self, unpremultiply: bool) -> Self {
        Self {
            unpremultiply,
            ..self
        }
    }

    /// These options with [`ignore_transformations`](Self::ignore_transformations) replaced.
    #[must_use]
    pub const fn with_ignore_transformations(self, ignore_transformations: bool) -> Self {
        Self {
            ignore_transformations,
            ..self
        }
    }

    /// These options with [`narrow_to_8bit`](Self::narrow_to_8bit) replaced.
    #[must_use]
    pub const fn with_narrow_to_8bit(self, narrow_to_8bit: bool) -> Self {
        Self {
            narrow_to_8bit,
            ..self
        }
    }
}

/// A `len`-element buffer of `fill`, reserved fallibly: a request the allocator refuses (or one
/// past `isize::MAX` bytes) is an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported)
/// error under `origin` rather than an abort.
pub(crate) fn try_filled<T: Clone>(len: usize, fill: T, origin: &'static str) -> Result<Vec<T>> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(len).map_err(|_| {
        Error::unsupported(origin, "HEIF: out of memory allocating a decode buffer")
    })?;
    buffer.resize(len, fill);
    Ok(buffer)
}

/// `spent + 1`, or the work-limit refusal `message` under `origin` if `spent` has already
/// reached `cap`.
pub(crate) fn charge(
    spent: u32,
    cap: u32,
    message: &'static str,
    origin: &'static str,
) -> Result<u32> {
    if spent >= cap {
        return Err(Error::unsupported(origin, message));
    }
    Ok(spent + 1)
}

/// Refuses, with [`BYTE_LIMIT`] under `origin`, a buffer of `elements` elements of
/// `element_bytes` bytes each past `limits`' [`max_image_bytes`](DecodeLimits::max_image_bytes).
/// `elements` is `None` when counting them overflowed `usize`: a buffer that large is past every
/// budget, so it is refused the same way.
pub(crate) fn check_bytes(
    limits: DecodeLimits,
    elements: Option<usize>,
    element_bytes: usize,
    origin: &'static str,
) -> Result<()> {
    match elements.and_then(|n| n.checked_mul(element_bytes)) {
        // `usize` is at most 64 bits on every target Rust supports, so the widening is lossless.
        Some(bytes) if limits.admits_bytes(bytes as u64) => Ok(()),
        _ => Err(Error::unsupported(origin, BYTE_LIMIT)),
    }
}

/// The samples of a `width × height` planar frame of `chroma`: its luma plane and both chroma
/// planes, or `None` if the count overflows `usize`.
fn planar_samples(width: u32, height: u32, chroma: ChromaSubsampling) -> Option<usize> {
    let (cw, ch) = chroma.chroma_dimensions(width, height);
    let luma = (width as usize).checked_mul(height as usize)?;
    let chroma = (cw as usize).checked_mul(ch as usize)?.checked_mul(2)?;
    luma.checked_add(chroma)
}

/// The samples of a `width × height` interleaved RGBA buffer, or `None` if the count overflows
/// `usize`.
pub(crate) fn rgba_samples(width: u32, height: u32) -> Option<usize> {
    (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)
}

#[cfg(test)]
mod tests {
    use gamut_core::ErrorKind;

    use super::*;

    const ORIGIN: &str = "gamut-caller";

    /// The refusal `result` carries, as `(kind, message)`, checking it names the caller.
    fn refusal(result: Result<()>) -> (ErrorKind, Option<&'static str>) {
        let error = result.unwrap_err();
        assert_eq!(error.origin(), Some(ORIGIN));
        (error.kind(), error.static_message())
    }

    /// Limits bounding each side at `side` and the pixel count at `pixels`.
    fn limits(side: u32, pixels: u64) -> DecodeLimits {
        DecodeLimits::new()
            .with_max_width(side)
            .with_max_height(side)
            .with_max_pixels(pixels)
    }

    #[test]
    fn default_work_caps_admit_a_full_grid_and_a_full_alpha_grid() {
        // A grid's rows/columns are 8-bit minus-one fields: at most 256 x 256 tiles, twice over.
        let options = DecodeOptions::default();
        assert_eq!(options.max_decoded_items, 2 * 256 * 256);
        assert_eq!(options.max_derived_items, 1024);
    }

    #[test]
    fn with_item_limits_sets_the_work_caps_and_keeps_the_limits() {
        let options = DecodeOptions::default()
            .with_limits(limits(10, 50))
            .with_item_limits(3, 7);
        assert_eq!(
            (
                options.limits,
                options.max_decoded_items,
                options.max_derived_items
            ),
            (limits(10, 50), 3, 7)
        );
    }

    #[test]
    fn options_default_to_the_default_limits_and_interpolated_chroma() {
        let options = DecodeOptions::default();
        // libavif's AVIF_DEFAULT_IMAGE_DIMENSION_LIMIT and AVIF_DEFAULT_IMAGE_SIZE_LIMIT.
        assert_eq!(options.limits, DecodeLimits::default());
        assert_eq!(options.chroma_upsampling, ChromaUpsampling::Interpolated);
        let options = options
            .with_limits(limits(1, 1))
            .with_chroma_upsampling(ChromaUpsampling::Nearest);
        assert_eq!(options.limits, limits(1, 1));
        assert_eq!(options.chroma_upsampling, ChromaUpsampling::Nearest);
        // Neither builder touches the work caps.
        assert_eq!(
            (options.max_decoded_items, options.max_derived_items),
            (2 * 256 * 256, 1024)
        );
    }

    #[test]
    fn options_default_to_libavifs_and_libheifs_presentation_switches() {
        // libavif: alphaPremultiplied = false; libheif: ignore_transformations = false,
        // convert_hdr_to_8bit = false.
        let options = DecodeOptions::default();
        assert_eq!(
            (
                options.unpremultiply,
                options.ignore_transformations,
                options.narrow_to_8bit
            ),
            (true, false, false)
        );
    }

    #[test]
    fn each_switch_builder_sets_its_own_field_only() {
        let base = DecodeOptions::default().with_limits(limits(3, 9));
        let switches = |o: DecodeOptions| {
            (
                o.limits,
                o.unpremultiply,
                o.ignore_transformations,
                o.narrow_to_8bit,
            )
        };
        let limits = limits(3, 9);
        assert_eq!(
            switches(base.with_unpremultiply(false)),
            (limits, false, false, false)
        );
        assert_eq!(
            switches(base.with_ignore_transformations(true)),
            (limits, true, true, false)
        );
        assert_eq!(
            switches(base.with_narrow_to_8bit(true)),
            (limits, true, false, true)
        );
    }

    #[test]
    fn charge_counts_up_to_the_cap_and_refuses_at_it() {
        assert_eq!(charge(0, 2, DECODED_ITEM_LIMIT, ORIGIN).unwrap(), 1);
        assert_eq!(charge(1, 2, DECODED_ITEM_LIMIT, ORIGIN).unwrap(), 2);
        assert_eq!(
            refusal(charge(2, 2, DECODED_ITEM_LIMIT, ORIGIN).map(drop)),
            (ErrorKind::Unsupported, Some(DECODED_ITEM_LIMIT))
        );
        // A zero cap admits nothing, and a saturated counter cannot wrap past the cap.
        assert!(charge(0, 0, DECODED_ITEM_LIMIT, ORIGIN).is_err());
        assert!(charge(u32::MAX, u32::MAX, DECODED_ITEM_LIMIT, ORIGIN).is_err());
    }

    #[test]
    fn check_dimensions_accepts_an_image_exactly_at_both_caps() {
        let limits = limits(10, 50);
        assert!(check_dimensions(limits, 10, 5, ORIGIN).is_ok());
        assert!(check_dimensions(limits, 5, 10, ORIGIN).is_ok());
    }

    #[test]
    fn check_dimensions_refuses_a_width_or_a_height_one_past_the_dimension_cap() {
        let limits = limits(10, 1000);
        let past = (ErrorKind::Unsupported, Some(DIMENSION_LIMIT));
        assert_eq!(refusal(check_dimensions(limits, 11, 1, ORIGIN)), past);
        assert_eq!(refusal(check_dimensions(limits, 1, 11, ORIGIN)), past);
    }

    #[test]
    fn check_dimensions_holds_each_side_to_its_own_bound() {
        // A 10 x 4 bound: the width may reach 10 where the height may not, and vice versa.
        let limits = DecodeLimits::new()
            .with_max_width(10)
            .with_max_height(4)
            .with_max_pixels(1000);
        assert!(check_dimensions(limits, 10, 4, ORIGIN).is_ok());
        let past = (ErrorKind::Unsupported, Some(DIMENSION_LIMIT));
        assert_eq!(refusal(check_dimensions(limits, 4, 10, ORIGIN)), past);
        assert_eq!(refusal(check_dimensions(limits, 11, 1, ORIGIN)), past);
    }

    #[test]
    fn check_dimensions_reports_a_side_past_its_bound_before_the_pixel_count() {
        // 11 x 11 is past both the side bound and the pixel bound: the side is named.
        assert_eq!(
            refusal(check_dimensions(limits(10, 50), 11, 11, ORIGIN)),
            (ErrorKind::Unsupported, Some(DIMENSION_LIMIT))
        );
    }

    #[test]
    fn check_dimensions_refuses_a_pixel_count_past_the_cap_with_both_dimensions_inside() {
        // 8 x 7 = 56 > 50, while each side is within 10, and 8 + 7 and 8 / 7 are not past 50.
        assert_eq!(
            refusal(check_dimensions(limits(10, 50), 8, 7, ORIGIN)),
            (ErrorKind::Unsupported, Some(PIXEL_LIMIT))
        );
    }

    #[test]
    fn check_dimensions_counts_pixels_without_overflowing_u32() {
        // 65536 x 65536 = 2^32: a u32 product would wrap to 0 and pass.
        let limits = limits(u32::MAX, u64::from(u32::MAX));
        assert_eq!(
            refusal(check_dimensions(limits, 65536, 65536, ORIGIN)),
            (ErrorKind::Unsupported, Some(PIXEL_LIMIT))
        );
    }

    #[test]
    fn check_planar_bytes_counts_both_chroma_planes_at_two_bytes_a_sample() {
        // 5 x 3: 15 luma samples, and two chroma planes of 3 x 2 (4:2:0) or 5 x 3 (4:4:4).
        for (chroma, bytes) in [
            (ChromaSubsampling::Cs400, 30),
            (ChromaSubsampling::Cs420, 54),
            (ChromaSubsampling::Cs444, 90),
        ] {
            let check = |budget| {
                let limits = DecodeLimits::new().with_max_image_bytes(budget);
                check_planar_bytes(limits, 5, 3, chroma, ORIGIN)
            };
            assert!(check(bytes).is_ok());
            assert_eq!(
                refusal(check(bytes - 1)),
                (ErrorKind::Unsupported, Some(BYTE_LIMIT))
            );
        }
    }

    #[test]
    fn check_planar_bytes_refuses_a_count_past_usize_under_an_unbounded_budget() {
        // 3 · (2^32 - 1)^2 samples are past u64::MAX, and `DecodeLimits::new` bounds no bytes.
        assert_eq!(
            refusal(check_planar_bytes(
                DecodeLimits::new(),
                u32::MAX,
                u32::MAX,
                ChromaSubsampling::Cs444,
                ORIGIN
            )),
            (ErrorKind::Unsupported, Some(BYTE_LIMIT))
        );
    }

    #[test]
    fn try_filled_returns_the_requested_buffer() {
        assert_eq!(try_filled(3, 7u16, ORIGIN).unwrap(), vec![7, 7, 7]);
    }

    #[test]
    fn try_filled_refuses_an_impossible_allocation_instead_of_aborting() {
        // usize::MAX u64s is past isize::MAX bytes, so the reservation fails without allocating.
        let error = try_filled(usize::MAX, 0u64, ORIGIN).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
        assert_eq!(error.origin(), Some(ORIGIN));
    }
}

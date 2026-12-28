//! Adapters between the shared [`gamut_codec_abi`] seam and gamut-jxl's typed codestream traits.
//!
//! [`gamut-codec-abi`](gamut_codec_abi) is the workspace-wide door a foreign (C / `-sys`) or
//! alternate codestream backend enters by; [`JxlCodestreamEncoder`] / [`JxlCodestreamDecoder`] are
//! the JPEG-XL-shaped trait pair the host actually calls. These two adapters bridge them, so a C
//! backend reached through [`gamut_codec_abi::bridge::ForeignEncoder`] and a pure-Rust one
//! implementing [`gamut_codec_abi::Encoder`] both plug into
//! [`JxlEncoder::with_backend`](crate::JxlEncoder::with_backend) unchanged:
//!
//! ```text
//! C vtable ──bridge::ForeignEncoder──▶ gamut_codec_abi::Encoder ──AbiJxlEncoder──▶ JxlCodestreamEncoder
//! ```
//!
//! # Status translation
//!
//! [`Status::OK`] is success. **Every non-OK status is terminal** — a late
//! [`Status::UNSUPPORTED`] included, since declining is `supports`' job alone — and becomes an
//! [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error that propagates to the
//! caller with the numeric status as its detail: a backend that may have produced a partial result
//! is never silently retried.
//!
//! # What the ABI can and cannot carry
//!
//! [`EncodeConfig`] carries a codec id and a `0..=100` quality; [`ImageDesc`] carries the pixel
//! format, dimensions, coded depth, and plane pointers. That covers the raster, the coded bit depth
//! and the lossless/lossy target, but **not** JPEG XL's [`Effort`](crate::Effort) dial,
//! [`ModularMode`] coding-tool selection, [`FrameSettings`] per-frame overrides, alpha distance,
//! colour encoding ([`ColorSpec`] or ICC profile) or [`Orientation`] metadata.
//! Rather than emit a stream that silently ignores a request, [`AbiJxlEncoder`]'s `supports`
//! **declines** any job whose colour encoding, orientation, coding tool or frame settings are
//! non-default, or that codes alpha at its own distance (the one `0..=100` quality covers the whole
//! image). Effort is the one exception: it is a search-time dial every encoder interprets its own
//! way (libjxl's levels have no meaning to another implementation), so it is simply not conveyed and
//! an ABI backend picks its own. A pinned [`ModularMode`] is a property of the produced stream — it
//! reshapes the codestream — so it is declined rather than dropped, and so is any set
//! [`FrameSettings`] field, explicit `Off`/`Tier0` included: a progressive layout, or a stream built
//! for a decode-speed tier, is a property of the output the caller asked for by name, and a
//! backend that ignored it would hand back a stream without it.
//!
//! In the other direction [`StreamConfig`] carries the storage width of the samples but not the range
//! they should fill, so [`AbiJxlDecoder`] declines a decode at the
//! [codestream's own bit depth](crate::JxlDecoder::with_codestream_bit_depth).

use gamut_codec_abi::{
    Decoder as AbiDecoder, EncodeConfig, Encoder as AbiEncoder, ImageDesc, MAX_PLANES, Status,
    StreamConfig, codec_id,
};
use gamut_core::{Error, Orientation, Result};

use crate::backend::{
    JxlCodestreamDecoder, JxlCodestreamEncoder, JxlDecoded, JxlEncodeRequest, JxlImageRef,
    JxlOwnedSamples, JxlSamples, JxlStreamInfo, layout_of,
};
use crate::config::{ColorSpec, FrameSettings, ModularMode};

/// The codec identifier gamut-jxl puts in every [`StreamConfig`] / [`EncodeConfig`] it builds: the
/// four-character code `"jxl "` read big-endian (`0x6A_78_6C_20`).
///
/// A backend registered for JPEG XL matches on this value; it is a permanent part of the wire
/// contract and never changes.
pub const JXL_CODEC_ID: u32 = codec_id(*b"jxl ");

/// The quality value [`EncodeConfig`] carries for a mathematically lossless job.
const LOSSLESS_QUALITY: u32 = 100;

/// Maps a JPEG XL request onto the ABI's `0..=100` quality scale.
///
/// The mapping is a **frozen contract** so an ABI backend can rely on it:
///
/// - lossless → [`LOSSLESS_QUALITY`] (`100`), the only value that means "bit-exact";
/// - lossy at Butteraugli distance `d` ∈ (0, 25] → `100 - round(4 · d)`, clamped to `0..=99`.
///
/// The scale is therefore monotonically decreasing in distance (a larger distance is lower
/// quality), it spans the whole lossy range (`d = 25` → `0`), and no lossy job can ever collide with
/// the lossless sentinel.
fn quality_for(req: &JxlEncodeRequest<'_>) -> u32 {
    match req.distance() {
        None => LOSSLESS_QUALITY,
        Some(d) => {
            let scaled = (4.0 * f64::from(d.get())).round();
            let quality = 100.0 - scaled;
            // `Distance` is validated finite and in (0, 25], so `scaled` is in [0, 100]; the clamp
            // pins the lossy band to 0..=99 so it can never read as the lossless sentinel.
            (quality.clamp(0.0, 99.0)) as u32
        }
    }
}

/// Whether the ABI descriptors can faithfully carry `req`.
///
/// The colour encoding, orientation, the coding-tool selection, the frame settings and an alpha
/// distance have no [`EncodeConfig`] field, so a non-default request for any of them is declined
/// rather than dropped (see the [module docs](self#what-the-abi-can-and-cannot-carry)). The frame
/// settings are compared as a whole, so a field added to [`FrameSettings`] later is declined here
/// without a change.
fn is_conveyable(req: &JxlEncodeRequest<'_>) -> bool {
    req.alpha_distance().is_none()
        && req.icc_profile().is_none()
        && req.color() == ColorSpec::Srgb
        && req.orientation() == Orientation::Identity
        && req.modular() == ModularMode::Auto
        && req.frame_settings() == FrameSettings::default()
}

/// Builds an [`ImageDesc`] over a borrowed encode raster: one interleaved plane, tightly packed.
///
/// The plane pointer is `*mut u8` because [`ImageDesc`] is used in both directions; as an *encode
/// input* it is read-only, exactly as the descriptor documents. Deriving `*mut` from a shared slice
/// is a plain pointer cast — no dereference, so the crate stays `#![deny(unsafe_code)]`.
fn image_desc(image: &JxlImageRef<'_>, coded_depth: u32) -> ImageDesc {
    let bytes_per_sample = (image.bits_per_sample() / 8) as usize;
    let stride = (image.dimensions().width() as usize)
        .saturating_mul(image.channels() as usize)
        .saturating_mul(bytes_per_sample);
    let base = match image.samples() {
        JxlSamples::U8(s) => s.as_ptr().cast_mut(),
        JxlSamples::U16(s) => s.as_ptr().cast::<u8>().cast_mut(),
    };
    let mut planes = [core::ptr::null_mut(); MAX_PLANES];
    planes[0] = base;
    let mut strides = [0usize; MAX_PLANES];
    strides[0] = stride;
    ImageDesc::new(
        image.format() as u32,
        image.dimensions().width(),
        image.dimensions().height(),
        coded_depth,
        1,
        planes,
        strides,
    )
}

/// Translates a terminal (non-OK) [`Status`] into a typed error: every non-OK status, a late
/// [`Status::UNSUPPORTED`] included, is an
/// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error carrying the numeric
/// status as its detail.
fn status_error(status: Status, failed: &'static str) -> Error {
    Error::invalid_input(env!("CARGO_PKG_NAME"), failed)
        .with_detail(format!("codec-abi status {}", status.0))
}

/// Adapts a [`gamut_codec_abi::Encoder`] into a [`JxlCodestreamEncoder`] that can be added to a
/// [`JxlEncoder`](crate::JxlEncoder).
///
/// The wrapped backend must produce a **bare JPEG XL codestream** (signature `FF 0A`) — the seam's
/// boundary — streamed through the ABI's write callback.
#[derive(Debug, Clone)]
pub struct AbiJxlEncoder<E> {
    /// The wrapped ABI backend.
    inner: E,
}

impl<E> AbiJxlEncoder<E> {
    /// Wraps an ABI encoder as a gamut-jxl codestream backend.
    #[must_use]
    pub fn new(inner: E) -> Self {
        Self { inner }
    }

    /// The wrapped backend.
    #[must_use]
    pub fn get_ref(&self) -> &E {
        &self.inner
    }

    /// The wrapped backend, mutably.
    #[must_use]
    pub fn get_mut(&mut self) -> &mut E {
        &mut self.inner
    }

    /// Unwraps the backend.
    #[must_use]
    pub fn into_inner(self) -> E {
        self.inner
    }
}

impl<E: AbiEncoder> JxlCodestreamEncoder for AbiJxlEncoder<E> {
    fn supports(&mut self, req: &JxlEncodeRequest<'_>) -> bool {
        is_conveyable(req)
            && self
                .inner
                .supports(&EncodeConfig::new(JXL_CODEC_ID, quality_for(req)))
    }

    fn encode(&mut self, req: &JxlEncodeRequest<'_>, image: &JxlImageRef<'_>) -> Result<Vec<u8>> {
        if !is_conveyable(req) {
            // Reached only by a caller that skipped `supports`: refusing keeps an unconveyable
            // request from being silently dropped.
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "JXL: codec-abi encode cannot carry this request",
            ));
        }
        let cfg = EncodeConfig::new(JXL_CODEC_ID, quality_for(req));
        let desc = image_desc(image, req.coded_bit_depth());
        let mut out = Vec::new();
        let mut sink = |chunk: &[u8]| {
            out.extend_from_slice(chunk);
            Status::OK
        };
        let status = self.inner.encode(&cfg, &desc, &mut sink);
        if status.is_ok() {
            Ok(out)
        } else {
            Err(status_error(status, "JXL: codec-abi encode backend failed"))
        }
    }
}

/// Adapts a [`gamut_codec_abi::Decoder`] into a [`JxlCodestreamDecoder`] that can be added to a
/// [`JxlDecoder`](crate::JxlDecoder).
///
/// The ABI decodes into a **caller-allocated** buffer, so the adapter must know the output
/// dimensions before the call. It takes them from [`JxlStreamInfo::dimensions`] and **declines** when
/// the host could not determine them (no built-in header parser compiled in), rather than guessing.
#[derive(Debug, Clone)]
pub struct AbiJxlDecoder<D> {
    /// The wrapped ABI backend.
    inner: D,
}

impl<D> AbiJxlDecoder<D> {
    /// Wraps an ABI decoder as a gamut-jxl codestream backend.
    #[must_use]
    pub fn new(inner: D) -> Self {
        Self { inner }
    }

    /// The wrapped backend.
    #[must_use]
    pub fn get_ref(&self) -> &D {
        &self.inner
    }

    /// The wrapped backend, mutably.
    #[must_use]
    pub fn get_mut(&mut self) -> &mut D {
        &mut self.inner
    }

    /// Unwraps the backend.
    #[must_use]
    pub fn into_inner(self) -> D {
        self.inner
    }
}

impl<D: AbiDecoder> JxlCodestreamDecoder for AbiJxlDecoder<D> {
    fn supports(&mut self, info: &JxlStreamInfo) -> bool {
        if info.codestream_bit_depth() {
            return false;
        }
        let (Some(dims), Some((_, _, bits))) = (info.dimensions(), layout_of(info.format())) else {
            return false;
        };
        self.inner.supports(&StreamConfig::new(
            JXL_CODEC_ID,
            dims.width(),
            dims.height(),
            bits,
        ))
    }

    fn decode(&mut self, info: &JxlStreamInfo, codestream: &[u8]) -> Result<JxlDecoded> {
        let Some(dims) = info.dimensions() else {
            // Reached only by a caller that skipped `supports`: without dimensions there is no
            // buffer to decode into.
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "JXL: codec-abi decode needs stream dimensions the host could not determine",
            ));
        };
        let (color_channels, has_alpha, bits) = layout_of(info.format()).ok_or_else(|| {
            Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "JXL: pixel format is not a JPEG XL coded layout",
            )
        })?;
        // At most 4: `layout_of`'s table gives 1 or 3 colour channels. `count` is checked, and the
        // buffers below are sized from `dims` only after the host held them to the caller's
        // `DecodeLimits` (`JxlDecoder::dispatch_backends`); `JxlStreamInfo` is built by that host
        // alone, its constructor being crate-private.
        let channels = color_channels + u32::from(has_alpha);
        let count = dims
            .sample_count(channels as usize)
            .ok_or_else(|| Error::invalid_input(env!("CARGO_PKG_NAME"), "JXL: image too large"))?;
        let bytes_per_sample = (bits / 8) as usize;
        let stride = (dims.width() as usize)
            .saturating_mul(channels as usize)
            .saturating_mul(bytes_per_sample);

        let cfg = StreamConfig::new(JXL_CODEC_ID, dims.width(), dims.height(), bits);
        let mut strides = [0usize; MAX_PLANES];
        strides[0] = stride;

        // Allocate the output at the requested storage width, hand the ABI a byte view of it, and
        // wrap the filled buffer back up in the same width.
        let samples = match bits {
            8 => {
                let mut buf = vec![0u8; count];
                let mut planes = [core::ptr::null_mut(); MAX_PLANES];
                planes[0] = buf.as_mut_ptr();
                let mut desc = ImageDesc::new(
                    info.format() as u32,
                    dims.width(),
                    dims.height(),
                    bits,
                    1,
                    planes,
                    strides,
                );
                run_decode(&mut self.inner, &cfg, codestream, &mut desc)?;
                JxlOwnedSamples::U8(buf)
            }
            _ => {
                let mut buf = vec![0u16; count];
                let mut planes = [core::ptr::null_mut(); MAX_PLANES];
                planes[0] = buf.as_mut_ptr().cast::<u8>();
                let mut desc = ImageDesc::new(
                    info.format() as u32,
                    dims.width(),
                    dims.height(),
                    bits,
                    1,
                    planes,
                    strides,
                );
                run_decode(&mut self.inner, &cfg, codestream, &mut desc)?;
                JxlOwnedSamples::U16(buf)
            }
        };

        JxlDecoded::new(info.format(), dims, samples)
    }
}

/// Runs one ABI decode call and translates its status.
fn run_decode<D: AbiDecoder>(
    inner: &mut D,
    cfg: &StreamConfig,
    codestream: &[u8],
    out: &mut ImageDesc,
) -> Result<()> {
    let status = inner.decode(cfg, codestream, out);
    if status.is_ok() {
        Ok(())
    } else {
        Err(status_error(status, "JXL: codec-abi decode backend failed"))
    }
}

#[cfg(test)]
mod tests {
    use gamut_core::{Dimensions, PixelFormat};

    use super::*;
    use crate::backend::{JxlFraming, JxlSamples};
    use crate::config::{
        AlphaDistance, DecodingSpeed, Distance, EdgePreservingFilter, Effort, GroupOrder,
        ModularGroupSize, ModularPredictor, ProgressiveDc, Resampling, Toggle,
    };

    /// A request with the given distance and otherwise ABI-conveyable settings.
    fn request(distance: Option<Distance>) -> JxlEncodeRequest<'static> {
        JxlEncodeRequest::new(
            PixelFormat::Rgb8,
            Dimensions::new(1, 1).unwrap(),
            distance,
            None,
            Effort::Squirrel,
            ModularMode::Auto,
            FrameSettings::default(),
            8,
            ColorSpec::Srgb,
            None,
            Orientation::Identity,
        )
    }

    #[test]
    fn codec_id_is_the_jxl_fourcc() {
        assert_eq!(JXL_CODEC_ID, 0x6A78_6C20);
        assert_eq!(JXL_CODEC_ID.to_be_bytes(), *b"jxl ");
    }

    #[test]
    fn quality_mapping_is_the_frozen_contract() {
        // Lossless is the sentinel 100 and nothing else reaches it.
        assert_eq!(quality_for(&request(None)), 100);
        assert_eq!(quality_for(&request(Some(Distance::new(1.0).unwrap()))), 96);
        assert_eq!(quality_for(&request(Some(Distance::new(0.5).unwrap()))), 98);
        assert_eq!(quality_for(&request(Some(Distance::new(2.0).unwrap()))), 92);
        assert_eq!(quality_for(&request(Some(Distance::new(25.0).unwrap()))), 0);
        // Below 0.25 the unclamped value would be 100; the clamp keeps the lossy band at 99.
        assert_eq!(
            quality_for(&request(Some(Distance::new(f32::MIN_POSITIVE).unwrap()))),
            99
        );
        // Monotonically non-increasing across the whole validated distance range.
        let mut previous = 100;
        for step in 1..=250u32 {
            let d = Distance::new(step as f32 / 10.0).unwrap();
            let q = quality_for(&request(Some(d)));
            assert!(q <= previous, "quality rose at distance {}", d.get());
            assert!(q < 100, "lossy quality collided with the lossless sentinel");
            previous = q;
        }
    }

    #[test]
    fn conveyable_only_for_default_colour_orientation_and_coding_tool() {
        assert!(is_conveyable(&request(None)));
        for color in [
            ColorSpec::LinearSrgb,
            ColorSpec::Pq,
            ColorSpec::Hlg,
            ColorSpec::DisplayP3,
            ColorSpec::AdobeRgb,
        ] {
            assert!(!is_conveyable(&JxlEncodeRequest::new(
                PixelFormat::Rgb8,
                Dimensions::new(1, 1).unwrap(),
                None,
                None,
                Effort::Squirrel,
                ModularMode::Auto,
                FrameSettings::default(),
                8,
                color,
                None,
                Orientation::Identity
            )));
        }
        assert!(!is_conveyable(&JxlEncodeRequest::new(
            PixelFormat::Rgb8,
            Dimensions::new(1, 1).unwrap(),
            None,
            None,
            Effort::Squirrel,
            ModularMode::Auto,
            FrameSettings::default(),
            8,
            ColorSpec::Srgb,
            None,
            Orientation::Rotate180
        )));
        // An embedded ICC profile has no EncodeConfig field either.
        assert!(!is_conveyable(&JxlEncodeRequest::new(
            PixelFormat::Rgb8,
            Dimensions::new(1, 1).unwrap(),
            None,
            None,
            Effort::Squirrel,
            ModularMode::Auto,
            FrameSettings::default(),
            8,
            ColorSpec::Srgb,
            Some(&[0u8; 128]),
            Orientation::Identity
        )));
        // A pinned coding tool has no EncodeConfig field either, so both non-default modes decline.
        for modular in [ModularMode::Modular, ModularMode::VarDct] {
            assert!(
                !is_conveyable(&JxlEncodeRequest::new(
                    PixelFormat::Rgb8,
                    Dimensions::new(1, 1).unwrap(),
                    Some(Distance::new(1.0).unwrap()),
                    None,
                    Effort::Squirrel,
                    modular,
                    FrameSettings::default(),
                    8,
                    ColorSpec::Srgb,
                    None,
                    Orientation::Identity
                )),
                "{modular:?} should not be conveyable"
            );
        }
    }

    #[test]
    fn conveyable_only_for_default_frame_settings() {
        // Any single set field declines — including an explicit Off, which is a request too.
        let base = FrameSettings::default();
        for settings in [
            base.with_progressive_ac(Toggle::On),
            base.with_qprogressive_ac(Toggle::Off),
            base.with_progressive_dc(ProgressiveDc::OneLevel),
            base.with_responsive(Toggle::On),
            base.with_decoding_speed(DecodingSpeed::Tier0),
            base.with_keep_invisible(Toggle::Off),
            base.with_brotli_effort(0),
            base.with_photon_noise_iso(0),
            base.with_group_order(GroupOrder::Scanline),
            base.with_group_order_center_x(0),
            base.with_group_order_center_y(0),
            base.with_resampling(Resampling::Off),
            base.with_adaptive_noise(Toggle::Off),
            base.with_dots(Toggle::Off),
            base.with_patches(Toggle::Off),
            base.with_edge_preserving_filter(EdgePreservingFilter::Off),
            base.with_gaborish(Toggle::Off),
            base.with_modular_color_space(0),
            base.with_modular_group_size(ModularGroupSize::Size128),
            base.with_modular_predictor(ModularPredictor::Zero),
            base.with_modular_nb_prev_channels(0),
            base.with_modular_ma_tree_learning_percent(0.0),
        ] {
            assert!(
                !is_conveyable(&JxlEncodeRequest::new(
                    PixelFormat::Rgb8,
                    Dimensions::new(1, 1).unwrap(),
                    Some(Distance::new(1.0).unwrap()),
                    None,
                    Effort::Squirrel,
                    ModularMode::Auto,
                    settings,
                    8,
                    ColorSpec::Srgb,
                    None,
                    Orientation::Identity
                )),
                "{settings:?} should not be conveyable"
            );
        }
    }

    #[test]
    fn conveyable_only_without_an_alpha_distance() {
        // `EncodeConfig` has one quality for the whole image, so any alpha distance of its own —
        // lossless alpha included — declines.
        for alpha in [AlphaDistance::LOSSLESS, AlphaDistance::new(2.0).unwrap()] {
            assert!(
                !is_conveyable(&JxlEncodeRequest::new(
                    PixelFormat::Rgb8,
                    Dimensions::new(1, 1).unwrap(),
                    Some(Distance::new(1.0).unwrap()),
                    Some(alpha),
                    Effort::Squirrel,
                    ModularMode::Auto,
                    FrameSettings::default(),
                    8,
                    ColorSpec::Srgb,
                    None,
                    Orientation::Identity
                )),
                "{alpha:?} should not be conveyable"
            );
        }
    }

    #[test]
    fn status_error_is_terminal_for_every_status() {
        // A late UNSUPPORTED is no decline: declining is `supports`' job alone.
        for status in [Status::UNSUPPORTED, Status(-7), Status(1)] {
            let failed = status_error(status, "failed");
            assert_eq!(failed.kind(), gamut_core::ErrorKind::InvalidInput);
            assert_eq!(failed.static_message(), Some("failed"));
        }
        assert_eq!(
            status_error(Status::UNSUPPORTED, "failed").detail(),
            Some("codec-abi status -1")
        );
    }

    #[test]
    fn image_desc_describes_one_tight_interleaved_plane() {
        let dims = Dimensions::new(4, 2).unwrap();
        let pixels = [0u8; 4 * 2 * 4];
        let image = JxlImageRef::new(PixelFormat::Rgba8, dims, JxlSamples::U8(&pixels)).unwrap();
        let desc = image_desc(&image, 8);
        assert_eq!(desc.pixel_format, PixelFormat::Rgba8 as u32);
        assert_eq!(desc.width, 4);
        assert_eq!(desc.height, 2);
        assert_eq!(desc.bit_depth, 8);
        assert_eq!(desc.plane_count, 1);
        assert_eq!(desc.strides[0], 16);
        assert_eq!(desc.strides[1], 0);
        assert!(!desc.planes[0].is_null());
        assert!(desc.planes[1].is_null());
        assert!(desc.is_abi_current());

        // 16-bit: the stride counts bytes, so it doubles; the coded depth is carried verbatim.
        let wide = [0u16; 4 * 2 * 3];
        let image = JxlImageRef::new(PixelFormat::Rgb16, dims, JxlSamples::U16(&wide)).unwrap();
        let desc = image_desc(&image, 10);
        assert_eq!(desc.strides[0], 24);
        assert_eq!(desc.bit_depth, 10);
    }

    /// An ABI encoder that answers `supports` from a flag and `encode` with a fixed status,
    /// emitting a fixed payload through the sink on the OK path.
    struct FakeAbiEncoder {
        supported: bool,
        status: Status,
        payload: Vec<u8>,
        /// The config the last `encode` call saw.
        seen_quality: Option<u32>,
    }

    impl AbiEncoder for FakeAbiEncoder {
        fn supports(&mut self, cfg: &EncodeConfig) -> bool {
            assert_eq!(cfg.codec_id, JXL_CODEC_ID);
            self.supported
        }

        fn encode(
            &mut self,
            cfg: &EncodeConfig,
            image: &ImageDesc,
            sink: &mut dyn FnMut(&[u8]) -> Status,
        ) -> Status {
            self.seen_quality = Some(cfg.quality);
            assert_eq!(image.plane_count, 1);
            if self.status.is_ok() {
                // Two chunks, to prove the sink concatenates.
                let (a, b) = self.payload.split_at(self.payload.len() / 2);
                let first = sink(a);
                assert!(first.is_ok());
                sink(b)
            } else {
                self.status
            }
        }
    }

    /// A 2×2 RGB8 raster and the borrowed image ref over it.
    const RGB_2X2: [u8; 12] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];

    #[test]
    fn abi_encode_backend_round_trips_bytes_and_forwards_quality() {
        let mut backend = AbiJxlEncoder::new(FakeAbiEncoder {
            supported: true,
            status: Status::OK,
            payload: vec![0xFF, 0x0A, 0xAB, 0xCD],
            seen_quality: None,
        });
        let req = request(Some(Distance::new(2.0).unwrap()));
        assert!(backend.supports(&req));

        let dims = Dimensions::new(2, 2).unwrap();
        let image = JxlImageRef::new(PixelFormat::Rgb8, dims, JxlSamples::U8(&RGB_2X2)).unwrap();
        let bytes = backend.encode(&req, &image).expect("encode");
        assert_eq!(bytes, vec![0xFF, 0x0A, 0xAB, 0xCD]);
        assert_eq!(backend.get_ref().seen_quality, Some(92));
        assert_eq!(backend.get_mut().seen_quality, Some(92));
        assert_eq!(backend.into_inner().seen_quality, Some(92));
    }

    #[test]
    fn abi_encode_backend_declines_and_propagates_per_status() {
        let dims = Dimensions::new(2, 2).unwrap();
        let image = JxlImageRef::new(PixelFormat::Rgb8, dims, JxlSamples::U8(&RGB_2X2)).unwrap();
        let req = request(None);

        // supports=false is an early decline.
        let mut declining = AbiJxlEncoder::new(FakeAbiEncoder {
            supported: false,
            status: Status::OK,
            payload: Vec::new(),
            seen_quality: None,
        });
        assert!(!declining.supports(&req));

        // Every non-OK status after acceptance is a terminal failure, a late UNSUPPORTED included.
        for status in [Status::UNSUPPORTED, Status(-42)] {
            let mut failing = AbiJxlEncoder::new(FakeAbiEncoder {
                supported: true,
                status,
                payload: Vec::new(),
                seen_quality: None,
            });
            let error = failing.encode(&req, &image).unwrap_err();
            assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
            assert_eq!(
                error.static_message(),
                Some("JXL: codec-abi encode backend failed")
            );
        }
    }

    #[test]
    fn abi_encode_backend_declines_unconveyable_requests_both_ways() {
        let dims = Dimensions::new(2, 2).unwrap();
        let image = JxlImageRef::new(PixelFormat::Rgb8, dims, JxlSamples::U8(&RGB_2X2)).unwrap();
        let odd = JxlEncodeRequest::new(
            PixelFormat::Rgb8,
            Dimensions::new(1, 1).unwrap(),
            None,
            None,
            Effort::Squirrel,
            ModularMode::Auto,
            FrameSettings::default(),
            8,
            ColorSpec::Srgb,
            None,
            Orientation::Rotate90Cw,
        );
        let mut backend = AbiJxlEncoder::new(FakeAbiEncoder {
            supported: true,
            status: Status::OK,
            payload: vec![0xFF, 0x0A],
            seen_quality: None,
        });
        assert!(!backend.supports(&odd));
        let error = backend.encode(&odd, &image).unwrap_err();
        assert_eq!(error.kind(), gamut_core::ErrorKind::Unsupported);
        assert_eq!(
            error.static_message(),
            Some("JXL: codec-abi encode cannot carry this request")
        );
        // The inner backend was never asked to encode.
        assert_eq!(backend.get_ref().seen_quality, None);
    }

    /// An ABI decoder that fills the output plane with a fixed byte and reports a fixed status.
    struct FakeAbiDecoder {
        supported: bool,
        status: Status,
        fill: u8,
        seen_size: Option<(u32, u32, u32)>,
    }

    impl AbiDecoder for FakeAbiDecoder {
        fn supports(&mut self, cfg: &StreamConfig) -> bool {
            assert_eq!(cfg.codec_id, JXL_CODEC_ID);
            self.seen_size = Some((cfg.width, cfg.height, cfg.bit_depth));
            self.supported
        }

        fn decode(&mut self, cfg: &StreamConfig, _stream: &[u8], out: &mut ImageDesc) -> Status {
            self.seen_size = Some((cfg.width, cfg.height, cfg.bit_depth));
            if self.status.is_ok() {
                // Write through the plane pointer exactly as a real backend would; the host
                // allocated `height * stride` bytes.
                let len = (out.height as usize) * out.strides[0];
                for i in 0..len {
                    // SAFETY-free: the write goes through a slice built by the host, not raw
                    // pointers — this fake reconstructs it from the descriptor it was handed.
                    let byte = self.fill;
                    unsafe_write(out.planes[0], i, byte);
                }
            }
            self.status
        }
    }

    /// The one raw write the decode fake needs, isolated so the `unsafe` stays in the test module.
    #[allow(unsafe_code)]
    fn unsafe_write(base: *mut u8, offset: usize, value: u8) {
        // SAFETY: the host allocated `height * stride` bytes at `base` and the caller keeps
        // `offset` inside that region.
        unsafe { base.add(offset).write(value) };
    }

    #[test]
    fn abi_decode_backend_fills_the_requested_layout() {
        let dims = Dimensions::new(2, 2).unwrap();
        let info = JxlStreamInfo::new(
            PixelFormat::Gray8,
            JxlFraming::Codestream,
            Some(dims),
            false,
        );
        let mut backend = AbiJxlDecoder::new(FakeAbiDecoder {
            supported: true,
            status: Status::OK,
            fill: 0x5A,
            seen_size: None,
        });
        assert!(backend.supports(&info));
        assert_eq!(backend.get_ref().seen_size, Some((2, 2, 8)));
        assert_eq!(backend.get_mut().seen_size, Some((2, 2, 8)));

        let decoded = backend.decode(&info, &[0xFF, 0x0A]).expect("decode");
        assert_eq!(decoded.format(), PixelFormat::Gray8);
        assert_eq!(decoded.dimensions(), dims);
        assert_eq!(decoded.samples(), &JxlOwnedSamples::U8(vec![0x5A; 4]));
    }

    #[test]
    fn abi_decode_backend_allocates_sixteen_bit_output() {
        let dims = Dimensions::new(2, 2).unwrap();
        let info = JxlStreamInfo::new(
            PixelFormat::Rgba16,
            JxlFraming::Codestream,
            Some(dims),
            false,
        );
        let mut backend = AbiJxlDecoder::new(FakeAbiDecoder {
            supported: true,
            status: Status::OK,
            fill: 0x11,
            seen_size: None,
        });
        assert!(backend.supports(&info));
        assert_eq!(backend.get_ref().seen_size, Some((2, 2, 16)));
        let decoded = backend.decode(&info, &[0xFF, 0x0A]).expect("decode");
        // 2x2 RGBA at 16 bits: 16 samples, every byte 0x11.
        assert_eq!(
            decoded.into_samples(),
            JxlOwnedSamples::U16(vec![0x1111; 16])
        );
    }

    #[test]
    fn abi_decode_backend_declines_the_codestreams_own_bit_depth() {
        let mut backend = AbiJxlDecoder::new(FakeAbiDecoder {
            supported: true,
            status: Status::OK,
            fill: 0,
            seen_size: None,
        });
        let dims = Some(Dimensions::new(2, 2).unwrap());
        for (own_depth, accepted) in [(false, true), (true, false)] {
            let info =
                JxlStreamInfo::new(PixelFormat::Rgb16, JxlFraming::Codestream, dims, own_depth);
            assert_eq!(backend.supports(&info), accepted);
        }
    }

    #[test]
    fn abi_decode_backend_declines_without_dimensions() {
        let info = JxlStreamInfo::new(PixelFormat::Gray8, JxlFraming::Codestream, None, false);
        let mut backend = AbiJxlDecoder::new(FakeAbiDecoder {
            supported: true,
            status: Status::OK,
            fill: 0,
            seen_size: None,
        });
        // `supports` declines outright, and a caller that skips it gets an Unsupported refusal.
        assert!(!backend.supports(&info));
        let error = backend.decode(&info, &[0xFF, 0x0A]).unwrap_err();
        assert_eq!(error.kind(), gamut_core::ErrorKind::Unsupported);
        assert_eq!(
            error.static_message(),
            Some("JXL: codec-abi decode needs stream dimensions the host could not determine")
        );
    }

    #[test]
    fn abi_decode_backend_maps_statuses() {
        let dims = Dimensions::new(1, 1).unwrap();
        let info = JxlStreamInfo::new(
            PixelFormat::Gray8,
            JxlFraming::Codestream,
            Some(dims),
            false,
        );
        // Every non-OK status after acceptance is a terminal failure, a late UNSUPPORTED included.
        for status in [Status::UNSUPPORTED, Status(9)] {
            let mut failing = AbiJxlDecoder::new(FakeAbiDecoder {
                supported: true,
                status,
                fill: 0,
                seen_size: None,
            });
            let error = failing.decode(&info, &[0xFF, 0x0A]).unwrap_err();
            assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
            assert_eq!(
                error.static_message(),
                Some("JXL: codec-abi decode backend failed")
            );
        }

        // supports=false is the early decline.
        let mut declining = AbiJxlDecoder::new(FakeAbiDecoder {
            supported: false,
            status: Status::OK,
            fill: 0,
            seen_size: None,
        });
        assert!(!declining.supports(&info));
    }
}

//! The AVIF encoder object, its settings record, and one encode method per input layout.

use gamut::avif;
use gamut::core::{
    Dimensions, EncodeImage, Gray8, ImageRef, Orientation, Pixel, Rgb8, Rgb16, Rgba8, Rgba16,
};
use gamut_color::{
    BitDepth, ColorPrimaries, ColorRange, MatrixCoefficients, TransferCharacteristics,
};

use crate::GamutError;

/// How the chroma planes are sampled relative to luma.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ChromaSubsampling {
    /// 4:4:4, full-resolution chroma.
    Cs444,
    /// 4:2:2, horizontally halved chroma.
    Cs422,
    /// 4:2:0, chroma halved in both directions.
    Cs420,
    /// 4:0:0, monochrome.
    Cs400,
}

impl From<ChromaSubsampling> for gamut_color::ChromaSubsampling {
    fn from(value: ChromaSubsampling) -> Self {
        match value {
            ChromaSubsampling::Cs444 => Self::Cs444,
            ChromaSubsampling::Cs422 => Self::Cs422,
            ChromaSubsampling::Cs420 => Self::Cs420,
            ChromaSubsampling::Cs400 => Self::Cs400,
        }
    }
}

/// How an RGBA input's colour relates to its alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AvifAlphaMode {
    /// The colour is unassociated and coded as given.
    Unassociated,
    /// The colour is already premultiplied, and the file declares it so.
    Premultiplied,
    /// The encoder premultiplies unassociated colour, and the file declares it so.
    PremultiplyOnEncode,
    /// The encoder cleans the colour hidden under transparency before a lossy encode.
    CleanOnEncode,
}

impl From<AvifAlphaMode> for avif::AlphaMode {
    fn from(value: AvifAlphaMode) -> Self {
        match value {
            AvifAlphaMode::Unassociated => Self::Unassociated,
            AvifAlphaMode::Premultiplied => Self::Premultiplied,
            AvifAlphaMode::PremultiplyOnEncode => Self::PremultiplyOnEncode,
            AvifAlphaMode::CleanOnEncode => Self::CleanOnEncode,
        }
    }
}

/// Whether an RGBA input whose every alpha sample is fully opaque keeps its alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AvifOpaqueAlpha {
    /// Drop it: the file is the one the RGB encode of the same colour writes.
    Drop,
    /// Keep it.
    Keep,
}

impl From<AvifOpaqueAlpha> for avif::OpaqueAlpha {
    fn from(value: AvifOpaqueAlpha) -> Self {
        match value {
            AvifOpaqueAlpha::Drop => Self::Drop,
            AvifOpaqueAlpha::Keep => Self::Keep,
        }
    }
}

/// What the file's C2PA manifest-store slot holds.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AvifC2pa {
    /// Zero bytes, for an external signer to overwrite after encoding. At least 8.
    Reserved {
        /// The slot's length in bytes.
        len: u64,
    },
    /// A manifest store already computed over this exact output, written verbatim and unchecked.
    Store {
        /// The store's bytes.
        data: Vec<u8>,
    },
}

/// Everything an [`AvifEncoder`] can be told. Every field has a default, which is the encoder's
/// own.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct AvifEncoderSettings {
    /// Lossy quality, `0..=100`: higher is larger and closer to the source, and values above
    /// `100` behave as `100`. Absent means lossless.
    #[uniffi(default = None)]
    pub quality: Option<u8>,
    /// A separate lossy quality for alpha, on the same scale. Absent means `quality`. Ignored by a
    /// lossless encode.
    #[uniffi(default = None)]
    pub alpha_quality: Option<u8>,
    /// Chroma subsampling. Absent means 4:2:0. Ignored by a lossless encode and by the identity
    /// matrix, which keep 4:4:4.
    #[uniffi(default = None)]
    pub chroma: Option<ChromaSubsampling>,
    /// The CICP (ITU-T H.273) matrix code point the samples are coded through: identity (`0`),
    /// BT.709 (`1`, the lossy default), BT.601 (`6`) or BT.2020 NCL (`9`). Ignored by a lossless
    /// encode.
    #[uniffi(default = None)]
    pub matrix: Option<u16>,
    /// The CICP colour-primaries code point to tag the image with. A tag, not a conversion.
    #[uniffi(default = None)]
    pub primaries: Option<u16>,
    /// The CICP transfer-characteristics code point to tag the image with. A tag, not a
    /// conversion.
    #[uniffi(default = None)]
    pub transfer: Option<u16>,
    /// Whether the coded samples use the full signal range (the default) or the limited one.
    /// Ignored by a lossless encode.
    #[uniffi(default = None)]
    pub full_range: Option<bool>,
    /// The depth the samples are coded at. 8-bit inputs take `8` (their default), `10` or `12`;
    /// 16-bit inputs take `10` or `12` (their default), and their encode refuses `8`.
    #[uniffi(default = None)]
    pub bit_depth: Option<u32>,
    /// How an RGBA input's colour relates to its alpha. Absent means unassociated.
    #[uniffi(default = None)]
    pub alpha_mode: Option<AvifAlphaMode>,
    /// Whether a fully opaque RGBA input keeps its alpha. Absent means it is dropped.
    #[uniffi(default = None)]
    pub opaque_alpha: Option<AvifOpaqueAlpha>,
    /// The display orientation to record, as an EXIF `Orientation` value (`1..=8`). The stored
    /// pixels do not change.
    #[uniffi(default = None)]
    pub orientation: Option<u8>,
    /// An ICC profile to embed verbatim.
    #[uniffi(default = None)]
    pub icc_profile: Option<Vec<u8>>,
    /// Exif metadata to embed verbatim: a bare TIFF stream, without the `Exif\0\0` prefix.
    #[uniffi(default = None)]
    pub exif: Option<Vec<u8>>,
    /// An XMP packet to embed verbatim.
    #[uniffi(default = None)]
    pub xmp: Option<Vec<u8>>,
    /// A C2PA manifest-store slot. [`EncodedAvif::c2pa_slot`] says where it landed.
    #[uniffi(default = None)]
    pub c2pa: Option<AvifC2pa>,
}

/// A range of bytes within a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ByteRange {
    /// The first byte.
    pub offset: u64,
    /// The number of bytes.
    pub len: u64,
}

/// An encoded AVIF file.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EncodedAvif {
    /// The file's bytes.
    pub data: Vec<u8>,
    /// Where the C2PA manifest store sits in `data`, when the settings asked for a slot. This is
    /// the range a signer overwrites, not a hash exclusion range.
    pub c2pa_slot: Option<ByteRange>,
}

/// An AVIF encoder. Immutable, so one encoder may serve any number of threads.
#[derive(Debug, uniffi::Object)]
pub struct AvifEncoder {
    inner: avif::AvifEncoder,
}

/// Maps a setting that may name something gamut does not model.
fn known<T>(value: Option<T>, setting: &str, given: u32) -> Result<T, GamutError> {
    value.ok_or_else(|| GamutError::Unsupported(format!("unsupported {setting}: {given}")))
}

#[uniffi::export]
impl AvifEncoder {
    /// Builds an encoder.
    ///
    /// # Errors
    ///
    /// [`GamutError::Unsupported`] for a CICP code point or bit depth gamut does not model and for
    /// a C2PA slot of 4 GiB or more; [`GamutError::InvalidInput`] for an orientation outside
    /// `1..=8` and for a C2PA reservation under 8 bytes. A value gamut models but AVIF cannot code
    /// is refused by the encode instead.
    #[uniffi::constructor]
    pub fn new(settings: AvifEncoderSettings) -> Result<Self, GamutError> {
        let mut encoder = match settings.quality {
            Some(quality) => avif::AvifEncoder::lossy(quality),
            None => avif::AvifEncoder::lossless(),
        }
        .with_alpha_quality(settings.alpha_quality);
        if let Some(chroma) = settings.chroma {
            encoder = encoder.with_chroma(chroma.into());
        }
        if let Some(code) = settings.matrix {
            let matrix = MatrixCoefficients::from_code_point(code);
            encoder = encoder.with_matrix(known(matrix, "matrix code point", code.into())?);
        }
        if let Some(code) = settings.primaries {
            let primaries = ColorPrimaries::from_code_point(code);
            encoder =
                encoder.with_primaries(known(primaries, "primaries code point", code.into())?);
        }
        if let Some(code) = settings.transfer {
            let transfer = TransferCharacteristics::from_code_point(code);
            encoder = encoder.with_transfer(known(transfer, "transfer code point", code.into())?);
        }
        if let Some(full) = settings.full_range {
            encoder = encoder.with_range(if full {
                ColorRange::Full
            } else {
                ColorRange::Limited
            });
        }
        if let Some(bits) = settings.bit_depth {
            encoder = encoder.with_bit_depth(known(BitDepth::from_bits(bits), "bit depth", bits)?);
        }
        if let Some(mode) = settings.alpha_mode {
            encoder = encoder.with_alpha_mode(mode.into());
        }
        if let Some(opaque) = settings.opaque_alpha {
            encoder = encoder.with_opaque_alpha(opaque.into());
        }
        if let Some(value) = settings.orientation {
            let orientation = Orientation::from_exif_value(value).ok_or_else(|| {
                GamutError::InvalidInput(format!("orientation must be 1 to 8, got {value}"))
            })?;
            encoder = encoder.with_orientation(orientation);
        }
        if let Some(icc) = &settings.icc_profile {
            encoder = encoder.with_icc_profile(icc);
        }
        if let Some(exif) = &settings.exif {
            encoder = encoder.with_exif(exif);
        }
        if let Some(xmp) = &settings.xmp {
            encoder = encoder.with_xmp(xmp);
        }
        encoder = match &settings.c2pa {
            // A length past the address space is past every limit the encoder enforces too.
            Some(AvifC2pa::Reserved { len }) => {
                encoder.with_c2pa_reserved(usize::try_from(*len).unwrap_or(usize::MAX))?
            }
            Some(AvifC2pa::Store { data }) => encoder.with_c2pa(data),
            None => encoder,
        };
        Ok(Self { inner: encoder })
    }

    /// Encodes interleaved 8-bit RGB samples: `width * height * 3` bytes.
    ///
    /// # Errors
    ///
    /// [`GamutError::InvalidInput`] when a dimension is zero or `samples` is not the length the
    /// dimensions call for, and otherwise the encoder's own error.
    pub fn encode_rgb8(
        &self,
        samples: Vec<u8>,
        width: u32,
        height: u32,
    ) -> Result<EncodedAvif, GamutError> {
        self.encode::<Rgb8>(&samples, width, height)
    }

    /// Encodes interleaved 8-bit RGBA samples: `width * height * 4` bytes.
    ///
    /// # Errors
    ///
    /// As [`encode_rgb8`](Self::encode_rgb8).
    pub fn encode_rgba8(
        &self,
        samples: Vec<u8>,
        width: u32,
        height: u32,
    ) -> Result<EncodedAvif, GamutError> {
        self.encode::<Rgba8>(&samples, width, height)
    }

    /// Encodes 8-bit greyscale samples to a monochrome file: `width * height` bytes.
    ///
    /// # Errors
    ///
    /// As [`encode_rgb8`](Self::encode_rgb8).
    pub fn encode_gray8(
        &self,
        samples: Vec<u8>,
        width: u32,
        height: u32,
    ) -> Result<EncodedAvif, GamutError> {
        self.encode::<Gray8>(&samples, width, height)
    }

    /// Encodes interleaved 16-bit RGB samples at the full 16-bit scale: `width * height * 6`
    /// bytes, each sample in the machine's own byte order, as `array.array("H").tobytes()` and a
    /// NumPy `uint16` array's `tobytes()` give them.
    ///
    /// # Errors
    ///
    /// As [`encode_rgb8`](Self::encode_rgb8).
    pub fn encode_rgb16(
        &self,
        samples: Vec<u8>,
        width: u32,
        height: u32,
    ) -> Result<EncodedAvif, GamutError> {
        self.encode::<Rgb16>(&samples16(&samples)?, width, height)
    }

    /// Encodes interleaved 16-bit RGBA samples: `width * height * 8` bytes, laid out as
    /// [`encode_rgb16`](Self::encode_rgb16) takes them.
    ///
    /// # Errors
    ///
    /// As [`encode_rgb8`](Self::encode_rgb8).
    pub fn encode_rgba16(
        &self,
        samples: Vec<u8>,
        width: u32,
        height: u32,
    ) -> Result<EncodedAvif, GamutError> {
        self.encode::<Rgba16>(&samples16(&samples)?, width, height)
    }
}

impl AvifEncoder {
    fn encode<P: Pixel>(
        &self,
        samples: &[P::Sample],
        width: u32,
        height: u32,
    ) -> Result<EncodedAvif, GamutError>
    where
        avif::AvifEncoder: EncodeImage<P>,
    {
        let image = ImageRef::<P>::new(samples, Dimensions::new(width, height)?)?;
        let mut data = Vec::new();
        let report = self.inner.encode_with_report(image, &mut data)?;
        Ok(EncodedAvif {
            data,
            c2pa_slot: report.c2pa.map(|slot| ByteRange {
                offset: slot.start,
                len: slot.end - slot.start,
            }),
        })
    }
}

/// Reads native-endian 16-bit samples.
fn samples16(bytes: &[u8]) -> Result<Vec<u16>, GamutError> {
    let (pairs, rest) = bytes.as_chunks::<2>();
    if !rest.is_empty() {
        return Err(GamutError::InvalidInput(format!(
            "16-bit samples need an even number of bytes, got {}",
            bytes.len()
        )));
    }
    Ok(pairs.iter().map(|pair| u16::from_ne_bytes(*pair)).collect())
}

#[cfg(test)]
mod tests {
    //! The oracle is the Rust encoder each binding wraps, configured through its own builders: a
    //! binding is right when it writes the same bytes.

    use gamut::avif::{AlphaMode, AvifEncoder as Oracle, OpaqueAlpha};

    use super::*;

    const WIDTH: u32 = 6;
    const HEIGHT: u32 = 4;

    /// A deterministic ramp of `channels` interleaved 8-bit samples, with varying alpha.
    fn ramp(channels: usize) -> Vec<u8> {
        (0..24 * channels).map(|i| (i * 37 % 256) as u8).collect()
    }

    fn ramp16(channels: usize) -> Vec<u16> {
        (0..24 * channels)
            .map(|i| (i * 2_741 % 65_536) as u16)
            .collect()
    }

    fn native(samples: &[u16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_ne_bytes()).collect()
    }

    fn oracle<P: Pixel>(encoder: &Oracle, samples: &[P::Sample]) -> Vec<u8>
    where
        Oracle: EncodeImage<P>,
    {
        let dimensions = Dimensions::new(WIDTH, HEIGHT).unwrap();
        encoder
            .encode_to_vec(ImageRef::<P>::new(samples, dimensions).unwrap())
            .unwrap()
    }

    fn build(settings: AvifEncoderSettings) -> AvifEncoder {
        AvifEncoder::new(settings).unwrap()
    }

    fn lossy() -> AvifEncoderSettings {
        AvifEncoderSettings {
            quality: Some(40),
            ..Default::default()
        }
    }

    #[test]
    fn each_encode_method_writes_what_its_rust_layout_writes() {
        let encoder = build(AvifEncoderSettings::default());
        let rust = Oracle::lossless();
        let data = |encoded: Result<EncodedAvif, GamutError>| encoded.unwrap().data;
        assert_eq!(
            data(encoder.encode_rgb8(ramp(3), WIDTH, HEIGHT)),
            oracle::<Rgb8>(&rust, &ramp(3))
        );
        assert_eq!(
            data(encoder.encode_rgba8(ramp(4), WIDTH, HEIGHT)),
            oracle::<Rgba8>(&rust, &ramp(4))
        );
        assert_eq!(
            data(encoder.encode_gray8(ramp(1), WIDTH, HEIGHT)),
            oracle::<Gray8>(&rust, &ramp(1))
        );
        assert_eq!(
            data(encoder.encode_rgb16(native(&ramp16(3)), WIDTH, HEIGHT)),
            oracle::<Rgb16>(&rust, &ramp16(3))
        );
        assert_eq!(
            data(encoder.encode_rgba16(native(&ramp16(4)), WIDTH, HEIGHT)),
            oracle::<Rgba16>(&rust, &ramp16(4))
        );
    }

    /// Asserts `settings` configures the encoder `expected` describes, and that it is not the
    /// encoder `base` describes: a setting that is dropped would pass the first check alone if the
    /// value under test were the default.
    #[track_caller]
    fn assert_setting(settings: AvifEncoderSettings, base: &Oracle, expected: &Oracle) {
        let encoder = build(settings);
        assert_eq!(format!("{:?}", encoder.inner), format!("{expected:?}"));
        assert_ne!(format!("{:?}", encoder.inner), format!("{base:?}"));
    }

    #[test]
    fn quality_selects_lossless_or_lossy() {
        assert_eq!(
            build(AvifEncoderSettings::default()).inner.config(),
            Oracle::lossless().config()
        );
        assert_setting(lossy(), &Oracle::lossless(), &Oracle::lossy(40));
    }

    #[test]
    fn colour_settings_reach_their_builders() {
        let base = Oracle::lossy(40);
        let set = |edit: fn(&mut AvifEncoderSettings)| {
            let mut settings = lossy();
            edit(&mut settings);
            settings
        };
        assert_setting(
            set(|s| s.matrix = Some(6)),
            &base,
            &base.clone().with_matrix(MatrixCoefficients::Bt601),
        );
        assert_setting(
            set(|s| s.primaries = Some(9)),
            &base,
            &base.clone().with_primaries(ColorPrimaries::Bt2020),
        );
        assert_setting(
            set(|s| s.transfer = Some(16)),
            &base,
            &base.clone().with_transfer(TransferCharacteristics::Pq),
        );
        assert_setting(
            set(|s| s.full_range = Some(false)),
            &base,
            &base.clone().with_range(ColorRange::Limited),
        );
        assert_eq!(
            build(set(|s| s.full_range = Some(true)))
                .inner
                .config()
                .range,
            ColorRange::Full
        );
        assert_setting(
            set(|s| s.bit_depth = Some(10)),
            &base,
            &base.clone().with_bit_depth(BitDepth::Ten),
        );
        assert_setting(
            set(|s| s.orientation = Some(6)),
            &base,
            &base.clone().with_orientation(Orientation::Rotate90Cw),
        );
    }

    #[test]
    fn each_chroma_value_maps_to_its_layout() {
        for (value, expected) in [
            (
                ChromaSubsampling::Cs444,
                gamut_color::ChromaSubsampling::Cs444,
            ),
            (
                ChromaSubsampling::Cs422,
                gamut_color::ChromaSubsampling::Cs422,
            ),
            (
                ChromaSubsampling::Cs420,
                gamut_color::ChromaSubsampling::Cs420,
            ),
            (
                ChromaSubsampling::Cs400,
                gamut_color::ChromaSubsampling::Cs400,
            ),
        ] {
            let settings = AvifEncoderSettings {
                chroma: Some(value),
                ..lossy()
            };
            assert_eq!(build(settings).inner.config().chroma, expected);
        }
    }

    #[test]
    fn alpha_settings_reach_their_builders() {
        for (value, expected) in [
            (AvifAlphaMode::Unassociated, AlphaMode::Unassociated),
            (AvifAlphaMode::Premultiplied, AlphaMode::Premultiplied),
            (
                AvifAlphaMode::PremultiplyOnEncode,
                AlphaMode::PremultiplyOnEncode,
            ),
            (AvifAlphaMode::CleanOnEncode, AlphaMode::CleanOnEncode),
        ] {
            let settings = AvifEncoderSettings {
                alpha_mode: Some(value),
                ..lossy()
            };
            assert_eq!(build(settings).inner.config().alpha_mode, expected);
        }
        for (value, expected) in [
            (AvifOpaqueAlpha::Drop, OpaqueAlpha::Drop),
            (AvifOpaqueAlpha::Keep, OpaqueAlpha::Keep),
        ] {
            let settings = AvifEncoderSettings {
                opaque_alpha: Some(value),
                ..lossy()
            };
            assert_eq!(build(settings).inner.config().opaque_alpha, expected);
        }
        let settings = AvifEncoderSettings {
            alpha_quality: Some(90),
            ..lossy()
        };
        let base = Oracle::lossy(40);
        assert_setting(settings, &base, &base.clone().with_alpha_quality(Some(90)));
    }

    #[test]
    fn metadata_settings_embed_their_bytes() {
        let settings = AvifEncoderSettings {
            icc_profile: Some(b"icc bytes".to_vec()),
            exif: Some(b"MM\0\x2a\0\0\0\x08\0\0".to_vec()),
            xmp: Some(b"<x:xmpmeta/>".to_vec()),
            ..Default::default()
        };
        let rust = Oracle::lossless()
            .with_icc_profile(b"icc bytes")
            .with_exif(b"MM\0\x2a\0\0\0\x08\0\0")
            .with_xmp(b"<x:xmpmeta/>");
        let encoded = build(settings).encode_rgb8(ramp(3), WIDTH, HEIGHT).unwrap();
        assert_eq!(encoded.data, oracle::<Rgb8>(&rust, &ramp(3)));
        assert_eq!(encoded.c2pa_slot, None);
    }

    #[test]
    fn the_c2pa_slot_range_locates_the_slot() {
        let encode = |c2pa| {
            build(AvifEncoderSettings {
                c2pa: Some(c2pa),
                ..Default::default()
            })
            .encode_rgb8(ramp(3), WIDTH, HEIGHT)
            .unwrap()
        };
        let slice = |encoded: &EncodedAvif| {
            let slot = encoded.c2pa_slot.unwrap();
            encoded.data[slot.offset as usize..][..slot.len as usize].to_vec()
        };
        let reserved = encode(AvifC2pa::Reserved { len: 12 });
        assert_eq!(slice(&reserved), [0; 12]);
        let stored = encode(AvifC2pa::Store {
            data: b"a manifest!!".to_vec(),
        });
        assert_eq!(slice(&stored), b"a manifest!!");
        assert_eq!(stored.c2pa_slot, reserved.c2pa_slot);
    }

    #[test]
    fn unusable_settings_are_refused_at_construction() {
        let fail = |edit: fn(&mut AvifEncoderSettings)| {
            let mut settings = lossy();
            edit(&mut settings);
            AvifEncoder::new(settings).unwrap_err()
        };
        assert_eq!(
            fail(|s| s.matrix = Some(999)),
            GamutError::Unsupported("unsupported matrix code point: 999".into())
        );
        assert_eq!(
            fail(|s| s.primaries = Some(998)),
            GamutError::Unsupported("unsupported primaries code point: 998".into())
        );
        assert_eq!(
            fail(|s| s.transfer = Some(997)),
            GamutError::Unsupported("unsupported transfer code point: 997".into())
        );
        assert_eq!(
            fail(|s| s.bit_depth = Some(9)),
            GamutError::Unsupported("unsupported bit depth: 9".into())
        );
        for value in [0, 9] {
            let settings = AvifEncoderSettings {
                orientation: Some(value),
                ..lossy()
            };
            assert_eq!(
                AvifEncoder::new(settings).unwrap_err(),
                GamutError::InvalidInput(format!("orientation must be 1 to 8, got {value}"))
            );
        }
        assert!(matches!(
            fail(|s| s.c2pa = Some(AvifC2pa::Reserved { len: 7 })),
            GamutError::InvalidInput(_)
        ));
        assert!(matches!(
            fail(|s| s.c2pa = Some(AvifC2pa::Reserved { len: 1 << 32 })),
            GamutError::Unsupported(_)
        ));
    }

    #[test]
    fn samples_that_do_not_fit_the_dimensions_are_refused() {
        let encoder = build(AvifEncoderSettings::default());
        for result in [
            encoder.encode_rgb8(ramp(4), WIDTH, HEIGHT),
            encoder.encode_rgb8(Vec::new(), 0, HEIGHT),
            encoder.encode_rgb16(vec![0; 6 * 24 + 1], WIDTH, HEIGHT),
        ] {
            assert!(matches!(result, Err(GamutError::InvalidInput(_))));
        }
    }
}

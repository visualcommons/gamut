//! The DNG encoder.
//!
//! The C2PA manifest-store checks — what [`DngEncoder::with_c2pa`] and
//! [`DngEncoder::with_c2pa_reserved`] configured, validated before any pixel work — are the `c2pa`
//! submodule.

mod c2pa;

use gamut_core::{Error, Result};
use gamut_deflate::Level;
use gamut_ifd::{
    ByteOrder, C2paExclusions, Ifd, Value, Variant, append_c2pa_store, reserve_c2pa_entry,
};

use crate::gain_map::ProfileGainTableMap;
use crate::jxl::JxlSettings;
use crate::metadata::DngMetadata;
use crate::profile::{CameraProfile, srational, urational};
use crate::raw::{RawImage, RawPhotometry};
use crate::values::{CalibrationIlluminant, Compression, PhotometricInterpretation};
use crate::writer::{ImageBlocks, write_cfa_dng, write_raw_ifd0_dng};
use crate::{DngPreview, LosslessPredictor, bitpack, compression, preview, tags};

/// Encoder for DNG (Adobe Digital Negative) raw images.
///
/// [`encode`](Self::encode) writes a raw image — a CFA mosaic or a demosaiced `LinearRaw` — as a
/// DNG: an IFD 0 holding a small RGB preview plus the camera/colour-profile tags, and a raw
/// sub-IFD holding the full-resolution image — or, with [`DngPreview::None`], an IFD 0 that is
/// the raw image itself ([`with_preview`](Self::with_preview)). Defaults to little-endian (`II`)
/// classic TIFF.
#[derive(Debug, Clone)]
pub struct DngEncoder {
    order: ByteOrder,
    dng_version: Option<[u8; 4]>,
    backward_version: [u8; 4],
    variant: Variant,
    compression: DngCompression,
    deflate_level: Level,
    preview: DngPreview,
    tiling: Option<(u32, u32)>,
    gain_table_map: Option<ProfileGainTableMap>,
    gain_table_map2: Option<ProfileGainTableMap>,
    metadata: DngMetadata,
    c2pa: Option<Vec<u8>>,
    c2pa_reserve: Option<usize>,
}

/// The raw-image compression [`DngEncoder::with_compression`] writes: the schemes gamut-dng
/// encodes, each carrying only the parameters it reads.
///
/// [`code`](Self::code) is the `Compression` (tag 259) value written. Unlike gamut-ifd's plain
/// [`Compression`] code list, this is the encoder's choice, so a scheme it cannot write (lossy
/// JPEG, the TIFF-only codes) is not representable, and JPEG XL's [`JxlSettings`] cannot be set
/// without selecting JPEG XL, nor a lossless-JPEG predictor without selecting lossless JPEG. The
/// payloads are reachable through [`jxl`](Self::jxl) and
/// [`lossless_predictor`](Self::lossless_predictor).
///
/// `#[non_exhaustive]`: a scheme the encoder learns later is added without a breaking change.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum DngCompression {
    /// Uncompressed (`Compression = 1`).
    Uncompressed,
    /// Deflate (`Compression = 8`, zlib; DNG 1.4), 8/16-bit samples only.
    Deflate,
    /// Lossless JPEG (`Compression = 7`, ITU-T T.81 SOF3), DNG's standard raw compression, coded
    /// with the given T.81 Table H.1 predictor.
    ///
    /// [`LosslessPredictor::Left`] (`Ss = 1`) is what the DNG SDK writes and pairs with the
    /// encoder's like-colour frame geometry: a Bayer chunk is declared as interleaved
    /// components, so the left neighbour is the same colour (DNG 1.7.1.0 p. 20). A predictor
    /// that reads the line above (`Rb`/`Rc`) differences against the mosaic row above, which
    /// is a different colour on a 2-row repeat — valid and exactly decodable, but usually
    /// larger on CFA data. Every predictor is lossless: no point transform is applied.
    LosslessJpeg(LosslessPredictor),
    /// JPEG XL (`Compression = 52546`, DNG 1.7) with the given settings: full-range 16-bit
    /// samples, and the `jxl-encode` cargo feature (non-wasm) to encode.
    Jxl(JxlSettings),
}

/// Lossless JPEG with [`LosslessPredictor::Left`], the scheme [`DngEncoder::new`] writes — the
/// DNG SDK's own default raw compression (`Compression = 7`, predictor 1).
impl Default for DngCompression {
    fn default() -> Self {
        Self::LosslessJpeg(LosslessPredictor::Left)
    }
}

impl DngCompression {
    /// The `Compression` (tag 259) code written for this scheme.
    #[must_use]
    pub fn code(&self) -> Compression {
        match self {
            Self::Uncompressed => Compression::None,
            Self::Deflate => Compression::Deflate,
            Self::LosslessJpeg(_) => Compression::Jpeg,
            Self::Jxl(_) => Compression::JpegXl,
        }
    }

    /// The JPEG XL settings, for [`Jxl`](Self::Jxl); `None` for every other scheme.
    #[must_use]
    pub fn jxl(&self) -> Option<JxlSettings> {
        match self {
            Self::Jxl(settings) => Some(*settings),
            _ => None,
        }
    }

    /// The lossless-JPEG predictor, for [`LosslessJpeg`](Self::LosslessJpeg); `None` for every
    /// other scheme.
    #[must_use]
    pub fn lossless_predictor(&self) -> Option<LosslessPredictor> {
        match self {
            Self::LosslessJpeg(predictor) => Some(*predictor),
            _ => None,
        }
    }
}

/// What [`DngEncoder::encode`] produced: the byte count, and — when the file
/// carries a C2PA manifest store or a reservation for one — the two byte ranges an external
/// signer excludes from its `c2pa.hash.data` binding (C2PA 2.4 §18.5.5).
///
/// `#[non_exhaustive]`: later encoder features may report more without a breaking change.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DngEncodeReport {
    /// The number of bytes appended to the output — the whole DNG.
    pub len: usize,
    /// The C2PA exclusion ranges, as offsets from the first byte of this DNG (not of the
    /// output buffer it was appended to). `None` when no store or reservation was requested.
    ///
    /// `store` is the last range of the file — the store is placed after everything else
    /// (§A.3.6), so a signer overwriting a reservation in place, or replacing the store with one
    /// of a different size, moves no other offset.
    pub c2pa: Option<C2paExclusions>,
}

impl Default for DngEncoder {
    fn default() -> Self {
        Self {
            order: ByteOrder::LittleEndian,
            // None = computed from the features used at encode time (see
            // `required_dng_version`); the backward version (oldest reader that can parse the
            // file) starts at the widely-supported 1.1.0.0 and is raised per the spec's
            // compatibility rules.
            dng_version: None,
            backward_version: [1, 1, 0, 0],
            variant: Variant::Classic,
            // Lossless JPEG, as the DNG SDK writes by default: the raw stays exact, every DNG
            // reader decodes it (it needs no newer backward version), and any bit depth codes.
            compression: DngCompression::default(),
            deflate_level: Level::Default,
            preview: DngPreview::default(),
            tiling: None,
            gain_table_map: None,
            gain_table_map2: None,
            metadata: DngMetadata::default(),
            c2pa: None,
            c2pa_reserve: None,
        }
    }
}

impl DngEncoder {
    /// Creates an encoder that writes little-endian (`II`) classic-TIFF DNG with a lossless-JPEG
    /// raw image (`Compression = 7`, predictor 1 — what the DNG SDK writes by default) and an
    /// uncapped uncompressed RGB preview in IFD 0.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a copy of this encoder that writes in the given byte order.
    #[must_use]
    pub fn with_byte_order(mut self, order: ByteOrder) -> Self {
        self.order = order;
        self
    }

    /// Returns a copy of this encoder that declares the given `DNGVersion` (e.g. `[1, 4, 0, 0]`)
    /// verbatim, overriding the default: the minimal version covering the features actually
    /// written (JPEG XL / `ProfileGainTableMap2` → 1.7.0.0, `ProfileGainTableMap` / the
    /// spectral illuminant → 1.6.0.0, opcodes → their defining version, else 1.4.0.0).
    #[must_use]
    pub fn with_dng_version(mut self, version: [u8; 4]) -> Self {
        self.dng_version = Some(version);
        self
    }

    /// Returns a copy of this encoder that declares the given `DNGBackwardVersion` — the oldest DNG
    /// version a reader needs to fully parse the file.
    ///
    /// If the raw image carries a **non-optional** opcode introduced by a newer DNG version, the
    /// written tag is automatically raised to that opcode's version: a writer must not declare a
    /// backward version below the DNG version of any non-optional opcode present (DNG 1.7.1
    /// Compatibility Issue 7, p. 124). It is raised in the same way for what else a reader cannot do
    /// without: to 1.4.0.0 for Deflate, 1.6.0.0 for the spectral illuminant and 1.7.0.0 for JPEG XL.
    #[must_use]
    pub fn with_backward_version(mut self, version: [u8; 4]) -> Self {
        self.backward_version = version;
        self
    }

    /// Returns a copy of this encoder that writes the given container variant: classic TIFF
    /// ([`Variant::Classic`], the default) or **BigTIFF** ([`Variant::Big`], 64-bit offsets),
    /// letting a DNG exceed the 4 GiB classic limit (a DNG 1.7 feature).
    ///
    /// BigTIFF only widens the container's structural fields; every photometry, bit depth, and
    /// profile applies unchanged. A reader detects the variant from the header, so the decoder needs
    /// no flag. Callers should also declare a `DNGVersion`/`DNGBackwardVersion` of at least 1.7.0.0.
    #[must_use]
    pub fn with_variant(mut self, variant: Variant) -> Self {
        self.variant = variant;
        self
    }

    /// Returns a copy of this encoder that compresses the raw image with `compression` (default
    /// lossless JPEG with predictor 1, `DngCompression::LosslessJpeg(LosslessPredictor::Left)`,
    /// the DNG SDK's own default; [`DngCompression::Uncompressed`] writes the packed samples
    /// verbatim).
    ///
    /// Each [`DngCompression`] is a scheme the encoder writes, with two encode-time limits:
    /// [`Deflate`](DngCompression::Deflate) needs 8/16-bit samples, and
    /// [`Jxl`](DngCompression::Jxl) needs the `jxl-encode` cargo feature and full-range 16-bit
    /// samples. JPEG XL's distance and effort travel in that variant's [`JxlSettings`], the
    /// lossless-JPEG predictor in [`LosslessJpeg`](DngCompression::LosslessJpeg)'s payload. The
    /// raw image alone is compressed: the preview is [`with_preview`](Self::with_preview)'s.
    #[must_use]
    pub fn with_compression(mut self, compression: DngCompression) -> Self {
        self.compression = compression;
        self
    }

    /// Returns a copy of this encoder that runs [`DngCompression::Deflate`] at `level` (default
    /// [`DeflateLevel::Default`](crate::DeflateLevel::Default)), trading encode time for file size.
    /// Every level writes a valid zlib stream the DNG SDK inflates; they differ only in ratio.
    ///
    /// The level is read only when [`with_compression`](Self::with_compression) selects Deflate,
    /// and is otherwise ignored rather than refused: the builders compose in any order, and the
    /// level changes no byte of the file outside the raw image's Deflate strips or tiles.
    #[must_use]
    pub fn with_deflate_level(mut self, level: Level) -> Self {
        self.deflate_level = level;
        self
    }

    /// Returns a copy of this encoder that writes the given IFD 0 preview (default: an uncapped
    /// [`DngPreview::Uncompressed`]).
    ///
    /// [`DngPreview::None`] writes no preview: IFD 0 is then the raw image itself, which the DNG
    /// spec permits. [`DngPreview::Uncompressed`] with a `max_dimension` bounds the preview's
    /// longer side, so its uncompressed size no longer grows with the raw's; a zero cap is a typed
    /// error at encode time. [`DngPreview::Jpeg`] stores the same preview as baseline JPEG.
    #[must_use]
    pub fn with_preview(mut self, preview: DngPreview) -> Self {
        self.preview = preview;
        self
    }

    /// Returns a copy of this encoder that stores the raw image as a `tile_width × tile_height`
    /// tile grid (`TileOffsets`/`TileByteCounts`) instead of strips.
    ///
    /// Tile dimensions must be positive multiples of 16 (TIFF 6.0 §15); edge tiles are stored
    /// full-size with zero padding, which decoders crop. The tiled layout is how real-world
    /// large raws (e.g. Apple ProRAW) are stored, and it bounds a reader's per-chunk working
    /// set; for small images the per-tile padding overhead usually outweighs that. The preview
    /// stays stripped.
    ///
    /// Without this the raw is one strip, except a lossless-JPEG raw too large for one T.81 frame
    /// (a frame width or height past 65535), which is tiled automatically at up to 256 × 256.
    #[must_use]
    pub fn with_tiling(mut self, tile_width: u32, tile_height: u32) -> Self {
        self.tiling = Some((tile_width, tile_height));
        self
    }

    /// Returns a copy of this encoder that embeds `map` as the raw IFD's `ProfileGainTableMap`
    /// (52525, DNG 1.6). The v1 tag stores 32-bit float gains with no gamma — encoding fails
    /// with a typed error if `map` uses v2-only content.
    #[must_use]
    pub fn with_gain_table_map(mut self, map: ProfileGainTableMap) -> Self {
        self.gain_table_map = Some(map);
        self
    }

    /// Returns a copy of this encoder that embeds `map` as IFD 0's `ProfileGainTableMap2`
    /// (52544, DNG 1.7), the extended form with gamma and integer gain storage. When both maps
    /// are embedded, readers apply only this one (DNG 1.7.1 p. 88).
    #[must_use]
    pub fn with_gain_table_map2(mut self, map: ProfileGainTableMap) -> Self {
        self.gain_table_map2 = Some(map);
        self
    }

    /// Returns a copy of this encoder that embeds `metadata`: the EXIF sub-IFD and the XMP /
    /// IPTC-IIM / ICC blocks, replacing any set before. With the `metadata` feature the facade's
    /// `MetadataSink` setters write into the same carriers.
    #[must_use]
    pub fn with_dng_metadata(mut self, metadata: DngMetadata) -> Self {
        self.metadata = metadata;
        self
    }

    /// Returns a copy of this encoder that embeds `store` as the file's C2PA manifest store, in
    /// the `C2PA` tag ([`gamut_ifd::C2PA_MANIFEST_STORE`], 52545, type `UNDEFINED`), verbatim.
    ///
    /// **Opaque, and bound to one exact file.** A manifest store is a signed hash over the bytes
    /// *around* it (C2PA 2.4 §18.5), so the only store valid here is one an external signer
    /// computed over this encoder's own output — through
    /// [`with_c2pa_reserved`](Self::with_c2pa_reserved) and the exclusion ranges
    /// [`encode`](Self::encode) reports. A store copied out of another file
    /// ([`DecodedDng::c2pa`](crate::DecodedDng::c2pa)) is invalid by construction. The bytes
    /// are written exactly as given: the TIFF byte order does not govern them (§A.3.6). The
    /// length rules are [`with_c2pa_reserved`](Self::with_c2pa_reserved)'s.
    #[must_use]
    pub fn with_c2pa(mut self, store: &[u8]) -> Self {
        self.c2pa = Some(store.to_vec());
        self
    }

    /// Returns a copy of this encoder that reserves `len` zero bytes for a C2PA manifest store
    /// an external signer will fill in afterwards.
    ///
    /// The reservation is written exactly where a store goes — the `C2PA` tag (52545) of IFD 0,
    /// its value last in the file (C2PA 2.4 §A.3.6) — and [`encode`](Self::encode) reports its
    /// two exclusion ranges (§18.5.5). A signer hashes the file around those ranges and
    /// overwrites the reservation in place; nothing else in the file moves. `len` must be at least
    /// [`gamut_core::c2pa::MIN_STORE_LEN`] (a JUMBF box header) — and, with
    /// [`Variant::Big`], strictly more, since BigTIFF packs an 8-byte
    /// value inline — and at most what classic TIFF's 32-bit count describes (without BigTIFF)
    /// and what a buffer can hold; a reservation cannot be combined with a store supplied
    /// through [`with_c2pa`](Self::with_c2pa). Each is a typed error at encode time,
    /// raised before the reservation is allocated.
    #[must_use]
    pub fn with_c2pa_reserved(mut self, len: usize) -> Self {
        self.c2pa_reserve = Some(len);
        self
    }

    /// The container variant this encoder writes ([`Self::with_variant`]).
    fn variant(&self) -> Variant {
        self.variant
    }

    /// Encodes a raw image — a CFA mosaic or a demosaiced `LinearRaw` — as a DNG, appending the
    /// bytes to `out` and reporting what was written: the byte count, and where the C2PA manifest
    /// store (or its reservation, [`with_c2pa_reserved`](Self::with_c2pa_reserved)) landed.
    ///
    /// `raw` supplies the sensor samples plus the photometry and levels; `profile` supplies the
    /// colour calibration and as-shot white balance. The output is an IFD 0 holding an RGB preview
    /// plus the DNG/profile tags, with the full-resolution image in a `SubIFDs` sub-IFD — or, with
    /// [`DngPreview::None`], an IFD 0 holding the full-resolution image beside those tags.
    ///
    /// The store is written last in the file and its entry lives in IFD 0 — the last (and only)
    /// IFD of this encoder's main chain — as C2PA 2.4 §A.3.6 requires. The report's ranges are
    /// offsets from the first byte of the DNG, so a caller appending to a non-empty `out`
    /// rebases them by `out.len()` before the call.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error if the raw
    /// is not 3-colour (the profile is a `3 × 3` matrix), or if its
    /// [`bits_per_sample`](RawImage::bits_per_sample) is below 8: DNG 1.7.1.0's `BitsPerSample`
    /// clause (p. 20) supports only 8 to 32 bits/sample, so a 1–7-bit raw — which
    /// [`RawImage::new_cfa`]/[`RawImage::new_linear_raw`] accept so decoded non-conformant files
    /// stay representable — is no longer written under any compression (widen it to 8 bits, and
    /// scale its levels, first).
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error — before
    /// any pixel work — if the
    /// Exif sub-IFD written for [`DngMetadata::exif`], or a directory nested in it, carries a field under a
    /// standard pointer tag (`SubIFDs`, `ExifIFD`, `GPSInfo`, `InteroperabilityIFD`) whose on-disk
    /// type is a pointer's own (`LONG`, `IFD`, `LONG8`, `IFD8`, judged by [`Value::type_code`],
    /// the code the reader classifies by), or stores one tag twice (a field and
    /// a sub-IFD group, or two groups): either would be written into a file
    /// [`DngRewrite::open`](crate::DngRewrite::open) refuses or reads back changed.
    /// Also an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if both a
    /// C2PA store and a reservation were configured; if the store (or reservation) is shorter
    /// than [`gamut_core::c2pa::MIN_STORE_LEN`]; or if, with [`Variant::Big`], it is exactly
    /// `MIN_STORE_LEN` (8) bytes — BigTIFF packs a value that short inline in its entry, so it
    /// could not be the out-of-line run at the end of the file §A.3.6 wants; or if, without
    /// BigTIFF, it is longer than a 32-bit `LONG` count describes, or a reservation is longer
    /// than a buffer can hold. Also an
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error, before any pixel
    /// work, if the [`DngPreview`] size cap is `0`. Propagates buffer/validation errors.
    pub fn encode(
        &self,
        raw: &RawImage,
        profile: &CameraProfile,
        out: &mut Vec<u8>,
    ) -> Result<DngEncodeReport> {
        let store = self.c2pa_store()?;
        self.metadata.check()?;
        self.preview.check()?;
        if color_plane_count(raw) != 3 {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "DNG: only 3-colour (RGB) raw images are supported so far",
            ));
        }
        let bits = raw.bits_per_sample();
        // DNG 1.7.1.0 p. 20, BitsPerSample: "Supported values are from 8 to 32 bits/sample." A
        // 1–7-bit raw — which `RawImage` still accepts, so the decoder can hand back the
        // non-conformant files that exist — would be written outside the spec under every
        // compression, so it is refused rather than silently widened.
        if bits < 8 {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "DNG: BitsPerSample must be at least 8 (DNG 1.7.1.0 supports 8 to 32 bits/sample)",
            ));
        }
        // Deflate compresses the *packed* byte stream, and the DNG SDK's reader only accepts it
        // at whole-byte integer depths (8/16/32-bit; dng_read_image::CanReadTile) — a 9–15-bit
        // deflate raw would be a file the reference reader cannot decode.
        if self.compression == DngCompression::Deflate && !matches!(bits, 8 | 16) {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "DNG: Deflate compression requires 8- or 16-bit samples",
            ));
        }
        // JPEG XL image data is full-range 16-bit in the DNG ecosystem (readers decode it at
        // pixel-format depth; Apple ProRAW pairs a 10-bit codestream with WhiteLevel 65535).
        // Encoding N-bit code values directly would produce a file the reference SDK decodes
        // scaled — misrendering against the written levels — so sub-16-bit input is rejected:
        // scale the code values and levels to 16-bit first.
        if self.compression.jxl().is_some() && bits != 16 {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "DNG: JPEG XL compression requires full-range 16-bit samples",
            ));
        }
        let (width, height) = (
            raw.dimensions().width() as usize,
            raw.dimensions().height() as usize,
        );
        let spp = usize::from(raw.samples_per_pixel());
        let period = horizontal_cfa_period(raw);
        let tiling = self.raw_tiling(raw.dimensions(), spp, period);

        let raw_data = match tiling {
            None => vec![self.encode_chunk(raw.samples(), width, height, spp, period, bits)?],
            Some((tile_width, tile_height)) => {
                if tile_width == 0
                    || tile_height == 0
                    || tile_width % 16 != 0
                    || tile_height % 16 != 0
                {
                    return Err(Error::invalid_input(
                        env!("CARGO_PKG_NAME"),
                        "DNG: tile dimensions must be positive multiples of 16",
                    ));
                }
                let (tw, th) = (tile_width as usize, tile_height as usize);
                tile_samples(raw.samples(), width, height, spp, tw, th)
                    .iter()
                    .map(|tile| self.encode_chunk(tile, tw, th, spp, period, bits))
                    .collect::<Result<Vec<_>>>()?
            }
        };

        let preview = match self.preview {
            DngPreview::None => None,
            DngPreview::Uncompressed { max_dimension } => {
                Some(preview::raw_preview(raw, max_dimension)?)
            }
            DngPreview::Jpeg {
                quality,
                max_dimension,
            } => {
                let (dims, rgb) = preview::raw_preview(raw, max_dimension)?;
                Some((dims, preview::jpeg_preview(dims, &rgb, quality)?))
            }
        };
        // Effective versions: the backward version per the compatibility rules, and (unless
        // overridden) the minimal DNGVersion covering the features used — never below the
        // backward version, which a reader is entitled to assume.
        let backward_version = backward_version_for(self, raw, profile);
        let dng_version = self.dng_version.unwrap_or_else(|| {
            let required = required_dng_version(self, raw, profile);
            if backward_version > required {
                backward_version
            } else {
                required
            }
        });
        let mut ifd0 = self.build_ifd0(profile, dng_version, backward_version)?;
        if let Some((preview_dims, _)) = &preview {
            set_preview_image_tags(&mut ifd0, *preview_dims);
            if matches!(self.preview, DngPreview::Jpeg { .. }) {
                set_jpeg_preview_tags(&mut ifd0);
            }
        }
        // The raw-data integrity digest (P17). `gdng_validate` runs ValidateRawImageDigest, so
        // every oracle-gated test enforces this value against the SDK's own computation. For
        // lossy-compressed storage (JPEG XL) the digest covers the compressed chunks; for
        // everything else, the raw samples.
        let digest = if self.compression.jxl().is_some() {
            crate::digest::lossy_compressed_digest(&raw_data)
        } else {
            crate::digest::new_raw_image_digest(raw)
        };
        ifd0.set(tags::NEW_RAW_IMAGE_DIGEST, Value::Byte(digest.to_vec()));
        // Embed metadata: XMP/IPTC/ICC blocks go in IFD 0; EXIF becomes an `ExifIFD` sub-IFD.
        if !self.metadata.is_empty()
            && let Some(exif) = self.metadata.apply(&mut ifd0)
        {
            ifd0.set_sub_ifd(tags::EXIF_IFD, vec![exif]);
        }
        // The C2PA entry goes in the last IFD of the main chain — IFD 0 here — as an inline
        // placeholder, so the directory layout is final while the store itself is placed after
        // the image data, last in the file (§A.3.6).
        if store.is_some() {
            reserve_c2pa_entry(&mut ifd0);
        }
        let raw_ifd = build_raw_ifd(self, raw, tiling)?;

        let raw_blocks = match tiling {
            None => ImageBlocks {
                offset_tag: tags::STRIP_OFFSETS,
                bytecount_tag: tags::STRIP_BYTE_COUNTS,
                blocks: raw_data,
            },
            Some(_) => ImageBlocks {
                offset_tag: tags::TILE_OFFSETS,
                bytecount_tag: tags::TILE_BYTE_COUNTS,
                blocks: raw_data,
            },
        };

        let mut bytes = match preview {
            Some((_, preview_data)) => {
                let preview_blocks = ImageBlocks {
                    offset_tag: tags::STRIP_OFFSETS,
                    bytecount_tag: tags::STRIP_BYTE_COUNTS,
                    blocks: vec![preview_data],
                };
                write_cfa_dng(
                    self.order,
                    self.variant(),
                    ifd0,
                    &preview_blocks,
                    raw_ifd,
                    &raw_blocks,
                )?
            }
            // No preview: IFD 0 is the raw image, so the raw IFD's image and level tags join the
            // DNG/profile tags there (none of them is set on both).
            None => {
                for field in raw_ifd.fields() {
                    ifd0.set(field.tag, field.value.clone());
                }
                write_raw_ifd0_dng(self.order, self.variant(), ifd0, &raw_blocks)?
            }
        };
        let c2pa = match store {
            Some(store) => Some(append_c2pa_store(&mut bytes, &store)?),
            None => None,
        };
        out.extend_from_slice(&bytes);
        Ok(DngEncodeReport {
            len: bytes.len(),
            c2pa,
        })
    }

    /// Builds IFD 0's own tags: the DNG version, camera identity, and the colour-calibration
    /// profile — no image tags, which are the preview's ([`set_preview_image_tags`]) or, with no
    /// preview, the raw IFD's. The `SubIFDs` pointer and strip offsets are filled in by the
    /// writer. `backward_version` is the effective (possibly opcode-raised) `DNGBackwardVersion`.
    fn build_ifd0(
        &self,
        profile: &CameraProfile,
        dng_version: [u8; 4],
        backward_version: [u8; 4],
    ) -> Result<Ifd> {
        let mut ifd = Ifd::new();
        ifd.set(tags::ORIENTATION, Value::Short(vec![1]));
        ifd.set(tags::SOFTWARE, Value::Ascii("gamut-dng".to_owned()));
        ifd.set(
            tags::MODEL,
            Value::Ascii(profile.unique_camera_model().to_owned()),
        );

        // DNG identity + colour profile.
        ifd.set(tags::DNG_VERSION, Value::Byte(dng_version.to_vec()));
        ifd.set(
            tags::DNG_BACKWARD_VERSION,
            Value::Byte(backward_version.to_vec()),
        );
        ifd.set(
            tags::UNIQUE_CAMERA_MODEL,
            Value::Ascii(profile.unique_camera_model().to_owned()),
        );
        ifd.set(
            tags::COLOR_MATRIX1,
            Value::SRational(
                profile
                    .color_matrix1()
                    .iter()
                    .map(|&x| srational(x))
                    .collect(),
            ),
        );
        ifd.set(
            tags::CALIBRATION_ILLUMINANT1,
            Value::Short(vec![u16::from(profile.calibration_illuminant1())]),
        );
        // The two as-shot white-balance tags are mutually exclusive: a profile that records a
        // chromaticity writes `AsShotWhiteXY` and leaves `AsShotNeutral` out, even though the
        // derived neutral is available, because a reader must not have to reconcile two answers.
        if let Some([x, y]) = profile.as_shot_white_xy() {
            ifd.set(
                tags::AS_SHOT_WHITE_XY,
                Value::Rational(vec![urational(x), urational(y)]),
            );
        } else {
            ifd.set(
                tags::AS_SHOT_NEUTRAL,
                Value::Rational(
                    profile
                        .as_shot_neutral()
                        .iter()
                        .map(|&x| urational(x))
                        .collect(),
                ),
            );
        }

        // Optional calibration / profile-identity fields.
        if let Some((matrix2, illuminant2)) = profile.second_illuminant() {
            ifd.set(tags::COLOR_MATRIX2, srational_matrix(matrix2));
            ifd.set(
                tags::CALIBRATION_ILLUMINANT2,
                Value::Short(vec![u16::from(*illuminant2)]),
            );
        }
        let (cc1, cc2) = profile.camera_calibration();
        if let Some(cc1) = cc1 {
            ifd.set(tags::CAMERA_CALIBRATION1, srational_matrix(cc1));
        }
        if let Some(cc2) = cc2 {
            ifd.set(tags::CAMERA_CALIBRATION2, srational_matrix(cc2));
        }
        let (fm1, fm2) = profile.forward_matrices();
        if let Some(fm1) = fm1 {
            ifd.set(tags::FORWARD_MATRIX1, srational_matrix(fm1));
        }
        if let Some(fm2) = fm2 {
            ifd.set(tags::FORWARD_MATRIX2, srational_matrix(fm2));
        }
        if let Some(ab) = profile.analog_balance() {
            ifd.set(
                tags::ANALOG_BALANCE,
                Value::Rational(ab.iter().map(|&x| urational(x)).collect()),
            );
        }
        if let Some(stops) = profile.baseline_exposure() {
            ifd.set(
                tags::BASELINE_EXPOSURE,
                Value::SRational(vec![srational(stops)]),
            );
        }
        if let Some(name) = profile.profile_name() {
            ifd.set(tags::PROFILE_NAME, Value::Ascii(name.to_owned()));
        }
        if let Some(policy) = profile.profile_embed_policy() {
            ifd.set(
                tags::PROFILE_EMBED_POLICY,
                Value::Long(vec![u32::from(policy)]),
            );
        }
        // The extended gain-table map lives in IFD 0 (its v1 sibling lives in the raw IFD).
        if let Some(map) = &self.gain_table_map2 {
            ifd.set(
                tags::PROFILE_GAIN_TABLE_MAP2,
                Value::Undefined(map.to_bytes_v2(self.order)?),
            );
        }
        Ok(ifd)
    }
}

/// The facade's encoder sink (the `metadata` feature): EXIF, XMP, ICC and IPTC-IIM blocks land
/// in the same [`DngMetadata`] carriers [`with_dng_metadata`](DngEncoder::with_dng_metadata)
/// sets, each replacing what was there. An EXIF stream is parsed into the [`DngMetadata::exif`]
/// model, of which only the Exif sub-IFD (with its Interoperability sub-IFD) is written — see
/// there. A C2PA store is refused,
/// as by every sink; set one with [`with_c2pa`](DngEncoder::with_c2pa).
#[cfg(feature = "metadata")]
impl gamut_metadata::MetadataSink for DngEncoder {
    const CARRIERS: &'static [gamut_metadata::Carrier] = &[
        gamut_metadata::Carrier::Exif,
        gamut_metadata::Carrier::Xmp,
        gamut_metadata::Carrier::Icc,
        gamut_metadata::Carrier::IptcIim,
    ];

    fn write_exif(mut self, tiff: &[u8]) -> Result<Self> {
        self.metadata.exif = Some(gamut_exif::Exif::parse(tiff)?);
        Ok(self)
    }

    fn write_xmp(mut self, packet: &[u8]) -> Result<Self> {
        self.metadata.xmp = Some(packet.to_vec());
        Ok(self)
    }

    fn write_icc(mut self, profile: &[u8]) -> Result<Self> {
        self.metadata.icc = Some(profile.to_vec());
        Ok(self)
    }

    fn write_iptc_iim(mut self, datasets: &[u8]) -> Result<Self> {
        self.metadata.iptc = Some(datasets.to_vec());
        Ok(self)
    }
}

/// The effective `DNGBackwardVersion`: the configured version, raised to the spec version of
/// every **non-optional** opcode the raw carries (DNG 1.7.1 Compatibility Issue 7, p. 124 — a
/// reader that must execute an opcode needs at least the DNG version that defined it). The same
/// applies to features a reader cannot skip: JPEG XL raw compression requires a 1.7 reader
/// (Compatibility Issue 18), Deflate/lossy-JPEG a 1.4 reader (Issues 10/11), and the
/// spectral-data illuminant (255) a 1.6 reader (Issue 17). Optional content — gain-table maps,
/// masks, depth — deliberately does *not* raise it (Issues 12–15/20). The four version octets
/// compare lexicographically, which matches dotted-version ordering.
fn backward_version_for(encoder: &DngEncoder, raw: &RawImage, profile: &CameraProfile) -> [u8; 4] {
    let mut version = encoder.backward_version;
    let raise = |v: [u8; 4], version: &mut [u8; 4]| {
        if v > *version {
            *version = v;
        }
    };
    let lists = [raw.opcode_list1(), raw.opcode_list2(), raw.opcode_list3()];
    for opcode in lists.iter().flat_map(|l| l.opcodes()) {
        if !opcode.is_optional() {
            raise(opcode.spec_version, &mut version);
        }
    }
    // A baseline-JPEG preview raises nothing: the raw image is readable without it.
    // Lossy JPEG would also need a 1.4 reader (Issue 11), but the encoder does not write it.
    match encoder.compression {
        DngCompression::Jxl(_) => raise([1, 7, 0, 0], &mut version),
        DngCompression::Deflate => raise([1, 4, 0, 0], &mut version),
        DngCompression::Uncompressed | DngCompression::LosslessJpeg(_) => {}
    }
    if uses_spectral_illuminant(profile) {
        raise([1, 6, 0, 0], &mut version);
    }
    version
}

/// The minimal `DNGVersion` covering everything this encode writes, used when no explicit
/// version is configured. The floor is 1.4.0.0 (the crate's baseline feature set); JPEG XL and
/// `ProfileGainTableMap2` need 1.7, `ProfileGainTableMap` and illuminant 255 need 1.6, and any
/// opcode (optional included — `DNGVersion` declares what the file *uses*, unlike the backward
/// version) needs its defining version. BigTIFF is independent of the DNG version (spec,
/// "64-bit Format").
fn required_dng_version(encoder: &DngEncoder, raw: &RawImage, profile: &CameraProfile) -> [u8; 4] {
    let mut version = [1, 4, 0, 0];
    let raise = |v: [u8; 4], version: &mut [u8; 4]| {
        if v > *version {
            *version = v;
        }
    };
    if encoder.compression.jxl().is_some() {
        raise([1, 7, 0, 0], &mut version);
    }
    if encoder.gain_table_map.is_some() {
        raise([1, 6, 0, 0], &mut version);
    }
    if encoder.gain_table_map2.is_some() {
        raise([1, 7, 0, 0], &mut version);
    }
    if uses_spectral_illuminant(profile) {
        raise([1, 6, 0, 0], &mut version);
    }
    let lists = [raw.opcode_list1(), raw.opcode_list2(), raw.opcode_list3()];
    for opcode in lists.iter().flat_map(|l| l.opcodes()) {
        raise(opcode.spec_version, &mut version);
    }
    version
}

/// Whether the profile uses the spectral-data illuminant (`CalibrationIlluminant` 255, DNG 1.6).
fn uses_spectral_illuminant(profile: &CameraProfile) -> bool {
    profile.calibration_illuminant1() == CalibrationIlluminant::Other
        || profile
            .second_illuminant()
            .is_some_and(|(_, illuminant)| *illuminant == CalibrationIlluminant::Other)
}

impl DngEncoder {
    /// The raw image's chunk layout: the [`with_tiling`](Self::with_tiling) grid when one was set,
    /// otherwise one strip — unless the raw is lossless JPEG and that strip's frame (its
    /// [`lossless_jpeg_geometry`] width, or its height) exceeds the 65535 that a T.81 B.2.2 frame
    /// header's 16-bit `X`/`Y` can carry. Such a raw is tiled instead, at
    /// [`AUTO_TILE`]-capped tiles, so lossless JPEG writes every raw that uncompressed writes
    /// (the DNG SDK likewise writes its own lossless-JPEG raws tiled, `dng_ifd::FindTileSize`).
    fn raw_tiling(
        &self,
        dims: gamut_core::Dimensions,
        spp: usize,
        period: usize,
    ) -> Option<(u32, u32)> {
        if self.tiling.is_some() || !matches!(self.compression, DngCompression::LosslessJpeg(_)) {
            return self.tiling;
        }
        let (frame_width, _) = lossless_jpeg_geometry(dims.width() as usize, spp, period);
        (frame_width > LOSSLESS_JPEG_MAX_DIM || dims.height() as usize > LOSSLESS_JPEG_MAX_DIM)
            .then(|| (auto_tile_side(dims.width()), auto_tile_side(dims.height())))
    }

    /// Encodes one chunk (a strip or tile) of `cols × rows` pixels at `spp` samples each.
    /// Lossless JPEG and JPEG XL code samples directly; the byte-oriented schemes pack then
    /// compress. Rows are byte-aligned per chunk (each chunk is an independent sample stream),
    /// which is exactly how the decoder consumes them. `period` is the mosaic's horizontal
    /// repeat ([`horizontal_cfa_period`]), which only lossless JPEG's frame geometry reads.
    fn encode_chunk(
        &self,
        samples: &[u16],
        cols: usize,
        rows: usize,
        spp: usize,
        period: usize,
        bits: u16,
    ) -> Result<Vec<u8>> {
        match self.compression {
            DngCompression::LosslessJpeg(predictor) => {
                let (width, components) = lossless_jpeg_geometry(cols, spp, period);
                // `encode` refuses depths below 8 (DNG's `BitsPerSample` floor), so `bits` is
                // always inside T.81 B.2.2's 2..=16 lossless precision range here.
                gamut_jpeg::lossless::LosslessEncoder::new()
                    .with_predictor(predictor)
                    .encode(samples, width, rows, components, bits)
            }
            DngCompression::Jxl(settings) => {
                #[cfg(all(
                    feature = "jxl-encode",
                    any(not(target_arch = "wasm32"), target_os = "emscripten")
                ))]
                {
                    crate::jxl::encode_chunk(samples, cols, rows, spp, settings)
                }
                #[cfg(not(all(
                    feature = "jxl-encode",
                    any(not(target_arch = "wasm32"), target_os = "emscripten")
                )))]
                {
                    let _ = settings;
                    Err(Error::unsupported(
                        env!("CARGO_PKG_NAME"),
                        "DNG: JPEG XL encoding requires the `jxl-encode` feature (non-wasm)",
                    ))
                }
            }
            // Both byte-oriented schemes pack first, so the row width is computed at one site.
            // Deflate is reached only at 8/16 bits, where `pack` ignores the row width, so a
            // second, Deflate-only copy of `cols * spp` was a mutant no input could kill; the
            // shared site is killed through the sub-byte uncompressed round trips.
            DngCompression::Uncompressed | DngCompression::Deflate => {
                let packed = bitpack::pack(samples, bits, cols * spp, self.order);
                Ok(if self.compression == DngCompression::Deflate {
                    compression::deflate(&packed, self.deflate_level)
                } else {
                    packed
                })
            }
        }
    }
}

/// The mosaic's horizontal repeat — `CFARepeatPatternDim`'s column count for a CFA image, `1`
/// for `LinearRaw` (each pixel already carries every plane).
fn horizontal_cfa_period(raw: &RawImage) -> usize {
    match raw.photometry() {
        RawPhotometry::Cfa { repeat, .. } => usize::from(repeat.1),
        RawPhotometry::LinearRaw { .. } => 1,
    }
}

/// The lossless-JPEG frame geometry `(width, components)` for a `cols`-wide chunk of `spp`
/// samples per pixel whose colours repeat every `period` columns.
///
/// A full-width single-component frame makes predictor 1 difference each photosite against its
/// horizontal neighbour, a *different* colour filter — on a strongly tinted mosaic that costs
/// more bits than the raw sample it replaces (#584). Declaring the same row as `period`
/// interleaved components at `cols / period` wide puts every sample `period` columns behind its
/// predictor, which is the same colour, with **no sample reordering**: an interleaved scan already reads a
/// row `c0, c1, …, c0, c1, …`. DNG 1.7.1.0 p. 20 sanctions exactly this ("the internal
/// width/length/components in the JPEG stream are not required to match the strip or tile's
/// … Only the total sample counts need to match. It is common for CFA images to be encoded with
/// a different width, length or component count to allow the JPEG compression predictors to
/// work across like colors"). For `LinearRaw` the period is `1` and the geometry is the chunk's
/// own. A chunk the split does not fit — more than four components (T.81 B.2.3 caps a scan at
/// four; an X-Trans `6`-column repeat lands here), or a width the period does not divide — keeps
/// that unreshaped geometry, which is always valid, rather than mis-shaping the frame.
fn lossless_jpeg_geometry(cols: usize, spp: usize, period: usize) -> (usize, usize) {
    let components = spp * period;
    if components <= 4 && cols.is_multiple_of(period) {
        (cols / period, components)
    } else {
        (cols, spp)
    }
}

/// The largest lossless-JPEG frame width or height: T.81 B.2.2's `X` and `Y` are 16-bit (`Y = 0`
/// defers the height to a DNL marker, which this encoder does not write).
const LOSSLESS_JPEG_MAX_DIM: usize = 65535;

/// The side of a tile [`DngEncoder::raw_tiling`] picks for a raw no single lossless-JPEG frame
/// holds: 256 — a square far inside T.81's 65535 frame limit whose zero-padded edge tiles stay
/// small — or, for a side shorter than that, the side rounded up to TIFF 6.0 §15's multiple of
/// 16, so a thin raw is not zero-padded to 256. (The DNG SDK sizes its tiles from a byte budget
/// instead; any multiple of 16 is conformant, so the side is this encoder's choice.)
const AUTO_TILE: u32 = 256;

/// One side of [`DngEncoder::raw_tiling`]'s automatic tile for an image `extent` pixels long.
fn auto_tile_side(extent: u32) -> u32 {
    extent.min(AUTO_TILE).next_multiple_of(16)
}

/// Splits an image into full-size `tw × th` sample tiles in row-major tile order, zero-padding
/// edge tiles (TIFF 6.0 §15: every stored tile has the same dimensions).
fn tile_samples(
    samples: &[u16],
    width: usize,
    height: usize,
    spp: usize,
    tw: usize,
    th: usize,
) -> Vec<Vec<u16>> {
    let (across, down) = (width.div_ceil(tw), height.div_ceil(th));
    let mut tiles = Vec::with_capacity(across * down);
    for ty in 0..down {
        for tx in 0..across {
            let mut tile = vec![0u16; tw * th * spp];
            let (x0, y0) = (tx * tw, ty * th);
            let copy_cols = tw.min(width - x0);
            for r in 0..th.min(height - y0) {
                let src = ((y0 + r) * width + x0) * spp;
                let dst = r * tw * spp;
                tile[dst..dst + copy_cols * spp]
                    .copy_from_slice(&samples[src..src + copy_cols * spp]);
            }
            tiles.push(tile);
        }
    }
    tiles
}

/// Sets IFD 0's image tags for a `dims` uncompressed 8-bit RGB preview in one strip (the
/// reduced-resolution primary preview, `NewSubFileType = 1`).
fn set_preview_image_tags(ifd: &mut Ifd, dims: gamut_core::Dimensions) {
    ifd.set(tags::NEW_SUBFILE_TYPE, Value::Long(vec![1]));
    ifd.set(tags::IMAGE_WIDTH, count_value(dims.width()));
    ifd.set(tags::IMAGE_LENGTH, count_value(dims.height()));
    ifd.set(tags::BITS_PER_SAMPLE, Value::Short(vec![8, 8, 8]));
    ifd.set(
        tags::COMPRESSION,
        Value::Short(vec![u16::from(Compression::None)]),
    );
    ifd.set(
        tags::PHOTOMETRIC_INTERPRETATION,
        Value::Short(vec![u16::from(PhotometricInterpretation::Rgb)]),
    );
    ifd.set(tags::SAMPLES_PER_PIXEL, Value::Short(vec![3]));
    ifd.set(tags::ROWS_PER_STRIP, count_value(dims.height()));
    ifd.set(tags::X_RESOLUTION, Value::Rational(vec![(72, 1)]));
    ifd.set(tags::Y_RESOLUTION, Value::Rational(vec![(72, 1)]));
    ifd.set(tags::RESOLUTION_UNIT, Value::Short(vec![2])); // inch
}

/// Restates [`set_preview_image_tags`]'s preview as JPEG-coded YCbCr: the fields the Adobe DNG SDK
/// writes for its own JPEG previews (`dng_jpeg_preview_tag_set`), over full-range BT.601 as JPEG
/// codes it, with the centred chroma siting of a JFIF 4:2:0 stream.
fn set_jpeg_preview_tags(ifd: &mut Ifd) {
    ifd.set(
        tags::COMPRESSION,
        Value::Short(vec![u16::from(Compression::Jpeg)]),
    );
    ifd.set(
        tags::PHOTOMETRIC_INTERPRETATION,
        Value::Short(vec![u16::from(PhotometricInterpretation::YCbCr)]),
    );
    let factors = preview::JPEG_SUBSAMPLING.factors();
    ifd.set(
        tags::YCBCR_COEFFICIENTS,
        Value::Rational(vec![(299, 1000), (587, 1000), (114, 1000)]),
    );
    ifd.set(
        tags::YCBCR_SUB_SAMPLING,
        Value::Short(vec![factors.width() as u16, factors.height() as u16]),
    );
    ifd.set(tags::YCBCR_POSITIONING, Value::Short(vec![1])); // centred
    ifd.set(
        tags::REFERENCE_BLACK_WHITE,
        Value::Rational(vec![
            (0, 1),
            (255, 1),
            (128, 1),
            (255, 1),
            (128, 1),
            (255, 1),
        ]),
    );
}

/// Builds an `SRATIONAL` value from a row-major `3 × 3` colour/calibration matrix.
fn srational_matrix(m: &[f64; 9]) -> Value {
    Value::SRational(m.iter().map(|&x| srational(x)).collect())
}

/// The number of distinct colour planes a raw's photometry carries (`CFAPlaneColor` length for a
/// mosaic, the plane count for a linear image).
fn color_plane_count(raw: &RawImage) -> usize {
    match raw.photometry() {
        RawPhotometry::Cfa { plane_color, .. } => plane_color.len(),
        RawPhotometry::LinearRaw { planes } => usize::from(*planes),
    }
}

/// Builds the raw sub-IFD: the image-data tags, the photometry-specific tags (CFA pattern, or
/// `LinearRaw` planes), and the level model. The strip offsets are filled in by the writer.
/// `tiling` is the layout [`DngEncoder::raw_tiling`] chose, `None` for one strip.
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the level
/// model cannot be stored: a delta vector whose
/// length doesn't match the active area, a non-integral white level, or a level outside the
/// tag's representable range.
fn build_raw_ifd(encoder: &DngEncoder, raw: &RawImage, tiling: Option<(u32, u32)>) -> Result<Ifd> {
    let compression = encoder.compression.code();
    let mut ifd = Ifd::new();
    let dims = raw.dimensions();
    let spp = raw.samples_per_pixel();
    ifd.set(tags::NEW_SUBFILE_TYPE, Value::Long(vec![0])); // full-resolution main image
    ifd.set(tags::IMAGE_WIDTH, count_value(dims.width()));
    ifd.set(tags::IMAGE_LENGTH, count_value(dims.height()));
    ifd.set(
        tags::BITS_PER_SAMPLE,
        Value::Short(vec![raw.bits_per_sample(); usize::from(spp)]),
    );
    ifd.set(
        tags::COMPRESSION,
        Value::Short(vec![u16::from(compression)]),
    );
    ifd.set(tags::SAMPLES_PER_PIXEL, Value::Short(vec![spp]));
    // A tiled image carries the tile geometry; a stripped one carries RowsPerStrip (a strip/tile
    // IFD must not mix the two families).
    match tiling {
        Some((tile_width, tile_height)) => {
            ifd.set(tags::TILE_WIDTH, count_value(tile_width));
            ifd.set(tags::TILE_LENGTH, count_value(tile_height));
        }
        None => ifd.set(tags::ROWS_PER_STRIP, count_value(dims.height())),
    }
    // JPEG XL records its encode parameters (optional tags; DNG 1.7.1 pp. 97-98).
    if let Some(settings) = encoder.compression.jxl() {
        ifd.set(
            tags::JXL_DISTANCE,
            Value::Float(vec![settings.distance_tag()]),
        );
        ifd.set(
            tags::JXL_EFFORT,
            Value::Long(vec![u32::from(settings.effort().level())]),
        );
    }
    // The v1 gain-table map lives in the raw IFD (its v2 sibling lives in IFD 0).
    if let Some(map) = &encoder.gain_table_map {
        ifd.set(
            tags::PROFILE_GAIN_TABLE_MAP,
            Value::Undefined(map.to_bytes_v1(encoder.order)?),
        );
    }
    ifd.set(
        tags::SAMPLE_FORMAT,
        Value::Short(vec![
            u16::from(crate::values::SampleFormat::UnsignedInteger);
            usize::from(spp)
        ]),
    );
    match raw.photometry() {
        RawPhotometry::Cfa {
            repeat,
            pattern,
            plane_color,
            layout,
        } => {
            ifd.set(
                tags::PHOTOMETRIC_INTERPRETATION,
                Value::Short(vec![u16::from(PhotometricInterpretation::Cfa)]),
            );
            ifd.set(
                tags::CFA_REPEAT_PATTERN_DIM,
                Value::Short(vec![repeat.0, repeat.1]),
            );
            ifd.set(tags::CFA_PATTERN, Value::Byte(pattern.clone()));
            ifd.set(tags::CFA_PLANE_COLOR, Value::Byte(plane_color.clone()));
            ifd.set(tags::CFA_LAYOUT, Value::Short(vec![u16::from(*layout)]));
        }
        RawPhotometry::LinearRaw { .. } => {
            ifd.set(
                tags::PHOTOMETRIC_INTERPRETATION,
                Value::Short(vec![u16::from(PhotometricInterpretation::LinearRaw)]),
            );
        }
    }
    let levels = raw.levels();
    let (rows, cols) = levels.black_repeat();
    ifd.set(tags::BLACK_LEVEL_REPEAT_DIM, Value::Short(vec![rows, cols]));
    ifd.set(tags::BLACK_LEVEL, black_level_value(levels.black())?);
    ifd.set(tags::WHITE_LEVEL, white_level_value(levels.white())?);
    if let Some(table) = levels.linearization_table() {
        if table.is_empty() {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "DNG: LinearizationTable must not be empty",
            ));
        }
        ifd.set(tags::LINEARIZATION_TABLE, Value::Short(table.to_vec()));
    }

    // Delta lengths are tied to the active-area geometry (one per column/row, DNG 1.7.1
    // pp. 28-29), which defaults to the full image when the tag is absent.
    let (aa_width, aa_height) = match raw.active_area() {
        Some([top, left, bottom, right]) => (
            right.saturating_sub(left) as usize,
            bottom.saturating_sub(top) as usize,
        ),
        None => (dims.width() as usize, dims.height() as usize),
    };
    if let Some(deltas) = levels.black_delta_h() {
        if deltas.len() != aa_width {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "DNG: BlackLevelDeltaH needs one value per active-area column",
            ));
        }
        ifd.set(tags::BLACK_LEVEL_DELTA_H, delta_value(deltas)?);
    }
    if let Some(deltas) = levels.black_delta_v() {
        if deltas.len() != aa_height {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "DNG: BlackLevelDeltaV needs one value per active-area row",
            ));
        }
        ifd.set(tags::BLACK_LEVEL_DELTA_V, delta_value(deltas)?);
    }
    if !raw.masked_areas().is_empty() {
        ifd.set(
            tags::MASKED_AREAS,
            Value::Long(raw.masked_areas().iter().flatten().copied().collect()),
        );
    }
    for (tag, list) in [
        (tags::OPCODE_LIST1, raw.opcode_list1()),
        (tags::OPCODE_LIST2, raw.opcode_list2()),
        (tags::OPCODE_LIST3, raw.opcode_list3()),
    ] {
        if !list.is_empty() {
            ifd.set(tag, Value::Undefined(list.to_bytes()));
        }
    }
    if let Some([t, l, b, r]) = raw.active_area() {
        ifd.set(tags::ACTIVE_AREA, Value::Long(vec![t, l, b, r]));
    }
    if let Some((origin, size)) = raw.default_crop() {
        ifd.set(
            tags::DEFAULT_CROP_ORIGIN,
            Value::Long(vec![origin[0], origin[1]]),
        );
        ifd.set(tags::DEFAULT_CROP_SIZE, Value::Long(vec![size[0], size[1]]));
    }
    Ok(ifd)
}

/// The fixed denominator for fractional levels/deltas: `1 / 65536` steps represent any sub-16-bit
/// fractional level exactly enough for sensor calibration, and keep the numerator of any value
/// below `65536` inside `u32` (and any delta within `±32768` inside `i32`). Fractional values are
/// quantized to this grid when stored.
const LEVEL_DEN: u32 = 65536;

/// Stores a `BlackLevel` pattern: `SHORT`/`LONG` when every value is integral, else `RATIONAL`
/// on the [`LEVEL_DEN`] grid (the three types the tag allows, DNG 1.7.1 p. 28).
fn black_level_value(values: &[f64]) -> Result<Value> {
    let integral = values.iter().all(|v| v.fract() == 0.0);
    if integral && values.iter().all(|v| *v <= f64::from(u16::MAX)) {
        Ok(Value::Short(values.iter().map(|&v| v as u16).collect()))
    } else if integral && values.iter().all(|v| *v <= f64::from(u32::MAX)) {
        Ok(Value::Long(values.iter().map(|&v| v as u32).collect()))
    } else if values.iter().all(|v| *v < f64::from(LEVEL_DEN)) {
        Ok(Value::Rational(
            values
                .iter()
                .map(|&v| ((v * f64::from(LEVEL_DEN)).round() as u32, LEVEL_DEN))
                .collect(),
        ))
    } else {
        Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "DNG: fractional black levels must be below 65536",
        ))
    }
}

/// Stores `BlackLevelDeltaH`/`BlackLevelDeltaV` as `SRATIONAL`s on the [`LEVEL_DEN`] grid.
fn delta_value(deltas: &[f64]) -> Result<Value> {
    if deltas.iter().any(|v| !v.is_finite() || v.abs() >= 32768.0) {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "DNG: black-level deltas must be finite and within +/-32768",
        ));
    }
    Ok(Value::SRational(
        deltas
            .iter()
            .map(|&v| ((v * f64::from(LEVEL_DEN)).round() as i32, LEVEL_DEN as i32))
            .collect(),
    ))
}

/// Stores the per-plane `WhiteLevel`, which has no `RATIONAL` form (DNG 1.7.1 p. 29): values must
/// be integers, stored `SHORT` when they all fit, else `LONG`.
fn white_level_value(values: &[f64]) -> Result<Value> {
    if values
        .iter()
        .any(|v| v.fract() != 0.0 || *v > f64::from(u32::MAX))
    {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "DNG: white levels must be integers storable as SHORT or LONG",
        ));
    }
    if values.iter().all(|v| *v <= f64::from(u16::MAX)) {
        Ok(Value::Short(values.iter().map(|&v| v as u16).collect()))
    } else {
        Ok(Value::Long(values.iter().map(|&v| v as u32).collect()))
    }
}

/// Stores a dimension/count as `SHORT` when it fits, else `LONG` (both valid per TIFF 6.0 §2).
fn count_value(n: u32) -> Value {
    if n <= u32::from(u16::MAX) {
        Value::Short(vec![n as u16])
    } else {
        Value::Long(vec![n])
    }
}

#[cfg(test)]
mod tests {
    use gamut_core::Dimensions;
    use gamut_ifd::read_ifd_at;

    use super::*;
    use crate::raw::cfa_color;
    use crate::values::CalibrationIlluminant;

    /// Both halves of the WhiteLevel guard, and the width it picks when the value passes.
    ///
    /// `values.iter().any(|v| v.fract() != 0.0 || *v > u32::MAX)` was only ever fed values that
    /// pass, so neither disjunct was exercised: relaxing the `||` to `&&` accepted a fractional
    /// level, and narrowing the `>` to `==` accepted one past `u32::MAX` (#110). Each needs its
    /// own case, because a value that trips one does not trip the other.
    #[test]
    fn a_white_level_must_be_a_whole_number_that_fits_a_long() {
        let fractional = white_level_value(&[100.5]).expect_err("fractional is not storable");
        assert!(
            fractional.to_string().contains("must be integers"),
            "{fractional}"
        );

        let too_large = white_level_value(&[f64::from(u32::MAX) + 1.0])
            .expect_err("past u32::MAX is not storable");
        assert!(
            too_large.to_string().contains("must be integers"),
            "{too_large}"
        );
    }

    /// The other side of that bound: `u32::MAX` itself is a LONG and is stored, so the
    /// comparison is `>`, not `>=` (a survivor of the #891 survey; every case above sat one past
    /// the bound or well inside it).
    #[test]
    fn a_white_level_of_exactly_u32_max_is_stored_as_a_long() {
        assert_eq!(
            white_level_value(&[f64::from(u32::MAX)]).expect("u32::MAX fits a LONG"),
            Value::Long(vec![u32::MAX])
        );
    }

    /// The RATIONAL grid's upper bound is exclusive, and has to be.
    ///
    /// A fractional black level is stored as `(v * 65536).round() / 65536`, so a value of exactly
    /// 65536 would need a numerator of 2^32 -- one past `u32::MAX`, where the `as u32` cast
    /// wraps. Relaxing `<` to `<=` admits precisely the value whose numerator does not fit (#110).
    ///
    /// Reaching that arm needs a *mixed* slice: 65536 on its own is integral and is taken by the
    /// LONG arm above, so it never gets here. The 0.5 is what forces the fractional path.
    #[test]
    fn a_fractional_black_level_must_stay_below_the_rational_grid() {
        let err = black_level_value(&[f64::from(LEVEL_DEN), 0.5])
            .expect_err("65536 has no numerator on this grid");
        assert!(err.to_string().contains("must be below 65536"), "{err}");

        // One below the bound, with the same fractional companion, is stored.
        assert!(matches!(
            black_level_value(&[f64::from(LEVEL_DEN) - 1.0, 0.5]),
            Ok(Value::Rational(_))
        ));
    }

    /// The same boundary for `BlackLevel`, which has its own copy of the comparison.
    #[test]
    fn a_black_level_is_stored_short_only_while_it_fits() {
        assert!(matches!(
            black_level_value(&[f64::from(u16::MAX)]),
            Ok(Value::Short(_))
        ));
        assert!(matches!(
            black_level_value(&[f64::from(u16::MAX) + 1.0]),
            Ok(Value::Long(_))
        ));
    }

    /// SHORT while the levels fit, LONG once one does not -- a size choice both DNG readers
    /// accept, so only the file's length records which was taken.
    #[test]
    fn a_white_level_is_stored_short_only_while_it_fits() {
        assert!(matches!(
            white_level_value(&[f64::from(u16::MAX)]),
            Ok(Value::Short(_))
        ));
        assert!(matches!(
            white_level_value(&[f64::from(u16::MAX) + 1.0]),
            Ok(Value::Long(_))
        ));
    }

    #[test]
    fn black_level_delta_rejects_each_invalid_class_independently() {
        for value in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            32768.0,
            -32768.0,
        ] {
            let error = delta_value(&[value]).expect_err("invalid delta");
            assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
        }
        assert!(delta_value(&[32767.999, -32767.999]).is_ok());
    }

    fn sample_profile() -> CameraProfile {
        // A plausible XYZ->camera matrix and white balance; values are illustrative.
        let m = [0.95, -0.20, -0.05, -0.40, 1.30, 0.10, 0.02, -0.18, 0.85];
        CameraProfile::new(
            "gamut TestCam",
            m,
            CalibrationIlluminant::D65,
            [0.52, 1.0, 0.66],
        )
        .unwrap()
    }

    fn sample_raw(w: u32, h: u32, bits: u16) -> RawImage {
        let pattern = vec![
            cfa_color::RED,
            cfa_color::GREEN,
            cfa_color::GREEN,
            cfa_color::BLUE,
        ];
        let n = (w * h) as usize;
        let max = ((1u32 << bits) - 1) as u16;
        let samples: Vec<u16> = (0..n)
            .map(|i| ((i as u32 * 37) % u32::from(max)) as u16)
            .collect();
        RawImage::new_cfa(
            Dimensions::new(w, h).unwrap(),
            bits,
            (2, 2),
            pattern,
            samples,
        )
        .unwrap()
        .with_black_level(8.0)
        .unwrap()
        .with_white_level(f64::from(max))
        .unwrap()
        .with_active_area([0, 0, h, w])
    }

    fn roundtrip_structure(order: ByteOrder, bits: u16) {
        let raw = sample_raw(8, 6, bits);
        let profile = sample_profile();
        let mut out = Vec::new();
        // Uncompressed, so the raw strip is the packed samples this unpacks directly.
        let report = DngEncoder::new()
            .with_byte_order(order)
            .with_compression(DngCompression::Uncompressed)
            .encode(&raw, &profile, &mut out)
            .expect("encode");
        assert_eq!(report.len, out.len());
        assert_eq!(report.c2pa, None);

        // The container parses as a TIFF, IFD 0 is the preview + DNG/profile tags.
        let file = gamut_ifd::read(&out).expect("parse DNG");
        assert_eq!(file.order, order);
        assert_eq!(file.ifds.len(), 1, "raw lives in a sub-IFD, not the chain");
        let ifd0 = &file.ifds[0];
        assert_eq!(
            ifd0.get(tags::DNG_VERSION),
            Some(&Value::Byte(vec![1, 4, 0, 0]))
        );
        assert_eq!(
            ifd0.get(tags::UNIQUE_CAMERA_MODEL),
            Some(&Value::Ascii("gamut TestCam".to_owned()))
        );
        assert_eq!(ifd0.get_u32(tags::PHOTOMETRIC_INTERPRETATION), Some(2));
        assert_eq!(ifd0.get_u32(tags::CALIBRATION_ILLUMINANT1), Some(21)); // D65
        if let Some(Value::SRational(m)) = ifd0.get(tags::COLOR_MATRIX1) {
            assert_eq!(m.len(), 9);
            assert!((f64::from(m[0].0) / f64::from(m[0].1) - 0.95).abs() < 1e-4);
        } else {
            panic!("ColorMatrix1 missing/wrong type");
        }

        // Follow the SubIFDs pointer to the raw CFA image.
        let raw_off = ifd0.get_u32(tags::SUB_IFDS).expect("SubIFDs pointer");
        let raw_ifd = read_ifd_at(&out, raw_off.into(), order, Variant::Classic).expect("raw IFD");
        assert_eq!(raw_ifd.get_u32(tags::NEW_SUBFILE_TYPE), Some(0));
        assert_eq!(
            raw_ifd.get_u32(tags::PHOTOMETRIC_INTERPRETATION),
            Some(32803)
        );
        assert_eq!(raw_ifd.get_u32(tags::IMAGE_WIDTH), Some(8));
        assert_eq!(raw_ifd.get_u32(tags::IMAGE_LENGTH), Some(6));
        assert_eq!(
            raw_ifd.get_u32(tags::BITS_PER_SAMPLE),
            Some(u32::from(bits))
        );
        assert_eq!(
            raw_ifd.get(tags::CFA_PATTERN),
            Some(&Value::Byte(vec![0, 1, 1, 2]))
        );
        assert_eq!(
            raw_ifd.get_u32(tags::WHITE_LEVEL),
            Some(raw.levels().white()[0] as u32)
        );
        assert_eq!(raw_ifd.get_u32(tags::BLACK_LEVEL), Some(8));

        // The raw strip bytes deserialize back to the original mosaic.
        let off = raw_ifd.get_u32_vec(tags::STRIP_OFFSETS).expect("offsets")[0] as usize;
        let len = raw_ifd
            .get_u32_vec(tags::STRIP_BYTE_COUNTS)
            .expect("counts")[0] as usize;
        // sample_raw is 8x6, one plane (CFA), so samples_per_row = 8, rows = 6.
        let got = crate::bitpack::unpack(&out[off..off + len], bits, 8, 6, order);
        assert_eq!(got, raw.samples(), "raw samples must round-trip");
    }

    #[test]
    fn cfa_dng_roundtrips_structure_le_16bit() {
        roundtrip_structure(ByteOrder::LittleEndian, 16);
    }

    #[test]
    fn cfa_dng_roundtrips_structure_be_16bit() {
        roundtrip_structure(ByteOrder::BigEndian, 16);
    }

    #[test]
    fn cfa_dng_roundtrips_structure_8bit() {
        roundtrip_structure(ByteOrder::LittleEndian, 8);
    }

    #[test]
    fn cfa_dng_roundtrips_packed_depths() {
        for bits in [10, 12, 14] {
            roundtrip_structure(ByteOrder::LittleEndian, bits);
            roundtrip_structure(ByteOrder::BigEndian, bits);
        }
    }

    #[test]
    fn rejects_non_rgb_inputs() {
        let profile = sample_profile();
        // A 4-plane linear image is not a 3-colour profile target.
        let raw4 =
            RawImage::new_linear_raw(Dimensions::new(4, 4).unwrap(), 16, 4, vec![0; 64]).unwrap();
        assert!(
            DngEncoder::new()
                .encode(&raw4, &profile, &mut Vec::new())
                .is_err()
        );
        // ...but a 12-bit RGB CFA now encodes (packed) fine.
        let raw12 = sample_raw(4, 4, 12);
        assert!(
            DngEncoder::new()
                .encode(&raw12, &profile, &mut Vec::new())
                .is_ok()
        );
    }

    /// Hand-computed golden for the tile splitter: a symmetric split∘assemble round-trip cannot
    /// see a transposed grid or swapped padding, so the expected tiles are written out.
    #[test]
    fn tile_samples_splits_row_major_and_zero_pads_edges() {
        // A 3x3 single-plane image with 2x2 tiles: a 2x2 grid whose right/bottom edges pad.
        let samples: Vec<u16> = (1..=9).collect();
        let tiles = tile_samples(&samples, 3, 3, 1, 2, 2);
        assert_eq!(
            tiles,
            vec![
                vec![1, 2, 4, 5],
                vec![3, 0, 6, 0],
                vec![7, 8, 0, 0],
                vec![9, 0, 0, 0],
            ]
        );
        // Two planes interleave within each tile row.
        let planar: Vec<u16> = (1..=8).collect(); // 2x2 image, 2 planes
        let tiles = tile_samples(&planar, 2, 2, 2, 2, 2);
        assert_eq!(tiles, vec![(1..=8).collect::<Vec<u16>>()]);
    }

    /// Each row is one decision of the geometry rule (#584): the like-colour reshape, the
    /// four-component T.81 ceiling on both sides, a width the period does not divide, and the
    /// `LinearRaw` identity.
    #[test]
    fn lossless_jpeg_geometry_reshapes_only_when_the_period_fits() {
        // Bayer: half width, two components.
        assert_eq!(lossless_jpeg_geometry(512, 1, 2), (256, 2));
        // A 4-column repeat is the most a scan can interleave...
        assert_eq!(lossless_jpeg_geometry(16, 1, 4), (4, 4));
        // ...and X-Trans's 6 is over it: unreshaped.
        assert_eq!(lossless_jpeg_geometry(12, 1, 6), (12, 1));
        // A width the period does not divide keeps the chunk's own geometry.
        assert_eq!(lossless_jpeg_geometry(33, 1, 2), (33, 1));
        // LinearRaw: period 1, the planes are already the components.
        assert_eq!(lossless_jpeg_geometry(48, 3, 1), (48, 3));
    }

    /// End to end: a Bayer CFA strip is written as a two-component half-width SOF3 frame whose
    /// interleaved samples *are* the mosaic in raster order — the reshape reorders nothing.
    #[test]
    fn cfa_lossless_jpeg_strip_declares_like_colour_components() {
        let raw = sample_raw(8, 6, 16);
        let mut out = Vec::new();
        DngEncoder::new()
            .with_compression(DngCompression::LosslessJpeg(LosslessPredictor::Left))
            .encode(&raw, &sample_profile(), &mut out)
            .expect("encode");
        let file = gamut_ifd::read(&out).expect("parse DNG");
        let raw_off = file.ifds[0]
            .get_u32(tags::SUB_IFDS)
            .expect("SubIFDs pointer");
        let raw_ifd = read_ifd_at(&out, raw_off.into(), file.order, Variant::Classic).expect("raw");
        let off = raw_ifd.get_u32_vec(tags::STRIP_OFFSETS).expect("offsets")[0] as usize;
        let len = raw_ifd
            .get_u32_vec(tags::STRIP_BYTE_COUNTS)
            .expect("counts")[0] as usize;
        let frame = gamut_jpeg::lossless::decode(&out[off..off + len]).expect("SOF3 strip");
        assert_eq!((frame.width, frame.height, frame.components), (4, 6, 2));
        assert_eq!(frame.samples, raw.samples());
    }

    /// Encodes `raw` with `compression` and no explicit tiling; returns the raw IFD's
    /// `(TileWidth, TileLength)` (`None` when stripped) after checking the file decodes back to
    /// `raw` exactly.
    fn untiled_layout(raw: &RawImage, compression: DngCompression) -> Option<(u32, u32)> {
        let mut out = Vec::new();
        DngEncoder::new()
            .with_compression(compression)
            .encode(raw, &sample_profile(), &mut out)
            .expect("encode");
        // These raws are past the default 32768-per-side cap on purpose (they probe the T.81
        // frame ceiling), so the decode widens the sides; the pixel cap still holds.
        let decoded = crate::DngDecoder::new()
            .with_limits(
                gamut_core::DecodeLimits::new()
                    .with_max_width(u32::MAX)
                    .with_max_height(u32::MAX),
            )
            .decode(&out)
            .expect("decode");
        assert_eq!(decoded.raw.samples(), raw.samples());
        let file = gamut_ifd::read(&out).expect("parse");
        let raw_off = file.ifds[0].get_u32(tags::SUB_IFDS).expect("SubIFDs");
        let raw_ifd = read_ifd_at(&out, raw_off.into(), file.order, Variant::Classic).expect("raw");
        let tile = raw_ifd
            .get_u32(tags::TILE_WIDTH)
            .zip(raw_ifd.get_u32(tags::TILE_LENGTH));
        assert_eq!(tile.is_none(), raw_ifd.get(tags::ROWS_PER_STRIP).is_some());
        tile
    }

    /// The reshape moves the T.81 65535-sample-line ceiling from the strip's width to its
    /// *frame* width: an untiled Bayer strip stays one strip up to `2 × 65535` photosites wide
    /// (the TIFF `ImageWidth` is a LONG, and DNG 1.7.1.0 p. 20 lets the JPEG geometry differ
    /// from the strip's). One past that the frame would be 65536 wide, so the raw is tiled
    /// instead — 256-wide tiles, and only 16 rows tall for this 2-row raw — rather than refused:
    /// lossless JPEG writes every raw uncompressed writes.
    #[test]
    fn lossless_jpeg_tiles_a_raw_wider_than_one_frame() {
        let lj = DngCompression::LosslessJpeg(LosslessPredictor::Left);
        let widest = 2 * 65535;
        assert_eq!(untiled_layout(&sample_raw(widest, 2, 16), lj), None);
        assert_eq!(
            untiled_layout(&sample_raw(widest + 2, 2, 16), lj),
            Some((256, 16))
        );
    }

    /// A lossless-JPEG raw taller than a frame's 65535 lines is tiled too (16-wide tiles for this
    /// 2-column raw, 256 tall); at 65535 rows it is still one strip, and an uncompressed raw is
    /// never tiled on its own, whatever its height.
    #[test]
    fn lossless_jpeg_tiles_a_raw_taller_than_one_frame() {
        let lj = DngCompression::LosslessJpeg(LosslessPredictor::Left);
        assert_eq!(untiled_layout(&sample_raw(2, 65535, 16), lj), None);
        assert_eq!(
            untiled_layout(&sample_raw(2, 65536, 16), lj),
            Some((16, 256))
        );
        assert_eq!(
            untiled_layout(&sample_raw(2, 65536, 16), DngCompression::Uncompressed),
            None
        );
    }

    #[test]
    fn encode_rejects_bad_tile_dimensions() {
        let raw = sample_raw(32, 32, 16);
        let profile = sample_profile();
        for (tw, th) in [(0, 32), (32, 0), (24, 32), (32, 40)] {
            let err = DngEncoder::new()
                .with_tiling(tw, th)
                .encode(&raw, &profile, &mut Vec::new())
                .unwrap_err();
            assert!(
                matches!(err, ref error if error.kind() == gamut_core::ErrorKind::InvalidInput && error.static_message().is_some_and(|message| message.contains("multiples of 16"))),
                "({tw}, {th}) must be rejected, got {err:?}"
            );
        }
    }

    #[test]
    fn tiled_raw_ifd_carries_tile_tags_not_rows_per_strip() {
        let raw = sample_raw(48, 32, 16);
        let profile = sample_profile();
        let mut out = Vec::new();
        DngEncoder::new()
            .with_tiling(32, 16)
            .encode(&raw, &profile, &mut out)
            .expect("encode");
        let file = gamut_ifd::read(&out).expect("parse");
        let raw_off = file.ifds[0].get_u32(tags::SUB_IFDS).expect("SubIFDs");
        let raw_ifd =
            read_ifd_at(&out, raw_off.into(), file.order, Variant::Classic).expect("raw IFD");
        assert_eq!(raw_ifd.get_u32(tags::TILE_WIDTH), Some(32));
        assert_eq!(raw_ifd.get_u32(tags::TILE_LENGTH), Some(16));
        assert_eq!(raw_ifd.get(tags::ROWS_PER_STRIP), None);
        // 48x32 in 32x16 tiles: 2 across, 2 down.
        assert_eq!(
            raw_ifd.get_u32_vec(tags::TILE_OFFSETS).map(|v| v.len()),
            Some(4)
        );
        assert_eq!(
            raw_ifd.get_u32_vec(tags::TILE_BYTE_COUNTS).map(|v| v.len()),
            Some(4)
        );
        // The preview stays stripped.
        assert!(file.ifds[0].get(tags::STRIP_OFFSETS).is_some());
    }

    /// Encodes with `enc` and returns the written `(DNGVersion, DNGBackwardVersion)`.
    fn versions_of(enc: DngEncoder, raw: &RawImage, profile: &CameraProfile) -> ([u8; 4], [u8; 4]) {
        let mut out = Vec::new();
        enc.encode(raw, profile, &mut out).expect("encode");
        let file = gamut_ifd::read(&out).expect("parse");
        let get = |tag: u16| -> [u8; 4] {
            let Some(Value::Byte(b)) = file.ifds[0].get(tag) else {
                panic!("version tag {tag} missing");
            };
            [b[0], b[1], b[2], b[3]]
        };
        (get(tags::DNG_VERSION), get(tags::DNG_BACKWARD_VERSION))
    }

    /// The exact version table per the spec's compatibility rules — asserted as literal
    /// `[u8; 4]` values so no symmetric transform can hide a wrong raise.
    #[test]
    fn version_computation_follows_the_compatibility_rules() {
        let raw = sample_raw(16, 16, 16);
        let profile = sample_profile();

        // Baseline floor.
        assert_eq!(
            versions_of(DngEncoder::new(), &raw, &profile),
            ([1, 4, 0, 0], [1, 1, 0, 0])
        );
        // Deflate raises the backward version to 1.4 (Compatibility Issue 10).
        assert_eq!(
            versions_of(
                DngEncoder::new().with_compression(DngCompression::Deflate),
                &raw,
                &profile
            ),
            ([1, 4, 0, 0], [1, 4, 0, 0])
        );
        // Gain-table maps raise DNGVersion (1.6 / 1.7) but never the backward version
        // (Issues 15/20).
        let map = ProfileGainTableMap {
            points_v: 1,
            points_h: 1,
            spacing_v: 1.0,
            spacing_h: 1.0,
            origin_v: 0.0,
            origin_h: 0.0,
            points_n: 2,
            input_weights: [0.2; 5],
            gamma: 1.0,
            gain_min: 0.0,
            gain_max: 0.0,
            gains: crate::gain_map::GainValues::F32(vec![1.0, 2.0]),
        };
        assert_eq!(
            versions_of(
                DngEncoder::new().with_gain_table_map(map.clone()),
                &raw,
                &profile
            ),
            ([1, 6, 0, 0], [1, 1, 0, 0])
        );
        let mut map2 = map;
        map2.gains = crate::gain_map::GainValues::U8(vec![0, 255]);
        map2.gain_min = 0.5;
        map2.gain_max = 2.0;
        assert_eq!(
            versions_of(DngEncoder::new().with_gain_table_map2(map2), &raw, &profile),
            ([1, 7, 0, 0], [1, 1, 0, 0])
        );
        // An *optional* opcode raises DNGVersion (the file uses it) but not the backward
        // version; a non-optional one raises both (Issue 7).
        let opcode = |flags: u32| crate::opcode::Opcode {
            id: crate::opcode::opcode_id::TRIM_BOUNDS,
            spec_version: [1, 5, 0, 0],
            flags,
            parameters: vec![0; 16],
        };
        let mut optional = crate::opcode::OpcodeList::default();
        optional.push(opcode(crate::opcode::Opcode::FLAG_OPTIONAL));
        let raw_optional = sample_raw(16, 16, 16).with_opcode_list2(optional);
        assert_eq!(
            versions_of(DngEncoder::new(), &raw_optional, &profile),
            ([1, 5, 0, 0], [1, 1, 0, 0])
        );
        let mut required = crate::opcode::OpcodeList::default();
        required.push(opcode(0));
        let raw_required = sample_raw(16, 16, 16).with_opcode_list2(required);
        assert_eq!(
            versions_of(DngEncoder::new(), &raw_required, &profile),
            ([1, 5, 0, 0], [1, 5, 0, 0])
        );
        // An explicit override is written verbatim.
        assert_eq!(
            versions_of(
                DngEncoder::new().with_dng_version([1, 3, 0, 0]),
                &raw,
                &profile
            ),
            ([1, 3, 0, 0], [1, 1, 0, 0])
        );
        // An explicit backward version above the auto floor lifts DNGVersion with it (a reader
        // may assume DNGVersion >= DNGBackwardVersion).
        assert_eq!(
            versions_of(
                DngEncoder::new().with_backward_version([1, 6, 0, 0]),
                &raw,
                &profile
            ),
            ([1, 6, 0, 0], [1, 6, 0, 0])
        );
        // The spectral-data illuminant (255) needs a 1.6 reader — as the first illuminant...
        let m = [0.9, -0.2, -0.1, -0.4, 1.3, 0.1, 0.0, -0.2, 0.9];
        let spectral1 = CameraProfile::new(
            "gamut SpectralCam",
            m,
            crate::values::CalibrationIlluminant::Other,
            [0.5, 1.0, 0.6],
        )
        .expect("profile");
        assert_eq!(
            versions_of(DngEncoder::new(), &raw, &spectral1),
            ([1, 6, 0, 0], [1, 6, 0, 0])
        );
        // ...and equally when only the *second* illuminant is spectral.
        let spectral2 =
            sample_profile().with_second_illuminant(m, crate::values::CalibrationIlluminant::Other);
        assert_eq!(
            versions_of(DngEncoder::new(), &raw, &spectral2),
            ([1, 6, 0, 0], [1, 6, 0, 0])
        );
        // JPEG XL requires a 1.7 reader: both versions raise (Issue 18).
        #[cfg(feature = "jxl-encode")]
        assert_eq!(
            versions_of(
                DngEncoder::new().with_compression(DngCompression::Jxl(JxlSettings::lossless())),
                &raw,
                &profile
            ),
            ([1, 7, 0, 0], [1, 7, 0, 0])
        );
    }

    #[test]
    fn count_value_switches_to_long_above_the_u16_boundary() {
        assert_eq!(count_value(0), Value::Short(vec![0]));
        assert_eq!(count_value(65535), Value::Short(vec![65535]));
        assert_eq!(count_value(65536), Value::Long(vec![65536]));
    }

    /// Each scheme writes its own `Compression` (tag 259) code.
    #[test]
    fn dng_compression_code_is_the_written_tag_value() {
        assert_eq!(DngCompression::Uncompressed.code(), Compression::None);
        assert_eq!(DngCompression::Deflate.code(), Compression::Deflate);
        assert_eq!(
            DngCompression::LosslessJpeg(LosslessPredictor::Left).code(),
            Compression::Jpeg
        );
        assert_eq!(
            DngCompression::Jxl(JxlSettings::lossless()).code(),
            Compression::JpegXl
        );
    }

    /// Only the JPEG XL scheme carries settings, and it hands back exactly the ones it holds.
    #[test]
    fn dng_compression_jxl_is_the_jxl_payload_only() {
        let settings = JxlSettings::lossless().with_effort(crate::JxlEffort::Hare);
        assert_eq!(DngCompression::Jxl(settings).jxl(), Some(settings));
        for scheme in [
            DngCompression::Uncompressed,
            DngCompression::Deflate,
            DngCompression::LosslessJpeg(LosslessPredictor::Left),
        ] {
            assert_eq!(scheme.jxl(), None, "{scheme:?}");
        }
    }

    /// Only the lossless-JPEG scheme carries a predictor, and it hands back the one it holds —
    /// a non-default one, so a body returning the default cannot pass.
    #[test]
    fn dng_compression_lossless_predictor_is_the_lossless_payload_only() {
        assert_eq!(
            DngCompression::LosslessJpeg(LosslessPredictor::Average).lossless_predictor(),
            Some(LosslessPredictor::Average)
        );
        for scheme in [
            DngCompression::Uncompressed,
            DngCompression::Deflate,
            DngCompression::Jxl(JxlSettings::lossless()),
        ] {
            assert_eq!(scheme.lossless_predictor(), None, "{scheme:?}");
        }
    }

    /// The selection value `Ss` of the first scan in a lossless-JPEG strip (T.81 B.2.3: the SOS
    /// header is `FF DA`, `Ls`, `Ns`, `Ns` component pairs, then `Ss`).
    fn scan_predictor(strip: &[u8]) -> u8 {
        let sos = strip
            .windows(2)
            .position(|w| w == [0xFF, 0xDA])
            .expect("SOS marker");
        let ns = usize::from(strip[sos + 4]);
        strip[sos + 5 + 2 * ns]
    }

    /// Every Table H.1 predictor reaches the raw strip's scan header as its own `Ss`, and the
    /// file decodes back to the mosaic exactly, so the choice is carried and stays lossless.
    #[test]
    fn each_lossless_predictor_is_written_and_decodes_exactly() {
        let raw = sample_raw(8, 6, 12);
        for predictor in LosslessPredictor::ALL {
            let mut out = Vec::new();
            DngEncoder::new()
                .with_compression(DngCompression::LosslessJpeg(predictor))
                .encode(&raw, &sample_profile(), &mut out)
                .expect("encode");
            let file = gamut_ifd::read(&out).expect("parse DNG");
            let raw_off = file.ifds[0].get_u32(tags::SUB_IFDS).expect("SubIFDs");
            let raw_ifd =
                read_ifd_at(&out, raw_off.into(), file.order, Variant::Classic).expect("raw");
            let off = raw_ifd.get_u32_vec(tags::STRIP_OFFSETS).expect("offsets")[0] as usize;
            let len = raw_ifd
                .get_u32_vec(tags::STRIP_BYTE_COUNTS)
                .expect("counts")[0] as usize;
            assert_eq!(
                scan_predictor(&out[off..off + len]),
                predictor as u8,
                "{predictor:?}"
            );
            let decoded = crate::DngDecoder::new().decode(&out).expect("decode");
            assert_eq!(decoded.raw.samples(), raw.samples(), "{predictor:?}");
        }
    }

    /// DNG 1.7.1.0's `BitsPerSample` clause supports 8 to 32 bits/sample, so every 1–7-bit raw
    /// is refused — typed, by the depth guard (not Deflate's), under every scheme, and before
    /// anything is written — while 8 bits, the clause's floor, still encodes.
    #[test]
    fn encode_refuses_bits_per_sample_below_eight() {
        let profile = sample_profile();
        for compression in [
            DngCompression::default(),
            DngCompression::Uncompressed,
            DngCompression::Deflate,
        ] {
            let encoder = DngEncoder::new().with_compression(compression);
            for bits in 1..8 {
                let mut out = Vec::new();
                let error = encoder
                    .encode(&sample_raw(8, 6, bits), &profile, &mut out)
                    .expect_err("a sub-8-bit raw is outside DNG 1.7.1");
                assert_eq!(error.kind(), gamut_core::ErrorKind::Unsupported);
                assert!(
                    error
                        .static_message()
                        .is_some_and(|message| message.contains("BitsPerSample")),
                    "{compression:?} at {bits} bits: {error}"
                );
                assert!(out.is_empty(), "nothing is written for a refused raw");
            }
            assert!(
                encoder
                    .encode(&sample_raw(8, 6, 8), &profile, &mut Vec::new())
                    .is_ok(),
                "{compression:?}: 8 bits is the clause's floor"
            );
        }
    }

    /// The default scheme is the DNG SDK's: lossless JPEG at predictor 1, on both the enum's
    /// `Default` and the encoder a caller gets from `new`.
    #[test]
    fn the_default_compression_is_predictor_1_lossless_jpeg() {
        let sdk_default = DngCompression::LosslessJpeg(LosslessPredictor::Left);
        assert_eq!(DngCompression::default(), sdk_default);
        assert_eq!(DngEncoder::new().compression, sdk_default);
    }

    #[test]
    fn with_compression_preserves_other_builder_state() {
        let enc = DngEncoder::new()
            .with_variant(Variant::Big)
            .with_compression(DngCompression::Deflate);
        assert!(enc.compression == DngCompression::Deflate);
        // A reset to `Default::default()` would clear the variant; the real setter must not.
        assert_eq!(
            enc.variant(),
            Variant::Big,
            "with_compression must keep earlier settings"
        );
    }

    #[test]
    fn with_deflate_level_sets_the_level_and_keeps_other_builder_state() {
        assert_eq!(DngEncoder::new().deflate_level, Level::Default);
        let enc = DngEncoder::new()
            .with_compression(DngCompression::Deflate)
            .with_deflate_level(Level::Store);
        assert_eq!(enc.deflate_level, Level::Store);
        // A reset to `Default::default()` would restore lossless JPEG; the real setter must not.
        assert_eq!(enc.compression, DngCompression::Deflate);
    }

    /// `encode_chunk` hands the configured level to the Deflate raw strips: `Store` writes a
    /// larger file than `Best`, both decode to the same mosaic, the default level writes the bytes
    /// an encoder that never heard of the knob writes, and another scheme ignores it.
    #[test]
    fn the_deflate_level_reaches_the_raw_strips_and_only_the_deflate_strips() {
        let raw = sample_raw(32, 16, 16);
        let profile = sample_profile();
        let encode = |encoder: DngEncoder| {
            let mut out = Vec::new();
            encoder
                .with_preview(DngPreview::None)
                .encode(&raw, &profile, &mut out)
                .expect("encode");
            out
        };
        let deflate = DngEncoder::new().with_compression(DngCompression::Deflate);
        let default = encode(deflate.clone());
        assert_eq!(
            encode(deflate.clone().with_deflate_level(Level::Default)),
            default
        );
        let store = encode(deflate.clone().with_deflate_level(Level::Store));
        let best = encode(deflate.with_deflate_level(Level::Best));
        assert!(
            store.len() > best.len(),
            "{} vs {}",
            store.len(),
            best.len()
        );
        for dng in [&store, &best] {
            let decoded = crate::DngDecoder::new().decode(dng).expect("decode");
            assert_eq!(decoded.raw.samples(), raw.samples());
        }
        let uncompressed = DngEncoder::new().with_compression(DngCompression::Uncompressed);
        assert_eq!(
            encode(uncompressed.clone().with_deflate_level(Level::Store)),
            encode(uncompressed)
        );
    }

    /// The sink names the four carriers `DngMetadata` holds, and never the C2PA store, which
    /// only [`DngEncoder::with_c2pa`] writes.
    #[cfg(feature = "metadata")]
    #[test]
    fn the_metadata_sink_names_the_four_dng_metadata_carriers() {
        use gamut_metadata::{Carrier, MetadataSink};
        assert_eq!(
            <DngEncoder as MetadataSink>::CARRIERS,
            [Carrier::Exif, Carrier::Xmp, Carrier::Icc, Carrier::IptcIim]
        );
    }

    /// Each sink setter writes its own `DngMetadata` carrier and leaves the others alone.
    #[cfg(feature = "metadata")]
    #[test]
    fn each_metadata_sink_setter_writes_its_own_carrier() {
        use gamut_metadata::MetadataSink;

        let mut exif = gamut_exif::Exif::new(ByteOrder::LittleEndian);
        exif.exif_ifd_mut()
            .set(tags::ISO_SPEED_RATINGS, Value::Short(vec![200]));
        let enc = DngEncoder::new()
            .write_exif(&exif.to_bytes().unwrap())
            .unwrap()
            .write_xmp(b"<x:xmpmeta/>")
            .unwrap()
            .write_icc(&[1, 2])
            .unwrap()
            .write_iptc_iim(&[0x1c, 0x02])
            .unwrap();
        assert_eq!(
            enc.metadata,
            DngMetadata::new()
                .with_exif(exif)
                .with_xmp(b"<x:xmpmeta/>".to_vec())
                .with_icc(vec![1, 2])
                .with_iptc(vec![0x1c, 0x02])
        );
        assert_eq!(enc.c2pa, None);
    }

    /// An EXIF payload whose Exif sub-IFD holds only its Interoperability pointer reaches the
    /// written `ExifIFD` as that group, rather than being dropped as an empty directory.
    #[cfg(feature = "metadata")]
    #[test]
    fn the_metadata_sink_keeps_an_interop_only_exif_payload() {
        use gamut_ifd::tags::INTEROPERABILITY_IFD;
        use gamut_metadata::MetadataSink;

        let mut exif = gamut_exif::Exif::new(ByteOrder::LittleEndian);
        exif.interop_ifd_mut().set(1, Value::Ascii("R98".into())); // InteroperabilityIndex
        let enc = DngEncoder::new()
            .write_exif(&exif.to_bytes().unwrap())
            .unwrap();
        let written = enc.metadata.apply(&mut Ifd::new()).expect("exif IFD");
        assert_eq!(written.sub_ifds().len(), 1);
        assert_eq!(written.sub_ifds()[0].tag, INTEROPERABILITY_IFD);
        assert_eq!(
            written.sub_ifds()[0].ifds,
            vec![exif.interop_ifd().unwrap().clone()]
        );
    }

    /// An EXIF payload that is not a TIFF stream is refused by the sink, not stored.
    #[cfg(feature = "metadata")]
    #[test]
    fn the_metadata_sink_refuses_an_exif_payload_that_is_not_tiff() {
        use gamut_metadata::MetadataSink;
        assert!(DngEncoder::new().write_exif(b"not a TIFF stream").is_err());
    }
}

//! The TIFF encoder.

use std::borrow::Cow;

use gamut_core::c2pa::MIN_STORE_LEN;
use gamut_core::{
    Bilevel, Cmyk8, ColorModel, Dimensions, EncodeImage, Error, Gray8, Gray16, GrayAlpha8,
    GrayAlpha16, ImageRef, Indexed8, Palette, Pixel, Result, Rgb8, Rgb16, Rgba8, Rgba16,
};
use gamut_deflate::Level;
use gamut_exif::Exif;
use gamut_ifd::{
    ByteOrder, C2paExclusions, Ifd, Value, Variant, append_c2pa_store, c2pa_exclusions,
    reserve_c2pa_entry,
};
use gamut_jpeg::ChromaSubsampling;

use crate::codec::{BlockWriter, Options};
use crate::compression::{Compression, predictor};
use crate::ifd::{PhotometricInterpretation, Predictor};
use crate::info::ExtraSample;
use crate::metadata::{MetadataNotice, TiffMetadata};
use crate::palette::Palette8;
use crate::{planes, tags, writer};

/// The refusal [`TiffEncoder::encode_indexed8`] returns for an index past the palette's last
/// entry, which would select a colour the caller never gave.
pub(crate) const INDEX_OUT_OF_RANGE: &str = "TIFF: palette index out of range";

/// The on-disk sample layout of an image, shared by every encode path.
#[derive(Clone, Copy)]
struct SampleLayout {
    spp: usize,
    bits_per_sample: u16,
    stored_row_bytes: usize,
    photometric: PhotometricInterpretation,
    /// Whether the last sample is alpha, written as unassociated (`ExtraSamples = 2`, §18).
    alpha: bool,
}

impl SampleLayout {
    /// The layout pixel type `P` is stored in, at `width` pixels a row.
    fn of<P: TiffPixel>(width: u32) -> Self {
        let spp = P::CHANNELS;
        let bits = usize::from(P::BITS_PER_SAMPLE);
        Self {
            spp,
            bits_per_sample: P::BITS_PER_SAMPLE,
            // Sub-byte samples pack across the row and pad it to a byte (§3); whole-byte ones
            // divide exactly.
            stored_row_bytes: (width as usize * spp * bits).div_ceil(8),
            photometric: P::PHOTOMETRIC,
            alpha: matches!(P::MODEL, ColorModel::GrayAlpha | ColorModel::Rgba),
        }
    }
}

/// A pixel layout [`TiffEncoder`] writes, and so one [`TiffEncoder::encode_pages`] takes.
///
/// Sealed: implemented for exactly the layouts [`EncodeImage`] is implemented for, each stored
/// chunky (`PlanarConfiguration = 1`) as:
///
/// | Pixel | `PhotometricInterpretation` | `BitsPerSample` | `ExtraSamples` |
/// |---|---|---|---|
/// | [`Gray8`], [`Gray16`] | `BlackIsZero` (1) | 8, 16 | — |
/// | [`GrayAlpha8`], [`GrayAlpha16`] | `BlackIsZero` (1) | 8, 16 | 2 (unassociated alpha) |
/// | [`Rgb8`], [`Rgb16`] | `RGB` (2) | 8, 16 | — |
/// | [`Rgba8`], [`Rgba16`] | `RGB` (2) | 8, 16 | 2 (unassociated alpha) |
/// | [`Cmyk8`] | `Separated` (5) | 8 | — |
/// | [`Bilevel`] | `BlackIsZero` (1), `0` = black | 1 | — |
///
/// 16-bit samples are written in the encoder's byte order. [`Indexed8`] is not one: palette
/// colour needs its colour table beside the pixels, so it has its own entry point,
/// [`TiffEncoder::encode_indexed8`].
pub trait TiffPixel: Pixel + sealed::Stored {}

impl TiffPixel for Gray8 {}
impl TiffPixel for GrayAlpha8 {}
impl TiffPixel for Rgb8 {}
impl TiffPixel for Rgba8 {}
impl TiffPixel for Cmyk8 {}
impl TiffPixel for Bilevel {}
impl TiffPixel for Gray16 {}
impl TiffPixel for GrayAlpha16 {}
impl TiffPixel for Rgb16 {}
impl TiffPixel for Rgba16 {}

mod sealed {
    use std::borrow::Cow;

    use gamut_core::{
        Bilevel, Cmyk8, Gray8, Gray16, GrayAlpha8, GrayAlpha16, ImageRef, Pixel, Rgb8, Rgb16,
        Rgba8, Rgba16,
    };
    use gamut_ifd::ByteOrder;

    use crate::ifd::PhotometricInterpretation;

    /// How a [`TiffPixel`](super::TiffPixel) is stored; the seal on it.
    pub trait Stored: Pixel {
        /// The `PhotometricInterpretation` (262) the layout is written under.
        const PHOTOMETRIC: PhotometricInterpretation;
        /// The `BitsPerSample` (258) of every sample.
        const BITS_PER_SAMPLE: u16;

        /// The image's samples as the file stores them, rows packed back to back in `order`.
        fn packed(image: ImageRef<'_, Self>, order: ByteOrder) -> Cow<'_, [u8]>;
    }

    /// 8-bit layouts are stored as they are held: the samples are the bytes.
    macro_rules! stored_8bit {
        ($($pixel:ty => $photometric:ident;)*) => {$(
            impl Stored for $pixel {
                const PHOTOMETRIC: PhotometricInterpretation = PhotometricInterpretation::$photometric;
                const BITS_PER_SAMPLE: u16 = 8;

                fn packed(image: ImageRef<'_, Self>, _: ByteOrder) -> Cow<'_, [u8]> {
                    Cow::Borrowed(image.as_samples())
                }
            }
        )*};
    }

    /// 16-bit layouts are serialised into the file's byte order: one allocation is the format's
    /// unavoidable cost, and the buffer is owned so the predictor can difference it in place.
    macro_rules! stored_16bit {
        ($($pixel:ty => $photometric:ident;)*) => {$(
            impl Stored for $pixel {
                const PHOTOMETRIC: PhotometricInterpretation = PhotometricInterpretation::$photometric;
                const BITS_PER_SAMPLE: u16 = 16;

                fn packed(image: ImageRef<'_, Self>, order: ByteOrder) -> Cow<'_, [u8]> {
                    Cow::Owned(image.as_samples().iter().flat_map(|&s| order.pack_u16(s)).collect())
                }
            }
        )*};
    }

    stored_8bit! {
        Gray8 => BlackIsZero;
        GrayAlpha8 => BlackIsZero;
        Rgb8 => Rgb;
        Rgba8 => Rgb;
        Cmyk8 => Cmyk;
    }

    stored_16bit! {
        Gray16 => BlackIsZero;
        GrayAlpha16 => BlackIsZero;
        Rgb16 => Rgb;
        Rgba16 => Rgb;
    }

    impl Stored for Bilevel {
        const PHOTOMETRIC: PhotometricInterpretation = PhotometricInterpretation::BlackIsZero;
        const BITS_PER_SAMPLE: u16 = 1;

        /// Packs one byte per pixel (`0` = black, non-zero = white) MSB-first into bits, each row
        /// padded to a byte.
        fn packed(image: ImageRef<'_, Self>, _: ByteOrder) -> Cow<'_, [u8]> {
            let w = image.width() as usize;
            let stored_row_bytes = w.div_ceil(8);
            let mut packed = vec![0u8; stored_row_bytes * image.height() as usize];
            for (row, dst) in image.rows().zip(packed.chunks_exact_mut(stored_row_bytes)) {
                for (x, &p) in row.iter().enumerate() {
                    if p != 0 {
                        dst[x / 8] |= 0x80 >> (x % 8);
                    }
                }
            }
            Cow::Owned(packed)
        }
    }
}

/// Encoder for baseline TIFF images.
///
/// Writes strips or tiles using the compression selected by [`Self::with_compression`], chunky
/// (`PlanarConfiguration = 1`) unless [`Self::with_separate_planes`] asks otherwise. Supports 8- and 16-bit grayscale/grey + alpha/RGB/RGBA (alpha always
/// written unassociated, `ExtraSamples = 2`), 8-bit CMYK/palette, 4-bit grayscale
/// ([`Self::encode_gray4`]), and 1-bit bilevel. 16-bit samples are written in this encoder's byte order; no `SampleFormat` tag is
/// emitted, since unsigned integer is the TIFF default and the only format written.
/// Emits classic TIFF by default, or BigTIFF (64-bit offsets) when [`Self::with_variant`] selects
/// [`Variant::Big`].
#[derive(Debug, Clone)]
pub struct TiffEncoder {
    order: ByteOrder,
    compression: Compression,
    deflate_level: Level,
    predictor: Predictor,
    tiling: Option<(u32, u32)>,
    variant: Variant,
    separate_planes: bool,
    jpeg_quality: u8,
    jpeg_subsampling: ChromaSubsampling,
    metadata: TiffMetadata,
    c2pa: Option<Vec<u8>>,
    c2pa_reserve: Option<usize>,
}

/// What [`TiffEncoder::encode_with_report`] produced: the byte count, and — when the file carries
/// a C2PA manifest store or a reservation for one — the two byte ranges an external signer
/// excludes from its `c2pa.hash.data` hard binding (C2PA 2.4 §18.5.5).
///
/// `#[non_exhaustive]`: later encoder features may report more without a breaking change.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TiffEncodeReport {
    /// The number of bytes appended to the output — the whole TIFF.
    pub len: usize,
    /// The C2PA exclusion ranges, as offsets from the first byte of this TIFF (not of the output
    /// buffer it was appended to). `None` when no store or reservation was requested.
    ///
    /// `store` is the last range of the file — the store is placed after everything else
    /// (§A.3.6), so a signer overwriting a reservation in place, or replacing the store with one
    /// of a different size, moves no other offset.
    pub c2pa: Option<C2paExclusions>,
}

impl Default for TiffEncoder {
    fn default() -> Self {
        Self {
            order: ByteOrder::LittleEndian,
            compression: Compression::None,
            deflate_level: Level::Default,
            predictor: Predictor::None,
            tiling: None,
            variant: Variant::Classic,
            separate_planes: false,
            // gamut-jpeg's own defaults.
            jpeg_quality: 75,
            jpeg_subsampling: ChromaSubsampling::Cs420,
            metadata: TiffMetadata::new(),
            c2pa: None,
            c2pa_reserve: None,
        }
    }
}

impl TiffEncoder {
    /// Creates an encoder that writes little-endian (`II`) TIFF.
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

    /// Returns a copy of this encoder that compresses image data with `compression`.
    #[must_use]
    pub fn with_compression(mut self, compression: Compression) -> Self {
        self.compression = compression;
        self
    }

    /// Returns a copy of this encoder that runs [`Compression::Deflate`] at `level` (default
    /// [`DeflateLevel::Default`](crate::DeflateLevel::Default)), trading encode time for file size
    /// as `gamut-png`'s `with_level` does. Every level writes a valid zlib stream any Adobe Deflate
    /// reader inflates; they differ only in ratio.
    ///
    /// The level is read only when [`with_compression`](Self::with_compression) selects Deflate,
    /// and is otherwise ignored rather than refused: the builders compose in any order, and the
    /// level changes no byte of the file outside the Deflate streams.
    #[must_use]
    pub fn with_deflate_level(mut self, level: Level) -> Self {
        self.deflate_level = level;
        self
    }

    /// Returns a copy of this encoder that runs [`Compression::Jpeg`] at `quality` on the IJG
    /// scale, clamped to 1..=100 (default 75).
    ///
    /// JPEG is **lossy**. It is written as TIFF Technical Note 2 lays out: baseline streams in
    /// strips or tiles that share their tables through `JPEGTables`. [`Gray8`] is stored as
    /// grey, and [`Rgb8`] as YCbCr. The other 8-bit layouts are coded only under
    /// [`with_separate_planes`](Self::with_separate_planes), each component as a grey plane;
    /// everything else, a predictor included, is refused at the encode.
    ///
    /// Read only when [`with_compression`](Self::with_compression) selects JPEG, as
    /// [`with_deflate_level`](Self::with_deflate_level) is for Deflate.
    ///
    /// ```
    /// use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8};
    /// use gamut_tiff::{Compression, TiffDecoder, TiffEncoder};
    ///
    /// let pixels = [180u8, 90, 40].repeat(64 * 48);
    /// let image = ImageRef::<Rgb8>::new(&pixels, Dimensions::new(64, 48)?)?;
    /// let tiff = TiffEncoder::new()
    ///     .with_compression(Compression::Jpeg)
    ///     .with_jpeg_quality(90)
    ///     .encode_to_vec(image)?;
    /// let decoded: ImageBuf<Rgb8> = TiffDecoder::new().decode_image(&tiff)?;
    /// let error = decoded.as_samples().iter().zip(&pixels).map(|(a, b)| a.abs_diff(*b)).max();
    /// assert!(error <= Some(3));
    /// # Ok::<(), gamut_core::Error>(())
    /// ```
    #[must_use]
    pub fn with_jpeg_quality(mut self, quality: u8) -> Self {
        self.jpeg_quality = quality;
        self
    }

    /// Returns a copy of this encoder that codes the chroma of a [`Compression::Jpeg`] colour page
    /// at `subsampling` (default 4:2:0). 4:4:4, 4:2:2 and 4:2:0 are written; 4:4:0 is refused at
    /// the encode, because `YCbCrSubSampling` may not subsample more vertically than horizontally
    /// (TIFF 6.0 §21).
    ///
    /// Ignored where nothing is subsampled: with another compression, on a page that is not RGB, and
    /// with [`with_separate_planes`](Self::with_separate_planes), which codes each component whole.
    #[must_use]
    pub fn with_jpeg_subsampling(mut self, subsampling: ChromaSubsampling) -> Self {
        self.jpeg_subsampling = subsampling;
        self
    }

    /// Returns a copy of this encoder that stores each component in its own plane
    /// (`PlanarConfiguration = 2`, TIFF 6.0 §8) when `separate`, rather than interleaved.
    ///
    /// The planes take the same strip or tile layout, predictor and compression, each applied to
    /// one component alone. An image of one component has no planes to separate and is written
    /// unchanged. Chunky is the default and what baseline readers must support; not all of them
    /// read planes.
    #[must_use]
    pub fn with_separate_planes(mut self, separate: bool) -> Self {
        self.separate_planes = separate;
        self
    }

    /// Returns a copy of this encoder that applies `predictor` before compression.
    ///
    /// [`Predictor::HorizontalDifferencing`] requires 8- or 16-bit samples and pairs well with LZW
    /// or Deflate. At 16 bits it differences sample *values* (TIFF 6.0 §14), not bytes. The other
    /// predictors gamut-ifd names (floating-point, and DNG's `X2`/`X4`) are refused at encode time.
    #[must_use]
    pub fn with_predictor(mut self, predictor: Predictor) -> Self {
        self.predictor = predictor;
        self
    }

    /// Returns a copy of this encoder that writes the image as tiles of `tile_width × tile_height`
    /// pixels instead of strips.
    ///
    /// Both dimensions must be positive multiples of 16. Tiling supports every byte-oriented
    /// compression at 8 and 16 bits; horizontal differencing on encode is currently enabled with
    /// Deflate, and is refused with any other.
    ///
    /// [`encode_pages`](Self::encode_pages) ignores this and writes strips.
    #[must_use]
    pub fn with_tiling(mut self, tile_width: u32, tile_height: u32) -> Self {
        self.tiling = Some((tile_width, tile_height));
        self
    }

    /// Returns a copy of this encoder that writes the container `variant`: classic TIFF
    /// ([`Variant::Classic`], magic `42`, the default) or BigTIFF ([`Variant::Big`], magic `43`,
    /// 64-bit offsets).
    ///
    /// BigTIFF only widens the container's structural fields; every colour mode, compression
    /// scheme, strip/tile layout, and multi-page feature applies unchanged, so this composes with
    /// the other builders. Its 64-bit offsets let a file exceed the 4 GiB classic limit. A reader
    /// detects the variant from the header magic, so no decoder flag is needed.
    #[must_use]
    pub fn with_variant(mut self, variant: Variant) -> Self {
        self.variant = variant;
        self
    }

    /// Returns a copy of this encoder that embeds `metadata` — the EXIF model's directories a TIFF
    /// holds (see [`TiffMetadata::exif`]) and opaque XMP / IPTC-IIM / ICC blocks — replacing any
    /// set earlier.
    ///
    /// The blocks, the carried 0th-IFD fields and the Exif and GPS sub-IFDs go in **IFD 0**, for a
    /// multi-page encode the first page. What of the EXIF model a TIFF cannot hold — a thumbnail, a
    /// 0th-IFD field outside [`IFD0_EXIF_TAGS`](crate::IFD0_EXIF_TAGS), a 0th-IFD sub-IFD group —
    /// is left behind and reported by [`metadata_notices`](Self::metadata_notices), never written
    /// over the page's own entries.
    ///
    /// A C2PA manifest store [`TiffMetadata::c2pa`] holds is **not** written: it was read from
    /// another file and is signed over that file's bytes, so a copy here would be invalid by
    /// construction. It is left behind with [`MetadataNotice::C2paManifestStore`]; set a store
    /// computed for this output with [`with_c2pa`](Self::with_c2pa).
    ///
    /// **What this encoder writes, [`TiffDecoder::metadata`](crate::TiffDecoder::metadata) reads
    /// back.** What could break the agreement is the caller's own directories, which this crate
    /// did not build. For the Exif and GPS sub-IFDs four shapes are refused —
    /// each a typed [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error raised
    /// before any pixel work, with its own message,
    /// rather than a well-formed file this crate's own reader then rejects:
    ///
    /// * a **field** under one of the four standard pointer tags — `SubIFDs` (330), `ExifIFD`
    ///   (34665), `GPSInfo` (34853), `InteroperabilityIFD` (40965) — whose **on-disk type code**
    ///   is a pointer's own (`LONG` 4, `IFD` 13, `LONG8` 16, `IFD8` 18). The reader decides
    ///   "pointer" from the entry it parses, so it would follow that integer as an offset into a
    ///   file it never came from. The code ([`Value::type_code`](gamut_ifd::Value::type_code))
    ///   is what is checked, because it is what the reader classifies by. A value of any other
    ///   type under those tags is not a
    ///   pointer to either side, and is written and read back unchanged;
    /// * a **group** under any other tag: the reader resolves only those four inside the Exif
    ///   subtree, so a group elsewhere comes back as the raw offset this encoder gave it;
    /// * a tag carrying **both** a field and a group: that is two entries under one tag, which
    ///   TIFF 6.0 §2 does not allow, and readers disagree about which one survives — this crate
    ///   keeps the last, libtiff the first — so the field the caller set is dropped by at least
    ///   one of them;
    /// * a directory nested **below** the `ExifIFD` → `InteroperabilityIFD` pair (EXIF 2.3
    ///   §4.6.3), which is as deep as the reader walks.
    #[must_use]
    pub fn with_tiff_metadata(mut self, metadata: TiffMetadata) -> Self {
        self.metadata = metadata;
        self
    }

    /// Returns a copy of this encoder that embeds the EXIF TIFF stream `exif` (`II`/`MM` first,
    /// no `Exif\0\0` marker), parsed into [`TiffMetadata::exif`] — a TIFF stores EXIF as
    /// directories of the page, not as a block. It replaces the whole EXIF model set earlier; the
    /// stream's byte order does not travel — the file's is [`with_byte_order`](Self::with_byte_order)'s.
    /// What of the model a TIFF cannot hold is left behind and reported by
    /// [`metadata_notices`](Self::metadata_notices).
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error when the
    /// stream does not parse (the parser's message is carried as [`Error::detail`]); the encoder
    /// is then unchanged, being consumed.
    pub fn with_exif(mut self, exif: &[u8]) -> Result<Self> {
        let model = Exif::parse(exif).map_err(|e| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "TIFF: EXIF block does not parse")
                .with_detail(e.to_string())
        })?;
        self.metadata.exif = Some(model);
        Ok(self)
    }

    /// Returns a copy of this encoder that embeds `packet` as the file's XMP, in the `XMP` tag
    /// (700) of IFD 0, verbatim.
    #[must_use]
    pub fn with_xmp(mut self, packet: &[u8]) -> Self {
        self.metadata.xmp = Some(packet.to_vec());
        self
    }

    /// Returns a copy of this encoder that embeds `profile` as the file's ICC profile, in the
    /// `ICCProfile` tag (34675) of IFD 0, verbatim.
    ///
    /// If this crate has another major version, this method will be renamed `with_icc`.
    #[must_use]
    pub fn with_icc_profile(mut self, profile: &[u8]) -> Self {
        self.metadata.icc = Some(profile.to_vec());
        self
    }

    /// Returns a copy of this encoder that embeds `datasets` as the file's legacy IPTC-IIM
    /// stream, in the `IPTC/NAA` tag (33723) of IFD 0, verbatim.
    ///
    /// If this crate has another major version, this method will be renamed `with_iptc`.
    #[must_use]
    pub fn with_iptc_iim(mut self, datasets: &[u8]) -> Self {
        self.metadata.iptc = Some(datasets.to_vec());
        self
    }

    /// What this encoder's metadata leaves behind — whole payloads it holds but will not write,
    /// in a fixed order — empty when everything comes along.
    ///
    /// Surface this to whoever asked for the re-encode: losing metadata without saying so is the
    /// defect a carry exists to remove. The notices belong to the metadata last set, by
    /// [`with_tiff_metadata`](Self::with_tiff_metadata) or a metadata sink, and are computed from
    /// it, so they need no reset.
    #[must_use]
    pub fn metadata_notices(&self) -> Vec<MetadataNotice> {
        self.metadata.notices()
    }

    /// Returns a copy of this encoder that embeds `store` as the file's C2PA manifest store, in
    /// the `C2PA` tag ([`tags::C2PA_MANIFEST_STORE`], 52545, type `UNDEFINED`), verbatim.
    ///
    /// The store's entry goes in the **last IFD of the main chain** and its bytes at the **end of
    /// the file**, as C2PA 2.4 §A.3.6 requires — for a single-image encode IFD 0, for
    /// [`encode_pages`](Self::encode_pages) the last page — and
    /// [`encode_with_report`](Self::encode_with_report) (or [`c2pa_exclusions`] over the produced
    /// bytes) reports its two exclusion ranges (§18.5.5).
    ///
    /// **Opaque, and bound to one exact file.** A manifest store is signed over the bytes *around*
    /// it (§18.5), so the only store valid here is one an external signer computed over this
    /// encoder's own output, through [`with_c2pa_reserved`](Self::with_c2pa_reserved) and those
    /// ranges. The bytes are written exactly as given: the TIFF header's byte order does not
    /// govern them (§A.3.6). The store answers to the length rules
    /// [`with_c2pa_reserved`](Self::with_c2pa_reserved) states, and cannot be combined with a
    /// reservation; both are refused at the encode, before any pixel work.
    #[must_use]
    pub fn with_c2pa(mut self, store: &[u8]) -> Self {
        self.c2pa = Some(store.to_vec());
        self
    }

    /// Returns a copy of this encoder that reserves `len` zero bytes for a C2PA manifest store an
    /// external signer will fill in afterwards.
    ///
    /// The reservation is written exactly where a store goes — the `C2PA` tag (52545) of the last
    /// main-chain IFD, its value last in the file (C2PA 2.4 §A.3.6) — and
    /// [`encode_with_report`](Self::encode_with_report) (or [`c2pa_exclusions`] over the produced
    /// bytes) reports its two exclusion ranges (§18.5.5). A signer hashes the file around those
    /// ranges and overwrites the reservation in place; nothing else in the file moves. `len` must
    /// be at least [`gamut_core::c2pa::MIN_STORE_LEN`] (a JUMBF box header, 8 bytes) **and longer
    /// than the container's inline threshold**, so BigTIFF's true minimum is 9 — a value of 8 or
    /// less would be packed into the entry's own value word rather than placed out of line at the
    /// end of the file. It must also be a length a buffer can hold: past `isize::MAX` a `Vec<u8>`
    /// cannot exist, so the reservation is taken fallibly and such a `len` is refused rather than
    /// panicking. In a **classic** TIFF it must further be countable by the 32-bit `LONG` the
    /// entry's `count` field is — 4 GiB — since a longer store could not be described whatever
    /// else held it; BigTIFF's count is 64-bit and has no such bound. A reservation cannot be
    /// combined with a store supplied through [`with_c2pa`](Self::with_c2pa). Each of
    /// those is a typed error raised before any pixel work, not after the image has been
    /// compressed. What the length alone cannot settle stays with
    /// [`gamut_ifd::append_c2pa_store`]: a store whose *offset* would pass classic TIFF's 4 GiB
    /// limit depends on the size of the file it lands after, so it is refused there, once the
    /// file exists. What is left outside this crate's
    /// reach is the allocator's: a reservation the machine has no memory for aborts, as any
    /// oversized allocation in Rust does.
    #[must_use]
    pub fn with_c2pa_reserved(mut self, len: usize) -> Self {
        self.c2pa_reserve = Some(len);
        self
    }

    /// The shortest manifest store this encoder can place, for the container variant it writes.
    ///
    /// Two lower bounds apply and the larger wins. [`MIN_STORE_LEN`] (8) is the format's: a
    /// manifest store is a JUMBF superbox, so nothing shorter than an `LBox` + `TBox` could be
    /// one. The container's is the variant's **inline threshold** — 4 bytes in classic TIFF, 8 in
    /// BigTIFF — because a value that fits inline is packed into the entry's value word instead of
    /// being placed out of line, which is not where §A.3.6 puts a store and would make the two
    /// exclusion ranges overlap. So classic TIFF's minimum is 8 and BigTIFF's is **9**.
    fn min_store_len(&self) -> usize {
        MIN_STORE_LEN.max(self.variant.inline_threshold() + 1)
    }

    /// The C2PA manifest store to write, if any: the caller's, or a zero-filled reservation.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if both
    /// were requested, if the store is shorter than
    /// [`min_store_len`](Self::min_store_len), if classic TIFF's 32-bit `LONG` count cannot
    /// describe it, or if a reservation is longer than a buffer can hold ([`zeroed`]) — all
    /// caught here, before any pixel work, rather than after a whole image has been compressed.
    fn c2pa_store(&self) -> Result<Option<Cow<'_, [u8]>>> {
        // The *length* is settled before a reservation is materialised, so an unusable one costs
        // neither the allocation nor the panic `vec![0; len]` raises past `isize::MAX`.
        let len = match (&self.c2pa, self.c2pa_reserve) {
            (Some(_), Some(_)) => {
                return Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "TIFF: supply either a C2PA manifest store or a reservation, not both",
                ));
            }
            (Some(store), None) => store.len(),
            (None, Some(len)) => len,
            (None, None) => return Ok(None),
        };
        if len < self.min_store_len() {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "TIFF: a C2PA manifest store must be a JUMBF box header (8 bytes) and longer \
                 than the container's inline threshold (9 bytes in BigTIFF)",
            ));
        }
        // Classic TIFF counts an `UNDEFINED` value with a 32-bit `LONG` and addresses it with a
        // 32-bit offset; BigTIFF's words are 64-bit. A store no `LONG` can count is one
        // `gamut_ifd::append_c2pa_store` refuses — but only once the whole image has been
        // compressed and the reservation zero-filled, and with a message about the file's 4 GiB
        // limit rather than about the length the caller passed. Comparing two lengths costs
        // nothing, so the refusal is taken here as well. It is *necessary*, not sufficient: the
        // store's own offset must also fit, and that depends on the size of the file it lands
        // after, which only `append_c2pa_store` knows.
        if uncountable_store_len(self.variant, len) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "TIFF: a C2PA manifest store longer than 4 GiB cannot be counted by classic \
                 TIFF's 32-bit LONG (BigTIFF's count is 64-bit)",
            ));
        }
        Ok(Some(match &self.c2pa {
            Some(store) => Cow::Borrowed(store.as_slice()),
            None => Cow::Owned(zeroed(len)?),
        }))
    }

    /// Every refusal a configuration can earn, taken together before any pixel work: metadata
    /// this crate would write but could not read back ([`TiffMetadata::check`]), and the C2PA
    /// manifest store ([`c2pa_store`](Self::c2pa_store)), whose bytes come back for the layout
    /// stage to place.
    ///
    /// The two are resolved at one call rather than at each entry point's own convenience,
    /// because "before any pixel work" is a promise every entry point has to keep and a second
    /// place to forget it is a defect waiting to be written.
    ///
    /// # Errors
    ///
    /// As [`TiffMetadata::check`] and [`c2pa_store`](Self::c2pa_store).
    fn checked_store(&self) -> Result<Option<Cow<'_, [u8]>>> {
        self.metadata.check()?;
        self.c2pa_store()
    }

    /// Places `store` (if any) at the end of the finished file and appends the result to `out`,
    /// returning the number of bytes written.
    ///
    /// The store lands after everything else, and the reserved entry is re-pointed at it, by
    /// [`gamut_ifd::append_c2pa_store`] — so a store of a different size moves no other offset.
    fn emit(
        &self,
        mut bytes: Vec<u8>,
        store: Option<Cow<'_, [u8]>>,
        out: &mut Vec<u8>,
    ) -> Result<usize> {
        if let Some(store) = store {
            append_c2pa_store(&mut bytes, &store)?;
        }
        out.extend_from_slice(&bytes);
        Ok(bytes.len())
    }

    /// Encodes `image` as [`encode_image`](EncodeImage::encode_image) does, also reporting where
    /// the C2PA manifest store (or its reservation,
    /// [`with_c2pa_reserved`](Self::with_c2pa_reserved)) landed.
    ///
    /// The report's ranges are offsets from the first byte of the TIFF, so a caller appending to
    /// a non-empty `out` rebases them by `out.len()` before the call. They are read back out of
    /// the bytes just written by [`c2pa_exclusions`], the same locator a verifier uses — which is
    /// also how the entry points this method cannot reach (`encode_indexed8`,
    /// `encode_pages`) report their store.
    ///
    /// # Errors
    ///
    /// As [`encode_image`](EncodeImage::encode_image). The configuration refusals below are
    /// shared by every entry point of this encoder — `encode_image`,
    /// [`encode_indexed8`](Self::encode_indexed8) and
    /// [`encode_pages`](Self::encode_pages) alike — and each is an
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error. These are raised **before any pixel work**:
    ///
    /// * the Exif or GPS sub-IFD supplied through [`with_tiff_metadata`](Self::with_tiff_metadata)
    ///   is one this crate's reader could not hand back — a pointer-typed field under a pointer
    ///   tag, a directory hung off a tag the reader does not resolve, a field and a directory
    ///   under one tag, or nesting deeper than the reader walks (the shapes
    ///   [`with_tiff_metadata`](Self::with_tiff_metadata) lists);
    /// * both a manifest store and a reservation
    ///   ([`with_c2pa_reserved`](Self::with_c2pa_reserved)) were configured;
    /// * the store or reservation is shorter than [`gamut_core::c2pa::MIN_STORE_LEN`] (8 bytes),
    ///   or, in BigTIFF, not longer than the entry's 8-byte inline threshold — BigTIFF's minimum
    ///   is **9**;
    /// * in a classic TIFF, its length exceeds what the entry's 32-bit `LONG` count can describe
    ///   (4 GiB);
    /// * a reservation is longer than a buffer can hold (past `isize::MAX`), refused rather than
    ///   allocated.
    ///
    /// Once the image is encoded, [`gamut_ifd::append_c2pa_store`] refuses a store whose
    /// *offset* would pass classic TIFF's 4 GiB limit, which depends on the size of the file it
    /// lands after; and this method alone additionally returns any error [`c2pa_exclusions`]
    /// raises re-reading the bytes just written.
    pub fn encode_with_report<P: Pixel>(
        &self,
        image: ImageRef<'_, P>,
        out: &mut Vec<u8>,
    ) -> Result<TiffEncodeReport>
    where
        Self: EncodeImage<P>,
    {
        let base = out.len();
        let len = self.encode_image(image, out)?;
        Ok(TiffEncodeReport {
            len,
            c2pa: c2pa_exclusions(&out[base..])?,
        })
    }

    /// Whether the configured predictor differences samples — `false` for [`Predictor::None`].
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error for a predictor
    /// this encoder does not write: [`Predictor`] is gamut-ifd's shared code set, which also names
    /// the floating-point and DNG-only predictors.
    fn predicting(&self) -> Result<bool> {
        match self.predictor {
            Predictor::None => Ok(false),
            Predictor::HorizontalDifferencing => Ok(true),
            _ => Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "TIFF: unsupported predictor for encoding",
            )),
        }
    }

    /// Encodes an 8-bit palette-colour image: one [`Indexed8`] sample per pixel selecting an entry
    /// of `palette`.
    ///
    /// `image` is the `width * height` index buffer (already validated by [`ImageRef`]); `palette`
    /// is the workspace's shared colour table of 1–256 entries, written as the page's `ColorMap`
    /// (TIFF 6.0 §5), padded with black to the 256 entries 8-bit indices address. Returns the
    /// number of bytes written. Palette colour does not fit the single-buffer [`EncodeImage`]
    /// shape (it needs the separate colour table), so it stays an inherent method.
    ///
    /// # Errors
    ///
    /// On any of the configuration refusals [`encode_with_report`](Self::encode_with_report)
    /// lists; an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error if `palette`
    /// has a transparent entry, which a `ColorMap` cannot hold; an
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if an index is past
    /// the palette's last entry; and otherwise as [`encode_image`](EncodeImage::encode_image)
    /// fails for the same compression and strip or tile layout.
    pub fn encode_indexed8(
        &self,
        image: ImageRef<'_, Indexed8>,
        palette: &Palette,
        out: &mut Vec<u8>,
    ) -> Result<usize> {
        let store = self.checked_store()?;
        let table = Palette8::from_palette(palette)?;
        let entries = palette.rgb_entries().len();
        if image
            .as_samples()
            .iter()
            .any(|&i| usize::from(i) >= entries)
        {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                INDEX_OUT_OF_RANGE,
            ));
        }
        let indices = image;
        let w = indices.width() as usize;
        let colormap = table.to_tiff_colormap();
        self.encode_packed(
            indices.as_samples(),
            indices.dimensions(),
            &SampleLayout {
                spp: 1,
                bits_per_sample: 8,
                stored_row_bytes: w,
                photometric: PhotometricInterpretation::Palette,
                alpha: false,
            },
            &[(tags::COLOR_MAP, Value::Short(colormap))],
            store,
            out,
        )
    }

    /// Encodes `image` as 4-bit grayscale, two pixels a byte (TIFF 6.0 §4), the depth
    /// [`TiffDecoder`](crate::TiffDecoder) reads back as the same [`Gray8`] samples.
    ///
    /// The 16 levels a 4-bit sample holds are the multiples of 17, `0, 17, …, 255`, and `image` may
    /// hold no other value: reducing depth is the caller's choice to make, not something an encoder
    /// does unasked. Strips only, under any compression but JPEG and the fax schemes.
    ///
    /// ```
    /// use gamut_core::{DecodeImage, Dimensions, Gray8, ImageBuf, ImageRef};
    /// use gamut_tiff::{TiffDecoder, TiffEncoder};
    ///
    /// let pixels = [0u8, 17, 238, 255, 136, 85];
    /// let image = ImageRef::<Gray8>::new(&pixels, Dimensions::new(3, 2)?)?;
    /// let mut tiff = Vec::new();
    /// TiffEncoder::new().encode_gray4(image, &mut tiff)?;
    ///
    /// assert_eq!(TiffDecoder::new().info(&tiff)?.bits_per_sample, 4);
    /// let decoded: ImageBuf<Gray8> = TiffDecoder::new().decode_image(&tiff)?;
    /// assert_eq!(decoded.as_samples(), &pixels);
    /// # Ok::<(), gamut_core::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for a
    /// sample that is no multiple of 17, on any of the configuration refusals
    /// [`encode_with_report`](Self::encode_with_report) lists, and an
    /// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error for tiling, a
    /// predictor, or a compression that does not code 4-bit samples.
    pub fn encode_gray4(&self, image: ImageRef<'_, Gray8>, out: &mut Vec<u8>) -> Result<usize> {
        let store = self.checked_store()?;
        if image.as_samples().iter().any(|v| v % 17 != 0) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "TIFF: a 4-bit grey level is a multiple of 17",
            ));
        }
        let packed: Vec<u8> = image
            .rows()
            .flat_map(|row| {
                row.chunks(2)
                    .map(|pair| pair[0] / 17 * 16 + pair.get(1).map_or(0, |low| low / 17))
            })
            .collect();
        self.encode_packed(
            &packed,
            image.dimensions(),
            &SampleLayout {
                spp: 1,
                bits_per_sample: 4,
                stored_row_bytes: (image.width() as usize).div_ceil(2),
                photometric: PhotometricInterpretation::BlackIsZero,
                alpha: false,
            },
            &[],
            store,
            out,
        )
    }

    /// Encodes one image of a [`TiffPixel`] layout: every [`EncodeImage`] impl.
    ///
    /// No `SampleFormat` tag is written: unsigned integer is the TIFF 6.0 default and the only
    /// format these impls emit, so writing it would be redundant.
    fn encode_one<P: TiffPixel>(&self, image: ImageRef<'_, P>, out: &mut Vec<u8>) -> Result<usize> {
        // Before the packing pass below, so a bad C2PA configuration costs no pixel work.
        let store = self.checked_store()?;
        self.encode_packed(
            &P::packed(image, self.order),
            image.dimensions(),
            &SampleLayout::of::<P>(image.width()),
            &[],
            store,
            out,
        )
    }

    /// Lays out an image from already-packed sample bytes (`height * stored_row_bytes`), applying
    /// the strip codec and building the directory.
    ///
    /// `store` is the already-resolved C2PA manifest store (or reservation) to place at the end of
    /// the file. It is a parameter rather than something resolved here so that every entry point
    /// has to call [`c2pa_store`](Self::c2pa_store) — and so take its refusal — *before* whatever
    /// pixel work it does to produce `packed`, which for a 16-bit layout is a
    /// byte-order-corrected copy of the samples and for [`Bilevel`] a whole bit-packing pass.
    /// That is what makes [`with_c2pa_reserved`](Self::with_c2pa_reserved)'s promise to fail
    /// before any pixel work true on every path rather than on most of them, and it is the same
    /// shape [`encode_pages`](Self::encode_pages) uses.
    fn encode_packed(
        &self,
        packed: &[u8],
        dims: Dimensions,
        layout: &SampleLayout,
        extra_fields: &[(u16, Value)],
        store: Option<Cow<'_, [u8]>>,
        out: &mut Vec<u8>,
    ) -> Result<usize> {
        if let Some((tw, tl)) = self.tiling {
            return self.encode_tiled(packed, dims, layout, extra_fields, tw, tl, store, out);
        }
        let (mut ifd, strips) = self.build_strip_image(packed, dims, layout, extra_fields)?;
        self.metadata.apply(&mut ifd);
        if store.is_some() {
            reserve_c2pa_entry(&mut ifd);
        }
        let bytes = writer::write_image(self.order, self.variant, &ifd, &strips)?;
        self.emit(bytes, store, out)
    }

    /// Builds one strip image's directory (without `StripOffsets`/`StripByteCounts`) and its
    /// compressed strips, applying the predictor and strip codec.
    fn build_strip_image(
        &self,
        packed: &[u8],
        dims: Dimensions,
        layout: &SampleLayout,
        extra_fields: &[(u16, Value)],
    ) -> Result<(Ifd, Vec<Vec<u8>>)> {
        // Apply the horizontal-differencing predictor before compression. §14 differences sample
        // values, so 16-bit samples are differenced as `u16` lanes in the file's byte order — the
        // order they are already packed in here.
        let predicting = self.predicting()?;
        if predicting && !matches!(layout.bits_per_sample, 8 | 16) {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "TIFF: predictor requires 8- or 16-bit samples",
            ));
        }
        let (planes, plane_layout) = self.planes(packed, layout);
        let writer = self.block_writer(&plane_layout, predicting)?;
        let row_bytes = plane_layout.stored_row_bytes;

        // Partition rows into strips of roughly 8 KB (TIFF 6.0 §7), then apply the strip codec. A
        // JPEG strip is coded in rows of blocks 8 or 16 lines tall, so it takes whole ones, and at
        // least one however wide the row.
        let mut rows_per_strip = 8192 / row_bytes.max(1);
        if writer.is_jpeg() {
            rows_per_strip = rows_per_strip.max(16).next_multiple_of(16);
        }
        let rows_per_strip = rows_per_strip.clamp(1, dims.height() as usize);
        let mut strips: Vec<Vec<u8>> = Vec::new();
        for plane in planes {
            let mut plane = plane;
            if predicting {
                self.difference(plane.to_mut(), row_bytes, &plane_layout);
            }
            for raw in plane.chunks(rows_per_strip * row_bytes) {
                strips.push(writer.encode(raw, dims.width() as usize, row_bytes)?);
            }
        }

        let mut ifd = self.directory(dims, layout, &writer, predicting, extra_fields);
        ifd.set(tags::ROWS_PER_STRIP, dim_value(rows_per_strip as u32));
        Ok((ifd, strips))
    }

    /// The planes `packed` is stored as and the layout of each: `packed` itself when chunky, one
    /// single-sample plane per component under [`with_separate_planes`](Self::with_separate_planes).
    fn planes<'p>(
        &self,
        packed: &'p [u8],
        layout: &SampleLayout,
    ) -> (Vec<Cow<'p, [u8]>>, SampleLayout) {
        if !self.stores_planes(layout) {
            return (vec![Cow::Borrowed(packed)], *layout);
        }
        // Every layout of several components is 8- or 16-bit, so both divisions are exact.
        let planes = planes::split(packed, layout.spp, usize::from(layout.bits_per_sample / 8));
        (
            planes.into_iter().map(Cow::Owned).collect(),
            SampleLayout {
                spp: 1,
                stored_row_bytes: layout.stored_row_bytes / layout.spp,
                ..*layout
            },
        )
    }

    /// Whether an image of `layout` is stored as separate planes.
    fn stores_planes(&self, layout: &SampleLayout) -> bool {
        self.separate_planes && layout.spp > 1
    }

    /// The codec for strips or tiles of `plane`.
    ///
    /// # Errors
    ///
    /// As [`BlockWriter::new`], and an
    /// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error for JPEG with a
    /// predictor: differencing would wrap across the image and be lossily coded.
    fn block_writer(&self, plane: &SampleLayout, predicting: bool) -> Result<BlockWriter> {
        let writer = BlockWriter::new(
            self.compression,
            plane.spp,
            plane.bits_per_sample,
            plane.photometric,
            Options {
                deflate_level: self.deflate_level,
                jpeg_quality: self.jpeg_quality,
                jpeg_subsampling: self.jpeg_subsampling,
            },
        )?;
        if predicting && writer.is_jpeg() {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "TIFF: predictor does not apply to JPEG compression",
            ));
        }
        Ok(writer)
    }

    /// Differences whole rows of `row_bytes` in place (TIFF 6.0 §14).
    fn difference(&self, rows: &mut [u8], row_bytes: usize, layout: &SampleLayout) {
        if layout.bits_per_sample == 16 {
            predictor::forward16(rows, row_bytes, layout.spp, self.order);
        } else {
            predictor::forward(rows, row_bytes, layout.spp);
        }
    }

    /// The page's directory, less its strip or tile geometry.
    fn directory(
        &self,
        dims: Dimensions,
        layout: &SampleLayout,
        writer: &BlockWriter,
        predicting: bool,
        extra_fields: &[(u16, Value)],
    ) -> Ifd {
        let mut ifd = Ifd::new();
        ifd.set(tags::IMAGE_WIDTH, dim_value(dims.width()));
        ifd.set(tags::IMAGE_LENGTH, dim_value(dims.height()));
        ifd.set(
            tags::BITS_PER_SAMPLE,
            Value::Short(vec![layout.bits_per_sample; layout.spp]),
        );
        ifd.set(
            tags::COMPRESSION,
            Value::Short(vec![u16::from(self.compression)]),
        );
        let photometric = writer.photometric().unwrap_or(layout.photometric);
        ifd.set(
            tags::PHOTOMETRIC_INTERPRETATION,
            Value::Short(vec![u16::from(photometric)]),
        );
        ifd.set(
            tags::SAMPLES_PER_PIXEL,
            Value::Short(vec![layout.spp as u16]),
        );
        ifd.set(tags::X_RESOLUTION, Value::Rational(vec![(72, 1)]));
        ifd.set(tags::Y_RESOLUTION, Value::Rational(vec![(72, 1)]));
        ifd.set(tags::RESOLUTION_UNIT, Value::Short(vec![2])); // inch
        // Chunky is the tag's default, so it is written only for planes.
        if self.stores_planes(layout) {
            ifd.set(tags::PLANAR_CONFIGURATION, Value::Short(vec![2]));
        }
        set_extra_samples(&mut ifd, layout);
        if predicting {
            ifd.set(
                tags::PREDICTOR,
                Value::Short(vec![u16::from(self.predictor)]),
            );
        }
        for (tag, value) in writer.fields().iter().chain(extra_fields) {
            ifd.set(*tag, value.clone());
        }
        ifd
    }

    /// Encodes several images of one [`TiffPixel`] layout as the pages of one multi-page TIFF.
    ///
    /// Each page is a validated [`ImageRef`] and may have its own dimensions; each is stored as
    /// [`encode_image`](EncodeImage::encode_image) stores that layout, and marked a page of a
    /// multi-page document (`NewSubfileType` bit 1, `PageNumber` `i` of `pages.len()`). Pages are
    /// always written as strips: [`with_tiling`](Self::with_tiling) applies only to single-image
    /// entry points. Metadata goes in the first page's IFD and the C2PA store's entry in the last
    /// (C2PA 2.4 §A.3.6). Returns the number of bytes written.
    ///
    /// ```
    /// use gamut_core::{DecodeImage, Dimensions, GrayAlpha16, ImageBuf, ImageRef};
    /// use gamut_tiff::{TiffDecoder, TiffEncoder};
    ///
    /// let first = [100u16, 65535, 200, 0];
    /// let second = [7u16, 32768];
    /// let pages = [
    ///     ImageRef::<GrayAlpha16>::new(&first, Dimensions::new(2, 1)?)?,
    ///     ImageRef::<GrayAlpha16>::new(&second, Dimensions::new(1, 1)?)?,
    /// ];
    /// let mut tiff = Vec::new();
    /// TiffEncoder::new().encode_pages(&pages, &mut tiff)?;
    ///
    /// let decoder = TiffDecoder::new();
    /// assert_eq!(decoder.page_count(&tiff)?, 2);
    /// let page: ImageBuf<GrayAlpha16> = decoder.decode_page_as(&tiff, 1)?;
    /// assert_eq!(page.as_samples(), &second);
    /// # Ok::<(), gamut_core::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if `pages`
    /// is empty, on any of the configuration refusals
    /// [`encode_with_report`](Self::encode_with_report) lists, and otherwise as
    /// [`encode_image`](EncodeImage::encode_image) fails for the same layout and compression in
    /// strips.
    pub fn encode_pages<P: TiffPixel>(
        &self,
        pages: &[ImageRef<'_, P>],
        out: &mut Vec<u8>,
    ) -> Result<usize> {
        if pages.is_empty() {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "TIFF: no pages to encode",
            ));
        }
        let store = self.checked_store()?;
        let total = pages.len() as u16;
        let mut images: Vec<(Ifd, Vec<Vec<u8>>)> = Vec::with_capacity(pages.len());
        for (i, &page) in pages.iter().enumerate() {
            let extra = [
                (tags::NEW_SUBFILE_TYPE, Value::Long(vec![2])), // bit 1: page of a multi-page image
                (tags::PAGE_NUMBER, Value::Short(vec![i as u16, total])),
            ];
            images.push(self.build_strip_image(
                &P::packed(page, self.order),
                page.dimensions(),
                &SampleLayout::of::<P>(page.width()),
                &extra,
            )?);
        }
        // The blocks describe the document, so they go in IFD 0; the manifest store's entry must
        // sit in the *last* IFD of the main chain (C2PA 2.4 §A.3.6), which for a multi-page TIFF
        // is the last page rather than the first.
        if let Some((ifd0, _)) = images.first_mut() {
            self.metadata.apply(ifd0);
        }
        if store.is_some()
            && let Some((last, _)) = images.last_mut()
        {
            reserve_c2pa_entry(last);
        }
        let bytes = writer::write_multipage(self.order, self.variant, &images)?;
        self.emit(bytes, store, out)
    }

    /// Lays out an 8-bit image as a grid of `tile_w × tile_h` tiles (edge tiles zero-padded).
    #[allow(clippy::too_many_arguments)]
    fn encode_tiled<'a>(
        &self,
        packed: &[u8],
        dims: Dimensions,
        layout: &SampleLayout,
        extra_fields: &[(u16, Value)],
        tile_w: u32,
        tile_h: u32,
        store: Option<Cow<'a, [u8]>>,
        out: &mut Vec<u8>,
    ) -> Result<usize> {
        if !matches!(layout.bits_per_sample, 8 | 16) {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "TIFF: tiling requires 8- or 16-bit images",
            ));
        }
        let predicting = self.predicting()?;
        if predicting && self.compression != Compression::Deflate {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "TIFF: tiled predictor is supported only with Deflate",
            ));
        }
        let (tw, th) = (tile_w as usize, tile_h as usize);
        if tw == 0 || th == 0 || tw % 16 != 0 || th % 16 != 0 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "TIFF: tile dimensions must be positive multiples of 16",
            ));
        }
        let (w, h) = (dims.width() as usize, dims.height() as usize);
        let (planes, plane_layout) = self.planes(packed, layout);
        let writer = self.block_writer(&plane_layout, predicting)?;
        let stored_row_bytes = plane_layout.stored_row_bytes;
        // Every offset below is a byte offset, so the per-pixel stride carries the sample width too.
        let pixel_bytes = plane_layout.spp * (layout.bits_per_sample as usize / 8);
        let tile_row_bytes = tw * pixel_bytes;
        let tiles_across = w.div_ceil(tw);
        let tiles_down = h.div_ceil(th);

        let mut tiles: Vec<Vec<u8>> = Vec::with_capacity(planes.len() * tiles_across * tiles_down);
        for packed in &planes {
            for ty in 0..tiles_down {
                for tx in 0..tiles_across {
                    let mut tile = vec![0u8; th * tile_row_bytes];
                    let copy_bytes = tw.min(w - tx * tw) * pixel_bytes;
                    let band = packed
                        .chunks_exact(stored_row_bytes)
                        .skip(ty * th)
                        .zip(tile.chunks_exact_mut(tile_row_bytes));
                    for (src, dst) in band {
                        dst[..copy_bytes]
                            .copy_from_slice(&src[tx * tile_row_bytes..][..copy_bytes]);
                    }
                    if writer.is_jpeg() {
                        let rows = th.min(h - ty * th);
                        extend_edges(&mut tile, tile_row_bytes, copy_bytes, rows, pixel_bytes);
                    }
                    if predicting {
                        self.difference(&mut tile, tile_row_bytes, &plane_layout);
                    }
                    tiles.push(writer.encode(&tile, tw, tile_row_bytes)?);
                }
            }
        }

        let mut ifd = self.directory(dims, layout, &writer, predicting, extra_fields);
        ifd.set(tags::TILE_WIDTH, dim_value(tile_w));
        ifd.set(tags::TILE_LENGTH, dim_value(tile_h));
        self.metadata.apply(&mut ifd);
        if store.is_some() {
            reserve_c2pa_entry(&mut ifd);
        }

        let bytes = writer::write_image_tiled(self.order, self.variant, &ifd, &tiles)?;
        self.emit(bytes, store, out)
    }
}

/// One [`EncodeImage`] impl per [`TiffPixel`] layout, each storing it as that trait's table says.
macro_rules! encode_image {
    ($($pixel:ty),*) => {$(
        impl EncodeImage<$pixel> for TiffEncoder {
            fn encode_image(&self, image: ImageRef<'_, $pixel>, out: &mut Vec<u8>) -> Result<usize> {
                self.encode_one(image, out)
            }
        }
    )*};
}

encode_image!(
    Gray8,
    GrayAlpha8,
    Rgb8,
    Rgba8,
    Cmyk8,
    Bilevel,
    Gray16,
    GrayAlpha16,
    Rgb16,
    Rgba16
);

/// Whether `variant`'s count word is too narrow to describe a `len`-byte C2PA manifest store.
///
/// Classic TIFF counts an `UNDEFINED` value with a 32-bit `LONG`, so `u32::MAX` is the longest
/// store it can name and one byte more is unnameable; BigTIFF's count is 64-bit and no `usize`
/// exceeds it, so nothing is refused there.
///
/// A named predicate rather than the two lines inline, for two reasons that are the same reason.
/// The magnitude is the whole claim — a bound narrowed to sixteen bits refuses stores a classic
/// TIFF describes perfectly well — and no test in this crate can reach it through
/// [`TiffEncoder::c2pa_store`] without asking for a length whose *reservation* answers first, so
/// the boundary is only assertable here. And spelling it as the *refusing* condition leaves no `!`
/// for cargo-mutants to delete: inverting the guard at the call site would send an oversized
/// length on to [`zeroed`], which on a machine whose allocator grants it is a 4 GiB zero-fill and
/// a timed-out mutant rather than a caught one.
fn uncountable_store_len(variant: Variant, len: usize) -> bool {
    match variant {
        Variant::Classic => u32::try_from(len).is_err(),
        // BigTIFF's 64-bit count (and any wider variant `gamut_ifd` adds) names every `usize`.
        _ => false,
    }
}

/// A `len`-byte zero-filled C2PA reservation, or a typed error where `vec![0; len]` would panic.
///
/// [`TiffEncoder::with_c2pa_reserved`] returns `Self`, so it cannot refuse anything itself and the
/// length it stores is a caller's number that reaches this untouched. Past `isize::MAX` a `Vec<u8>`
/// cannot exist at all, and `vec![0; len]` says so by panicking with a capacity overflow — which a
/// library path must not do. Reserving fallibly turns that into an
/// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error, raised
/// before any pixel work.
///
/// What remains outside this crate's reach is the allocator's: a reservation the machine has no
/// memory for aborts, as any oversized allocation in Rust does, since a request the kernel
/// overcommits succeeds here and fails only when the bytes are written.
fn zeroed(len: usize) -> Result<Vec<u8>> {
    let mut store = Vec::new();
    store.try_reserve_exact(len).map_err(|_| {
        Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "TIFF: a C2PA manifest store reservation this long cannot be allocated",
        )
    })?;
    store.resize(len, 0);
    Ok(store)
}

/// Fills the padding of an edge tile, past the first `columns` bytes of its rows and past its first
/// `rows` rows, with the nearest pixel of the image.
///
/// The padding's content is free (TIFF 6.0 §15) and lossless schemes keep it zero, but JPEG codes
/// 8×8 blocks across the image's edge, where a step to zero would ring back into visible pixels.
fn extend_edges(
    tile: &mut [u8],
    row_bytes: usize,
    columns: usize,
    rows: usize,
    pixel_bytes: usize,
) {
    for row in tile.chunks_exact_mut(row_bytes).take(rows) {
        for at in columns..row_bytes {
            row[at] = row[at - pixel_bytes];
        }
    }
    for at in rows * row_bytes..tile.len() {
        tile[at] = tile[at - row_bytes];
    }
}

/// Declares `layout`'s alpha sample, when it has one, as unassociated (`ExtraSamples = 2`, §18):
/// the only alpha layout gamut's pixel types hold.
fn set_extra_samples(ifd: &mut Ifd, layout: &SampleLayout) {
    if layout.alpha {
        ifd.set(
            tags::EXTRA_SAMPLES,
            Value::Short(vec![u16::from(ExtraSample::UnassociatedAlpha)]),
        );
    }
}

/// Stores a dimension/count as `SHORT` when it fits, else `LONG` (both are valid per §2).
fn dim_value(n: u32) -> Value {
    if n <= u32::from(u16::MAX) {
        Value::Short(vec![n as u16])
    } else {
        Value::Long(vec![n])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dimension_is_stored_as_short_only_while_it_fits() {
        // Both types are valid per TIFF 6.0 §2, so a decoder -- ours or libtiff's -- accepts
        // either and no round-trip or differential test can see the difference. What it changes is
        // size: SHORT is 2 bytes inline, LONG is 4. The boundary is the whole claim, so it is
        // asserted at the two values that straddle it rather than at a typical dimension.
        assert!(matches!(dim_value(1), Value::Short(_)));
        assert!(matches!(dim_value(u32::from(u16::MAX)), Value::Short(_)));
        assert!(matches!(dim_value(u32::from(u16::MAX) + 1), Value::Long(_)));
    }

    #[test]
    fn a_store_and_a_reservation_cannot_both_be_configured() {
        // A reservation exists to be overwritten by a signer who has not computed a store yet;
        // supplying both says two different things about the same bytes, so it is refused rather
        // than silently resolved one way.
        let err = TiffEncoder::new()
            .with_c2pa(&[0; 16])
            .with_c2pa_reserved(16)
            .c2pa_store()
            .expect_err("contradictory configuration");
        assert!(err.to_string().contains("not both"), "{err}");
    }

    #[test]
    fn the_shortest_placeable_store_differs_between_classic_tiff_and_bigtiff() {
        // Two lower bounds, larger wins: the JUMBF box header (8) and the variant's inline
        // threshold + 1, since a value that fits inline is packed into the entry's value word
        // instead of being placed at the end of the file where §A.3.6 wants it. Classic TIFF's
        // minimum is therefore 8 and BigTIFF's is 9. The boundary is the whole claim, so each
        // variant is asserted at the two lengths that straddle its own — and 8 is the length that
        // separates them, accepted as classic and refused as BigTIFF.
        for (big_tiff, minimum) in [(false, 8), (true, 9)] {
            let at = |len: usize| {
                TiffEncoder::new()
                    .with_variant(if big_tiff {
                        Variant::Big
                    } else {
                        Variant::Classic
                    })
                    .with_c2pa_reserved(len)
            };
            assert_eq!(at(0).min_store_len(), minimum, "big_tiff={big_tiff}");
            let err = at(minimum - 1).c2pa_store().expect_err("too short");
            assert!(err.to_string().contains("JUMBF box header"), "{err}");
            assert!(
                at(minimum)
                    .c2pa_store()
                    .expect("the minimum is placeable")
                    .is_some(),
                "big_tiff={big_tiff}"
            );
            // A supplied store is held to the same bound as a reservation.
            assert!(
                TiffEncoder::new()
                    .with_variant(if big_tiff {
                        Variant::Big
                    } else {
                        Variant::Classic
                    })
                    .with_c2pa(&vec![0; minimum - 1])
                    .c2pa_store()
                    .is_err(),
                "big_tiff={big_tiff}"
            );
        }
    }

    #[test]
    fn a_reservation_no_buffer_could_hold_is_refused_instead_of_panicking() {
        // `with_c2pa_reserved` returns `Self`, so an unusable length arrives at the encode, and it
        // went straight into `vec![0; len]`. Past `isize::MAX` a `Vec<u8>` cannot exist and that
        // expression says so by panicking with a capacity overflow — a panic out of a library path
        // for a number the caller chose. `usize::MAX` is the shortest way to reach it; the
        // accepting side of the boundary is not asserted, since it would mean allocating
        // `isize::MAX` bytes. BigTIFF, because classic TIFF refuses this length one check earlier
        // for a different reason — its `count` word could not describe it.
        let err = TiffEncoder::new()
            .with_variant(Variant::Big)
            .with_c2pa_reserved(usize::MAX)
            .c2pa_store()
            .expect_err("no buffer holds usize::MAX bytes");
        assert!(err.to_string().contains("cannot be allocated"), "{err}");
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn the_classic_count_bound_is_the_width_of_a_tiff_long() {
        // The *magnitude* of the bound, which no test going through `c2pa_store` can reach: a
        // length large enough to be refused there is also large enough that some other bound —
        // `zeroed`'s reservation — answers first, so a bound narrowed to sixteen bits would refuse
        // stores a classic TIFF describes perfectly well and every existing test would still pass.
        // Asserted on the predicate instead, at the boundary and one past it, allocating nothing.
        assert!(
            !uncountable_store_len(Variant::Classic, u32::MAX as usize),
            "the longest store a 32-bit LONG counts"
        );
        assert!(
            uncountable_store_len(Variant::Classic, u32::MAX as usize + 1),
            "one byte past what a 32-bit LONG counts"
        );
        // BigTIFF's count is 64-bit, so no `usize` is uncountable there — the arm that makes the
        // refusal classic TIFF's alone rather than every container's.
        assert!(!uncountable_store_len(Variant::Big, usize::MAX));
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn a_classic_tiff_store_its_count_word_cannot_describe_is_refused_before_the_pixels() {
        // Classic TIFF counts an `UNDEFINED` value with a 32-bit `LONG`, so 4 GiB is the longest
        // store the entry could describe. `append_c2pa_store` does refuse it, but only after the image
        // has been compressed and the reservation zero-filled — 4 GiB of it. Length alone settles
        // this, so it is settled first.
        //
        // Neither the accepting side of the boundary nor BigTIFF's freedom from it is asserted:
        // both would mean successfully allocating 4 GiB in a unit test. The test is 64-bit-only
        // because on a 32-bit target no `usize` can exceed `u32::MAX`.
        //
        // `usize::MAX` rather than `u32::MAX + 1` for the same reason the guard avoids a `!`:
        // should any mutant let this length past the guard, the next thing it meets is a
        // reservation no allocator can satisfy, which fails instantly. A length the machine
        // *might* satisfy would make the mutant's fate depend on how fast that machine zero-fills
        // 4 GiB. Which of the two bounds fires first is what separates this from
        // `a_reservation_no_buffer_could_hold_is_refused_instead_of_panicking`, which asks for the
        // same length as BigTIFF and gets the other message.
        let err = TiffEncoder::new()
            .with_c2pa_reserved(usize::MAX)
            .c2pa_store()
            .expect_err("longer than a classic TIFF LONG can count");
        assert!(err.to_string().contains("cannot be counted"), "{err}");
    }

    #[test]
    fn the_store_is_the_callers_bytes_or_a_zero_filled_reservation() {
        let supplied = b"\0\0\0\x14jumbc2pa".to_vec();
        assert_eq!(
            TiffEncoder::new()
                .with_c2pa(&supplied)
                .c2pa_store()
                .expect("a store")
                .as_deref(),
            Some(&supplied[..])
        );
        assert_eq!(
            TiffEncoder::new()
                .with_c2pa_reserved(12)
                .c2pa_store()
                .expect("a reservation")
                .as_deref(),
            Some(&[0u8; 12][..])
        );
        assert!(
            TiffEncoder::new()
                .c2pa_store()
                .expect("no C2PA configured")
                .is_none()
        );
    }

    #[test]
    fn every_encode_path_resolves_the_c2pa_store_before_it_lays_out_pixels() {
        // `with_c2pa_reserved` promises a contradictory configuration is refused before any pixel
        // work. `encode_packed` takes the already-resolved store as a parameter, so every entry
        // point has to resolve it before whatever pass produces the packed bytes — a 16-bit
        // layout's byte-order-corrected copy of the samples, `Bilevel`'s whole bit-packing pass,
        // nothing at all for the 8-bit layouts.
        //
        // Ordering leaves no trace in a successful encode, so it is read off the *message* of the
        // refusal instead: each case is also given a tile size that is not a multiple of 16, which
        // the layout stage rejects with its own error. Coming back with the C2PA message rather
        // than the tiling one is what says the store was resolved before the layout stage ran —
        // asserting only `is_err` cannot tell the two orders apart, since both refuse. The
        // remaining step, resolving it before the pixel pass *within* an entry point, changes no
        // output at all and so is held by `encode_packed`'s signature rather than by a test.
        //
        // Every entry point that resolves a store of its own is here — `encode_one`, which every
        // `EncodeImage` impl is, at one layout of each packing pass, plus `encode_indexed8`, which
        // reaches the same layout stage. Only `encode_pages` is absent, and not by choice: it
        // always builds strip images, so there is no second refusal for the C2PA one to be told
        // apart from.
        let dims = Dimensions::new(2, 2).unwrap();
        let palette = Palette::new(&[[0u8; 3]]).expect("palette");
        let bad = TiffEncoder::new()
            .with_c2pa(&[0; 4])
            .with_c2pa_reserved(4)
            .with_tiling(17, 17);
        let mut out = Vec::new();
        let refusals = [
            (
                "the 16-bit path",
                bad.encode_image(
                    ImageRef::<Rgb16>::new(&[0u16; 12], dims).expect("16-bit image"),
                    &mut out,
                ),
            ),
            (
                "the bilevel path",
                bad.encode_image(
                    ImageRef::<Bilevel>::new(&[0u8; 4], dims).expect("bilevel image"),
                    &mut out,
                ),
            ),
            (
                "the 8-bit path",
                bad.encode_image(
                    ImageRef::<Rgb8>::new(&[0u8; 12], dims).expect("8-bit image"),
                    &mut out,
                ),
            ),
            (
                "the RGBA path",
                bad.encode_image(
                    ImageRef::<Rgba8>::new(&[0u8; 16], dims).expect("RGBA image"),
                    &mut out,
                ),
            ),
            (
                "the palette path",
                bad.encode_indexed8(
                    ImageRef::<Indexed8>::new(&[0u8; 4], dims).expect("palette image"),
                    &palette,
                    &mut out,
                ),
            ),
        ];
        for (path, result) in refusals {
            let err = result.expect_err(path);
            assert!(
                err.to_string().contains("not both"),
                "{path} refused for the wrong reason: {err}"
            );
        }
        assert!(out.is_empty(), "a refused encode writes nothing");
    }

    /// Exactly the grey + alpha and RGBA layouts declare an alpha sample — each alternative of the
    /// alpha match on its own — so no other layout is written with an `ExtraSamples` tag.
    #[test]
    fn sample_layout_marks_alpha_on_the_alpha_layouts_only() {
        let alpha = [
            SampleLayout::of::<GrayAlpha8>(1).alpha,
            SampleLayout::of::<Rgba8>(1).alpha,
            SampleLayout::of::<GrayAlpha16>(1).alpha,
            SampleLayout::of::<Rgba16>(1).alpha,
        ];
        assert_eq!(alpha, [true; 4]);
        let opaque = [
            SampleLayout::of::<Gray8>(1).alpha,
            SampleLayout::of::<Rgb8>(1).alpha,
            SampleLayout::of::<Cmyk8>(1).alpha,
            SampleLayout::of::<Bilevel>(1).alpha,
            SampleLayout::of::<Gray16>(1).alpha,
            SampleLayout::of::<Rgb16>(1).alpha,
        ];
        assert_eq!(opaque, [false; 6]);
    }

    /// A stored row is `width × samples × bits` rounded up to a byte: a 9-pixel bilevel row pads
    /// to 2 bytes, and whole-byte rows divide exactly.
    #[test]
    fn sample_layout_sizes_a_stored_row_by_width_samples_and_depth() {
        let rows = [
            SampleLayout::of::<Bilevel>(9).stored_row_bytes,
            SampleLayout::of::<Rgba8>(3).stored_row_bytes,
            SampleLayout::of::<GrayAlpha16>(5).stored_row_bytes,
        ];
        assert_eq!(rows, [2, 12, 20]);
    }

    /// Only §14's two predictors are written; the floating-point and DNG-only codes the shared
    /// `Predictor` also names are refused rather than silently encoded unpredicted.
    #[test]
    fn predicting_writes_only_none_and_horizontal_differencing() {
        let with = |p| TiffEncoder::new().with_predictor(p).predicting();
        assert!(!with(Predictor::None).unwrap());
        assert!(with(Predictor::HorizontalDifferencing).unwrap());
        for p in [
            Predictor::FloatingPoint,
            Predictor::HorizontalDifferencingX2,
            Predictor::FloatingPointX4,
        ] {
            assert_eq!(
                with(p).unwrap_err().kind(),
                gamut_core::ErrorKind::Unsupported,
                "{p:?}"
            );
        }
    }

    #[test]
    fn image_ref_rejects_mismatched_buffer() {
        // Validation now lives at the ImageRef boundary, so a wrong-length or zero-sized buffer
        // can't even be constructed for the encoder's pixel types.
        let dims = Dimensions::new(2, 2).unwrap();
        assert!(ImageRef::<Rgb8>::new(&[0; 11], dims).is_err());
        assert!(ImageRef::<Gray8>::new(&[0; 3], dims).is_err());
        assert!(ImageRef::<Bilevel>::new(&[0; 3], dims).is_err());
        // A zero-sized `Dimensions` is now refused by `Dimensions::new` itself, before an
        // `ImageRef` can be asked for one; the chain still asserts no such image exists.
        assert!(
            Dimensions::new(0, 1)
                .and_then(|dims| ImageRef::<Rgb8>::new(&[], dims))
                .is_err()
        );
    }

    #[test]
    fn writes_a_well_formed_header() {
        let enc = TiffEncoder::new();
        let mut out = Vec::new();
        let n = enc
            .encode_image(
                ImageRef::<Rgb8>::new(
                    &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
                    Dimensions::new(2, 2).unwrap(),
                )
                .unwrap(),
                &mut out,
            )
            .expect("encode");
        assert_eq!(n, out.len());
        assert_eq!(&out[0..2], b"II");
        // Classic TIFF by default: magic 42.
        assert_eq!(out[2], 42);
    }

    /// An index is checked against the palette it selects from, inclusively: with two entries,
    /// index 1 is the last one written and index 2 selects a colour nobody gave.
    #[test]
    fn encode_indexed8_refuses_an_index_past_the_palette() {
        let dims = Dimensions::new(2, 1).unwrap();
        let palette = Palette::new(&[[1, 2, 3], [4, 5, 6]]).unwrap();
        let encode = |indices: &[u8]| {
            TiffEncoder::new().encode_indexed8(
                ImageRef::<Indexed8>::new(indices, dims).unwrap(),
                &palette,
                &mut Vec::new(),
            )
        };
        assert!(encode(&[0, 1]).is_ok());
        let err = encode(&[1, 2]).unwrap_err();
        assert_eq!(err.kind(), gamut_core::ErrorKind::InvalidInput);
        assert_eq!(err.static_message(), Some(INDEX_OUT_OF_RANGE));
    }

    /// A transparent palette entry is refused rather than written without its alpha.
    #[test]
    fn encode_indexed8_refuses_a_palette_with_alpha() {
        let palette = Palette::with_alpha(&[[1, 2, 3]], &[0]).unwrap();
        let err = TiffEncoder::new()
            .encode_indexed8(
                ImageRef::<Indexed8>::new(&[0], Dimensions::new(1, 1).unwrap()).unwrap(),
                &palette,
                &mut Vec::new(),
            )
            .unwrap_err();
        assert_eq!(err.kind(), gamut_core::ErrorKind::Unsupported);
        assert_eq!(
            err.static_message(),
            Some(crate::palette::PALETTE_ALPHA_REFUSAL)
        );
    }

    /// A carried manifest store is reported left behind, and the encoder's own setting is not.
    #[test]
    fn a_carried_store_is_a_notice_and_the_encoders_own_is_not() {
        let mut carried = TiffMetadata::new();
        carried.c2pa = Some(vec![0; 16]);
        assert_eq!(
            TiffEncoder::new()
                .with_tiff_metadata(carried)
                .metadata_notices(),
            vec![MetadataNotice::C2paManifestStore]
        );
        assert!(
            TiffEncoder::new()
                .with_c2pa(&[0; 16])
                .metadata_notices()
                .is_empty()
        );
    }

    #[test]
    fn with_variant_big_emits_bigtiff_header() {
        let mut out = Vec::new();
        TiffEncoder::new()
            .with_variant(Variant::Big)
            .encode_image(
                ImageRef::<Rgb8>::new(
                    &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
                    Dimensions::new(2, 2).unwrap(),
                )
                .unwrap(),
                &mut out,
            )
            .expect("encode");
        // Magic 43, the fixed offset-size 8, and a 16-byte header (first IFD at offset >= 16).
        let gamut_ifd::Header {
            order,
            variant,
            first_ifd: first,
        } = gamut_ifd::read_header(&out).expect("header");
        assert_eq!(order, ByteOrder::LittleEndian);
        assert_eq!(variant, Variant::Big);
        assert_eq!(out[2], 0x2b);
        assert!(first >= 16);
    }

    #[test]
    fn with_deflate_level_sets_the_level_and_keeps_other_builder_state() {
        assert_eq!(TiffEncoder::new().deflate_level, Level::Default);
        let enc = TiffEncoder::new()
            .with_compression(Compression::Deflate)
            .with_deflate_level(Level::Store);
        assert_eq!(enc.deflate_level, Level::Store);
        // A reset to `Default::default()` would clear the compression; the real setter must not.
        assert_eq!(enc.compression, Compression::Deflate);
    }

    /// `compress_bytes` hands the configured level to the Deflate strips: `Store` writes a larger
    /// file than `Best`, both decode to the same pixels, the default level writes the bytes an
    /// encoder that never heard of the knob writes, and another compression ignores it.
    #[test]
    fn the_deflate_level_reaches_the_strips_and_only_the_deflate_strips() {
        use gamut_core::{DecodeImage, ImageBuf};

        let pixels: Vec<u8> = (0..32 * 8 * 3u32).map(|i| (i * 7 % 251) as u8).collect();
        let encode = |encoder: TiffEncoder| {
            let mut out = Vec::new();
            encoder
                .encode_image(
                    ImageRef::<Rgb8>::new(&pixels, Dimensions::new(32, 8).unwrap()).unwrap(),
                    &mut out,
                )
                .expect("encode");
            out
        };
        let deflate = TiffEncoder::new().with_compression(Compression::Deflate);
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
        for tiff in [&store, &best] {
            let decoded: ImageBuf<Rgb8> = crate::TiffDecoder::new().decode_image(tiff).unwrap();
            assert_eq!(decoded.as_samples(), &pixels[..]);
        }
        let lzw = TiffEncoder::new().with_compression(Compression::Lzw);
        assert_eq!(
            encode(lzw.clone().with_deflate_level(Level::Store)),
            encode(lzw)
        );
    }
}

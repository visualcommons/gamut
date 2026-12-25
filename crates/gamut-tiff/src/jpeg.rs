//! JPEG-in-TIFF (`Compression = 7`, TIFF Technical Note 2): each strip or tile is a complete JPEG
//! datastream, or an abbreviated one whose tables the `JPEGTables` field holds.
//!
//! The coding is [`gamut_jpeg`]'s; this module holds what the TIFF side decides: which stored
//! layouts JPEG carries, which colour space the components are in (the page's
//! `PhotometricInterpretation` states it, never the stream's own markers), and that a stream fills
//! the strip or tile it sits in. The reading follows libtiff's `tif_jpeg.c`, the crate's oracle.

use gamut_core::{DecodeLimits, Dimensions, Error, Gray8, ImageRef, Result, Rgb8};
use gamut_ifd::{Ifd, Value};
use gamut_jpeg::{ChromaSubsampling, JpegColorInterpretation, JpegDecoder, JpegEncoder};

use crate::ifd::PhotometricInterpretation;
use crate::tags;

/// `ReferenceBlackWhite` (532) for full-range YCbCr, the range JPEG codes: written because the
/// field's default describes no YCbCr image (TIFF Technical Note 2).
const FULL_RANGE_YCBCR: [(u32, u32); 6] =
    [(0, 1), (255, 1), (128, 1), (255, 1), (128, 1), (255, 1)];

/// The extent and samples per pixel of one strip or tile.
#[derive(Clone, Copy)]
pub(crate) struct Block {
    pub columns: usize,
    pub rows: usize,
    pub spp: usize,
    /// Whether a stream with more rows than `rows` is cropped rather than refused: the page's last
    /// strip, which some writers pad to the full `RowsPerStrip`, as libtiff reads it.
    pub croppable: bool,
}

/// Decodes the strips or tiles of one JPEG page.
pub(crate) struct Reader {
    decoder: JpegDecoder,
    limits: DecodeLimits,
}

impl Reader {
    /// A reader for the page `ifd` describes, whose samples are converted from YCbCr to RGB when
    /// `ycbcr` and handed over as coded otherwise.
    ///
    /// # Errors
    ///
    /// Returns [`JpegDecoder::with_tables`]'s error for a malformed `JPEGTables` field, or an
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for one that is not a
    /// byte string.
    pub(crate) fn new(ifd: &Ifd, ycbcr: bool, limits: DecodeLimits) -> Result<Self> {
        let decoder = JpegDecoder::new().with_color_interpretation(if ycbcr {
            JpegColorInterpretation::Ycbcr
        } else {
            JpegColorInterpretation::Stored
        });
        let decoder = match ifd.get(tags::JPEG_TABLES) {
            None => decoder,
            Some(Value::Undefined(tables) | Value::Byte(tables)) => decoder.with_tables(tables)?,
            Some(_) => {
                return Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "TIFF: JPEGTables is not a byte string",
                ));
            }
        };
        Ok(Self { decoder, limits })
    }

    /// Decodes one strip or tile to `block`'s interleaved 8-bit samples.
    ///
    /// The stream's frame header is checked against `block` before anything is decoded, so what a
    /// block may make the JPEG decoder allocate is what the page's own tags already claimed, save
    /// for a croppable strip, which the page's limits bound.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for a
    /// stream whose size or component count is not the block's, and otherwise
    /// [`JpegDecoder::decode_native`]'s.
    pub(crate) fn decode(&self, stream: &[u8], block: Block) -> Result<Vec<u8>> {
        let mismatch = || {
            Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "TIFF: JPEG stream does not match its strip or tile",
            )
        };
        let fits = |height: u32| {
            let height = height as usize;
            height == block.rows || (block.croppable && height > block.rows)
        };
        let info = self.decoder.info(stream)?;
        if info.width as usize != block.columns
            || usize::from(info.components) != block.spp
            || !info.height.is_none_or(fits)
        {
            return Err(mismatch());
        }
        let decoded = self
            .decoder
            .clone()
            .with_limits(self.limits)
            .decode_native(stream)?;
        // A height the header deferred to a DNL segment is known only now.
        if !fits(decoded.height()) {
            return Err(mismatch());
        }
        let mut samples = decoded.into_samples();
        samples.truncate(block.columns * block.rows * block.spp);
        Ok(samples)
    }
}

/// Encodes the strips or tiles of one JPEG page.
pub(crate) struct Writer {
    encoder: JpegEncoder,
    colour: bool,
    fields: Vec<(u16, Value)>,
}

impl Writer {
    /// A writer for blocks of `spp` samples of `bits` bits under `photometric`: 8-bit grey (one
    /// plane of a page stored as separate planes included), or chunky 8-bit RGB, which is coded as
    /// YCbCr.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error for any
    /// other layout, and for 4:4:0 on a colour page.
    pub(crate) fn new(
        spp: usize,
        bits: u16,
        photometric: PhotometricInterpretation,
        quality: u8,
        subsampling: ChromaSubsampling,
    ) -> Result<Self> {
        let unsupported = |message| Err(Error::unsupported(env!("CARGO_PKG_NAME"), message));
        if bits != 8 {
            return unsupported("TIFF: JPEG compression requires 8-bit samples");
        }
        if photometric == PhotometricInterpretation::Palette {
            return unsupported("TIFF: JPEG compression cannot code palette indices");
        }
        let encoder = JpegEncoder::new()
            .with_quality(quality)
            .with_subsampling(subsampling);
        let mut fields = Vec::new();
        let colour = match spp {
            1 => false,
            3 => true,
            _ => {
                return unsupported(
                    "TIFF: JPEG compression of chunky alpha or CMYK samples not supported (store \
                     separate planes)",
                );
            }
        };
        let tables = if colour {
            let factors = subsampling.factors();
            if factors.height() > factors.width() {
                // TIFF 6.0 §21: YCbCrSubsampleVert never exceeds YCbCrSubsampleHoriz.
                return unsupported("TIFF: YCbCrSubSampling cannot describe 4:4:0");
            }
            fields.push((
                tags::YCBCR_SUBSAMPLING,
                Value::Short(vec![factors.width() as u16, factors.height() as u16]),
            ));
            fields.push((
                tags::REFERENCE_BLACK_WHITE,
                Value::Rational(FULL_RANGE_YCBCR.to_vec()),
            ));
            encoder.table_specification::<Rgb8>()?
        } else {
            encoder.table_specification::<Gray8>()?
        };
        fields.push((tags::JPEG_TABLES, Value::Undefined(tables)));
        Ok(Self {
            encoder,
            colour,
            fields,
        })
    }

    /// The photometric interpretation the page is written under, where it is not the pixels' own.
    pub(crate) fn photometric(&self) -> Option<PhotometricInterpretation> {
        self.colour.then_some(PhotometricInterpretation::YCbCr)
    }

    /// The fields the page's directory gains.
    pub(crate) fn fields(&self) -> &[(u16, Value)] {
        &self.fields
    }

    /// Encodes one strip or tile of `columns` pixels a row.
    ///
    /// # Errors
    ///
    /// Returns [`JpegEncoder::encode_abbreviated`]'s error, e.g. for a side past JPEG's 65535.
    pub(crate) fn encode(&self, samples: &[u8], columns: usize) -> Result<Vec<u8>> {
        let row = columns * if self.colour { 3 } else { 1 };
        let dims = Dimensions::new(columns as u32, (samples.len() / row) as u32)?;
        let mut out = Vec::new();
        if self.colour {
            self.encoder
                .encode_abbreviated(ImageRef::<Rgb8>::new(samples, dims)?, &mut out)?;
        } else {
            self.encoder
                .encode_abbreviated(ImageRef::<Gray8>::new(samples, dims)?, &mut out)?;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use gamut_core::{EncodeImage, ErrorKind};

    use super::*;

    fn block(columns: usize, rows: usize, spp: usize, croppable: bool) -> Block {
        Block {
            columns,
            rows,
            spp,
            croppable,
        }
    }

    /// A 16×16 grey stream: rows 0..16 of a vertical ramp.
    fn stream() -> Vec<u8> {
        let pixels: Vec<u8> = (0..256).map(|i| (i / 16 * 8) as u8).collect();
        let image = ImageRef::<Gray8>::new(&pixels, Dimensions::new(16, 16).unwrap()).unwrap();
        JpegEncoder::new()
            .with_quality(100)
            .encode_to_vec(image)
            .unwrap()
    }

    fn reader(limits: DecodeLimits) -> Reader {
        Reader::new(&Ifd::new(), false, limits).unwrap()
    }

    /// A stream must be the block's width, component count and height; one taller than a croppable
    /// block loses its extra rows, one shorter is refused even there.
    #[test]
    fn a_stream_must_fill_its_block() {
        let reader = reader(DecodeLimits::new());
        let whole = reader.decode(&stream(), block(16, 16, 1, false)).unwrap();
        assert_eq!(whole.len(), 256);
        let cropped = reader.decode(&stream(), block(16, 5, 1, true)).unwrap();
        assert_eq!(cropped, whole[..80]);
        for bad in [
            block(15, 16, 1, true),
            block(17, 16, 1, true),
            block(16, 16, 3, true),
            block(16, 15, 1, false),
            block(16, 17, 1, false),
            block(16, 17, 1, true),
        ] {
            let error = reader.decode(&stream(), bad).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput);
        }
    }

    /// A height the frame header defers (`Y = 0`) and a DNL segment supplies is held to the block
    /// all the same.
    #[test]
    fn a_deferred_height_must_fill_its_block() {
        let mut deferred = stream();
        let sof = deferred.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        deferred[sof + 5..sof + 7].copy_from_slice(&[0, 0]);
        let eoi = deferred.len() - 2;
        deferred.splice(eoi..eoi, [0xFF, 0xDC, 0, 4, 0, 16]);
        let reader = reader(DecodeLimits::new());
        assert!(reader.decode(&deferred, block(16, 16, 1, false)).is_ok());
        let error = reader
            .decode(&deferred, block(16, 15, 1, false))
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
    }

    /// The page's limits reach the JPEG decoder, which is where a stream taller than the page's
    /// last strip is bounded.
    #[test]
    fn the_pages_limits_bound_a_croppable_stream() {
        let limits = DecodeLimits::new().with_max_height(15);
        let error = reader(limits)
            .decode(&stream(), block(16, 5, 1, true))
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
    }

    /// `JPEGTables` is read as `UNDEFINED` (its type) or `BYTE`, and refused as anything else or
    /// when it is no table stream.
    #[test]
    fn jpeg_tables_must_be_a_table_stream() {
        let tables = JpegEncoder::new().table_specification::<Gray8>().unwrap();
        let with = |value| {
            let mut ifd = Ifd::new();
            ifd.set(tags::JPEG_TABLES, value);
            Reader::new(&ifd, false, DecodeLimits::new())
        };
        assert!(with(Value::Undefined(tables.clone())).is_ok());
        assert!(with(Value::Byte(tables)).is_ok());
        for bad in [
            Value::Short(vec![0xFFD8, 0xFFD9]),
            Value::Undefined(vec![1, 2, 3]),
        ] {
            assert_eq!(with(bad).err().unwrap().kind(), ErrorKind::InvalidInput);
        }
    }

    /// Only 8-bit grey and chunky RGB have a writer, the latter not at 4:4:0.
    #[test]
    fn the_writer_refuses_layouts_jpeg_does_not_carry() {
        use PhotometricInterpretation::{BlackIsZero, Cmyk, Palette, Rgb};
        let new = |spp, bits, photometric, subsampling| {
            Writer::new(spp, bits, photometric, 75, subsampling)
        };
        let cs420 = ChromaSubsampling::Cs420;
        assert!(new(1, 8, BlackIsZero, ChromaSubsampling::Cs440).is_ok());
        for (spp, bits, photometric, subsampling) in [
            (1, 16, BlackIsZero, cs420),
            (1, 1, BlackIsZero, cs420),
            (1, 8, Palette, cs420),
            (2, 8, BlackIsZero, cs420),
            (4, 8, Rgb, cs420),
            (4, 8, Cmyk, cs420),
            (3, 8, Rgb, ChromaSubsampling::Cs440),
        ] {
            let error = new(spp, bits, photometric, subsampling).err().unwrap();
            assert_eq!(error.kind(), ErrorKind::Unsupported, "{spp} {bits}");
        }
    }

    /// A colour page declares what it stores: YCbCr, the sampling its streams use, full range, and
    /// the shared tables; a grey one only the tables.
    #[test]
    fn the_writer_declares_what_it_codes() {
        use PhotometricInterpretation::{BlackIsZero, Rgb, YCbCr};
        for (subsampling, declared) in [
            (ChromaSubsampling::Cs444, [1, 1]),
            (ChromaSubsampling::Cs422, [2, 1]),
            (ChromaSubsampling::Cs420, [2, 2]),
        ] {
            let writer = Writer::new(3, 8, Rgb, 75, subsampling).unwrap();
            assert_eq!(writer.photometric(), Some(YCbCr));
            let tags: Vec<u16> = writer.fields().iter().map(|(tag, _)| *tag).collect();
            assert_eq!(tags, [530, 532, 347]);
            assert_eq!(writer.fields()[0].1, Value::Short(declared.to_vec()));
        }
        let writer = Writer::new(1, 8, BlackIsZero, 75, ChromaSubsampling::Cs420).unwrap();
        assert_eq!(writer.photometric(), None);
        assert_eq!(writer.fields().len(), 1);
        assert_eq!(writer.fields()[0].0, 347);
    }
}

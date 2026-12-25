//! DCT-coded JPEG image data: lossy JPEG (`Compression = 34892`), and the baseline JPEG that
//! `Compression = 7` means on a rendered preview.
//!
//! The coding is [`gamut_jpeg`]'s; this module holds which IFDs carry it and that each stream
//! fills the strip or tile it sits in. Both follow the Adobe DNG SDK (`dng_ifd::IsBaselineJPEG`,
//! `dng_read_image::DecodeLossyJPEG`), the crate's oracle: `Compression = 7` names two codings
//! (DNG 1.7.1, "Compression"), told apart by the photometric interpretation and the bit depth.

use gamut_core::{DecodeLimits, Error, ErrorKind, Result};
use gamut_ifd::Value;
use gamut_jpeg::JpegDecoder;

use super::TrackedIfd;
use crate::tags;
use crate::values::{Compression, PhotometricInterpretation, dng_photometric};

/// Decodes the strips or tiles of one IFD whose JPEG streams are DCT-coded.
#[derive(Debug)]
pub(super) struct Reader {
    decoder: JpegDecoder,
    /// Whether the IFD declares YCbCr, which a decode turns into RGB.
    ycbcr: bool,
}

impl Reader {
    /// The reader for `ifd`'s chunks, or `None` when they are not DCT-coded. `first` is the first
    /// chunk, whose frame header settles a `Compression = 7` IFD of a DCT layout that some writer
    /// stored losslessly (SOF3) all the same.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::Unsupported`] error for lossy JPEG of a depth other than 8 bits,
    /// which DNG does not define, and an [`ErrorKind::InvalidInput`] error for a malformed
    /// `JPEGTables`.
    pub(super) fn for_ifd(
        ifd: &TrackedIfd,
        compression: Compression,
        spp: usize,
        bits: u16,
        first: Option<&[u8]>,
    ) -> Result<Option<Self>> {
        let photometric = ifd
            .get_u32(tags::PHOTOMETRIC_INTERPRETATION)
            .and_then(|code| u16::try_from(code).ok())
            .and_then(dng_photometric);
        let decoder = JpegDecoder::new();
        match compression {
            Compression::LossyJpeg if bits == 8 => {}
            Compression::LossyJpeg => {
                return Err(Error::unsupported(
                    env!("CARGO_PKG_NAME"),
                    "DNG: lossy JPEG image data must be 8-bit",
                ));
            }
            Compression::Jpeg if bits == 8 && is_dct_layout(photometric, spp) => {
                // The JPEG decoder reads every DCT process and calls SOF3 unsupported.
                let lossless = |chunk| {
                    decoder
                        .info(chunk)
                        .is_err_and(|e| e.kind() == ErrorKind::Unsupported)
                };
                if first.is_some_and(lossless) {
                    return Ok(None);
                }
            }
            _ => return Ok(None),
        }
        let decoder = match ifd.get(tags::JPEG_TABLES) {
            None => decoder,
            Some(Value::Undefined(tables) | Value::Byte(tables)) => decoder.with_tables(tables)?,
            Some(_) => {
                return Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "DNG: JPEGTables is not a byte string",
                ));
            }
        };
        Ok(Some(Self {
            decoder,
            ycbcr: photometric == Some(PhotometricInterpretation::YCbCr),
        }))
    }

    /// Whether the decoded samples are RGB where the IFD declares YCbCr.
    pub(super) fn converts_ycbcr(&self) -> bool {
        self.ycbcr
    }

    /// Decodes one chunk to its `cols * rows * spp` interleaved samples.
    ///
    /// The frame header is held to the chunk's geometry before anything is decoded, so a stream
    /// makes the JPEG decoder allocate no more than the IFD's own tags claimed, which `limits`
    /// already admitted. The colour transform is the one the stream declares, by libjpeg's rules,
    /// which are what the SDK leaves in place.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`] error for a stream whose size or component count is
    /// not the chunk's, and otherwise [`JpegDecoder::decode_native`]'s.
    pub(super) fn decode(
        &self,
        stream: &[u8],
        limits: DecodeLimits,
        (cols, rows, spp): (usize, usize, usize),
    ) -> Result<Vec<u16>> {
        let mismatch = || {
            Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "DNG: JPEG stream does not match its strip or tile",
            )
        };
        let info = self.decoder.info(stream)?;
        if info.width as usize != cols
            || usize::from(info.components) != spp
            || info.height.is_some_and(|height| height as usize != rows)
        {
            return Err(mismatch());
        }
        let decoded = self
            .decoder
            .clone()
            .with_limits(limits)
            .decode_native(stream)?;
        // A height the header deferred to a DNL segment is known only now.
        if decoded.height() as usize != rows {
            return Err(mismatch());
        }
        Ok(decoded.samples().iter().map(|&s| u16::from(s)).collect())
    }
}

/// Whether a `Compression = 7` IFD of 8-bit samples holds baseline JPEG rather than lossless:
/// `dng_ifd::IsBaselineJPEG`'s layouts, which are the rendered ones. A raw image (`CFA` or
/// `LinearRaw`) is never among them.
fn is_dct_layout(photometric: Option<PhotometricInterpretation>, spp: usize) -> bool {
    use PhotometricInterpretation as P;
    matches!(
        (photometric, spp),
        (Some(P::BlackIsZero), 1) | (Some(P::YCbCr), 3) | (Some(P::Rgb), 3 | 4)
    )
}

#[cfg(test)]
mod tests {
    use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
    use gamut_ifd::Ifd;
    use gamut_jpeg::JpegEncoder;

    use super::*;

    /// Each alternative on its own, and the raw photometries, which `Compression = 7` codes
    /// losslessly.
    #[test]
    fn only_rendered_layouts_are_dct_under_compression_7() {
        use PhotometricInterpretation as P;
        for (photometric, spp) in [(P::BlackIsZero, 1), (P::YCbCr, 3), (P::Rgb, 3), (P::Rgb, 4)] {
            assert!(is_dct_layout(Some(photometric), spp), "{photometric:?}");
        }
        for (photometric, spp) in [
            (P::BlackIsZero, 3),
            (P::YCbCr, 1),
            (P::Rgb, 1),
            (P::Cfa, 1),
            (P::LinearRaw, 3),
        ] {
            assert!(!is_dct_layout(Some(photometric), spp), "{photometric:?}");
        }
        assert!(!is_dct_layout(None, 3));
    }

    fn stream(columns: u32, rows: u32) -> Vec<u8> {
        let samples = vec![90u8; (columns * rows * 3) as usize];
        let image = ImageRef::<Rgb8>::new(&samples, Dimensions::new(columns, rows).unwrap());
        JpegEncoder::new().encode_to_vec(image.unwrap()).unwrap()
    }

    fn reader(
        photometric: PhotometricInterpretation,
        compression: Compression,
        bits: u16,
        first: &[u8],
    ) -> Result<Option<Reader>> {
        let mut ifd = Ifd::new();
        ifd.set(
            tags::PHOTOMETRIC_INTERPRETATION,
            Value::Short(vec![photometric.into()]),
        );
        Reader::for_ifd(&TrackedIfd::new(&ifd), compression, 3, bits, Some(first))
    }

    #[test]
    fn the_compression_layout_depth_and_frame_choose_the_coding() {
        use PhotometricInterpretation as P;
        let dct = stream(4, 2);
        let sof3 = gamut_jpeg::lossless::LosslessEncoder::new()
            .encode(&[9; 24], 4, 2, 3, 8)
            .unwrap();
        let is_dct = |photometric, compression, bits, first: &[u8]| {
            reader(photometric, compression, bits, first)
                .unwrap()
                .is_some()
        };
        assert!(is_dct(P::YCbCr, Compression::Jpeg, 8, &dct));
        assert!(is_dct(P::LinearRaw, Compression::LossyJpeg, 8, &dct));
        assert!(!is_dct(P::LinearRaw, Compression::Jpeg, 8, &dct));
        assert!(!is_dct(P::Rgb, Compression::Jpeg, 16, &dct));
        assert!(!is_dct(P::Rgb, Compression::Jpeg, 8, &sof3));
        assert!(!is_dct(P::YCbCr, Compression::None, 8, &dct));
        let error = reader(P::LinearRaw, Compression::LossyJpeg, 16, &dct).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
    }

    #[test]
    fn a_stream_must_have_its_chunks_size_and_components() {
        let stream = stream(4, 2);
        let photometric = PhotometricInterpretation::LinearRaw;
        let reader = reader(photometric, Compression::LossyJpeg, 8, &stream)
            .unwrap()
            .unwrap();
        let decode = |shape| reader.decode(&stream, DecodeLimits::new(), shape);
        assert_eq!(decode((4, 2, 3)).unwrap(), vec![90; 24]);
        for shape in [(5, 2, 3), (4, 1, 3), (4, 3, 3), (4, 2, 1)] {
            let error = decode(shape).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput, "{shape:?}");
        }
        let narrow = DecodeLimits::new().with_max_width(3);
        let error = reader.decode(&stream, narrow, (4, 2, 3)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
    }

    #[test]
    fn jpeg_tables_that_are_no_byte_string_are_malformed() {
        let mut ifd = Ifd::new();
        ifd.set(tags::JPEG_TABLES, Value::Short(vec![1]));
        let ifd = TrackedIfd::new(&ifd);
        let error = Reader::for_ifd(&ifd, Compression::LossyJpeg, 1, 8, None).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
    }
}

//! The abbreviated formats (T.81 §B.4, §B.5): an image datastream that leaves out tables, and the
//! table-specification datastream that carries them.
//!
//! A container that stores one image as many small JPEG datastreams writes the tables once. TIFF
//! Technical Note 2 does it with the `JPEGTables` field (347), which DNG inherits: the field holds
//! a §B.5 stream, SOI, DQT and DHT segments, EOI, and every strip or tile a §B.4 stream that may
//! omit whatever the field defines. [`JpegDecoder::with_tables`] reads that pair, and
//! [`JpegEncoder::table_specification`] with [`JpegEncoder::encode_abbreviated`] writes it.

use gamut_core::{Dimensions, EncodeImage, Error, ImageBuf, ImageRef, Pixel, Result};

use crate::JpegEncoder;
use crate::decoder::{expect_soi, read_marker, read_segment};
use crate::marker::code;
use crate::syntax::{Tables, parse_dht, parse_dqt, parse_dri};
#[cfg(doc)]
use crate::{JpegColorMode, JpegDecoder, Process};

/// Parses an abbreviated table-specification datastream (§B.5): SOI, any run of tables and
/// miscellaneous segments (§B.2.4), EOI. APPn and COM segments are skipped; bytes past EOI are
/// ignored, as a TIFF field may be padded.
///
/// # Errors
///
/// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) for a malformed stream or one
/// holding a frame or scan header, and
/// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) for arithmetic-coding
/// conditioning (DAC).
pub(crate) fn parse_tables(data: &[u8]) -> Result<Tables> {
    expect_soi(data)?;
    let mut tables = Tables::default();
    let mut pos = 2;
    loop {
        let (marker, after) = read_marker(data, pos)?;
        if marker == code::EOI_CODE {
            return Ok(tables);
        }
        if marker == code::DAC {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "JPEG: arithmetic coding not supported",
            ));
        }
        if !matches!(
            marker,
            code::DQT | code::DHT | code::DRI | code::APP0..=0xEF | 0xFE
        ) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: a table-specification stream may hold only tables and miscellaneous segments",
            )
            .with_byte_offset(pos as u64));
        }
        let (payload, next) = read_segment(data, after)?;
        match marker {
            code::DQT => parse_dqt(payload, &mut tables)?,
            code::DHT => parse_dht(payload, &mut tables)?,
            code::DRI => tables.restart_interval = parse_dri(payload)?,
            _ => {}
        }
        pos = next;
    }
}

/// The two halves an interchange stream splits into: its table segments and everything else that
/// is needed to decode it.
struct Split {
    /// SOI, the DQT and DHT segments, EOI (§B.5).
    tables: Vec<u8>,
    /// SOI, the frame from its header on without DHT segments, EOI (§B.4).
    image: Vec<u8>,
}

/// Splits a single-scan interchange stream this crate's encoder wrote, dropping its APPn segments.
fn split(stream: &[u8]) -> Result<Split> {
    let soi = [0xFF, code::SOI];
    let mut split = Split {
        tables: soi.to_vec(),
        image: soi.to_vec(),
    };
    expect_soi(stream)?;
    let mut pos = 2;
    loop {
        let (marker, after) = read_marker(stream, pos)?;
        if marker == code::SOS {
            break;
        }
        let (_, next) = read_segment(stream, after)?;
        match marker {
            code::DQT | code::DHT => split.tables.extend_from_slice(&stream[pos..next]),
            code::APP0..=0xEF => {}
            _ => split.image.extend_from_slice(&stream[pos..next]),
        }
        pos = next;
    }
    split.tables.extend_from_slice(&[0xFF, code::EOI]);
    split.image.extend_from_slice(&stream[pos..]);
    Ok(split)
}

impl JpegEncoder {
    /// The abbreviated table-specification datastream (T.81 §B.5) for images of pixel type `P`:
    /// SOI, the quantization and Huffman tables this configuration codes with, EOI. It is the
    /// value of a TIFF or DNG `JPEGTables` field (TIFF Technical Note 2) whose strips or tiles
    /// [`encode_abbreviated`](Self::encode_abbreviated) writes.
    ///
    /// The tables follow from the configuration alone, never from an image, so one stream serves
    /// every abbreviated image the same encoder writes for `P`.
    ///
    /// ```
    /// use gamut_core::{DecodeImage, Dimensions, Gray8, ImageBuf, ImageRef};
    /// use gamut_jpeg::{JpegDecoder, JpegEncoder};
    ///
    /// let encoder = JpegEncoder::new().with_quality(90);
    /// let tables = encoder.table_specification::<Gray8>()?;
    /// let pixels = [128u8; 64];
    /// let mut strip = Vec::new();
    /// encoder.encode_abbreviated(
    ///     ImageRef::<Gray8>::new(&pixels, Dimensions::new(8, 8)?)?,
    ///     &mut strip,
    /// )?;
    ///
    /// let image: ImageBuf<Gray8> = JpegDecoder::new().with_tables(&tables)?.decode_image(&strip)?;
    /// assert_eq!(image.as_samples(), &pixels);
    /// # Ok::<(), gamut_core::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// As [`encode_abbreviated`](Self::encode_abbreviated).
    pub fn table_specification<P: Pixel>(&self) -> Result<Vec<u8>>
    where
        Self: EncodeImage<P>,
    {
        let probe = ImageBuf::<P>::zeroed(Dimensions::new(1, 1)?)?;
        Ok(self.split_encode(probe.as_ref())?.tables)
    }

    /// Encodes `image` as an abbreviated image datastream (T.81 §B.4), appending it to `out` and
    /// returning its length: the stream [`encode_image`](EncodeImage::encode_image) writes less
    /// its quantization and Huffman tables, which
    /// [`table_specification`](Self::table_specification) returns, and less its APPn segments
    /// (JFIF APP0 and any configured metadata), which TIFF Technical Note 2 advises against inside
    /// a TIFF. Only a decoder given those tables can read it, and the colour space of its
    /// components is the container's to state.
    ///
    /// Pushed backends are not consulted: their tables are their own, so a shared table stream
    /// could not describe them.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) unless the process is
    /// [`Process::Baseline`], the one whose Huffman tables are fixed rather than fitted to each
    /// image, and the colour mode [`JpegColorMode::Ycbcr`]; otherwise as
    /// [`encode_image`](EncodeImage::encode_image).
    pub fn encode_abbreviated<P: Pixel>(
        &self,
        image: ImageRef<'_, P>,
        out: &mut Vec<u8>,
    ) -> Result<usize>
    where
        Self: EncodeImage<P>,
    {
        let image = self.split_encode(image)?.image;
        out.extend_from_slice(&image);
        Ok(image.len())
    }

    /// Encodes `image` with the built-in encoder and splits the result.
    fn split_encode<P: Pixel>(&self, image: ImageRef<'_, P>) -> Result<Split>
    where
        Self: EncodeImage<P>,
    {
        if !self.has_fixed_tables() {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "JPEG: abbreviated streams need the baseline process and the YCbCr colour mode",
            ));
        }
        split(&self.without_backends().encode_to_vec(image)?)
    }
}

#[cfg(test)]
mod tests {
    use gamut_core::{DecodeImage, ErrorKind, Gray8, Rgb8};

    use super::*;
    use crate::{
        DecodedJpeg, JpegCodestreamDecoder, JpegCodestreamEncoder, JpegColorInterpretation,
        JpegColorMode, JpegDecoder, JpegEncodeRequest, JpegStreamInfo, Process, ProgressiveScript,
        RasterRef,
    };

    /// The marker codes of `stream`, SOI first and up to (not past) the first scan's data.
    fn markers(stream: &[u8]) -> Vec<u8> {
        expect_soi(stream).unwrap();
        let mut codes = vec![code::SOI];
        let mut pos = 2;
        loop {
            let (marker, after) = read_marker(stream, pos).unwrap();
            codes.push(marker);
            if matches!(marker, code::SOS | code::EOI) {
                return codes;
            }
            pos = read_segment(stream, after).unwrap().1;
        }
    }

    fn rgb_ramp(w: u32, h: u32) -> ImageBuf<Rgb8> {
        let samples = (0..w * h * 3).map(|i| (i * 7 % 256) as u8).collect();
        ImageBuf::new(samples, Dimensions::new(w, h).unwrap()).unwrap()
    }

    /// Each half holds exactly its own segments: the tables stream only DQT and DHT, the image
    /// stream neither of them nor any APPn, while a configured restart interval stays with the
    /// image it applies to.
    #[test]
    fn split_puts_each_segment_in_its_own_stream() {
        let encoder = JpegEncoder::new()
            .with_restart_interval(1)
            .with_exif(b"II*\0\x08\0\0\0\0\0")
            .with_icc_profile(b"icc");
        let tables = encoder.table_specification::<Rgb8>().unwrap();
        assert_eq!(
            markers(&tables),
            [code::SOI, code::DQT, code::DHT, code::EOI]
        );
        let mut image = Vec::new();
        let n = encoder
            .encode_abbreviated(rgb_ramp(20, 9).as_ref(), &mut image)
            .unwrap();
        assert_eq!(n, image.len());
        assert_eq!(
            markers(&image),
            [code::SOI, code::SOF0, code::DRI, code::SOS]
        );
        assert_eq!(image[image.len() - 2..], [0xFF, code::EOI]);
    }

    /// The pair decodes to exactly what the interchange stream does, and the image half alone is
    /// refused for want of tables.
    #[test]
    fn an_abbreviated_pair_decodes_as_the_interchange_stream() {
        let encoder = JpegEncoder::new().with_quality(60);
        let source = rgb_ramp(33, 18);
        let whole = encoder.encode_to_vec(source.as_ref()).unwrap();
        let mut image = Vec::new();
        encoder
            .encode_abbreviated(source.as_ref(), &mut image)
            .unwrap();
        let want: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&whole).unwrap();
        let decoder = JpegDecoder::new()
            .with_tables(&encoder.table_specification::<Rgb8>().unwrap())
            .unwrap();
        let got: ImageBuf<Rgb8> = decoder.decode_image(&image).unwrap();
        assert_eq!(got.as_samples(), want.as_samples());
        let bare: Result<ImageBuf<Rgb8>> = JpegDecoder::new().decode_image(&image);
        assert_eq!(bare.unwrap_err().kind(), ErrorKind::InvalidInput);
    }

    /// A stream's own tables replace the ones given ahead of it (§B.2.4: a redefinition
    /// supersedes).
    #[test]
    fn a_streams_own_tables_supersede_the_given_ones() {
        let source = rgb_ramp(16, 16);
        let whole = JpegEncoder::new()
            .with_quality(90)
            .encode_to_vec(source.as_ref())
            .unwrap();
        let other = JpegEncoder::new()
            .with_quality(5)
            .table_specification::<Rgb8>()
            .unwrap();
        let want: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&whole).unwrap();
        let got: ImageBuf<Rgb8> = JpegDecoder::new()
            .with_tables(&other)
            .unwrap()
            .decode_image(&whole)
            .unwrap();
        assert_eq!(got.as_samples(), want.as_samples());
    }

    /// A table stream's restart interval reaches the scan: the stream's own DRI segment moved into
    /// the tables leaves the pair decodable.
    #[test]
    fn a_table_streams_restart_interval_applies() {
        let encoder = JpegEncoder::new().with_restart_interval(1);
        let source = rgb_ramp(48, 16);
        let whole = encoder.encode_to_vec(source.as_ref()).unwrap();
        let mut image = Vec::new();
        encoder
            .encode_abbreviated(source.as_ref(), &mut image)
            .unwrap();
        let dri = [0xFF, code::DRI, 0, 4, 0, 1];
        let at = image.windows(6).position(|w| w == dri).unwrap();
        image.drain(at..at + 6);
        let mut tables = encoder.table_specification::<Rgb8>().unwrap();
        let end = tables.len() - 2;
        tables.splice(end..end, dri);
        let want: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&whole).unwrap();
        let got: ImageBuf<Rgb8> = JpegDecoder::new()
            .with_tables(&tables)
            .unwrap()
            .decode_image(&image)
            .unwrap();
        assert_eq!(got.as_samples(), want.as_samples());
    }

    /// A table stream holds tables and miscellaneous segments only: APPn and COM are skipped, a
    /// frame header or a missing EOI is malformed, arithmetic conditioning unsupported.
    #[test]
    fn parse_tables_admits_only_table_and_miscellaneous_segments() {
        let app_and_com = [
            0xFF, 0xD8, 0xFF, 0xE0, 0, 3, 9, 0xFF, 0xEF, 0, 2, 0xFF, 0xFE, 0, 2, 0xFF, 0xD9, 0,
        ];
        assert!(parse_tables(&app_and_com).is_ok());
        for (bad, kind) in [
            (
                &[0xFF, 0xD8, 0xFF, 0xC0, 0, 2, 0xFF, 0xD9][..],
                ErrorKind::InvalidInput,
            ),
            (
                &[0xFF, 0xD8, 0xFF, 0xDA, 0, 2, 0xFF, 0xD9],
                ErrorKind::InvalidInput,
            ),
            (
                &[0xFF, 0xD8, 0xFF, 0xD8, 0xFF, 0xD9],
                ErrorKind::InvalidInput,
            ),
            (&[0xFF, 0xD8], ErrorKind::InvalidInput),
            (&[], ErrorKind::InvalidInput),
            (
                &[0xFF, 0xD8, 0xFF, 0xCC, 0, 2, 0xFF, 0xD9],
                ErrorKind::Unsupported,
            ),
        ] {
            assert_eq!(parse_tables(bad).unwrap_err().kind(), kind, "{bad:02X?}");
        }
    }

    /// A backend that must never be asked.
    struct Unconsulted;

    impl JpegCodestreamDecoder for Unconsulted {
        fn supports(&mut self, _: &JpegStreamInfo) -> bool {
            panic!("a decode backend was consulted")
        }
        fn decode(&mut self, _: &JpegStreamInfo, _: &[u8]) -> Result<DecodedJpeg> {
            unreachable!()
        }
    }

    impl JpegCodestreamEncoder for Unconsulted {
        fn supports(&mut self, _: &JpegEncodeRequest) -> bool {
            panic!("an encode backend was consulted")
        }
        fn encode(&mut self, _: &JpegEncodeRequest, _: &RasterRef<'_>) -> Result<Vec<u8>> {
            unreachable!()
        }
    }

    /// The seam carries an interchange stream and no colour hint, so neither an abbreviated
    /// encode nor a decode given tables or a colour interpretation reaches a pushed backend.
    #[test]
    fn backends_are_not_consulted_for_what_the_seam_cannot_carry() {
        let encoder = JpegEncoder::new().with_backend(Unconsulted);
        let tables = encoder.table_specification::<Rgb8>().unwrap();
        let mut image = Vec::new();
        encoder
            .encode_abbreviated(rgb_ramp(8, 8).as_ref(), &mut image)
            .unwrap();
        let given_tables = JpegDecoder::new()
            .with_backend(Unconsulted)
            .with_tables(&tables)
            .unwrap();
        assert!(given_tables.decode_native(&image).is_ok());
        let whole = JpegEncoder::new()
            .encode_to_vec(rgb_ramp(8, 8).as_ref())
            .unwrap();
        let given_color = JpegDecoder::new()
            .with_backend(Unconsulted)
            .with_color_interpretation(JpegColorInterpretation::Ycbcr);
        assert!(given_color.decode_native(&whole).is_ok());
    }

    /// Only a configuration whose tables are independent of the image can share them.
    #[test]
    fn abbreviated_encoding_refuses_fitted_tables_and_xyb() {
        for encoder in [
            JpegEncoder::new().with_process(Process::Optimized),
            JpegEncoder::new().with_process(Process::Progressive(ProgressiveScript::Libjpeg)),
            JpegEncoder::new().with_color_mode(JpegColorMode::Xyb),
        ] {
            let err = encoder.table_specification::<Rgb8>().unwrap_err();
            assert_eq!(err.kind(), ErrorKind::Unsupported);
        }
    }

    /// The colour interpretation overrides what the stream's markers and component ids say: a
    /// JFIF stream read as `Stored` hands back its YCbCr samples, and the `RGB`-id stream of the
    /// XYB mode read as `Ycbcr` is transformed.
    #[test]
    fn color_interpretation_overrides_the_streams_own_hints() {
        // A flat mid-grey-free colour, so the coded planes are flat and exact at quality 100.
        let flat: Vec<u8> = [200u8, 30, 60].repeat(64);
        let image = ImageRef::<Rgb8>::new(&flat, Dimensions::new(8, 8).unwrap()).unwrap();
        let jfif = JpegEncoder::new()
            .with_quality(100)
            .encode_to_vec(image)
            .unwrap();
        let native = |interpretation, stream: &[u8]| {
            JpegDecoder::new()
                .with_color_interpretation(interpretation)
                .decode_native(stream)
                .unwrap()
                .into_samples()
        };
        let stored = native(JpegColorInterpretation::Stored, &jfif);
        let (y, cb, cr) =
            gamut_color::bt601_rgb_to_ycbcr(200, 30, 60, gamut_color::ColorRange::Full);
        assert_eq!(stored[..3], [y, cb, cr]);
        assert_eq!(
            native(JpegColorInterpretation::Declared, &jfif),
            native(JpegColorInterpretation::Ycbcr, &jfif)
        );
        let rgb_ids = JpegEncoder::new()
            .with_color_mode(JpegColorMode::Xyb)
            .encode_to_vec(image)
            .unwrap();
        assert_eq!(
            native(JpegColorInterpretation::Declared, &rgb_ids),
            native(JpegColorInterpretation::Stored, &rgb_ids)
        );
        assert_ne!(
            native(JpegColorInterpretation::Declared, &rgb_ids),
            native(JpegColorInterpretation::Ycbcr, &rgb_ids)
        );
    }

    /// `decode_native` reports the stream's own layout, where a typed decode would convert it.
    #[test]
    fn decode_native_keeps_the_component_count() {
        let gray = [7u8; 15];
        let image = ImageRef::<Gray8>::new(&gray, Dimensions::new(5, 3).unwrap()).unwrap();
        let stream = JpegEncoder::new().encode_to_vec(image).unwrap();
        let native = JpegDecoder::new().decode_native(&stream).unwrap();
        assert_eq!((native.width(), native.height()), (5, 3));
        assert_eq!(native.format(), gamut_core::PixelFormat::Gray8);
        assert_eq!(native.samples().len(), 15);
    }
}

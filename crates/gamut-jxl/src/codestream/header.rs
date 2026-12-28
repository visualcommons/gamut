//! The codestream's image header and table of contents (ISO/IEC 18181-1, D and F).

use gamut_bitstream::jxl::BitWriter;
use gamut_color::RgbGamut;
use gamut_core::{ColorModel, Dimensions, Error, Orientation, Result};

use crate::backend::JxlEncodeRequest;
use crate::config::{ADOBE_RGB_GAMMA, ColorSpec};

/// The classes of an enumerated header field.
const ENUM: [(u32, u32); 4] = [(0, 0), (0, 1), (4, 2), (6, 18)];
/// The classes of an image dimension, less one.
const DIMENSION: [(u32, u32); 4] = [(9, 0), (13, 0), (18, 0), (30, 0)];
/// The classes of a chromaticity coordinate.
const COORDINATE: [(u32, u32); 4] = [(19, 0), (19, 524_288), (20, 1_048_576), (21, 2_097_152)];
/// The primaries that are stated by their coordinates.
const CUSTOM_PRIMARIES: u32 = 2;
/// The classes of a table-of-contents entry.
const SECTION: [(u32, u32); 4] = [(10, 0), (14, 1024), (22, 17_408), (30, 4_211_712)];
/// The largest size a table-of-contents entry can state.
const MAX_SECTION: u32 = 4_211_712 + (1 << 30) - 1;

/// The largest side JPEG XL can state.
const MAX_SIDE: u32 = 1 << 30;

/// The signature and the image header, which open a codestream: the size, the bit depth, the colour
/// encoding and the orientation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageHeader {
    /// The image's dimensions, each at most [`MAX_SIDE`].
    pub(crate) dimensions: Dimensions,
    /// The coded bit depth of every channel, 1 to 16.
    pub(crate) bit_depth: u32,
    /// Whether the samples are grey rather than RGB.
    pub(crate) gray: bool,
    /// Whether an alpha channel follows the colour ones.
    pub(crate) alpha: bool,
    /// The colour encoding to signal.
    pub(crate) color: ColorSpec,
    /// The display orientation to signal.
    pub(crate) orientation: Orientation,
    /// Whether the frames are coded in XYB.
    pub(crate) xyb: bool,
}

impl ImageHeader {
    /// The header of the image `request` describes, coded in its own colour encoding.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if a side exceeds
    /// the 2^30 the format can state, and an
    /// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) one for an ICC profile, which
    /// this header cannot carry.
    pub fn new(request: &JxlEncodeRequest<'_>) -> Result<Self> {
        if request.icc_profile().is_some() {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "JXL: this image header carries no ICC profile",
            ));
        }
        let model = request.pixel_format().color_model();
        Self {
            dimensions: request.dimensions(),
            bit_depth: request.coded_bit_depth(),
            gray: matches!(model, ColorModel::Gray | ColorModel::GrayAlpha),
            alpha: matches!(model, ColorModel::GrayAlpha | ColorModel::Rgba),
            color: request.color(),
            orientation: request.orientation(),
            xyb: false,
        }
        .validated()
    }

    /// Refuses a side the format cannot state.
    fn validated(self) -> Result<Self> {
        if self.dimensions.width().max(self.dimensions.height()) > MAX_SIDE {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: a side exceeds the format's limit of 2^30",
            ));
        }
        Ok(self)
    }

    /// States that the frames are coded in XYB, as lossy ones are. The colour encoding is then the
    /// one a decoder is asked to convert to.
    #[must_use]
    pub const fn with_xyb(mut self, xyb: bool) -> Self {
        self.xyb = xyb;
        self
    }

    /// The header's bytes. A frame starts right after them.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = BitWriter::default();
        self.write(&mut w);
        w.finish()
    }

    /// Writes the signature and the image header.
    fn write(&self, w: &mut BitWriter) {
        w.put(0x0AFF, 16);

        // The size: not a multiple of 8, then the height, no fixed aspect ratio, the width.
        w.put(0, 1);
        w.put_u32(self.dimensions.height() - 1, DIMENSION);
        w.put(0, 3);
        w.put_u32(self.dimensions.width() - 1, DIMENSION);

        // The metadata: not all default.
        w.put(0, 1);
        // With the extra fields: orientation and tone mapping.
        w.put(1, 1);
        w.put(u32::from(self.orientation.exif_value()) - 1, 3);
        // No intrinsic size, preview or animation.
        w.put(0, 3);
        self.write_bit_depth(w);
        // Whether 16-bit buffers hold every value a Modular decoder computes, which the reference
        // encoder promises up to 12 bits; the colour channels of an XYB image are not Modular.
        let modular_samples = self.alpha || !self.xyb;
        w.put(u32::from(self.bit_depth <= 12 || !modular_samples), 1);
        // The number of extra channels, 0 or 1.
        w.put(u32::from(self.alpha), 2);
        if self.alpha {
            // Not all default; an alpha channel.
            w.put(0, 1);
            w.put_u32(0, ENUM);
            self.write_bit_depth(w);
            // Full resolution, unnamed, not premultiplied.
            w.put(0, 5);
        }
        w.put(u32::from(self.xyb), 1);
        self.write_color(w);
        // No extensions, and the default transform data.
        w.put(0, 2);
        w.put(1, 1);
    }

    /// Writes an integer bit depth.
    fn write_bit_depth(&self, w: &mut BitWriter) {
        w.put(0, 1);
        // The class that states any depth, rather than the short ones for 8, 10 and 12.
        w.put(3, 2);
        w.put(self.bit_depth - 1, 6);
    }

    /// Writes the colour encoding and the tone mapping that goes with it.
    ///
    /// The peak luminance of PQ (10 000 nits) and the nominal one of HLG (1000) are what libjxl
    /// states for them, as binary16; the other encodings keep the default.
    fn write_color(&self, w: &mut BitWriter) {
        let (primaries, transfer, peak) = match self.color {
            ColorSpec::Srgb => (1, Some(13), None),
            ColorSpec::LinearSrgb => (1, Some(8), None),
            ColorSpec::Pq => (9, Some(16), Some(0x70E2)),
            ColorSpec::Hlg => (9, Some(18), Some(0x63D0)),
            ColorSpec::DisplayP3 => (11, Some(13), None),
            // No code for the transfer function: a gamma.
            ColorSpec::AdobeRgb => (CUSTOM_PRIMARIES, None, None),
        };
        // Not all default, and no ICC profile.
        w.put(0, 2);
        w.put_u32(u32::from(self.gray), ENUM);
        // The D65 white point.
        w.put_u32(1, ENUM);
        if !self.gray {
            w.put_u32(primaries, ENUM);
            if primaries == CUSTOM_PRIMARIES {
                let primaries = RgbGamut::AdobeRgb.chromaticities().primaries;
                for coordinate in primaries.into_iter().flatten() {
                    // In millionths, as a signed number: an even code is a positive one.
                    w.put_u32((coordinate * 2e6).round() as u32, COORDINATE);
                }
            }
        }
        match transfer {
            Some(transfer) => {
                w.put(0, 1);
                w.put_u32(transfer, ENUM);
            }
            // A gamma, in steps of 1e-7. Rounded in single precision, as libjxl does, so that both
            // state the same number.
            None => {
                w.put(1, 1);
                w.put(((ADOBE_RGB_GAMMA * 1e7) as f32).round() as u32, 24);
            }
        }
        // Relative colorimetric intent.
        w.put_u32(1, ENUM);

        match peak {
            None => w.put(1, 1),
            Some(peak) => {
                w.put(0, 1);
                w.put(peak, 16);
                // No black level, and no linear range.
                w.put(0, 16);
                w.put(0, 17);
            }
        }
    }
}

/// The table of contents of a frame whose sections have the given sizes in bytes, in order.
///
/// It goes after the frame header, a zero bit (the sections are not permuted) and the padding to a
/// byte boundary; the sections follow it.
///
/// # Errors
///
/// An [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if a section is longer
/// than the format can state, a little over 1 GiB.
pub fn table_of_contents(sizes: impl IntoIterator<Item = usize>) -> Result<Vec<u8>> {
    let mut w = BitWriter::default();
    for size in sizes {
        let size = u32::try_from(size)
            .ok()
            .filter(|&size| size <= MAX_SECTION)
            .ok_or_else(|| {
                Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "JXL: a section exceeds the size a table of contents can state",
                )
            })?;
        w.put_u32(size, SECTION);
    }
    Ok(w.finish())
}

#[cfg(test)]
mod limits {
    use gamut_core::{Dimensions, ErrorKind, Orientation, PixelFormat};

    use super::{ImageHeader, table_of_contents};
    use crate::backend::JxlEncodeRequest;
    use crate::config::{ColorSpec, Effort, FrameSettings, ModularMode};

    /// A lossless request for an image of the given format and size.
    fn request(
        format: PixelFormat,
        (width, height): (u32, u32),
        icc_profile: Option<&[u8]>,
    ) -> JxlEncodeRequest<'_> {
        JxlEncodeRequest::new(
            format,
            Dimensions::new(width, height).unwrap(),
            None,
            None,
            Effort::Squirrel,
            ModularMode::Auto,
            FrameSettings::default(),
            10,
            ColorSpec::Pq,
            icc_profile,
            Orientation::Rotate180,
        )
    }

    #[test]
    fn the_header_is_the_requests() {
        for (format, gray, alpha) in [
            (PixelFormat::Gray8, true, false),
            (PixelFormat::GrayAlpha8, true, true),
            (PixelFormat::Rgb16, false, false),
            (PixelFormat::Rgba16, false, true),
        ] {
            let expected = ImageHeader {
                dimensions: Dimensions::new(5, 3).unwrap(),
                bit_depth: 10,
                gray,
                alpha,
                color: ColorSpec::Pq,
                orientation: Orientation::Rotate180,
                xyb: false,
            };
            assert_eq!(
                ImageHeader::new(&request(format, (5, 3), None)).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn what_the_header_cannot_state_is_refused() {
        let new = |size, icc| ImageHeader::new(&request(PixelFormat::Rgb8, size, icc));
        assert!(new((1 << 30, 1 << 30), None).is_ok());
        for size in [((1 << 30) + 1, 1), (1, (1 << 30) + 1)] {
            let error = new(size, None).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput);
            assert_eq!(
                error.static_message(),
                Some("JXL: a side exceeds the format's limit of 2^30")
            );
        }
        assert_eq!(
            new((1, 1), Some(&[1])).unwrap_err().kind(),
            ErrorKind::Unsupported
        );
    }

    #[test]
    fn a_table_of_contents_states_each_size_up_to_the_formats_limit() {
        const MAX: usize = 4_211_712 + (1 << 30) - 1;
        // Class 0 and 10 bits; class 3 and 30 bits.
        assert_eq!(table_of_contents([5]).unwrap(), [5 << 2, 0]);
        assert_eq!(table_of_contents([MAX]).unwrap(), [0xFF; 4]);
        assert_eq!(table_of_contents([]).unwrap(), []);
        for size in [MAX + 1, usize::MAX] {
            assert_eq!(
                table_of_contents([size]).unwrap_err().kind(),
                ErrorKind::InvalidInput
            );
        }
    }
}

#[cfg(all(test, feature = "decode"))]
mod tests {
    use gamut_core::{Dimensions, Orientation};
    use jxl::api::{JxlDecoder, JxlDecoderOptions};

    use super::ImageHeader;
    use crate::config::ColorSpec;

    /// Whether 16-bit buffers are enough: true up to 12 bits, as libjxl writes it. Decoders are free
    /// to ignore it, so it is read from its place in the header.
    #[test]
    fn sixteen_bit_buffers_are_promised_up_to_12_bits() {
        for (bit_depth, promised) in [(8, 1), (12, 1), (13, 0), (16, 0)] {
            let header = ImageHeader {
                dimensions: Dimensions::new(5, 3).unwrap(),
                bit_depth,
                gray: true,
                alpha: false,
                color: ColorSpec::Srgb,
                orientation: Orientation::Identity,
                xyb: false,
            }
            .to_bytes();
            // After the signature (16 bits), the size (1 + 11 + 3 + 11), the metadata's flags and
            // orientation (8), and the bit depth (1 + 2 + 6).
            let bit = 16 + 26 + 8 + 9;
            assert_eq!(header[bit / 8] >> (bit % 8) & 1, promised, "{bit_depth}");
        }
    }

    /// XYB is what jxl-rs reads as not using the original colour profile. The 16-bit promise then
    /// speaks only of alpha, the one Modular channel left.
    #[test]
    fn xyb_is_stated_and_lifts_the_colour_channels_depth() {
        for (xyb, alpha, promised) in [(false, false, 0), (true, false, 1), (true, true, 0)] {
            let header = ImageHeader {
                dimensions: Dimensions::new(5, 3).unwrap(),
                bit_depth: 16,
                gray: false,
                alpha,
                color: ColorSpec::Srgb,
                orientation: Orientation::Identity,
                xyb: false,
            }
            .with_xyb(xyb)
            .to_bytes();
            // The bit the test above reads.
            assert_eq!(header[59 / 8] >> (59 % 8) & 1, promised, "{xyb} {alpha}");
            let mut decoder = JxlDecoder::new(JxlDecoderOptions::default());
            decoder.process(&mut header.as_slice(), None, None).unwrap();
            assert_eq!(decoder.basic_info().unwrap().uses_original_profile, !xyb);
        }
    }

    /// The peak luminance jxl-rs reads from a header that signals `color`.
    fn peak(color: ColorSpec, gray: bool) -> f32 {
        let header = ImageHeader {
            dimensions: Dimensions::new(5, 3).unwrap(),
            bit_depth: 16,
            gray,
            alpha: true,
            color,
            orientation: Orientation::Identity,
            xyb: false,
        }
        .to_bytes();
        let mut decoder = JxlDecoder::new(JxlDecoderOptions::default());
        decoder.process(&mut header.as_slice(), None, None).unwrap();
        let info = decoder.basic_info().unwrap();
        assert_eq!(info.tone_mapping.min_nits, 0.0);
        assert_eq!(info.tone_mapping.linear_below, 0.0);
        assert!(!info.tone_mapping.relative_to_max_display);
        info.tone_mapping.intensity_target
    }

    /// The values libjxl states: 10 000 nits for PQ (SMPTE ST 2084), 1000 for HLG (BT.2100), and
    /// the format's default for the rest.
    #[test]
    fn hdr_encodings_state_their_peak_luminance() {
        for gray in [false, true] {
            assert_eq!(peak(ColorSpec::Srgb, gray), 255.0);
            assert_eq!(peak(ColorSpec::LinearSrgb, gray), 255.0);
            assert_eq!(peak(ColorSpec::Pq, gray), 10_000.0);
            assert_eq!(peak(ColorSpec::Hlg, gray), 1000.0);
            assert_eq!(peak(ColorSpec::DisplayP3, gray), 255.0);
            assert_eq!(peak(ColorSpec::AdobeRgb, gray), 255.0);
        }
    }
}

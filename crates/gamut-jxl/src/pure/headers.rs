//! The codestream's image and frame headers (ISO/IEC 18181-1, D and F) for a single lossless Modular
//! frame.

use gamut_color::RgbGamut;
use gamut_core::{Dimensions, Orientation};

use super::bits::BitWriter;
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

/// The largest side JPEG XL can state.
pub(super) const MAX_SIDE: u32 = 1 << 30;

/// What the image header states about the samples.
pub(super) struct ImageHeader {
    /// The image's dimensions, each at most [`MAX_SIDE`].
    pub(super) dimensions: Dimensions,
    /// The coded bit depth of every channel, 1 to 16.
    pub(super) bit_depth: u32,
    /// Whether the samples are grey rather than RGB.
    pub(super) gray: bool,
    /// Whether an alpha channel follows the colour ones.
    pub(super) alpha: bool,
    /// The colour encoding to signal.
    pub(super) color: ColorSpec,
    /// The display orientation to signal.
    pub(super) orientation: Orientation,
}

impl ImageHeader {
    /// Writes the signature, the image header and the padding after it.
    pub(super) fn write(&self, w: &mut BitWriter) {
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
        // Whether 16-bit buffers hold every value a decoder computes, which the reference encoder
        // promises up to 12 bits.
        w.put(u32::from(self.bit_depth <= 12), 1);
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
        // Not XYB: the samples are in the signalled encoding.
        w.put(0, 1);
        self.write_color(w);
        // No extensions, and the default transform data.
        w.put(0, 2);
        w.put(1, 1);
        w.align();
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

/// Writes the header of the only frame: Modular, the full image, replacing what is below it.
pub(super) fn write_frame_header(w: &mut BitWriter, alpha: bool) {
    // Not all default, a regular frame.
    w.put(0, 3);
    // Modular.
    w.put(1, 1);
    // No flags, no YCbCr, no upsampling.
    w.put(0, 5);
    if alpha {
        // Nor of the alpha channel.
        w.put(0, 2);
    }
    // Groups of 256 samples a side.
    w.put(1, 2);
    // One pass.
    w.put(0, 2);
    // No crop, and blending that replaces.
    w.put(0, 3);
    if alpha {
        w.put(0, 2);
    }
    // The last frame.
    w.put(1, 1);
    // Unnamed.
    w.put(0, 2);
    // Restoration filters, not all default: no smoothing, no edge-preserving filter, no
    // extensions; and no extensions of the frame header either.
    w.put(0, 8);
}

/// Writes the table of contents for sections of the given sizes, in order.
pub(super) fn write_toc(w: &mut BitWriter, sizes: impl IntoIterator<Item = usize>) {
    // Not permuted.
    w.put(0, 1);
    w.align();
    for size in sizes {
        w.put_u32(size as u32, SECTION);
    }
    w.align();
}

#[cfg(all(test, feature = "decode"))]
mod tests {
    use gamut_core::{Dimensions, Orientation};
    use jxl::api::{JxlDecoder, JxlDecoderOptions};

    use super::{BitWriter, ImageHeader};
    use crate::config::ColorSpec;

    /// Whether 16-bit buffers are enough: true up to 12 bits, as libjxl writes it. Decoders are free
    /// to ignore it, so it is read from its place in the header.
    #[test]
    fn sixteen_bit_buffers_are_promised_up_to_12_bits() {
        for (bit_depth, promised) in [(8, 1), (12, 1), (13, 0), (16, 0)] {
            let mut w = BitWriter::default();
            ImageHeader {
                dimensions: Dimensions::new(5, 3).unwrap(),
                bit_depth,
                gray: true,
                alpha: false,
                color: ColorSpec::Srgb,
                orientation: Orientation::Identity,
            }
            .write(&mut w);
            // After the signature (16 bits), the size (1 + 11 + 3 + 11), the metadata's flags and
            // orientation (8), and the bit depth (1 + 2 + 6).
            let bit = 16 + 26 + 8 + 9;
            assert_eq!(
                w.finish()[bit / 8] >> (bit % 8) & 1,
                promised,
                "{bit_depth}"
            );
        }
    }

    /// The peak luminance jxl-rs reads from a header that signals `color`.
    fn peak(color: ColorSpec, gray: bool) -> f32 {
        let mut w = BitWriter::default();
        ImageHeader {
            dimensions: Dimensions::new(5, 3).unwrap(),
            bit_depth: 16,
            gray,
            alpha: true,
            color,
            orientation: Orientation::Identity,
        }
        .write(&mut w);
        let header = w.finish();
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

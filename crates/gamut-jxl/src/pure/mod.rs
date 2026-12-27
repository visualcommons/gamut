//! A lossless JPEG XL encoder in pure Rust: one Modular frame coded with a fixed, small set of tools
//! (ISO/IEC 18181-1).
//!
//! The colour channels go through the reversible YCoCg transform, every sample is predicted by the
//! clamped gradient of its neighbours, and the residuals are ANS-coded in contexts a fixed decision
//! tree picks from the local gradient. Nothing is searched, which keeps the encoder small and its
//! time linear in the image; the price is density, which the crate's README measures.

mod ans;
mod bits;
mod entropy;
mod headers;
#[cfg(all(feature = "decode", any(test, feature = "test-support")))]
pub mod invariants;
mod modular;

use gamut_core::{Dimensions, Error, Result};

use self::bits::BitWriter;
use self::entropy::{EntropyCode, Histogram};
use self::headers::ImageHeader;
use self::modular::{GROUP_DIM, Group, Tree};
use crate::backend::{JxlCodestreamEncoder, JxlEncodeRequest, JxlImageRef, JxlSamples};
use crate::config::FrameSettings;

/// A lossless JPEG XL encoder written in Rust, for builds that cannot compile libjxl.
///
/// It is a codestream backend: add it with
/// [`JxlEncoder::with_backend`](crate::JxlEncoder::with_backend) and encode as usual. It codes all
/// eight pixel layouts, 8- and 16-bit, bit for bit, at any declared bit depth.
///
/// ```
/// use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
/// use gamut_jxl::{JxlEncoder, PureJxlEncoder};
///
/// let pixels = [0u8; 4 * 4 * 3];
/// let image = ImageRef::<Rgb8>::new(&pixels, Dimensions::new(4, 4)?)?;
/// let stream = JxlEncoder::lossless()
///     .with_backend(PureJxlEncoder::new())
///     .encode_to_vec(image)?;
/// assert!(stream.starts_with(&[0xFF, 0x0A]));
/// # Ok::<(), gamut_core::Error>(())
/// ```
///
/// # What it declines
///
/// Lossy encoding, an embedded ICC profile, and any [`FrameSettings`] that are set. Such a request
/// goes on to the next backend and then to libjxl where the `encode` feature compiles it in;
/// elsewhere it is an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error. Requests
/// for the container ([`Container::IsoBmff`](crate::Container::IsoBmff), Exif or XMP) never reach a
/// backend at all.
///
/// Every [`Effort`](crate::Effort) codes the same way: this encoder has one speed.
///
/// # Space and time
///
/// The image is coded in groups of 256 × 256 pixels, each visited twice, once to gather statistics
/// and once to code. Beyond the output, memory is bounded by one group's samples and symbols,
/// whatever the image's size. Files are larger than libjxl's; the crate's README says by how much.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PureJxlEncoder {
    /// Keeps the type constructible only through [`PureJxlEncoder::new`], so that it can gain
    /// settings.
    _private: (),
}

impl PureJxlEncoder {
    /// Creates the encoder.
    #[must_use]
    pub const fn new() -> Self {
        Self { _private: () }
    }
}

impl JxlCodestreamEncoder for PureJxlEncoder {
    /// Whether the request is one this encoder codes. The host has already refused lossless with
    /// [`ModularMode::VarDct`](crate::ModularMode::VarDct) or a lossy alpha distance.
    fn supports(&mut self, req: &JxlEncodeRequest<'_>) -> bool {
        req.is_lossless()
            && req.icc_profile().is_none()
            && req.frame_settings() == FrameSettings::default()
    }

    /// Encodes `image` losslessly.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if a side exceeds
    /// the 2^30 the format can state, or if a sample exceeds the declared bit depth, which a decoder
    /// would clip.
    fn encode(&mut self, req: &JxlEncodeRequest<'_>, image: &JxlImageRef<'_>) -> Result<Vec<u8>> {
        let (dimensions, bit_depth) = (image.dimensions(), req.coded_bit_depth());
        validate(dimensions, largest_sample(image), bit_depth)?;

        let mut out = BitWriter::default();
        ImageHeader {
            dimensions,
            bit_depth,
            gray: image.color_channels() == 1,
            alpha: image.has_alpha(),
            color: req.color(),
            orientation: req.orientation(),
        }
        .write(&mut out);
        headers::write_frame_header(&mut out, image.has_alpha());
        let sections = code_frame(image, bit_depth);
        headers::write_toc(&mut out, sections.iter().map(Vec::len));
        for section in &sections {
            out.put_bytes(section);
        }
        Ok(out.finish())
    }
}

/// Refuses what the format cannot state: a side above 2^30, or a sample above `bit_depth` bits.
fn validate(dimensions: Dimensions, largest_sample: u32, bit_depth: u32) -> Result<()> {
    if dimensions.width().max(dimensions.height()) > headers::MAX_SIDE {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "JXL: a side exceeds the format's limit of 2^30",
        ));
    }
    if largest_sample >> bit_depth != 0 {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "JXL: a sample exceeds the coded bit depth",
        ));
    }
    Ok(())
}

/// The largest sample of `image`, or 0 where it has none.
fn largest_sample(image: &JxlImageRef<'_>) -> u32 {
    match image.samples() {
        JxlSamples::U8(samples) => samples.iter().max().map_or(0, |&max| u32::from(max)),
        JxlSamples::U16(samples) => samples.iter().max().map_or(0, |&max| u32::from(max)),
    }
}

/// The values the context tree splits neighbour differences at, for `pixels` pixels of `bit_depth`
/// bits.
///
/// A larger tree costs more to state, so a small image gets a smaller one: below 2048 pixels, one
/// context per channel. The values are for 8 bits and scale with any depth beyond.
fn thresholds(pixels: usize, bit_depth: u32) -> Vec<i32> {
    let at_8_bits: &[i32] = match pixels.ilog2() {
        0..=10 => &[],
        11..=13 => &[-9, -1, 0, 8],
        _ => &[-25, -9, -3, -1, 0, 2, 8, 24],
    };
    let scale = bit_depth.saturating_sub(8);
    at_8_bits.iter().map(|value| value << scale).collect()
}

/// Codes `image` into the sections of its frame, in table-of-contents order.
///
/// An image of one group is one section. A larger one has a section for the tables, an empty one
/// for each 2048-sample LF group, another for the HF tables (Modular uses neither), and then its
/// groups.
fn code_frame(image: &JxlImageRef<'_>, bit_depth: u32) -> Vec<Vec<u8>> {
    let dimensions = image.dimensions();
    let (width, height) = (dimensions.width() as usize, dimensions.height() as usize);
    let groups = || {
        let span = |start: usize, end: usize| start..(start + GROUP_DIM).min(end);
        (0..height).step_by(GROUP_DIM).flat_map(move |y| {
            (0..width)
                .step_by(GROUP_DIM)
                .map(move |x| Group::read(image, span(x, width), span(y, height)))
        })
    };

    let tree = Tree::new(
        image.channels() as usize,
        &thresholds(dimensions.num_pixels().unwrap_or(usize::MAX), bit_depth),
    );
    let mut histograms = vec![Histogram::new(); tree.contexts()];
    for group in groups() {
        group.residuals(&tree, |symbol| histograms[symbol.context].add(symbol.value));
    }

    let mut global = BitWriter::default();
    // The default LF quantization, which Modular does not use, and a global tree.
    global.put(0b11, 2);
    entropy::write_stream(&mut global, tree.symbols(), modular::TREE_CONTEXTS);
    let code = EntropyCode::write(&mut global, &histograms);
    // The global tree, and the default parameters of the predictor this encoder does not use.
    global.put(0b11, 2);
    if image.color_channels() == 3 {
        // One transform: the reversible colour one, from channel 0, type 6 (YCoCg).
        global.put(1, 2);
        global.put(0, 9);
    } else {
        global.put(0, 2);
    }
    let write_group = |w: &mut BitWriter, group: &Group| {
        let mut symbols = Vec::new();
        group.residuals(&tree, |symbol| symbols.push(symbol));
        code.write_symbols(w, &symbols);
    };

    if width.max(height) <= GROUP_DIM {
        for group in groups() {
            write_group(&mut global, &group);
        }
        return vec![global.finish()];
    }
    let lf_groups = width.div_ceil(8 * GROUP_DIM) * height.div_ceil(8 * GROUP_DIM);
    let mut sections = vec![global.finish()];
    sections.resize(1 + lf_groups + 1, Vec::new());
    sections.extend(groups().map(|group| {
        let mut w = BitWriter::default();
        // The global tree, and the default predictor parameters.
        w.put(0b11, 2);
        // No transforms.
        w.put(0, 2);
        write_group(&mut w, &group);
        w.finish()
    }));
    sections
}

#[cfg(test)]
mod tests {
    use gamut_core::{Dimensions, ErrorKind};

    use super::{thresholds, validate};

    #[test]
    fn what_the_format_cannot_state_is_refused() {
        let side = |width, height| Dimensions::new(width, height).unwrap();
        assert!(validate(side(1 << 30, 1 << 30), 0xFFFF, 16).is_ok());
        assert!(validate(side(1, 1), 1023, 10).is_ok());
        for (dimensions, largest, bits, message) in [
            (
                side((1 << 30) + 1, 1),
                0,
                8,
                "JXL: a side exceeds the format's limit of 2^30",
            ),
            (
                side(1, (1 << 30) + 1),
                0,
                8,
                "JXL: a side exceeds the format's limit of 2^30",
            ),
            (
                side(1, 1),
                1024,
                10,
                "JXL: a sample exceeds the coded bit depth",
            ),
        ] {
            let error = validate(dimensions, largest, bits).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput);
            assert_eq!(error.static_message(), Some(message));
        }
    }

    #[test]
    fn the_tree_grows_with_the_image_and_scales_with_the_depth() {
        for (pixels, splits) in [(1, 0), (2047, 0), (2048, 4), (16_383, 4), (16_384, 8)] {
            assert_eq!(thresholds(pixels, 8).len(), splits, "{pixels} pixels");
        }
        assert_eq!(thresholds(2048, 1), [-9, -1, 0, 8]);
        assert_eq!(thresholds(2048, 16), [-2304, -256, 0, 2048]);
    }
}

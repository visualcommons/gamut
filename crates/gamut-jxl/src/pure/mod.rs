//! A lossless JPEG XL encoder in pure Rust: one Modular frame coded with a fixed, small set of tools
//! (ISO/IEC 18181-1).
//!
//! The colour channels go through the reversible YCoCg transform, every sample is predicted by the
//! clamped gradient of its neighbours, and the residuals are ANS-coded in contexts a fixed decision
//! tree picks from the local gradient. Nothing is searched, which keeps the encoder small and its
//! time linear in the image; the price is density, which the crate's README measures.

use core::ops::Range;

use gamut_bitstream::jxl::{BitWriter, EntropyCode};
use gamut_core::{Error, Result};

use crate::backend::{JxlCodestreamEncoder, JxlEncodeRequest, JxlImageRef, JxlSamples};
use crate::codestream::{
    Channel, ContextTree, FlatTree, ImageHeader, Predictor, TreeProperty, residuals,
    table_of_contents,
};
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
/// elsewhere it is an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error.
///
/// A container, Exif and XMP are not among them: [`JxlEncoder`](crate::JxlEncoder) writes those
/// itself, around this encoder's codestream.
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
        let header = ImageHeader::new(req)?;
        let bit_depth = req.coded_bit_depth();
        if largest_sample(image) >> bit_depth != 0 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: a sample exceeds the coded bit depth",
            ));
        }

        let mut out = BitWriter::default();
        out.put_bytes(&header.to_bytes());
        write_frame_header(&mut out, image.has_alpha());
        let sections = code_frame(image, bit_depth);
        // The sections are not permuted.
        out.put(0, 1);
        out.align();
        out.put_bytes(&table_of_contents(sections.iter().map(Vec::len))?);
        for section in &sections {
            out.put_bytes(section);
        }
        Ok(out.finish())
    }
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

/// The decision tree for `channels` channels: contexts split by channel, then by how much the west and
/// north neighbours differ from the north-west one, each at `thresholds`.
fn context_tree(channels: usize, thresholds: &[i32]) -> ContextTree {
    let channel_thresholds: Vec<i32> = (0i32..).take(channels - 1).collect();
    split(&[
        (TreeProperty::Channel, &channel_thresholds),
        (TreeProperty::WestLessNorthWest, thresholds),
        (TreeProperty::NorthWestLessNorth, thresholds),
    ])
}

/// The tree that tells apart every range the ascending thresholds of each property bound, by halving
/// the ranges of the first property that has any left.
fn split(properties: &[(TreeProperty, &[i32])]) -> ContextTree {
    let Some((&(property, thresholds), rest)) = properties.split_first() else {
        return ContextTree::Leaf(Predictor::Gradient);
    };
    // The lower of the two in the middle.
    let middle = thresholds.len().saturating_sub(1) / 2;
    let Some(&threshold) = thresholds.get(middle) else {
        return split(rest);
    };
    let half = |thresholds| {
        let mut properties = properties.to_vec();
        properties[0] = (property, thresholds);
        split(&properties)
    };
    ContextTree::split(
        property,
        threshold,
        half(&thresholds[middle + 1..]),
        half(&thresholds[..middle]),
    )
}

/// The size of a group's side: the frame header's `group_size_shift` of 1.
const GROUP_DIM: usize = 256;

/// The forward YCoCg-R transform (reversible colour transform type 6) of one pixel.
fn ycocg([r, g, b]: [i32; 3]) -> [i32; 3] {
    let co = r - b;
    let mid = b + (co >> 1);
    let cg = g - mid;
    [mid + (cg >> 1), co, cg]
}

/// The samples of one group, one plane per channel, colour already transformed.
struct Group {
    /// The group's width.
    width: usize,
    /// Each channel's samples, row-major.
    planes: Vec<Vec<i32>>,
}

impl Group {
    /// Reads the pixels of `image` in columns `xs` of rows `ys`.
    fn read(image: &JxlImageRef<'_>, xs: Range<usize>, ys: Range<usize>) -> Self {
        let channels = image.channels() as usize;
        let stride = image.dimensions().width() as usize * channels;
        let mut planes = vec![Vec::with_capacity(xs.len() * ys.len()); channels];
        let mut pixel = vec![0; channels];
        for y in ys {
            let row = y * stride + xs.start * channels..y * stride + xs.end * channels;
            for start in row.step_by(channels) {
                let samples = start..start + channels;
                match image.samples() {
                    JxlSamples::U8(all) => {
                        for (to, &from) in pixel.iter_mut().zip(&all[samples]) {
                            *to = i32::from(from);
                        }
                    }
                    JxlSamples::U16(all) => {
                        for (to, &from) in pixel.iter_mut().zip(&all[samples]) {
                            *to = i32::from(from);
                        }
                    }
                }
                if let Some(rgb) = pixel.first_chunk_mut::<3>() {
                    *rgb = ycocg(*rgb);
                }
                for (plane, &sample) in planes.iter_mut().zip(&pixel) {
                    plane.push(sample);
                }
            }
        }
        Self {
            width: xs.len(),
            planes,
        }
    }

    /// The planes, as the channels of a Modular sub-stream.
    fn channels(&self) -> Vec<Channel<'_>> {
        self.planes
            .iter()
            .map(|plane| Channel::rows(self.width, plane))
            .collect()
    }
}

/// Writes the header of the only frame: Modular, the full image, replacing what is below it.
fn write_frame_header(w: &mut BitWriter, alpha: bool) {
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

    let tree = FlatTree::new(&context_tree(
        image.channels() as usize,
        &thresholds(dimensions.num_pixels().unwrap_or(usize::MAX), bit_depth),
    ));
    let mut histograms = tree.histograms();
    for group in groups() {
        residuals(&group.channels(), &tree, |symbol| {
            histograms[symbol.context].add(symbol.value);
        });
    }

    let mut global = BitWriter::default();
    // The default LF quantization, which Modular does not use, and a global tree.
    global.put(0b11, 2);
    tree.write(&mut global);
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
        residuals(&group.channels(), &tree, |symbol| symbols.push(symbol));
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
    use super::{ContextTree, Predictor, context_tree, thresholds};
    #[cfg(feature = "decode")]
    use crate::codestream::TreeProperty;

    /// The 8-bit RGB image, `width` samples wide, that a decoder makes of a frame of one group whose
    /// planes are a sub-stream with `tree`, not the frame's.
    #[cfg(feature = "decode")]
    fn decoded(tree: &ContextTree, width: u32, samples: &[i32]) -> Vec<i32> {
        use gamut_bitstream::jxl::BitWriter;
        use gamut_core::{DecodeImage, Dimensions, ImageBuf, Orientation, Rgb8};

        use super::write_frame_header;
        use crate::JxlDecoder;
        use crate::codestream::{Channel, ImageHeader, table_of_contents};
        use crate::config::ColorSpec;

        let planes = [0, 1, 2].map(|channel| -> Vec<i32> {
            samples.iter().skip(channel).step_by(3).copied().collect()
        });
        let channels = planes
            .each_ref()
            .map(|plane| Channel::new(width as usize, plane).unwrap());
        let mut section = BitWriter::default();
        // The default LF quantization, and no global tree.
        section.put(0b01, 2);
        let stream = tree.encode(&channels);
        section.put_bits(stream.bytes(), stream.bit_len());
        let section = section.finish();

        let header = ImageHeader {
            dimensions: Dimensions::new(width, planes[0].len() as u32 / width).unwrap(),
            bit_depth: 8,
            gray: false,
            alpha: false,
            color: ColorSpec::Srgb,
            orientation: Orientation::Identity,
            xyb: false,
        };
        let mut w = BitWriter::default();
        w.put_bytes(&header.to_bytes());
        write_frame_header(&mut w, false);
        w.put(0, 1);
        w.align();
        w.put_bytes(&table_of_contents([section.len()]).unwrap());
        w.put_bytes(&section);
        let decoded: ImageBuf<Rgb8> = JxlDecoder::new().decode_image(&w.finish()).unwrap();
        decoded.as_samples().iter().map(|&s| i32::from(s)).collect()
    }

    /// Sub-streams of the global tree are in every image `tests/pure.rs` decodes.
    #[cfg(feature = "decode")]
    #[test]
    fn a_sub_stream_with_its_own_tree_decodes() {
        let samples: Vec<i32> = (0..40 * 30 * 3).map(|at| at * at % 251).collect();
        for tree in [
            ContextTree::Leaf(Predictor::Gradient),
            context_tree(3, &[-9, -1, 0, 8]),
        ] {
            assert_eq!(decoded(&tree, 40, &samples), samples);
        }
    }

    /// Neighbouring leaves predict in different ways, so that a sample whose property is taken for
    /// another value comes back wrong.
    #[cfg(feature = "decode")]
    #[test]
    fn predictors_and_properties_are_the_decoders() {
        let leaf = ContextTree::Leaf;
        let by = |property, threshold| {
            let below = leaf(Predictor::Zero);
            ContextTree::split(property, threshold, leaf(Predictor::Weighted), below)
        };
        let trees = [
            leaf(Predictor::Zero),
            leaf(Predictor::Weighted),
            by(TreeProperty::Row, 3),
            by(TreeProperty::West, 100),
            by(TreeProperty::WeightedError, 0),
            by(TreeProperty::WeightedError, -40),
            // The errors alone, with nothing predicted by the mean.
            ContextTree::split(
                TreeProperty::WeightedError,
                0,
                leaf(Predictor::Gradient),
                leaf(Predictor::Zero),
            ),
            // All at once, with no weighted leaf for one side of the errors.
            ContextTree::split(
                TreeProperty::WeightedError,
                9,
                ContextTree::split(
                    TreeProperty::Row,
                    7,
                    leaf(Predictor::Gradient),
                    leaf(Predictor::Zero),
                ),
                by(TreeProperty::West, 60),
            ),
        ];
        let smooth = |x: i32, y: i32, c: i32| 40 + 3 * x + x * y / 16 + 9 * c;
        let noise = |x: i32, y: i32, c: i32| (x * 7919 + y * 104_729 + c * 31 + x * y * y) % 256;
        let edges = |x: i32, y: i32, c: i32| {
            if (x / 5 + y / 3) % 2 == 0 {
                20 + c + x % 3
            } else {
                230 - y % 4
            }
        };
        for picture in [&smooth as &dyn Fn(i32, i32, i32) -> i32, &noise, &edges] {
            // One and two columns are all edge.
            for (width, height) in [(41, 29), (2, 40), (1, 40)] {
                let samples: Vec<i32> = (0..width * height * 3)
                    .map(|i| picture(i / 3 % width, i / 3 / width, i % 3))
                    .collect();
                for tree in &trees {
                    let back = decoded(tree, width as u32, &samples);
                    assert!(back == samples, "{tree:?}, {width} by {height}");
                }
            }
        }
    }

    /// How many decisions lead to each leaf.
    fn depths(tree: &ContextTree, depth: usize, leaves: &mut Vec<usize>) {
        match tree {
            ContextTree::Leaf(_) => leaves.push(depth),
            ContextTree::Split { above, below, .. } => {
                depths(above, depth + 1, leaves);
                depths(below, depth + 1, leaves);
            }
        }
    }

    /// A lopsided tree is as exact, only slower to code with, so no decoder shows it.
    #[test]
    fn the_tree_is_balanced() {
        let mut leaves = Vec::new();
        depths(&context_tree(4, &[-9, -1, 0, 8]), 0, &mut leaves);
        assert_eq!(leaves.len(), 4 * 5 * 5);
        assert_eq!(leaves.iter().min(), Some(&(2 + 2 + 2)));
        assert_eq!(leaves.iter().max(), Some(&(2 + 3 + 3)));
    }

    #[test]
    fn the_tree_grows_with_the_image_and_scales_with_the_depth() {
        for (pixels, splits) in [(1, 0), (2047, 0), (2048, 4), (16_383, 4), (16_384, 8)] {
            assert_eq!(thresholds(pixels, 8).len(), splits, "{pixels} pixels");
        }
        assert_eq!(thresholds(2048, 1), [-9, -1, 0, 8]);
        assert_eq!(thresholds(2048, 16), [-2304, -256, 0, 2048]);
    }

    /// Each predictor above a threshold and each property at one, on planes that follow each other: a
    /// decoder that has another prediction or property anywhere shows another image.
    #[cfg(feature = "decode")]
    #[test]
    fn every_predictor_and_property_is_the_decoders() {
        use TreeProperty::*;
        let samples: Vec<i32> = (0..40 * 30)
            .flat_map(|at| {
                let (x, y) = (at % 40, at / 40);
                let a = 60 + 2 * x + y + at * at % 23;
                [a, a / 2 + at % 7, 200 - a + at * 5 % 11]
            })
            .collect();
        let predictors = [
            Predictor::Zero,
            Predictor::West,
            Predictor::North,
            Predictor::WestAndNorth,
            Predictor::Select,
            Predictor::Gradient,
            Predictor::Weighted,
            Predictor::NorthEast,
            Predictor::NorthWest,
            Predictor::WestWest,
            Predictor::WestAndNorthWest,
            Predictor::NorthAndNorthWest,
            Predictor::NorthAndNorthEast,
            Predictor::Six,
        ];
        for predictor in predictors {
            let tree = ContextTree::Leaf(predictor);
            assert!(decoded(&tree, 40, &samples) == samples, "{predictor:?}");
        }
        let properties = [
            (Row, 7),
            (Column, 11),
            (NorthMagnitude, 90),
            (WestMagnitude, 90),
            (North, 90),
            (West, 90),
            (WestLessGradient, 1),
            (Gradient, 90),
            (WestLessNorthWest, 1),
            (NorthWestLessNorth, -1),
            (NorthLessNorthEast, -1),
            (NorthLessNorthNorth, 1),
            (WestLessWestWest, 1),
            (WeightedError, 8),
            (LastMagnitude, 80),
            (Last, 80),
            (LastErrorMagnitude, 5),
            (LastError, 1),
            (SecondLastMagnitude, 100),
            (SecondLast, 100),
            (SecondLastErrorMagnitude, 5),
            (SecondLastError, 1),
        ];
        for (property, threshold) in properties {
            let above = ContextTree::Leaf(Predictor::North);
            let below = ContextTree::Leaf(Predictor::Zero);
            let tree = ContextTree::split(property, threshold, above, below);
            assert!(decoded(&tree, 40, &samples) == samples, "{property:?}");
        }
    }

    /// A tree made for an image decodes, and is smaller than the best of one context.
    #[cfg(feature = "decode")]
    #[test]
    fn a_learned_tree_decodes_and_saves_bytes() {
        use crate::codestream::Channel;

        // Noise only on the right, and a second plane that follows the first.
        let samples: Vec<i32> = (0..64 * 64)
            .flat_map(|at| {
                let (x, y) = (at % 64, at / 64);
                let noise = if x < 32 { 0 } else { at * at % 41 };
                [60 + x + noise, 90 + x + 2 * noise, y]
            })
            .collect();
        let planes =
            [0, 1, 2].map(|c| -> Vec<i32> { samples.iter().skip(c).step_by(3).copied().collect() });
        let channels = planes.each_ref().map(|p| Channel::new(64, p).unwrap());
        let tree = ContextTree::learned(&channels);
        assert!(decoded(&tree, 64, &samples) == samples);
        let gradient = ContextTree::Leaf(Predictor::Gradient);
        let [learned, plain] = [&tree, &gradient].map(|tree| tree.encode(&channels).bit_len());
        assert!(2 * learned < plain, "{learned} {plain}");
    }
}

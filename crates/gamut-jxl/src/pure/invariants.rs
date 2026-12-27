//! The executable law of [`PureJxlEncoder`](crate::PureJxlEncoder), shared by this crate's property
//! test and the fuzz tier (`docs/testing.md`).
//!
//! A lossless stream decodes to exactly the image it was made from, in libjxl and in jxl-rs. The
//! two decoders are independent implementations, so a defect the encoder shares with one of them
//! still shows in the other. libjxl is reached through C, which this crate confines to its `ffi`
//! module, so the caller passes its decoder in.

use gamut_core::{
    DecodeImage, Dimensions, EncodeImage, Gray8, Gray16, GrayAlpha8, GrayAlpha16, ImageBuf,
    ImageRef, Pixel, Result as CoreResult, Rgb8, Rgb16, Rgba8, Rgba16,
};

use crate::{JxlDecoder, JxlEncoder};

/// An image, in one form for all eight pixel layouts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raster {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// Samples per pixel: grey, grey and alpha, RGB, or RGBA.
    pub channels: usize,
    /// Whether the samples are 16-bit rather than 8-bit.
    pub sixteen_bit: bool,
    /// The interleaved samples; an 8-bit one is at most 255.
    pub samples: Vec<u16>,
}

/// A law that did not hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation(String);

impl core::fmt::Display for Violation {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "a_lossless_stream_decodes_to_its_image: {}", self.0)
    }
}

/// Encodes `image` as `P` and decodes the stream with jxl-rs. Returns the stream and the samples.
fn round_trip<P: Pixel>(
    encoder: &JxlEncoder,
    image: &Raster,
    narrow: impl Fn(u16) -> P::Sample,
) -> CoreResult<(Vec<u8>, Raster)>
where
    P::Sample: Into<u16>,
    JxlEncoder: EncodeImage<P>,
    JxlDecoder: DecodeImage<P>,
{
    let samples: Vec<P::Sample> = image.samples.iter().map(|&sample| narrow(sample)).collect();
    let dimensions = Dimensions::new(image.width, image.height)?;
    let stream = encoder.encode_to_vec(ImageRef::<P>::new(&samples, dimensions)?)?;
    let decoded: ImageBuf<P> = JxlDecoder::new().decode_image(&stream)?;
    let decoded = Raster {
        width: decoded.dimensions().width(),
        height: decoded.dimensions().height(),
        channels: P::CHANNELS,
        sixteen_bit: image.sixteen_bit,
        samples: decoded.as_samples().iter().map(|&s| s.into()).collect(),
    };
    Ok((stream, decoded))
}

/// The law: the lossless stream `encoder` makes of `image` decodes to `image` in jxl-rs and in
/// `libjxl`, which decodes a stream with the reference decoder.
///
/// `encoder` must be lossless and leave orientation and bit depth alone, and `image` must be well
/// formed.
///
/// # Errors
///
/// A [`Violation`] naming the decoder that disagreed, or the step that failed.
pub fn a_lossless_stream_decodes_to_its_image(
    encoder: &JxlEncoder,
    image: &Raster,
    libjxl: impl Fn(&[u8]) -> Raster,
) -> Result<(), Violation> {
    let eight = |sample: u16| sample as u8;
    let sixteen = |sample: u16| sample;
    let outcome = match (image.channels, image.sixteen_bit) {
        (1, false) => round_trip::<Gray8>(encoder, image, eight),
        (2, false) => round_trip::<GrayAlpha8>(encoder, image, eight),
        (3, false) => round_trip::<Rgb8>(encoder, image, eight),
        (_, false) => round_trip::<Rgba8>(encoder, image, eight),
        (1, true) => round_trip::<Gray16>(encoder, image, sixteen),
        (2, true) => round_trip::<GrayAlpha16>(encoder, image, sixteen),
        (3, true) => round_trip::<Rgb16>(encoder, image, sixteen),
        (_, true) => round_trip::<Rgba16>(encoder, image, sixteen),
    };
    let (stream, decoded) = outcome.map_err(|error| Violation(format!("failed: {error}")))?;
    for (decoder, decoded) in [("jxl-rs", decoded), ("libjxl", libjxl(&stream))] {
        if decoded != *image {
            return Err(Violation(format!("{decoder} decoded another image")));
        }
    }
    Ok(())
}

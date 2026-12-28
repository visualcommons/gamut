//! The executable law of [`MeridianEncoder`], shared by this crate's property test and the fuzz tier
//! (`docs/testing.md`).
//!
//! Whatever the image, its stream decodes in libjxl and in jxl-rs, which agree with each other and
//! give something close to the image. libjxl is reached through C, so the caller passes its decoder in.

use gamut_core::{
    DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Pixel, Result as CoreResult, Rgb8,
    Rgb16,
};
pub use gamut_jxl::invariants::Raster;
use gamut_jxl::{ColorSpec, Distance, JxlDecoder, JxlEncoder};

use crate::MeridianEncoder;

/// How far the two decoders may be apart, as a root mean square on a scale of 255: each may round a
/// sample to another neighbour, and near black, where the curve of Adobe RGB has no end to its slope, to the
/// one after it. A plain dark blue has 1.01, and libjxl's own streams differ there too.
const APART: f64 = 2.0;
/// How far the picture may be from the image, likewise, for each unit of distance and at any. Lost most is
/// the finest detail between colours that are equally bright, which is all in B. At distance 2 a step of it
/// is about as large as the most there can be, so it may be gone: a chessboard of single pixels in magenta
/// and green then loses 118. At distance 1 it loses 41.
const LOST: (f64, f64) = (50.0, 30.0);

/// Codes `image` as `P` and decodes the stream with jxl-rs. Returns the stream and the samples.
fn round_trip<P: Pixel>(
    encoder: &JxlEncoder,
    image: &Raster,
    narrow: impl Fn(u16) -> P::Sample,
) -> CoreResult<(Vec<u8>, Vec<u16>)>
where
    P::Sample: Into<u16>,
    JxlEncoder: EncodeImage<P>,
    JxlDecoder: DecodeImage<P>,
{
    let samples: Vec<P::Sample> = image.samples.iter().map(|&s| narrow(s)).collect();
    let dimensions = Dimensions::new(image.width, image.height)?;
    let stream = encoder.encode_to_vec(ImageRef::<P>::new(&samples, dimensions)?)?;
    let decoded: ImageBuf<P> = JxlDecoder::new().decode_image(&stream)?;
    if decoded.dimensions() != dimensions {
        return Err(gamut_core::Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "jxl-rs: other dimensions",
        ));
    }
    let samples = decoded.as_samples().iter().map(|&s| s.into()).collect();
    Ok((stream, samples))
}

/// The root mean square of the differences, on a scale of 255.
fn distance_between(a: &[u16], b: &[u16], sixteen_bit: bool) -> f64 {
    let top = if sixteen_bit { 65535.0 } else { 255.0 };
    let sum: f64 = a
        .iter()
        .zip(b)
        .map(|(a, b)| f64::from(a.abs_diff(*b)).powi(2))
        .sum();
    (sum / a.len() as f64).sqrt() * 255.0 / top
}

/// The law, for an RGB `image` in `color` coded by `meridian` at `distance`, all of which must be ones
/// it accepts.
/// `libjxl` decodes a stream with the reference decoder.
///
/// # Errors
///
/// What did not hold.
pub fn a_stream_decodes_near_its_image(
    meridian: MeridianEncoder,
    image: &Raster,
    color: ColorSpec,
    distance: f32,
    libjxl: impl FnOnce(&[u8]) -> Raster,
) -> Result<(), String> {
    let text = |error: gamut_core::Error| error.to_string();
    let encoder = JxlEncoder::lossy(Distance::new(distance).map_err(text)?)
        .with_color(color)
        .with_backend(meridian);
    let (stream, jxl_rs) = if image.sixteen_bit {
        round_trip::<Rgb16>(&encoder, image, |s| s)
    } else {
        round_trip::<Rgb8>(&encoder, image, |s| s as u8)
    }
    .map_err(text)?;
    let reference = libjxl(&stream);
    let shape = |r: &Raster| (r.width, r.height, r.channels, r.sixteen_bit);
    if shape(&reference) != shape(image) {
        return Err(format!("libjxl: another shape, {:?}", shape(&reference)));
    }
    let apart = distance_between(&reference.samples, &jxl_rs, image.sixteen_bit);
    if apart > APART {
        return Err(format!("the decoders are {apart} apart"));
    }
    let lost = distance_between(&reference.samples, &image.samples, image.sixteen_bit);
    let (slope, floor) = LOST;
    if lost > floor + slope * f64::from(distance) {
        return Err(format!("the picture is {lost} from the image"));
    }
    Ok(())
}

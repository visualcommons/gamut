//! The executable laws of [`JxlContainer`] and of
//! [`PureJxlEncoder`](crate::PureJxlEncoder), shared by this crate's property tests and the fuzz
//! tier (`docs/testing.md`).
//!
//! The container: what is written reads back, and a stream decodes the same bare and wrapped.
//!
//! The encoder: a lossless stream decodes to exactly the image it was made from, in libjxl and in jxl-rs. The
//! two decoders are independent implementations, so a defect the encoder shares with one of them
//! still shows in the other. libjxl is reached through C, which this crate confines to its `ffi`
//! module, so the caller passes its decoder in.

#[cfg(feature = "decode")]
use gamut_core::{DecodeImage, DecodeLimits, ImageBuf, Rgba16, convert::ConvertPolicy};
#[cfg(all(feature = "encode-pure", feature = "decode"))]
use gamut_core::{
    Dimensions, EncodeImage, Gray8, Gray16, GrayAlpha8, GrayAlpha16, ImageRef, Pixel,
    Result as CoreResult, Rgb8, Rgb16, Rgba8,
};
use gamut_isobmff::BoxReader;

#[cfg(feature = "decode")]
use crate::JxlDecoder;
#[cfg(all(feature = "encode-pure", feature = "decode"))]
use crate::JxlEncoder;
use crate::container::into_codestream;
use crate::{CodestreamLevel, JxlContainer};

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
        f.write_str(&self.0)
    }
}

/// Encodes `image` as `P` and decodes the stream with jxl-rs. Returns the stream and the samples.
#[cfg(all(feature = "encode-pure", feature = "decode"))]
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
#[cfg(all(feature = "encode-pure", feature = "decode"))]
pub fn a_lossless_stream_decodes_to_its_image(
    encoder: &JxlEncoder,
    image: &Raster,
    libjxl: impl Fn(&[u8]) -> Raster,
) -> Result<(), Violation> {
    let violation =
        |what: String| Violation(format!("a_lossless_stream_decodes_to_its_image: {what}"));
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
    let (stream, decoded) = outcome.map_err(|error| violation(format!("failed: {error}")))?;
    for (decoder, decoded) in [("jxl-rs", decoded), ("libjxl", libjxl(&stream))] {
        if decoded != *image {
            return Err(violation(format!("{decoder} decoded another image")));
        }
    }
    Ok(())
}

/// The law: [`JxlContainer::write`] appends exactly the boxes `container` and `codestream` call for,
/// which the box walk, the codestream reader and [`JxlDecoder`] read back as they went in; and it
/// refuses, writing nothing, exactly what does not start with the codestream signature or has an
/// empty payload.
///
/// # Errors
///
/// A [`Violation`] naming what came back different.
pub fn a_container_returns_what_went_in(
    container: &JxlContainer<'_>,
    codestream: &[u8],
) -> Result<(), Violation> {
    let holds = |claim: bool, what: &str| {
        claim
            .then_some(())
            .ok_or_else(|| Violation(format!("a_container_returns_what_went_in: {what}")))
    };
    let writable = codestream.starts_with(&[0xFF, 0x0A])
        && container.exif() != Some(&[])
        && container.xmp() != Some(&[]);
    let mut out = b"before".to_vec();
    let written = container.write(codestream, &mut out);
    holds(written.is_ok() == writable, "the wrong files are refused")?;
    holds(out.starts_with(b"before"), "the caller's bytes changed")?;
    let file = out.split_off(6);
    holds(written.unwrap_or(0) == file.len(), "the length is wrong")?;
    if !writable {
        return Ok(());
    }

    let mut expected = vec![
        (*b"JXL ", b"\r\n\x87\n".to_vec()),
        (*b"ftyp", b"jxl \0\0\0\0jxl ".to_vec()),
    ];
    if container.level() == CodestreamLevel::Ten {
        expected.push((*b"jxll", vec![10]));
    }
    if let Some(exif) = container.exif() {
        expected.push((*b"Exif", [&[0; 4], exif].concat()));
    }
    if let Some(xmp) = container.xmp() {
        expected.push((*b"xml ", xmp.to_vec()));
    }
    expected.push((*b"jxlc", codestream.to_vec()));
    let boxes: Result<Vec<_>, _> = BoxReader::new(&file)
        .map(|next| next.map(|next| (next.ty, next.body.to_vec())))
        .collect();
    holds(
        boxes.is_ok_and(|boxes| boxes == expected),
        "the boxes differ",
    )?;

    #[cfg(feature = "decode")]
    {
        let read = JxlDecoder::new().metadata_boxes(&file);
        holds(
            read.is_ok_and(|read| {
                read.exif.as_deref() == container.exif() && read.xmp.as_deref() == container.xmp()
            }),
            "the metadata differs",
        )?;
    }
    holds(
        into_codestream(file).is_ok_and(|read| read == (codestream.to_vec(), container.level())),
        "the codestream or its level differs",
    )
}

/// The law: where jxl-rs or `libjxl` decodes `codestream`, it decodes the same from `container`
/// around it. `libjxl` returns what the reference decoder makes of a file, or `None`.
///
/// Says nothing of a stream that does not decode, or that `container` refuses.
///
/// # Errors
///
/// A [`Violation`] naming the decoder that disagreed with itself.
#[cfg(feature = "decode")]
pub fn a_wrapped_stream_decodes_as_its_codestream<T: PartialEq>(
    container: &JxlContainer<'_>,
    codestream: &[u8],
    libjxl: impl Fn(&[u8]) -> Option<T>,
) -> Result<(), Violation> {
    let mut file = Vec::new();
    if container.write(codestream, &mut file).is_err() {
        return Ok(());
    }
    // The limit keeps a hostile header from sizing a raster the fuzzer would report.
    let decoder = JxlDecoder::new()
        .with_limits(DecodeLimits::new().with_max_image_bytes(64 << 20))
        .with_convert_policy(ConvertPolicy::permissive());
    let jxl_rs = |data: &[u8]| -> Option<ImageBuf<Rgba16>> { decoder.decode_image(data).ok() };
    let disagrees = |decoder: &str| {
        Err(Violation(format!(
            "a_wrapped_stream_decodes_as_its_codestream: {decoder} decoded another image"
        )))
    };
    if let Some(bare) = jxl_rs(codestream)
        && jxl_rs(&file).is_none_or(|wrapped| {
            wrapped.dimensions() != bare.dimensions() || wrapped.as_samples() != bare.as_samples()
        })
    {
        return disagrees("jxl-rs");
    }
    if let Some(bare) = libjxl(codestream)
        && libjxl(&file) != Some(bare)
    {
        return disagrees("libjxl");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use proptest::prelude::{ProptestConfig, any, prop_assert_eq, proptest};
    use proptest::test_runner::RngSeed;

    use super::{CodestreamLevel, JxlContainer, a_container_returns_what_went_in};

    proptest! {
        // The workspace property-test configuration (`docs/testing.md`).
        #![proptest_config(ProptestConfig {
            cases: 512,
            max_shrink_iters: 2048,
            max_shrink_time: 10_000,
            rng_seed: RngSeed::Fixed(0x6761_6D75_745F_6A63),
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn a_container_reads_back(
            signed in any::<bool>(),
            mut codestream in proptest::collection::vec(any::<u8>(), 0..300),
            ten in any::<bool>(),
            exif in proptest::option::of(proptest::collection::vec(any::<u8>(), 0..40)),
            xmp in proptest::option::of(proptest::collection::vec(any::<u8>(), 0..40)),
        ) {
            if signed {
                codestream.splice(..0, [0xFF, 0x0A]);
            }
            let container = JxlContainer {
                level: if ten { CodestreamLevel::Ten } else { CodestreamLevel::Five },
                exif: exif.as_deref(),
                xmp: xmp.as_deref(),
            };
            prop_assert_eq!(a_container_returns_what_went_in(&container, &codestream), Ok(()));
        }
    }

    /// The second law can fail, in either decoder, and names it. A decoder that reads the framing
    /// into its answer stands in for libjxl; jxl-rs's half is reached through a stream it decodes.
    #[cfg(all(feature = "decode", feature = "encode-pure"))]
    #[test]
    fn a_decoder_that_sees_the_container_breaks_the_law() {
        use gamut_core::{Dimensions, EncodeImage, Gray8, ImageRef};

        use super::a_wrapped_stream_decodes_as_its_codestream;
        use crate::{JxlEncoder, PureJxlEncoder};

        let image = ImageRef::<Gray8>::new(&[3, 4], Dimensions::new(2, 1).unwrap()).unwrap();
        let stream = JxlEncoder::lossless()
            .with_backend(PureJxlEncoder::new())
            .encode_to_vec(image)
            .unwrap();
        let container = JxlContainer::new();
        let law = |libjxl: fn(&[u8]) -> Option<usize>| {
            a_wrapped_stream_decodes_as_its_codestream(&container, &stream, libjxl)
        };
        assert_eq!(law(|_| Some(1)), Ok(()));
        assert_eq!(law(|_| None), Ok(()));
        assert_eq!(
            law(|data| Some(data.len())).unwrap_err().to_string(),
            "a_wrapped_stream_decodes_as_its_codestream: libjxl decoded another image"
        );
    }
}

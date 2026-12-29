//! Every stream is read back by libjxl and by jxl-rs, which must agree and give the picture back.
#![cfg(any(not(target_arch = "wasm32"), target_os = "emscripten"))]

#[path = "../../gamut-jxl/tests/common/mod.rs"]
mod common;

use common::DecodedSamples;
use gamut_core::{
    DecodeImage, Dimensions, EncodeImage, ErrorKind, ImageBuf, ImageRef, Result, Rgb8, Rgb16,
};
use gamut_jxl::{
    BitDepth, ColorSpec, Container, Distance, Effort, JxlCodestreamEncoder, JxlDecoder,
    JxlEncodeRequest, JxlEncoder, JxlImageRef, ModularMode,
};
use gamut_meridian::MeridianEncoder;

/// A smooth picture with some texture and hard edges, 16 bits a sample.
fn picture(width: u32, height: u32) -> Vec<u16> {
    let mut noise = 0x2545_f491u32;
    let mut samples = Vec::new();
    for y in 0..height {
        for x in 0..width {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let grain = f64::from(noise >> 24) / 255.0 * 0.04;
            let (u, v) = (f64::from(x) / 40.0, f64::from(y) / 25.0);
            let edge = if (x / 24 + y / 17) % 5 == 0 {
                0.25
            } else {
                0.0
            };
            for phase in [0.0, 0.7, 1.9] {
                let wave = 0.35 + 0.2 * (u + phase).sin() + 0.1 * (v - phase).cos();
                samples.push(((wave + grain + edge) * 65535.0) as u16);
            }
        }
    }
    samples
}

fn encoder(distance: f32) -> JxlEncoder {
    JxlEncoder::lossy(Distance::new(distance).unwrap()).with_backend(MeridianEncoder::new())
}

/// The root of the mean squared error, of samples up to `top`, on a scale of 255.
fn error(a: &[u16], b: &[u16], top: f64) -> f64 {
    assert_eq!(a.len(), b.len());
    let sum: f64 = a
        .iter()
        .zip(b)
        .map(|(a, b)| (f64::from(*a) - f64::from(*b)).powi(2))
        .sum();
    (sum / a.len() as f64).sqrt() * 255.0 / top
}

fn encode_8(distance: f32, color: ColorSpec, (w, h): (u32, u32)) -> (Vec<u16>, Vec<u8>) {
    let samples: Vec<u8> = picture(w, h).iter().map(|v| (v >> 8) as u8).collect();
    let size = Dimensions::new(w, h).unwrap();
    let image = ImageRef::<Rgb8>::new(&samples, size).unwrap();
    let stream = encoder(distance)
        .with_color(color)
        .encode_to_vec(image)
        .unwrap();
    (samples.into_iter().map(u16::from).collect(), stream)
}

/// Sizes about the block, the group and the LF group: one section, many, and a second LF group.
#[test]
fn both_decoders_give_the_picture_back_at_every_size() {
    for size in [
        (1, 1),
        (8, 8),
        (9, 7),
        (256, 256),
        (257, 40),
        (300, 520),
        (2056, 17),
    ] {
        let (source, stream) = encode_8(1.0, ColorSpec::Srgb, size);
        let libjxl = common::decode(&stream);
        assert_eq!((libjxl.width, libjxl.height), size);
        let DecodedSamples::U8(libjxl) = libjxl.samples else {
            panic!("8 bits were coded")
        };
        let jxl_rs: ImageBuf<Rgb8> = JxlDecoder::new().decode_image(&stream).unwrap();
        let wide = |v: &[u8]| v.iter().map(|&v| u16::from(v)).collect::<Vec<_>>();
        let apart = error(&wide(&libjxl), &wide(jxl_rs.as_samples()), 255.0);
        // Each may round a sample to the other neighbour.
        assert!(apart < 1.0, "{size:?}: the decoders differ by {apart}");
        let lost = error(&source, &wide(&libjxl), 255.0);
        // A sanity bound, not a measure of quality: the encoder spends its bits where metrics of vision
        // look, so this error is 2.8 to 3.3 here, the most in the smallest pictures.
        assert!(lost < 3.5, "{size:?}: {lost}");
    }
}

/// A chessboard of single pixels in two saturated colours, which the fuzz target `jxl_meridian_encode`
/// found. The first division has none but large transforms, so nothing tells what the small ones cost;
/// they were chosen for that, and coded as nothing: 123 were lost.
#[test]
fn a_transform_that_was_never_used_is_not_taken_for_cheap() {
    let side = 263;
    let samples: Vec<u8> = [33u8, 253]
        .into_iter()
        .cycle()
        .take(side as usize * side as usize * 3)
        .collect();
    let image = ImageRef::<Rgb8>::new(&samples, Dimensions::new(side, side).unwrap()).unwrap();
    let stream = encoder(1.988)
        .with_color(ColorSpec::AdobeRgb)
        .encode_to_vec(image)
        .unwrap();
    let DecodedSamples::U8(decoded) = common::decode(&stream).samples else {
        panic!("8 bits were coded")
    };
    let wide = |v: &[u8]| v.iter().map(|&v| u16::from(v)).collect::<Vec<_>>();
    let lost = error(&wide(&samples), &wide(&decoded), 255.0);
    assert!(lost < 40.0, "{lost}");
}

#[test]
fn every_colour_space_comes_back_at_16_bits() {
    let samples = picture(70, 50);
    let image = ImageRef::<Rgb16>::new(&samples, Dimensions::new(70, 50).unwrap()).unwrap();
    for color in [ColorSpec::Srgb, ColorSpec::DisplayP3, ColorSpec::AdobeRgb] {
        let stream = encoder(0.5).with_color(color).encode_to_vec(image).unwrap();
        let DecodedSamples::U16(decoded) = common::decode(&stream).samples else {
            panic!("16 bits were coded")
        };
        let lost = error(&samples, &decoded, 65535.0);
        assert!(lost < 2.0, "{color:?}: {lost}");
    }
}

#[test]
fn a_larger_distance_loses_more_and_takes_fewer_bytes() {
    let coded = [0.5, 1.0, 2.0].map(|distance| {
        let (source, stream) = encode_8(distance, ColorSpec::Srgb, (200, 150));
        let DecodedSamples::U8(decoded) = common::decode(&stream).samples else {
            panic!("8 bits were coded")
        };
        let decoded: Vec<u16> = decoded.into_iter().map(u16::from).collect();
        (stream.len(), error(&source, &decoded, 255.0))
    });
    assert!(
        coded.is_sorted_by(|a, b| a.0 > b.0 && a.1 < b.1),
        "{coded:?}"
    );
}

/// Each transform alone, on a picture that is smooth in places and busy in others. A mistake in the
/// place, scale or order of the coefficients of one loses far more than its neighbours do.
#[cfg(feature = "test-support")]
#[test]
fn every_transform_gives_the_picture_back() {
    use gamut_meridian::tuning::Tuning;

    let samples: Vec<u8> = picture(136, 104).iter().map(|v| (v >> 8) as u8).collect();
    let image = ImageRef::<Rgb8>::new(&samples, Dimensions::new(136, 104).unwrap()).unwrap();
    let source: Vec<u16> = samples.iter().map(|&v| u16::from(v)).collect();
    let mut losses = Vec::new();
    // All sizes from 8 to 64 pixels a side.
    for kind in [0, 4, 5, 6, 7, 8, 9, 10, 11, 18, 19, 20] {
        let meridian = MeridianEncoder::with_tuning(Tuning {
            longest: 8,
            only: Some(kind),
            ..Tuning::PLAIN
        });
        let stream = JxlEncoder::lossy(Distance::new(0.5).unwrap())
            .with_backend(meridian)
            .encode_to_vec(image)
            .unwrap();
        let DecodedSamples::U8(decoded) = common::decode(&stream).samples else {
            panic!("8 bits were coded")
        };
        let decoded: Vec<u16> = decoded.into_iter().map(u16::from).collect();
        losses.push((error(&source, &decoded, 255.0), kind, stream.len()));
    }
    assert!(losses.iter().all(|(loss, ..)| *loss < 3.0), "{losses:?}");
}

/// The whole path of a file: the container, its metadata and the colour space, around this encoder.
#[test]
fn a_file_carries_its_metadata_and_colour_space() {
    const EXIF: &[u8] = b"II*\0\x08\0\0\0\0\0\0\0\0\0";
    const XMP: &[u8] = b"<x:xmpmeta xmlns:x='adobe:ns:meta/'/>";
    let samples = picture(40, 30);
    let image = ImageRef::<Rgb16>::new(&samples, Dimensions::new(40, 30).unwrap()).unwrap();
    let file = encoder(1.0)
        .with_color(ColorSpec::DisplayP3)
        .with_container(Container::IsoBmff)
        .with_exif(EXIF)
        .with_xmp(XMP)
        .encode_to_vec(image)
        .unwrap();
    assert!(file.starts_with(b"\0\0\0\x0CJXL "));
    let decoder = JxlDecoder::new();
    let metadata = decoder.metadata(&file).unwrap();
    assert_eq!(metadata.exif.as_deref(), Some(EXIF));
    assert_eq!(metadata.xmp.as_deref(), Some(XMP));
    let info = decoder.info(&file).unwrap();
    let cicp = info.color_encoding.cicp().unwrap();
    // Display P3 and the curve of sRGB, in ITU-T H.273.
    assert_eq!(
        (cicp.color_primaries, cicp.transfer_characteristics),
        (12, 13)
    );
    let decoded: ImageBuf<Rgb16> = decoder.decode_image(&file).unwrap();
    assert!(error(&samples, decoded.as_samples(), 65535.0) < 3.0);
}

/// A backend that takes whatever the one before it declines, and gives back a stream like no other.
struct Next;

impl Next {
    const STREAM: &[u8] = &[0xFF, 0x0A, b'n', b'e', b'x', b't'];
}

impl JxlCodestreamEncoder for Next {
    fn supports(&mut self, _: &JxlEncodeRequest<'_>) -> bool {
        true
    }

    fn encode(&mut self, _: &JxlEncodeRequest<'_>, _: &JxlImageRef<'_>) -> Result<Vec<u8>> {
        Ok(Self::STREAM.to_vec())
    }
}

/// A request that is declined goes to the next backend, whatever encoders `gamut-jxl` has built in.
#[test]
fn what_is_out_of_scope_is_declined() {
    let samples = [0u8; 3];
    let image = ImageRef::<Rgb8>::new(&samples, Dimensions::new(1, 1).unwrap()).unwrap();
    let declined = |encoder: JxlEncoder| {
        encoder.with_backend(Next).encode_to_vec(image).unwrap() == Next::STREAM
    };
    for distance in [0.49, 2.01] {
        assert!(declined(encoder(distance)), "{distance}");
    }
    assert!(declined(
        JxlEncoder::lossless().with_backend(MeridianEncoder::new())
    ));
    assert!(declined(encoder(1.0).with_color(ColorSpec::Pq)));
    assert!(declined(encoder(1.0).with_modular(ModularMode::Modular)));
    assert!(!declined(encoder(1.0).with_effort(Effort::Lightning)));
}

#[test]
fn a_sample_above_the_declared_depth_is_an_error() {
    let samples = [1024u16; 3];
    let image = ImageRef::<Rgb16>::new(&samples, Dimensions::new(1, 1).unwrap()).unwrap();
    let error = encoder(1.0)
        .with_bit_depth(BitDepth::Ten)
        .encode_to_vec(image)
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
}

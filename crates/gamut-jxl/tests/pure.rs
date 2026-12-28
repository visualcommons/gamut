//! oracle: the reference libjxl **decoder**, over what `PureJxlEncoder` writes. Where the `decode`
//! feature is on, jxl-rs decodes the same streams.
//!
//! Every image here must come back sample for sample. The images are chosen for the part of the
//! stream they reach: one group or several, one LF group or two, each size of context tree, the
//! widest residuals, and a map of more than eight clusters.
//!
//! These run with and without the `encode` feature, so the pure encoder is also shown to work in a
//! build that has no libjxl encoder.
#![cfg(all(
    feature = "encode-pure",
    any(not(target_arch = "wasm32"), target_os = "emscripten")
))]

mod common;

use common::{DecodedSamples, gen_u8, gen_u16};
#[cfg(feature = "decode")]
use gamut_core::{DecodeImage, ImageBuf};
use gamut_core::{
    Dimensions, EncodeImage, ErrorKind, Gray8, Gray16, GrayAlpha8, GrayAlpha16, ImageRef, Pixel,
    Rgb8, Rgb16, Rgba8, Rgba16,
};
#[cfg(feature = "decode")]
use gamut_jxl::JxlDecoder;
use gamut_jxl::{
    AlphaDistance, BitDepth, ColorSpec, Container, Distance, Effort, FrameSettings, JxlEncoder,
    ModularMode, Orientation, PureJxlEncoder, Toggle,
};

/// The lossless encoder with the pure backend added.
fn pure() -> JxlEncoder {
    JxlEncoder::lossless().with_backend(PureJxlEncoder::new())
}

/// Encodes `samples` with `encoder`.
fn encode<P: Pixel>(
    encoder: &JxlEncoder,
    (width, height): (u32, u32),
    samples: &[P::Sample],
) -> gamut_core::Result<Vec<u8>>
where
    JxlEncoder: EncodeImage<P>,
{
    let dimensions = Dimensions::new(width, height).unwrap();
    encoder.encode_to_vec(ImageRef::<P>::new(samples, dimensions).unwrap())
}

/// Defines `$name`, which encodes an image with the pure encoder, requires every decoder to return
/// it unchanged, and returns the stream.
macro_rules! exact {
    ($name:ident, $sample:ty, $variant:ident) => {
        fn $name<P: Pixel<Sample = $sample>>(size: (u32, u32), samples: &[$sample]) -> Vec<u8>
        where
            JxlEncoder: EncodeImage<P>,
            gamut_jxl::JxlDecoder: gamut_core::DecodeImage<P>,
        {
            let stream = encode::<P>(&pure(), size, samples).unwrap();
            let libjxl = common::decode(&stream);
            assert_eq!((libjxl.width, libjxl.height), size);
            assert_eq!(libjxl.num_channels as usize, P::CHANNELS);
            assert!(
                libjxl.samples == DecodedSamples::$variant(samples.to_vec()),
                "libjxl disagrees at {size:?}"
            );
            #[cfg(feature = "decode")]
            {
                let decoded: ImageBuf<P> = JxlDecoder::new().decode_image(&stream).unwrap();
                let dimensions = decoded.dimensions();
                assert_eq!((dimensions.width(), dimensions.height()), size);
                assert!(
                    decoded.as_samples() == samples,
                    "jxl-rs disagrees at {size:?}"
                );
            }
            stream
        }
    };
}
exact!(exact_8, u8, U8);
exact!(exact_16, u16, U16);

/// One group, then several: a second one of a single column or row, and a full grid.
const SIZES: [(u32, u32); 8] = [
    (1, 1),
    (3, 7),
    (64, 100),
    (256, 256),
    (257, 3),
    (3, 257),
    (300, 270),
    (520, 260),
];

/// A pseudo-random sequence of 32-bit values (a linear congruential generator's high bits).
fn noise() -> impl Iterator<Item = u32> {
    core::iter::successors(Some(0x6A78_6C00_u64), |state| {
        Some(state.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(1))
    })
    .skip(1)
    .map(|state| (state >> 32) as u32)
}

#[test]
fn every_8_bit_layout_is_exact_at_every_size() {
    for size @ (w, h) in SIZES {
        exact_8::<Gray8>(size, &gen_u8(w, h, 1));
        exact_8::<GrayAlpha8>(size, &gen_u8(w, h, 2));
        exact_8::<Rgb8>(size, &gen_u8(w, h, 3));
        exact_8::<Rgba8>(size, &gen_u8(w, h, 4));
    }
}

#[test]
fn every_16_bit_layout_is_exact_at_every_size() {
    for size @ (w, h) in SIZES {
        exact_16::<Gray16>(size, &gen_u16(w, h, 1));
        exact_16::<GrayAlpha16>(size, &gen_u16(w, h, 2));
        exact_16::<Rgb16>(size, &gen_u16(w, h, 3));
        exact_16::<Rgba16>(size, &gen_u16(w, h, 4));
    }
}

/// The 64-bit FNV-1a hash of `files`, one after another, each from its codestream signature on: a
/// container around the codestream is not this encoder's.
fn fnv(files: &[Vec<u8>]) -> u64 {
    let codestream = |file: &Vec<u8>| {
        let start = file.windows(2).position(|pair| pair == [0xFF, 0x0A]);
        file[start.unwrap()..].to_vec()
    };
    files
        .iter()
        .flat_map(codestream)
        .fold(0xCBF2_9CE4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3)
        })
}

/// The encoder's choices, pinned to the byte: a decoder accepts a worse table or context as readily
/// as the best one. Recorded before its entropy coder moved to `gamut-bitstream` (issue #1439).
#[test]
fn the_streams_are_the_ones_recorded() {
    fn all_8<P: Pixel<Sample = u8>>(encoder: &JxlEncoder) -> u64
    where
        JxlEncoder: EncodeImage<P>,
    {
        let channels = P::CHANNELS;
        fnv(&SIZES.map(|(w, h)| encode::<P>(encoder, (w, h), &gen_u8(w, h, channels)).unwrap()))
    }
    fn all_16<P: Pixel<Sample = u16>>(encoder: &JxlEncoder) -> u64
    where
        JxlEncoder: EncodeImage<P>,
    {
        let channels = P::CHANNELS;
        fnv(&SIZES.map(|(w, h)| encode::<P>(encoder, (w, h), &gen_u16(w, h, channels)).unwrap()))
    }
    let bare = pure();
    let noise: Vec<u8> = noise()
        .take(300 * 270 * 3)
        .map(|bits| (bits >> 29) as u8)
        .collect();
    let signalled = bare
        .clone()
        .with_color(ColorSpec::AdobeRgb)
        .with_orientation(Orientation::Rotate90Cw);
    let recorded = [
        all_8::<Gray8>(&bare),
        all_8::<GrayAlpha8>(&bare),
        all_8::<Rgb8>(&bare),
        all_8::<Rgba8>(&bare),
        all_16::<Gray16>(&bare),
        all_16::<GrayAlpha16>(&bare),
        all_16::<Rgb16>(&bare),
        all_16::<Rgba16>(&bare),
        fnv(&[encode::<Rgb8>(&bare, (300, 270), &noise).unwrap()]),
        all_8::<Rgba8>(&signalled),
        all_16::<Gray16>(&signalled.with_color(ColorSpec::Pq)),
    ];
    let expected = [
        0x1ADC_B985_9AE3_188B,
        0xAE89_5BF6_B780_9B3C,
        0x679C_2EFC_64FD_53AC,
        0xEBB2_4C79_2423_062A,
        0x526D_5408_00E4_68CE,
        0xFD28_F40E_A284_11B8,
        0x7251_F5D7_6086_D4D3,
        0xFB53_0EF0_6B50_95DB,
        0x6230_F55A_649C_E39E,
        0x0E3E_EFBE_534B_9DDB,
        0x8115_7F1B_4BD8_D73B,
    ];
    assert_eq!(recorded, expected, "{recorded:#018X?}");
}

/// An LF group is 2048 samples a side, and each adds a section to the table of contents.
#[test]
fn an_image_of_two_lf_groups_is_exact() {
    exact_8::<Gray8>((2049, 2), &gen_u8(2049, 2, 1));
    exact_8::<Gray8>((2, 2049), &gen_u8(2, 2049, 1));
    exact_8::<Gray8>((2048, 2), &gen_u8(2048, 2, 1));
}

/// Pixels that jump between black and white in every channel, in step and out of it, reach the
/// largest residuals there are: 18 bits, for 16-bit chroma.
#[test]
fn the_widest_residuals_are_exact() {
    let samples: Vec<u16> = noise()
        .take(200 * 90 * 3)
        .map(|bits| if bits >> 31 == 0 { 0 } else { u16::MAX })
        .collect();
    exact_16::<Rgb16>((200, 90), &samples);
}

/// Noise, whose amplitude grows across the image: every context's distribution differs, so the
/// context map has more clusters than its short form holds.
#[test]
fn many_distributions_are_exact() {
    let samples: Vec<u16> = noise()
        .take(256 * 256 * 4)
        .enumerate()
        .map(|(index, bits)| (bits >> (16 + 15 - index / 4 % 256 / 16)) as u16)
        .collect();
    exact_16::<Rgba16>((256, 256), &samples);
}

/// Four 512 × 512 planes, each residual drawn from values that depend on the channel and on the
/// neighbour differences the context tree splits at, so that nearly all of its 324 contexts want a
/// distribution of their own: more than the 256 a stream may have.
fn a_distribution_per_context() -> Vec<u16> {
    const SIDE: usize = 512;
    // Any two of 72 values far enough apart to be different tokens.
    let value = |token: usize| match token {
        0..16 => token as i32,
        _ => (4 + token as i32 % 4) << (token / 4 - 2),
    };
    let bucket = |difference: i32| {
        [-25, -9, -3, -1, 0, 2, 8, 24]
            .iter()
            .filter(|&&threshold| difference > threshold << 8)
            .count()
    };
    let mut noise = noise();
    let mut planes = vec![vec![0i32; SIDE * SIDE]; 4];
    for (channel, plane) in planes.iter_mut().enumerate() {
        for at in 0..SIDE * SIDE {
            let bits = noise.next().unwrap() as usize;
            let anywhere = (bits >> 8) as i32 % 9000;
            plane[at] = if at < SIDE || at % SIDE == 0 || bits.is_multiple_of(4) {
                anywhere
            } else {
                let (west, north, north_west) =
                    (plane[at - 1], plane[at - SIDE], plane[at - SIDE - 1]);
                let context =
                    (channel * 9 + bucket(west - north_west)) * 9 + bucket(north_west - north);
                let token = if bits & 4 == 0 {
                    context % 18
                } else {
                    18 + context / 18
                };
                let packed = value(token);
                let residual = (packed >> 1) ^ -(packed & 1);
                let gradient = (west + north - north_west).clamp(west.min(north), west.max(north));
                gradient + residual
            };
        }
    }
    // Undo the colour transform the encoder applies.
    (0..SIDE * SIDE)
        .flat_map(|at| {
            let [y, co, cg, alpha] = [0, 1, 2, 3].map(|channel| planes[channel][at]);
            let low = 20_000 + y - (cg >> 1);
            let blue = low - (co >> 1);
            [blue + co, cg + low, blue, 20_000 + alpha].map(|sample| sample as u16)
        })
        .collect()
}

#[test]
fn more_distributions_than_a_stream_may_have_are_exact() {
    exact_16::<Rgba16>((512, 512), &a_distribution_per_context());
}

/// Two flat fields: one distribution per channel has a single symbol, or nearly.
#[test]
fn a_flat_image_costs_next_to_nothing() {
    let stream = exact_8::<Rgba8>((256, 256), &[7, 99, 201, 255].repeat(256 * 256));
    assert!(stream.len() < 400, "{} bytes", stream.len());
}

/// Both decoders agree with a libjxl-written stream of the same request on what the header says.
#[cfg(feature = "encode")]
#[test]
fn colour_and_orientation_are_signalled_as_libjxl_signals_them() {
    let size = (5, 4);
    let (gray, rgb) = (gen_u8(5, 4, 1), gen_u8(5, 4, 3));
    for color in [
        ColorSpec::Srgb,
        ColorSpec::LinearSrgb,
        ColorSpec::Pq,
        ColorSpec::Hlg,
        ColorSpec::DisplayP3,
        ColorSpec::AdobeRgb,
    ] {
        let streams = [pure(), JxlEncoder::lossless()].map(|encoder| {
            let encoder = encoder.with_color(color);
            (
                encode::<Gray8>(&encoder, size, &gray).unwrap(),
                encode::<Rgb8>(&encoder, size, &rgb).unwrap(),
            )
        });
        let [ours, libjxl] = streams.map(|(gray, rgb)| {
            // The whole encoding, custom coordinates and gamma included.
            [gray, rgb].map(|stream| format!("{:?}", common::encoded_color_profile(&stream)))
        });
        assert_eq!(ours, libjxl, "{color:?}");
    }
    for value in 1..=8 {
        let orientation = Orientation::from_exif_value(value).unwrap();
        let [ours, libjxl] = [pure(), JxlEncoder::lossless()].map(|encoder| {
            let encoder = encoder.with_orientation(orientation);
            common::decode(&encode::<Rgb8>(&encoder, size, &rgb).unwrap())
        });
        assert_eq!((ours.width, ours.height), (libjxl.width, libjxl.height));
        assert_eq!(ours.samples, libjxl.samples, "{orientation:?}");
    }
}

/// A 10- or 12-bit image in a 16-bit buffer keeps its code values.
#[cfg(feature = "decode")]
#[test]
fn a_declared_bit_depth_is_kept() {
    for (depth, bits) in [(BitDepth::Ten, 10), (BitDepth::Twelve, 12)] {
        let samples: Vec<u16> = noise()
            .take(40 * 30 * 4)
            .map(|value| (value >> (32 - bits)) as u16)
            .collect();
        let encoder = pure().with_bit_depth(depth);
        let stream = encode::<Rgba16>(&encoder, (40, 30), &samples).unwrap();
        let decoder = JxlDecoder::new().with_codestream_bit_depth(true);
        let decoded: ImageBuf<Rgba16> = decoder.decode_image(&stream).unwrap();
        assert_eq!(decoded.as_samples(), samples);
        assert_eq!(decoder.info(&stream).unwrap().bits_per_sample, bits);
    }
}

#[test]
fn a_sample_above_the_declared_depth_is_refused() {
    let encoder = pure().with_bit_depth(BitDepth::Ten);
    assert!(encode::<Gray16>(&encoder, (2, 1), &[0, 1023]).is_ok());
    let error = encode::<Gray16>(&encoder, (2, 1), &[0, 1024]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
}

/// Settings that ask for what this encoder does anyway, or that have no meaning for it, keep it in
/// use: the stream is the one it writes without them.
#[test]
fn requests_it_can_honour_are_not_declined() {
    let samples = gen_u8(20, 20, 4);
    let plain = encode::<Rgba8>(&pure(), (20, 20), &samples).unwrap();
    for encoder in [
        pure().with_modular(ModularMode::Modular),
        pure().with_effort(Effort::Lightning),
        pure().with_alpha_distance(AlphaDistance::LOSSLESS),
        pure().with_container(Container::Codestream),
    ] {
        assert!(encode::<Rgba8>(&encoder, (20, 20), &samples).unwrap() == plain);
    }
}

/// What the pure encoder declines goes to libjxl where it is compiled in, exactly as if no backend
/// had been added, and is an `Unsupported` error where it is not.
#[test]
fn a_declined_request_goes_to_libjxl_or_is_unsupported() {
    let samples = gen_u8(20, 20, 3);
    let lossy = JxlEncoder::lossy(Distance::new(1.0).unwrap());
    let settings = FrameSettings::default().with_responsive(Toggle::Off);
    let icc = common::icc_profile(&encode::<Rgb8>(&pure(), (20, 20), &samples).unwrap()).unwrap();
    for encoder in [
        lossy,
        JxlEncoder::lossless().with_frame_settings(settings),
        JxlEncoder::lossless().with_icc_profile(&icc),
    ] {
        let with_pure = encoder.clone().with_backend(PureJxlEncoder::new());
        let outcome = encode::<Rgb8>(&with_pure, (20, 20), &samples);
        if cfg!(feature = "encode") {
            assert!(outcome.unwrap() == encode::<Rgb8>(&encoder, (20, 20), &samples).unwrap());
        } else {
            assert_eq!(outcome.unwrap_err().kind(), ErrorKind::Unsupported);
        }
    }
}

/// A container needs no libjxl: this holds in a build without its encoder too.
#[test]
fn a_container_with_metadata_is_written_around_the_pure_codestream() {
    let (exif, xmp): (&[u8], &[u8]) = (b"II*\0exif", b"<x:xmpmeta xmlns:x='adobe:ns:meta/'/>");
    let samples = gen_u16(20, 20, 3);
    // 16-bit lossless is level 10, so the container is not even a choice.
    let plain = encode::<Rgb16>(&pure(), (20, 20), &samples).unwrap();
    let file = encode::<Rgb16>(&pure().with_exif(exif).with_xmp(xmp), (20, 20), &samples).unwrap();
    for file in [&plain, &file] {
        assert!(file.starts_with(b"\0\0\0\x0CJXL \r\n\x87\n"));
        assert_eq!(file[32..41], *b"\0\0\0\x09jxll\x0A");
        assert_eq!(
            common::decode(file).samples,
            DecodedSamples::U16(samples.clone())
        );
    }
    #[cfg(feature = "decode")]
    {
        let decoded: ImageBuf<Rgb16> = JxlDecoder::new().decode_image(&file).unwrap();
        assert_eq!(decoded.as_samples(), samples);
        let metadata = JxlDecoder::new().metadata(&file).unwrap();
        assert_eq!(metadata.exif.as_deref(), Some(exif));
        assert_eq!(metadata.xmp.as_deref(), Some(xmp));
    }
}

/// The law the fuzz tier searches, sampled here from a pinned seed.
#[cfg(all(feature = "decode", feature = "test-support"))]
mod law {
    use gamut_core::Gray8;
    use gamut_jxl::invariants::{Raster, a_lossless_stream_decodes_to_its_image};
    use gamut_jxl::{JxlCodestreamEncoder, JxlEncodeRequest, JxlEncoder, JxlImageRef};
    use proptest::prelude::{ProptestConfig, Strategy, prop_assert_eq, prop_oneof, proptest};
    use proptest::test_runner::RngSeed;

    use super::common::{self, DecodedSamples};
    use super::{encode, pure};

    /// The workspace property-test configuration (`docs/testing.md`): a pinned seed, bounded
    /// shrinking, and no failure persistence.
    fn config() -> ProptestConfig {
        ProptestConfig {
            cases: 256,
            max_shrink_iters: 2048,
            max_shrink_time: 10_000,
            rng_seed: RngSeed::Fixed(0x6761_6D75_745F_7078),
            failure_persistence: None,
            ..ProptestConfig::default()
        }
    }

    /// Decodes `stream` with libjxl.
    fn libjxl(stream: &[u8]) -> Raster {
        let decoded = common::decode(stream);
        let (sixteen_bit, samples) = match decoded.samples {
            DecodedSamples::U8(samples) => (false, samples.into_iter().map(u16::from).collect()),
            DecodedSamples::U16(samples) => (true, samples),
        };
        Raster {
            width: decoded.width,
            height: decoded.height,
            channels: decoded.num_channels as usize,
            sixteen_bit,
            samples,
        }
    }

    /// An image of any layout, up to 40 pixels a side, whose samples mix noise of a drawn
    /// amplitude with the two extremes.
    fn image() -> impl Strategy<Value = Raster> {
        (1u32..=40, 1u32..=40, 1usize..=4, 0u32..=16).prop_flat_map(
            |(width, height, channels, bits)| {
                let sixteen_bit = bits > 8;
                let white = if sixteen_bit { u16::MAX } else { 255 };
                let noise = ((1u32 << bits) - 1) as u16;
                let sample = prop_oneof![8 => 0..=noise, 1 => proptest::strategy::Just(white)];
                let count = width as usize * height as usize * channels;
                proptest::collection::vec(sample, count).prop_map(move |samples| Raster {
                    width,
                    height,
                    channels,
                    sixteen_bit,
                    samples,
                })
            },
        )
    }

    proptest! {
        #![proptest_config(config())]

        #[test]
        fn a_pure_stream_decodes_to_its_image(image in image()) {
            prop_assert_eq!(
                a_lossless_stream_decodes_to_its_image(&pure(), &image, libjxl),
                Ok(())
            );
        }
    }

    /// An encoder that answers every request with one stream.
    struct Fixed(Vec<u8>);

    impl JxlCodestreamEncoder for Fixed {
        fn supports(&mut self, _: &JxlEncodeRequest<'_>) -> bool {
            true
        }

        fn encode(
            &mut self,
            _: &JxlEncodeRequest<'_>,
            _: &JxlImageRef<'_>,
        ) -> gamut_core::Result<Vec<u8>> {
            Ok(self.0.clone())
        }
    }

    /// The law can fail in jxl-rs: a stream of another image breaks it, in its size or its samples.
    #[test]
    fn a_stream_of_another_image_breaks_the_law() {
        let image = |width, height, samples: &[u16]| Raster {
            width,
            height,
            channels: 1,
            sixteen_bit: false,
            samples: samples.to_vec(),
        };
        let stream = encode::<Gray8>(&pure(), (2, 1), &[3, 4]).unwrap();
        let encoder = JxlEncoder::lossless().with_backend(Fixed(stream));
        for other in [image(2, 1, &[3, 5]), image(1, 2, &[3, 4])] {
            let violation =
                a_lossless_stream_decodes_to_its_image(&encoder, &other, |_| other.clone())
                    .unwrap_err();
            assert_eq!(
                violation.to_string(),
                "a_lossless_stream_decodes_to_its_image: jxl-rs decoded another image"
            );
        }
    }

    /// The law can fail in libjxl: a decoder that returns another image breaks it, and is named.
    #[test]
    fn a_decoder_that_disagrees_breaks_the_law() {
        let image = Raster {
            width: 2,
            height: 1,
            channels: 1,
            sixteen_bit: false,
            samples: vec![3, 4],
        };
        let wrong = |stream: &[u8]| Raster {
            samples: vec![3, 5],
            ..libjxl(stream)
        };
        let violation = a_lossless_stream_decodes_to_its_image(&pure(), &image, wrong).unwrap_err();
        assert_eq!(
            violation.to_string(),
            "a_lossless_stream_decodes_to_its_image: libjxl decoded another image"
        );
    }
}

//! End-to-end round-trip and conversion-contract tests for the pure-Rust decoder: gamut encodes a
//! stream with libjxl, gamut decodes it back with jxl-rs, and the result must be **bit-exact** to
//! the source (lossless) or obey the documented channel-conversion contracts.
//!
//! These exercise the encoder and decoder as a pair, so they need both codec halves; the module is
//! compiled only when both are available (i.e. off `wasm32`, with default features).
#![cfg(all(
    feature = "encode",
    feature = "decode",
    any(not(target_arch = "wasm32"), target_os = "emscripten")
))]

mod common;

use common::{DecodedSamples, gen_u8, gen_u16};
use gamut_core::convert::{AlphaPolicy, ConvertPolicy, DepthPolicy, LumaPolicy, convert};
use gamut_core::{
    DecodeImage, Dimensions, EncodeImage, ErrorKind, Gray8, Gray16, GrayAlpha8, GrayAlpha16,
    ImageBuf, ImageRef, Pixel, Rgb8, Rgb16, Rgba8, Rgba16,
};
use gamut_jxl::{BitDepth, Container, JxlDecoder, JxlEncoder};

/// The size grid: 1x1 up to a non-square textured image, including odd dimensions.
const SIZES: [(u32, u32); 5] = [(1, 1), (3, 7), (16, 16), (17, 13), (64, 100)];

/// Emits a lossless round-trip test for one 8-bit layout, over the size grid and both containers.
macro_rules! roundtrip_u8 {
    ($name:ident, $pixel:ty) => {
        #[test]
        fn $name() {
            let ch = <$pixel as Pixel>::CHANNELS;
            for (w, h) in SIZES {
                for container in [Container::Codestream, Container::IsoBmff] {
                    let px = gen_u8(w, h, ch);
                    let dims = Dimensions::new(w, h).unwrap();
                    let img = ImageRef::<$pixel>::new(&px, dims).unwrap();
                    let bytes = JxlEncoder::lossless()
                        .with_container(container)
                        .encode_to_vec(img)
                        .unwrap();
                    let out: ImageBuf<$pixel> = JxlDecoder::new().decode_image(&bytes).unwrap();
                    assert_eq!(out.dimensions(), dims, "dims {w}x{h} {container:?}");
                    assert_eq!(
                        out.as_samples(),
                        px.as_slice(),
                        "lossless not bit-exact at {w}x{h} {container:?}"
                    );
                }
            }
        }
    };
}

/// Emits a lossless round-trip test for one 16-bit layout. It is always
/// a container, so there is no framing to sweep.
macro_rules! roundtrip_u16 {
    ($name:ident, $pixel:ty) => {
        #[test]
        fn $name() {
            let ch = <$pixel as Pixel>::CHANNELS;
            for (w, h) in SIZES {
                let px = gen_u16(w, h, ch);
                let dims = Dimensions::new(w, h).unwrap();
                let img = ImageRef::<$pixel>::new(&px, dims).unwrap();
                let bytes = JxlEncoder::lossless().encode_to_vec(img).unwrap();
                let out: ImageBuf<$pixel> = JxlDecoder::new().decode_image(&bytes).unwrap();
                assert_eq!(out.dimensions(), dims, "dims {w}x{h}");
                assert_eq!(
                    out.as_samples(),
                    px.as_slice(),
                    "lossless not bit-exact at {w}x{h}"
                );
            }
        }
    };
}

roundtrip_u8!(roundtrip_gray8, Gray8);
roundtrip_u8!(roundtrip_gray_alpha8, GrayAlpha8);
roundtrip_u8!(roundtrip_rgb8, Rgb8);
roundtrip_u8!(roundtrip_rgba8, Rgba8);
roundtrip_u16!(roundtrip_gray16, Gray16);
roundtrip_u16!(roundtrip_gray_alpha16, GrayAlpha16);
roundtrip_u16!(roundtrip_rgb16, Rgb16);
roundtrip_u16!(roundtrip_rgba16, Rgba16);

/// Encodes a lossless RGBA8 image and returns `(bytes, source pixels, dims)`.
fn encode_rgba8(w: u32, h: u32) -> (Vec<u8>, Vec<u8>, Dimensions) {
    let dims = Dimensions::new(w, h).unwrap();
    let px = gen_u8(w, h, Rgba8::CHANNELS);
    let img = ImageRef::<Rgba8>::new(&px, dims).unwrap();
    let bytes = JxlEncoder::lossless().encode_to_vec(img).unwrap();
    (bytes, px, dims)
}

#[test]
fn decode_image_into_reuses_allocation_when_dims_match() {
    let (bytes, px, dims) = encode_rgba8(17, 13);

    // Seed a destination of the matching geometry, remember its buffer identity, decode into it.
    let mut dst = ImageBuf::<Rgba8>::zeroed(dims).unwrap();
    let ptr_before = dst.as_samples().as_ptr();
    JxlDecoder::new()
        .decode_image_into(&bytes, &mut dst)
        .unwrap();
    let ptr_after = dst.as_samples().as_ptr();

    assert_eq!(dst.as_samples(), px.as_slice(), "decoded pixels correct");
    assert_eq!(
        ptr_before, ptr_after,
        "matching dimensions must reuse the destination's sample allocation"
    );
}

#[test]
fn decode_image_into_replaces_buffer_on_dimension_mismatch() {
    let (bytes, px, dims) = encode_rgba8(16, 16);

    // A destination of the wrong geometry must be replaced, and end up holding the decoded image.
    let mut dst = ImageBuf::<Rgba8>::zeroed(Dimensions::new(4, 4).unwrap()).unwrap();
    JxlDecoder::new()
        .decode_image_into(&bytes, &mut dst)
        .unwrap();
    assert_eq!(
        dst.dimensions(),
        dims,
        "destination resized to decoded dims"
    );
    assert_eq!(dst.as_samples(), px.as_slice(), "decoded pixels correct");
}

// ---- Conversion contracts: request a layout that differs from the stream's ----

#[test]
fn gray_stream_expands_to_rgb8_and_rgba8() {
    let (w, h) = (17, 13);
    let dims = Dimensions::new(w, h).unwrap();
    let gray = gen_u8(w, h, Gray8::CHANNELS);
    let img = ImageRef::<Gray8>::new(&gray, dims).unwrap();
    let bytes = JxlEncoder::lossless().encode_to_vec(img).unwrap();

    // Grayscale -> RGB8: each luminance replicated across R, G, B.
    let rgb: ImageBuf<Rgb8> = JxlDecoder::new().decode_image(&bytes).unwrap();
    assert_eq!(rgb.dimensions(), dims);
    for (i, &g) in gray.iter().enumerate() {
        assert_eq!(&rgb.as_samples()[i * 3..i * 3 + 3], &[g, g, g], "px {i}");
    }

    // Grayscale -> RGBA8: replicated colour plus a fully-opaque alpha.
    let rgba: ImageBuf<Rgba8> = JxlDecoder::new().decode_image(&bytes).unwrap();
    for (i, &g) in gray.iter().enumerate() {
        assert_eq!(
            &rgba.as_samples()[i * 4..i * 4 + 4],
            &[g, g, g, 0xFF],
            "px {i}"
        );
    }
}

#[test]
fn rgba_stream_decodes_as_rgb8_dropping_alpha() {
    let (bytes, px, dims) = encode_rgba8(16, 16);

    // Discarding a present alpha channel is a loss, so the default decoder refuses it rather than
    // deciding for the caller.
    let refused = DecodeImage::<Rgb8>::decode_image(&JxlDecoder::new(), &bytes)
        .expect_err("alpha drop must not happen silently");
    assert_eq!(refused.kind(), ErrorKind::Unsupported);

    let rgb: ImageBuf<Rgb8> = JxlDecoder::new()
        .with_convert_policy(ConvertPolicy::lossless().with_alpha(AlphaPolicy::Drop))
        .decode_image(&bytes)
        .unwrap();
    assert_eq!(rgb.dimensions(), dims);
    // Every RGB triple matches the source's colour channels; the source alpha is discarded.
    for i in 0..(16 * 16) {
        assert_eq!(
            &rgb.as_samples()[i * 3..i * 3 + 3],
            &px[i * 4..i * 4 + 3],
            "px {i}"
        );
    }
}

#[test]
fn opaque_rgba_stream_roundtrips_as_rgba8_bit_exact() {
    // An RGBA source whose alpha is entirely opaque must survive a lossless round-trip unchanged.
    let (w, h) = (16, 16);
    let dims = Dimensions::new(w, h).unwrap();
    let mut px = gen_u8(w, h, Rgba8::CHANNELS);
    for i in 0..(w * h) as usize {
        px[i * 4 + 3] = 0xFF; // force opaque alpha
    }
    let img = ImageRef::<Rgba8>::new(&px, dims).unwrap();
    let bytes = JxlEncoder::lossless().encode_to_vec(img).unwrap();
    let out: ImageBuf<Rgba8> = JxlDecoder::new().decode_image(&bytes).unwrap();
    assert_eq!(out.as_samples(), px.as_slice(), "opaque RGBA bit-exact");
}

#[test]
fn color_stream_requested_as_gray8_is_unsupported() {
    let (bytes, _px, _dims) = encode_rgba8(16, 16);
    let err = <JxlDecoder as DecodeImage<Gray8>>::decode_image(&JxlDecoder::new(), &bytes)
        .expect_err("a colour image cannot be decoded as grayscale");
    assert!(
        err.kind() == gamut_core::ErrorKind::Unsupported,
        "expected Unsupported, got {err:?}"
    );

    // ...and the same holds for the RGB (no-alpha) colour source.
    let rgb_px = gen_u8(16, 16, Rgb8::CHANNELS);
    let dims = Dimensions::new(16, 16).unwrap();
    let rgb_bytes = JxlEncoder::lossless()
        .encode_to_vec(ImageRef::<Rgb8>::new(&rgb_px, dims).unwrap())
        .unwrap();
    let err = <JxlDecoder as DecodeImage<GrayAlpha8>>::decode_image(&JxlDecoder::new(), &rgb_bytes)
        .expect_err("colour as gray+alpha is also refused");
    assert_eq!(err.kind(), gamut_core::ErrorKind::Unsupported);
}

/// The policy that permits narrowing and no other loss.
const RESCALE: ConvertPolicy = ConvertPolicy::lossless().with_depth(DepthPolicy::Rescale);

/// Asserts that `decoded` is this crate's own refusal to narrow, not the error of a later stage.
fn assert_depth_refused<T>(decoded: gamut_core::Result<T>) {
    let error = decoded
        .err()
        .expect("the narrowing must not happen silently");
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert_eq!(
        error.static_message(),
        Some("JXL: target layout is narrower than the stream; set a DepthPolicy")
    );
}

/// Asserts that a 16-bit `D` stream decodes as the 8-bit `S` only under [`RESCALE`], and then as
/// [`convert`] narrows the source.
fn assert_narrows_only_when_asked<D, S>()
where
    D: Pixel<Sample = u16>,
    S: Pixel<Sample = u8>,
    JxlEncoder: EncodeImage<D>,
    JxlDecoder: DecodeImage<S>,
{
    // Larger than the 32×32 dither of jxl-rs, which the narrowed samples must not carry.
    let (w, h) = (40, 36);
    let dims = Dimensions::new(w, h).unwrap();
    let samples = gen_u16(w, h, D::CHANNELS);
    let source = ImageRef::<D>::new(&samples, dims).unwrap();
    let bytes = JxlEncoder::lossless().encode_to_vec(source).unwrap();

    let decoder = JxlDecoder::new();
    assert_depth_refused(DecodeImage::<S>::decode_image(&decoder, &bytes));
    let mut into = ImageBuf::<S>::zeroed(dims).unwrap();
    assert_depth_refused(decoder.decode_image_into(&bytes, &mut into));
    // Half a stream is refused alike, so the refusal needs no pixels.
    let half = &bytes[..bytes.len() / 2];
    assert_depth_refused(DecodeImage::<S>::decode_image(&decoder, half));

    let want = convert::<D, S>(source, RESCALE).unwrap();
    let decoder = decoder.with_convert_policy(RESCALE);
    let narrowed: ImageBuf<S> = decoder.decode_image(&bytes).unwrap();
    assert_eq!(narrowed.dimensions(), dims);
    assert_eq!(narrowed.as_samples(), want.as_samples());
    decoder.decode_image_into(&bytes, &mut into).unwrap();
    assert_eq!(into.as_samples(), want.as_samples());
}

#[test]
fn a_sixteen_bit_stream_narrows_only_when_asked_and_as_gamut_core_does() {
    assert_narrows_only_when_asked::<Gray16, Gray8>();
    assert_narrows_only_when_asked::<GrayAlpha16, GrayAlpha8>();
    assert_narrows_only_when_asked::<Rgb16, Rgb8>();
    assert_narrows_only_when_asked::<Rgba16, Rgba8>();
    // Together with a change of the channels.
    assert_narrows_only_when_asked::<Gray16, Rgba8>();
}

/// The coded range of a stream deeper than the layout does not fit it, so the setting changes
/// neither the refusal nor the range the narrowed samples fill.
#[test]
fn the_codestream_bit_depth_does_not_permit_narrowing() {
    let dims = Dimensions::new(3, 1).unwrap();
    let bytes = JxlEncoder::lossless()
        .with_bit_depth(BitDepth::Twelve)
        .encode_to_vec(ImageRef::<Gray16>::new(&[0, 2048, 4095], dims).unwrap())
        .unwrap();

    let decoder = JxlDecoder::new().with_codestream_bit_depth(true);
    assert_depth_refused(DecodeImage::<Gray8>::decode_image(&decoder, &bytes));
    let narrowed: ImageBuf<Gray8> = decoder
        .with_convert_policy(RESCALE)
        .decode_image(&bytes)
        .unwrap();
    assert_eq!(narrowed.as_samples(), [0, 128, 255]);
}

/// A lossless 4 × 1 grayscale image of the 32-bit floats 0.0, 0.1, 0.7 and 1.0, which
/// `JxlEncoder` cannot write. Encoded once by the libjxl of `gamut-jxl-sys` through its C API
/// (`bits_per_sample` 32, `exponent_bits_per_sample` 8, `JXL_TYPE_FLOAT` samples, sRGB gray).
#[rustfmt::skip]
const FLOAT_GRAY: [u8; 86] = [
    0x00, 0x00, 0x00, 0x0C, 0x4A, 0x58, 0x4C, 0x20, 0x0D, 0x0A, 0x87, 0x0A, 0x00, 0x00, 0x00, 0x14,
    0x66, 0x74, 0x79, 0x70, 0x6A, 0x78, 0x6C, 0x20, 0x00, 0x00, 0x00, 0x00, 0x6A, 0x78, 0x6C, 0x20,
    0x00, 0x00, 0x00, 0x09, 0x6A, 0x78, 0x6C, 0x6C, 0x0A, 0x00, 0x00, 0x00, 0x2D, 0x6A, 0x78, 0x6C,
    0x63, 0xFF, 0x0A, 0x00, 0x00, 0x06, 0x90, 0x03, 0x8A, 0x1B, 0x01, 0x08, 0x00, 0x01, 0x00, 0x54,
    0x00, 0x4B, 0x18, 0x8B, 0x15, 0x42, 0xFA, 0x06, 0x58, 0x7F, 0xC3, 0x9A, 0x99, 0x99, 0x7B, 0x98,
    0x99, 0xB1, 0xD5, 0xCC, 0xCC, 0x00,
];

#[test]
fn a_float_stream_needs_rescale_for_every_layout() {
    let decoder = JxlDecoder::new();
    assert!(decoder.info(&FLOAT_GRAY).unwrap().is_float);
    assert_depth_refused(DecodeImage::<Gray16>::decode_image(&decoder, &FLOAT_GRAY));
    assert_depth_refused(DecodeImage::<Gray8>::decode_image(&decoder, &FLOAT_GRAY));

    // A float has no coded range to keep, so the setting for it changes nothing.
    for coded in [false, true] {
        let decoder = decoder
            .clone()
            .with_codestream_bit_depth(coded)
            .with_convert_policy(RESCALE);
        let deep: ImageBuf<Gray16> = decoder.decode_image(&FLOAT_GRAY).unwrap();
        assert_eq!(deep.as_samples(), [0, 6554, 45874, 65535]);
        let narrow: ImageBuf<Gray8> = decoder.decode_image(&FLOAT_GRAY).unwrap();
        assert_eq!(narrow, convert(deep.as_ref(), RESCALE).unwrap());
    }
    let DecodedSamples::U16(reference) = common::decode(&FLOAT_GRAY).samples else {
        panic!("libjxl reads the fixture at 16 bits");
    };
    assert_eq!(reference, [0, 6554, 45874, 65535]);
}

/// A 12-bit image carried in u16 buffers: `with_bit_depth(12)` declares the coded depth on
/// encode, and `with_codestream_bit_depth(true)` reads it back at that depth — the pair must be
/// bit-exact on the 12-bit code values. This is the framing DNG tiles (e.g. Apple ProRAW's
/// 10-bit LinearRaw) rely on.
#[test]
fn coded_bit_depth_roundtrips_sub16_code_values_exactly() {
    let (w, h) = (17, 13);
    let dims = Dimensions::new(w, h).unwrap();
    for ch in [1usize, 3] {
        let px: Vec<u16> = gen_u16(w, h, ch).iter().map(|&s| s & 0x0FFF).collect();
        let encode = |img: &[u16]| -> Vec<u8> {
            let enc = JxlEncoder::lossless().with_bit_depth(BitDepth::Twelve);
            if ch == 1 {
                enc.encode_to_vec(ImageRef::<Gray16>::new(img, dims).unwrap())
                    .unwrap()
            } else {
                enc.encode_to_vec(ImageRef::<Rgb16>::new(img, dims).unwrap())
                    .unwrap()
            }
        };
        let bytes = encode(&px);

        // The stream declares 12-bit integer samples.
        let info = JxlDecoder::new().info(&bytes).expect("info");
        assert_eq!(info.bits_per_sample, 12);
        assert!(!info.is_float);
        assert_eq!(info.color_channels, ch as u8);
        assert!(!info.has_alpha);
        assert_eq!(info.dimensions, dims);

        // Codestream-depth decode returns the exact 12-bit code values...
        let dec = JxlDecoder::new().with_codestream_bit_depth(true);
        let got: Vec<u16> = if ch == 1 {
            let out: ImageBuf<Gray16> = dec.decode_image(&bytes).unwrap();
            out.as_samples().to_vec()
        } else {
            let out: ImageBuf<Rgb16> = dec.decode_image(&bytes).unwrap();
            out.as_samples().to_vec()
        };
        assert_eq!(got, px, "{ch}-channel 12-bit code values must round-trip");

        // ...while the default full-range decode rescales them (the two policies must differ for
        // any non-zero sample, pinning that the knob actually changes the output range).
        let full: ImageBuf<Gray16>;
        let full_samples: &[u16] = if ch == 1 {
            full = JxlDecoder::new().decode_image(&bytes).unwrap();
            full.as_samples()
        } else {
            &[]
        };
        if ch == 1 {
            for (i, (&coded, &fullr)) in px.iter().zip(full_samples).enumerate() {
                // jxl-rs renormalises through f32, so allow one code of rounding play — the
                // point here is only that full-range output is *rescaled*, not the coded values.
                let expect = (f64::from(coded) / 4095.0 * 65535.0).round() as i64;
                assert!(
                    (i64::from(fullr) - expect).abs() <= 1,
                    "full-range decode at {i}: {fullr} (want ~{expect})"
                );
            }
        }
    }
}

/// The coded-depth override is validated: wider than the sample width is a typed error.
#[test]
fn with_bit_depth_rejects_incoherent_depths() {
    let dims = Dimensions::new(4, 4).unwrap();
    let px8 = gen_u8(4, 4, 1);
    let img = ImageRef::<Gray8>::new(&px8, dims).unwrap();
    for bits in [BitDepth::Ten, BitDepth::Twelve, BitDepth::Sixteen] {
        // Each is wider than the 8-bit sample width.
        let err = JxlEncoder::lossless()
            .with_bit_depth(bits)
            .encode_to_vec(img)
            .expect_err("incoherent coded depth must be rejected");
        assert_eq!(err.kind(), gamut_core::ErrorKind::InvalidInput, "{bits:?}");
    }
    // An 8-bit override on an 8-bit layout is coherent (identity).
    assert!(
        JxlEncoder::lossless()
            .with_bit_depth(BitDepth::Eight)
            .encode_to_vec(img)
            .is_ok()
    );
}

/// `info` reports float sample types (which integer raw consumers must reject up front).
#[test]
fn info_reports_stream_properties_on_alpha_stream() {
    let dims = Dimensions::new(5, 3).unwrap();
    let px = gen_u8(5, 3, Rgba8::CHANNELS);
    let bytes = JxlEncoder::lossless()
        .encode_to_vec(ImageRef::<Rgba8>::new(&px, dims).unwrap())
        .unwrap();
    let info = JxlDecoder::new().info(&bytes).expect("info");
    assert_eq!(info.dimensions, dims);
    assert_eq!(info.bits_per_sample, 8);
    assert!(info.has_alpha);
    assert_eq!(info.extra_channels, 1);
    assert!(!info.is_cmyk);
    assert!(!info.has_gain_map);
    assert!(!info.is_float);
    assert!(!info.animated);
    // Junk input errors instead of panicking.
    assert!(JxlDecoder::new().info(&[0xFF, 0x0A]).is_err());
    assert!(JxlDecoder::new().info(&[]).is_err());
}

/// The conversion policy is readable back, and it reaches the decode.
///
/// `decode_samples` consults the policy *before* decoding, because the answer decides which layout
/// jxl-rs is asked for. A colour stream therefore cannot be presented as grayscale under the
/// default, and can once a `LumaPolicy` names the weights — and the two standards must disagree,
/// which pins that the policy's value is used rather than merely its presence.
#[test]
fn convert_policy_round_trips_and_reaches_the_decode() {
    let policy = ConvertPolicy::lossless().with_luma(LumaPolicy::Bt601);
    assert_eq!(
        JxlDecoder::new().convert_policy(),
        ConvertPolicy::lossless()
    );
    assert_eq!(
        JxlDecoder::new()
            .with_convert_policy(policy)
            .convert_policy(),
        policy
    );

    // Saturated red, so the chosen weights are plainly visible in the luma.
    let (w, h) = (16, 16);
    let dims = Dimensions::new(w, h).unwrap();
    let rgb: Vec<u8> = (0..w * h).flat_map(|_| [255u8, 0, 0]).collect();
    let bytes = JxlEncoder::lossless()
        .encode_to_vec(ImageRef::<Rgb8>::new(&rgb, dims).unwrap())
        .expect("encode");

    let refused = DecodeImage::<Gray8>::decode_image(&JxlDecoder::new(), &bytes)
        .expect_err("colour as grayscale must not be guessed");
    assert_eq!(refused.kind(), ErrorKind::Unsupported);
    // The refusal must come from this crate, before the entropy decode -- not from gamut-core
    // afterwards. Both would report Unsupported, so the origin is what distinguishes "declined the
    // request" from "decoded the whole image and then declined".
    assert_eq!(refused.origin(), Some("gamut-jxl"));

    let bt601: ImageBuf<Gray8> = JxlDecoder::new()
        .with_convert_policy(ConvertPolicy::lossless().with_luma(LumaPolicy::Bt601))
        .decode_image(&bytes)
        .expect("bt601 decode");
    let bt709: ImageBuf<Gray8> = JxlDecoder::new()
        .with_convert_policy(ConvertPolicy::lossless().with_luma(LumaPolicy::Bt709))
        .decode_image(&bytes)
        .expect("bt709 decode");
    assert_eq!(bt601.as_samples()[0], 76); // round(0.299 * 255)
    assert_eq!(bt709.as_samples()[0], 54); // round(0.2126 * 255)

    // A grayscale stream still reaches a grayscale target with no policy at all: the guard must
    // narrow to "colour source", not to "grayscale target".
    let gray: Vec<u8> = (0..w * h).map(|i| (i % 256) as u8).collect();
    let gray_bytes = JxlEncoder::lossless()
        .encode_to_vec(ImageRef::<Gray8>::new(&gray, dims).unwrap())
        .expect("encode grey");
    let back: ImageBuf<Gray8> = JxlDecoder::new()
        .decode_image(&gray_bytes)
        .expect("grey decode needs no policy");
    assert_eq!(back.as_samples(), gray.as_slice());
}

#[test]
fn the_codestream_bit_depth_holds_through_a_layout_change() {
    // Ten-bit pixels, the alpha of the first opaque and of the second clear.
    let dims = Dimensions::new(2, 1).unwrap();
    let encoder = JxlEncoder::lossless().with_bit_depth(BitDepth::Ten);
    let decoder = JxlDecoder::new().with_codestream_bit_depth(true);

    // Alpha that is added is opaque at the coded depth, not at 65535.
    let rgb: [u16; 6] = [0, 511, 1023, 7, 8, 9];
    let bytes = encoder
        .encode_to_vec(ImageRef::<Rgb16>::new(&rgb, dims).unwrap())
        .unwrap();
    let want: [u16; 8] = [0, 511, 1023, 1023, 7, 8, 9, 1023];
    let added: ImageBuf<Rgba16> = decoder.decode_image(&bytes).unwrap();
    assert_eq!(added.as_samples(), want);
    let mut into = ImageBuf::<Rgba16>::new(vec![0; 8], dims).unwrap();
    decoder.decode_image_into(&bytes, &mut into).unwrap();
    assert_eq!(into.as_samples(), want);

    // Alpha that is composited weighs as much as its coded depth says.
    let rgba: [u16; 8] = [0, 511, 1023, 1023, 7, 8, 9, 0];
    let bytes = encoder
        .encode_to_vec(ImageRef::<Rgba16>::new(&rgba, dims).unwrap())
        .unwrap();
    let over_white = ConvertPolicy::lossless()
        .with_alpha(AlphaPolicy::CompositeOver)
        .with_background([u16::MAX; 3]);
    let flat: ImageBuf<Rgb16> = decoder
        .with_convert_policy(over_white)
        .decode_image(&bytes)
        .unwrap();
    assert_eq!(flat.as_samples(), [0, 511, 1023, 1023, 1023, 1023]);
}

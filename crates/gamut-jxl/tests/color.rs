//! Colour-signalling differential tests against the reference libjxl oracle:
//!
//! - each [`ColorSpec`] variant produces exactly the structured colour encoding it promises
//!   (verified field-by-field via `JxlDecoderGetColorAsEncodedProfile`);
//! - lossless streams stay **bit-exact** through gamut's pure-Rust decoder for every built-in
//!   colour spec (colour signalling never touches the samples);
//! - an ICC profile set with `with_icc_profile` is carried verbatim (byte-exact ICC round-trip through the
//!   oracle) and replaces the structured encoding;
//! - `JxlInfo::color_encoding` reports the encoding libjxl wrote, as code points where they can
//!   state it;
//! - structural ICC mismatches (wrong colour family, truncated profile) are typed errors.
//!
//! Uses both codec halves; compiled only when both are available.
#![cfg(all(
    feature = "encode",
    feature = "decode",
    any(not(target_arch = "wasm32"), target_os = "emscripten")
))]

mod common;

use common::{DecodedSamples, decode, encoded_color_profile, gen_u8, gen_u16, icc_profile};
use gamut_core::{
    DecodeImage, Dimensions, EncodeImage, ErrorKind, Gray8, Gray16, ImageBuf, ImageRef, Rgb8, Rgb16,
};
use gamut_jxl::{ColorSpec, Distance, JxlColorEncoding, JxlDecoder, JxlEncoder, JxlTransfer};
use gamut_jxl_sys::{encode as enc, types as ty};

/// Encodes a deterministic 24x17 RGB8 image losslessly with the given colour spec.
fn encode_rgb8(color: ColorSpec) -> Vec<u8> {
    encode_rgb8_with(JxlEncoder::lossless().with_color(color))
}

/// Encodes the same deterministic 24x17 RGB8 image with `encoder`.
fn encode_rgb8_with(encoder: JxlEncoder) -> Vec<u8> {
    let dims = Dimensions::new(24, 17).unwrap();
    let samples = gen_u8(24, 17, 3);
    let image = ImageRef::<Rgb8>::new(&samples, dims).unwrap();
    let mut out = Vec::new();
    encoder
        .encode_image(image, &mut out)
        .expect("encode failed");
    out
}

/// Encodes a deterministic 24x17 RGB16 image losslessly with the given colour spec.
fn encode_rgb16(color: ColorSpec) -> (Vec<u16>, Vec<u8>) {
    let dims = Dimensions::new(24, 17).unwrap();
    let samples = gen_u16(24, 17, 3);
    let image = ImageRef::<Rgb16>::new(&samples, dims).unwrap();
    let mut out = Vec::new();
    JxlEncoder::lossless()
        .with_color(color)
        .encode_image(image, &mut out)
        .expect("encode failed");
    (samples, out)
}

/// Asserts the oracle-reported structured encoding matches the expected signal fields.
fn assert_signalled(
    jxl: &[u8],
    space: ty::JxlColorSpace,
    transfer: ty::JxlTransferFunction,
    primaries: ty::JxlPrimaries,
) {
    let enc = encoded_color_profile(jxl).expect("stream should carry a structured encoding");
    assert_eq!(enc.color_space, space, "colour space");
    assert_eq!(enc.transfer_function, transfer, "transfer function");
    assert_eq!(enc.white_point, ty::JxlWhitePoint::D65, "white point");
    if space != ty::JxlColorSpace::GRAY {
        assert_eq!(enc.primaries, primaries, "primaries");
    }
}

#[test]
fn srgb_default_signals_srgb() {
    let jxl = encode_rgb8(ColorSpec::Srgb);
    assert_signalled(
        &jxl,
        ty::JxlColorSpace::RGB,
        ty::JxlTransferFunction::SRGB,
        ty::JxlPrimaries::SRGB,
    );
    // `with_color` untouched must signal the same thing as the explicit default.
    let dims = Dimensions::new(24, 17).unwrap();
    let samples = gen_u8(24, 17, 3);
    let image = ImageRef::<Rgb8>::new(&samples, dims).unwrap();
    let mut plain = Vec::new();
    JxlEncoder::lossless()
        .encode_image(image, &mut plain)
        .unwrap();
    assert_eq!(
        plain, jxl,
        "default and explicit sRGB must encode identically"
    );
}

#[test]
fn linear_srgb_signals_linear_transfer() {
    let jxl = encode_rgb8(ColorSpec::LinearSrgb);
    assert_signalled(
        &jxl,
        ty::JxlColorSpace::RGB,
        ty::JxlTransferFunction::LINEAR,
        ty::JxlPrimaries::SRGB,
    );
}

#[test]
fn pq_signals_bt2100_pq() {
    let (_, jxl) = encode_rgb16(ColorSpec::Pq);
    assert_signalled(
        &jxl,
        ty::JxlColorSpace::RGB,
        ty::JxlTransferFunction::PQ,
        ty::JxlPrimaries::BT2100,
    );
}

#[test]
fn hlg_signals_bt2100_hlg() {
    let (_, jxl) = encode_rgb16(ColorSpec::Hlg);
    assert_signalled(
        &jxl,
        ty::JxlColorSpace::RGB,
        ty::JxlTransferFunction::HLG,
        ty::JxlPrimaries::BT2100,
    );
}

#[test]
fn display_p3_signals_p3_primaries_with_the_srgb_curve() {
    let jxl = encode_rgb8(ColorSpec::DisplayP3);
    assert_signalled(
        &jxl,
        ty::JxlColorSpace::RGB,
        ty::JxlTransferFunction::SRGB,
        ty::JxlPrimaries::P3,
    );
    assert_reports_cicp(&jxl, 12, 13);
}

/// The coordinates and the gamma, as libjxl and [`JxlInfo`](gamut_jxl::JxlInfo) read them back, from
/// a lossless and a lossy stream. The stream holds the coordinates in millionths, and the gamma in
/// steps of 1e-7.
#[test]
fn adobe_rgb_signals_its_primaries_and_gamma() {
    let expected = [[0.64, 0.33], [0.21, 0.71], [0.15, 0.06]];
    let gamma = 256.0 / 563.0;
    let lossy = JxlEncoder::lossy(Distance::new(1.0).unwrap());
    for encoder in [JxlEncoder::lossless(), lossy] {
        let jxl = encode_rgb8_with(encoder.with_color(ColorSpec::AdobeRgb));
        assert_signalled(
            &jxl,
            ty::JxlColorSpace::RGB,
            ty::JxlTransferFunction::GAMMA,
            ty::JxlPrimaries::CUSTOM,
        );
        let read = encoded_color_profile(&jxl).unwrap();
        let primaries = [
            read.primaries_red_xy,
            read.primaries_green_xy,
            read.primaries_blue_xy,
        ];
        for (read, expected) in primaries.as_flattened().iter().zip(expected.as_flattened()) {
            assert!((read - expected).abs() <= 5e-7, "{primaries:?}");
        }
        assert!((read.gamma - gamma).abs() <= 1e-7, "{}", read.gamma);

        let JxlColorEncoding::Custom(custom) = reported(&jxl) else {
            panic!("not custom: {:?}", reported(&jxl));
        };
        let primaries = custom.primaries.expect("RGB has primaries");
        for (read, expected) in primaries.as_flattened().iter().zip(expected.as_flattened()) {
            assert!((f64::from(*read) - expected).abs() <= 5e-7, "{custom:?}");
        }
        let JxlTransfer::Gamma(read) = custom.transfer else {
            panic!("not a gamma: {custom:?}");
        };
        assert!((f64::from(read) - gamma).abs() <= 1e-7, "{read}");
    }
}

/// A lossy stream of a wide-gamut image decodes to the space it signals, in both decoders: read as
/// sRGB instead, a saturated colour would be far off.
#[test]
fn lossy_wide_gamut_decodes_in_its_own_space() {
    let pixel = [40u8, 200, 60];
    let samples = pixel.repeat(24 * 17);
    let image = ImageRef::<Rgb8>::new(&samples, Dimensions::new(24, 17).unwrap()).unwrap();
    for color in [ColorSpec::DisplayP3, ColorSpec::AdobeRgb] {
        let jxl = JxlEncoder::lossy(Distance::new(0.5).unwrap())
            .with_color(color)
            .encode_to_vec(image)
            .unwrap();
        let gamut: ImageBuf<Rgb8> = JxlDecoder::new().decode_image(&jxl).unwrap();
        let DecodedSamples::U8(libjxl) = decode(&jxl).samples else {
            panic!("an 8-bit stream decodes to 8 bits");
        };
        for (name, decoded) in [("jxl-rs", gamut.as_samples()), ("libjxl", &libjxl)] {
            for (got, want) in decoded.iter().zip(&samples) {
                assert!(got.abs_diff(*want) <= 3, "{name}, {color:?}: {got}, {want}");
            }
        }
    }
}

#[test]
fn gray_pq_signals_gray_color_space() {
    let dims = Dimensions::new(9, 11).unwrap();
    let samples = gen_u16(9, 11, 1);
    let image = ImageRef::<Gray16>::new(&samples, dims).unwrap();
    let mut jxl = Vec::new();
    JxlEncoder::lossless()
        .with_color(ColorSpec::Pq)
        .encode_image(image, &mut jxl)
        .expect("encode failed");
    assert_signalled(
        &jxl,
        ty::JxlColorSpace::GRAY,
        ty::JxlTransferFunction::PQ,
        ty::JxlPrimaries::BT2100,
    );
}

#[test]
fn lossless_is_bit_exact_for_every_built_in_color_spec() {
    // Colour signalling declares interpretation; it must never alter lossless samples, and jxl-rs
    // passes non-XYB streams through in the embedded profile without any CMS transform.
    for color in [
        ColorSpec::Srgb,
        ColorSpec::LinearSrgb,
        ColorSpec::Pq,
        ColorSpec::Hlg,
        ColorSpec::DisplayP3,
        ColorSpec::AdobeRgb,
    ] {
        let (samples, jxl) = encode_rgb16(color);

        let image: ImageBuf<Rgb16> = JxlDecoder::new()
            .decode_image(&jxl)
            .unwrap_or_else(|e| panic!("gamut decode failed for {color:?}: {e:?}"));
        assert_eq!(image.as_samples(), samples.as_slice(), "gamut ({color:?})");

        let oracle = decode(&jxl);
        assert_eq!(
            oracle.samples,
            DecodedSamples::U16(samples.clone()),
            "oracle ({color:?})"
        );
    }
}

/// A real sRGB ICC profile, synthesized by libjxl itself from a plain sRGB stream.
fn srgb_icc() -> Vec<u8> {
    icc_profile(&encode_rgb8(ColorSpec::Srgb)).expect("oracle should synthesize an sRGB profile")
}

#[test]
fn icc_profile_is_carried_verbatim() {
    let icc = srgb_icc();
    let jxl = encode_rgb8_with(JxlEncoder::lossless().with_icc_profile(&icc));

    // An attached ICC profile replaces the structured encoding...
    assert!(
        encoded_color_profile(&jxl).is_none(),
        "ICC streams must not report a structured encoding"
    );
    // ...and comes back byte-for-byte.
    assert_eq!(
        icc_profile(&jxl).expect("ICC profile must be readable"),
        icc,
        "attached ICC bytes must round-trip exactly"
    );

    // The samples themselves are untouched: lossless stays bit-exact in gamut's decoder.
    let samples = gen_u8(24, 17, 3);
    let image: ImageBuf<Rgb8> = JxlDecoder::new()
        .decode_image(&jxl)
        .expect("gamut decode of an ICC stream failed");
    assert_eq!(image.as_samples(), samples.as_slice());
}

#[test]
fn gray_icc_on_gray_image_roundtrips() {
    // Synthesize a genuine grayscale profile from a plain gray stream first.
    let dims = Dimensions::new(9, 11).unwrap();
    let samples = gen_u8(9, 11, 1);
    let image = ImageRef::<Gray8>::new(&samples, dims).unwrap();
    let mut plain = Vec::new();
    JxlEncoder::lossless()
        .encode_image(image, &mut plain)
        .unwrap();
    let gray_icc = icc_profile(&plain).expect("oracle should synthesize a gray profile");

    let image = ImageRef::<Gray8>::new(&samples, dims).unwrap();
    let mut jxl = Vec::new();
    JxlEncoder::lossless()
        .with_icc_profile(&gray_icc)
        .encode_image(image, &mut jxl)
        .expect("gray ICC encode failed");
    assert_eq!(icc_profile(&jxl).expect("ICC must be readable"), gray_icc);
}

#[test]
fn icc_color_family_mismatch_is_rejected() {
    let rgb_icc = srgb_icc();
    let dims = Dimensions::new(9, 11).unwrap();
    let samples = gen_u8(9, 11, 1);
    let image = ImageRef::<Gray8>::new(&samples, dims).unwrap();
    let mut out = Vec::new();
    let err = JxlEncoder::lossless()
        .with_icc_profile(&rgb_icc)
        .encode_image(image, &mut out)
        .expect_err("an RGB profile on a grayscale image must be rejected");
    assert_eq!(err.kind(), ErrorKind::InvalidInput, "{err:?}");
    assert!(out.is_empty(), "no output on the rejected path");
}

#[test]
fn truncated_icc_is_rejected() {
    let dims = Dimensions::new(9, 11).unwrap();
    let samples = gen_u8(9, 11, 3);
    let image = ImageRef::<Rgb8>::new(&samples, dims).unwrap();
    let mut out = Vec::new();
    let err = JxlEncoder::lossless()
        .with_icc_profile(&[0u8; 64])
        .encode_image(image, &mut out)
        .expect_err("a truncated ICC profile must be rejected");
    assert_eq!(err.kind(), ErrorKind::InvalidInput, "{err:?}");
}

#[test]
fn decoder_surfaces_the_embedded_icc_profile() {
    let icc = srgb_icc();
    let jxl = encode_rgb8_with(JxlEncoder::lossless().with_icc_profile(&icc));
    let embedded = JxlDecoder::new()
        .embedded_icc_profile(&jxl)
        .expect("metadata parse failed")
        .expect("an ICC stream must surface its profile");
    assert_eq!(
        embedded, icc,
        "surfaced ICC bytes must match what was attached"
    );
}

#[test]
fn info_reports_whether_pixels_decode_into_the_embedded_profile() {
    // Lossless keeps the original colour space; lossy codes XYB, which decodes to sRGB rather
    // than into the embedded ICC profile.
    let icc = srgb_icc();
    let lossless = encode_rgb8_with(JxlEncoder::lossless().with_icc_profile(&icc));
    assert!(
        JxlDecoder::new()
            .info(&lossless)
            .unwrap()
            .uses_original_profile
    );

    let samples = gen_u8(24, 17, 3);
    let image = ImageRef::<Rgb8>::new(&samples, Dimensions::new(24, 17).unwrap()).unwrap();
    let mut lossy = Vec::new();
    JxlEncoder::lossy(Distance::new(1.0).unwrap())
        .with_icc_profile(&icc)
        .encode_image(image, &mut lossy)
        .expect("lossy ICC encode failed");
    assert!(
        !JxlDecoder::new()
            .info(&lossy)
            .unwrap()
            .uses_original_profile
    );
}

#[test]
fn decoder_reports_no_embedded_icc_for_structured_encodings() {
    // Structured encodings (sRGB, PQ, ...) carry no profile bytes: `None`, not a synthesized ICC.
    for color in [ColorSpec::Srgb, ColorSpec::Pq] {
        let jxl = encode_rgb8(color);
        assert_eq!(
            JxlDecoder::new()
                .embedded_icc_profile(&jxl)
                .expect("metadata parse failed"),
            None,
            "{color:?} must not report an embedded ICC profile"
        );
    }
}

#[test]
fn lossy_pq_encodes_and_decodes() {
    // Lossy (XYB) with an HDR transfer signalled: libjxl converts through its built-in CMS on
    // encode, and jxl-rs renders back to the embedded PQ encoding on decode.
    let dims = Dimensions::new(24, 17).unwrap();
    let samples = gen_u16(24, 17, 3);
    let image = ImageRef::<Rgb16>::new(&samples, dims).unwrap();
    let mut jxl = Vec::new();
    JxlEncoder::lossy(Distance::new(1.0).unwrap())
        .with_color(ColorSpec::Pq)
        .encode_image(image, &mut jxl)
        .expect("lossy PQ encode failed");
    assert_signalled(
        &jxl,
        ty::JxlColorSpace::RGB,
        ty::JxlTransferFunction::PQ,
        ty::JxlPrimaries::BT2100,
    );

    let image: ImageBuf<Rgb16> = JxlDecoder::new()
        .decode_image(&jxl)
        .expect("gamut decode of a lossy PQ stream failed");
    assert_eq!(image.dimensions(), dims);
    // XYB round-trips are approximate; sanity-bound the reconstruction error rather than pinning
    // the exact tolerance of a perceptual pipeline in an HDR transfer domain.
    let mut sse = 0.0f64;
    for (&a, &b) in image.as_samples().iter().zip(&samples) {
        let d = f64::from(a) - f64::from(b);
        sse += d * d;
    }
    let mse = sse / samples.len() as f64;
    let psnr = 20.0 * 65535.0f64.log10() - 10.0 * mse.log10();
    assert!(psnr >= 30.0, "lossy PQ PSNR too low: {psnr:.1} dB");
}

/// Encodes a flat mid-grey 24x17 RGB8 image directly through libjxl with a structured `color`,
/// which `ColorSpec` need not offer; lossless, or at distance 1.
fn encode_structured(color: &ty::JxlColorEncoding, lossless: bool) -> Vec<u8> {
    let ok = enc::JxlEncoderStatus::SUCCESS;
    let format = ty::JxlPixelFormat {
        num_channels: 3,
        data_type: ty::JxlDataType::UINT8,
        endianness: ty::JxlEndianness::NATIVE,
        align: 0,
    };
    let pixels = [128u8; 24 * 17 * 3];
    let mut out = vec![0u8; 64 * 1024];
    // SAFETY: every pointer is to a live local of the type the call takes, the pixel and output
    // lengths are those of the buffers, and the encoder is used only between create and destroy.
    unsafe {
        let encoder = enc::JxlEncoderCreate(core::ptr::null());
        assert!(!encoder.is_null(), "JxlEncoderCreate returned null");
        let mut info = core::mem::MaybeUninit::<ty::JxlBasicInfo>::zeroed();
        enc::JxlEncoderInitBasicInfo(info.as_mut_ptr());
        let mut info = info.assume_init();
        info.xsize = 24;
        info.ysize = 17;
        info.bits_per_sample = 8;
        info.uses_original_profile = if lossless {
            ty::JxlBool::TRUE
        } else {
            ty::JxlBool::FALSE
        };
        assert_eq!(enc::JxlEncoderSetBasicInfo(encoder, &info), ok);
        assert_eq!(enc::JxlEncoderSetColorEncoding(encoder, color), ok);
        let settings = enc::JxlEncoderFrameSettingsCreate(encoder, core::ptr::null());
        assert_eq!(
            if lossless {
                enc::JxlEncoderSetFrameLossless(settings, ty::JxlBool::TRUE)
            } else {
                enc::JxlEncoderSetFrameDistance(settings, 1.0)
            },
            ok
        );
        assert_eq!(
            enc::JxlEncoderAddImageFrame(settings, &format, pixels.as_ptr().cast(), pixels.len()),
            ok
        );
        enc::JxlEncoderCloseInput(encoder);
        let (mut next, mut available) = (out.as_mut_ptr(), out.len());
        let status = enc::JxlEncoderProcessOutput(encoder, &mut next, &mut available);
        enc::JxlEncoderDestroy(encoder);
        assert_eq!(status, ok, "the stream must fit the output buffer");
        out.truncate(out.len() - available);
    }
    out
}

/// A D65 RGB encoding with built-in primaries and transfer function.
fn structured(
    primaries: ty::JxlPrimaries,
    transfer_function: ty::JxlTransferFunction,
) -> ty::JxlColorEncoding {
    ty::JxlColorEncoding {
        color_space: ty::JxlColorSpace::RGB,
        white_point: ty::JxlWhitePoint::D65,
        white_point_xy: [0.0; 2],
        primaries,
        primaries_red_xy: [0.0; 2],
        primaries_green_xy: [0.0; 2],
        primaries_blue_xy: [0.0; 2],
        transfer_function,
        gamma: 0.0,
        rendering_intent: ty::JxlRenderingIntent::RELATIVE,
    }
}

/// The colour encoding the header probe reports.
fn reported(jxl: &[u8]) -> JxlColorEncoding {
    JxlDecoder::new()
        .info(jxl)
        .expect("header probe failed")
        .color_encoding
}

/// Asserts the probe reports exactly the given primaries and transfer, as full-range RGB.
fn assert_reports_cicp(jxl: &[u8], primaries: u16, transfer: u16) {
    let cicp = reported(jxl).cicp().expect("code points");
    assert_eq!(
        (cicp.color_primaries, cicp.transfer_characteristics),
        (primaries, transfer)
    );
    assert_eq!((cicp.matrix_coefficients, cicp.full_range), (0, true));
}

#[test]
fn info_reports_each_structured_encoding_as_code_points() {
    use ty::{JxlPrimaries as P, JxlTransferFunction as T};
    for (primaries, transfer, expected) in [
        (P::SRGB, T::SRGB, (1, 13)),
        (P::SRGB, T::LINEAR, (1, 8)),
        (P::P3, T::SRGB, (12, 13)),
        (P::BT2100, T::PQ, (9, 16)),
        (P::BT2100, T::HLG, (9, 18)),
    ] {
        for lossless in [true, false] {
            let jxl = encode_structured(&structured(primaries, transfer), lossless);
            assert_signalled(&jxl, ty::JxlColorSpace::RGB, transfer, primaries);
            let info = JxlDecoder::new().info(&jxl).unwrap();
            assert_eq!(info.uses_original_profile, lossless);
            assert_reports_cicp(&jxl, expected.0, expected.1);
        }
    }
}

#[test]
fn info_reports_the_values_of_an_encoding_code_points_cannot_state() {
    let srgb = structured(ty::JxlPrimaries::SRGB, ty::JxlTransferFunction::SRGB);
    let gamma = ty::JxlColorEncoding {
        transfer_function: ty::JxlTransferFunction::GAMMA,
        gamma: 1.0 / 2.2,
        ..srgb
    };
    // Adobe RGB (1998) primaries.
    let custom_primaries = ty::JxlColorEncoding {
        primaries: ty::JxlPrimaries::CUSTOM,
        primaries_red_xy: [0.64, 0.33],
        primaries_green_xy: [0.21, 0.71],
        primaries_blue_xy: [0.15, 0.06],
        ..srgb
    };
    let adobe = [[0.64, 0.33], [0.21, 0.71], [0.15, 0.06]];
    let bt709 = [[0.64, 0.33], [0.30, 0.60], [0.15, 0.06]];
    for (color, primaries, transfer) in [
        (gamma, bt709, JxlTransfer::Gamma(1.0 / 2.2)),
        (custom_primaries, adobe, JxlTransfer::Cicp(13)),
    ] {
        for lossless in [true, false] {
            let jxl = encode_structured(&color, lossless);
            assert!(encoded_color_profile(&jxl).is_some(), "must be structured");
            let JxlColorEncoding::Custom(custom) = reported(&jxl) else {
                panic!("not custom: {:?}", reported(&jxl));
            };
            let near =
                |a: [f32; 2], b: [f32; 2]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 2e-5);
            assert!(near(custom.white_point, [0.3127, 0.3290]), "{custom:?}");
            let stated = custom.primaries.unwrap();
            assert!(
                stated.iter().zip(primaries).all(|(&a, b)| near(a, b)),
                "{custom:?}"
            );
            match (custom.transfer, transfer) {
                (JxlTransfer::Gamma(a), JxlTransfer::Gamma(b)) => assert!((a - b).abs() < 1e-7),
                (a, b) => assert_eq!(a, b),
            }
        }
    }
}

/// Encodes a flat RGB8 image of `value` with `icc` attached, at distance 1.
fn encode_flat_lossy_with_icc(value: u8, icc: &[u8]) -> Vec<u8> {
    let samples = [value; 24 * 17 * 3];
    let image = ImageRef::<Rgb8>::new(&samples, Dimensions::new(24, 17).unwrap()).unwrap();
    JxlEncoder::lossy(Distance::new(1.0).unwrap())
        .with_icc_profile(icc)
        .encode_to_vec(image)
        .expect("lossy ICC encode failed")
}

#[test]
fn info_reports_an_icc_profile_only_while_the_stream_holds_one() {
    // Lossless keeps the profile. Lossy replaces one that a structured encoding expresses.
    let icc = icc_profile(&encode_structured(
        &structured(ty::JxlPrimaries::P3, ty::JxlTransferFunction::SRGB),
        true,
    ))
    .expect("oracle should synthesize a Display P3 profile");
    let lossless = encode_rgb8_with(JxlEncoder::lossless().with_icc_profile(&icc));
    assert_eq!(reported(&lossless), JxlColorEncoding::Icc);
    assert_eq!(reported(&lossless).cicp(), None);
    assert_reports_cicp(&encode_flat_lossy_with_icc(128, &icc), 12, 13);
}

#[test]
fn lossy_stream_with_an_icc_profile_decodes_to_srgb() {
    // An sRGB profile whose curves have the exponent 2.0 instead of 2.4 (`s15Fixed16Number`), and
    // whose `cicp` tag, which libjxl would believe over the curves, is renamed to an unknown one.
    // No structured encoding expresses it, so libjxl keeps the profile.
    let mut icc = srgb_icc();
    let edits: [([u8; 4], [u8; 4]); 2] = [
        ([0x00, 0x02, 0x66, 0x66], [0x00, 0x02, 0x00, 0x00]),
        (*b"cicp", *b"xxxx"),
    ];
    for (from, to) in edits {
        assert!(icc.windows(4).any(|bytes| bytes == from), "no {from:x?}");
        for at in 0..icc.len() - 3 {
            if icc[at..at + 4] == from {
                icc[at..at + 4].copy_from_slice(&to);
            }
        }
    }

    let jxl = encode_flat_lossy_with_icc(128, &icc);
    assert_eq!(reported(&jxl), JxlColorEncoding::Icc);
    let image: ImageBuf<Rgb8> = JxlDecoder::new().decode_image(&jxl).unwrap();
    // 128 in the profile is linear 0.279, which sRGB codes as 144.
    for &sample in image.as_samples() {
        assert!(sample.abs_diff(144) <= 2, "{sample} is not the sRGB value");
    }
}

//! Differential tests for [`FrameSettings`] against a **direct libjxl C-API encode**: for every
//! value of every setting, in both lossless and lossy mode, gamut's stream must be byte-identical to
//! the one libjxl produces when a plain C client sets the same frame setting (issue #1018). Each
//! setting is also shown to be observable — some value changes the stream — so the equality is not
//! vacuous, and the all-default settings must match a direct encode that sets nothing. The direct
//! side names each option by its literal `encode.h` id, so the comparison also pins
//! gamut-jxl-sys's constants. The group-order, resampling, coding-tool and Modular-tuning settings
//! (issue #1359) are also decoded, by the libjxl oracle and by the built-in decoder.
//!
//! The rate knobs beside the frame settings are held to libjxl here too: `Distance::from_quality`
//! against `JxlEncoderDistanceFromQuality` (issue #1242).
//!
//! Cost: about 200 libjxl encodes of a 300×280 image at the default effort, a few seconds per run
//! (2.1 s measured on a loaded 16-core host), paid by every gamut-jxl mutant.
//!
//! Compiled wherever the libjxl encoder and the built-in decoder both are.
#![cfg(all(
    feature = "encode",
    feature = "decode",
    any(not(target_arch = "wasm32"), target_os = "emscripten")
))]

mod common;

use common::{
    DecodedSamples, DirectEncode, decode, encode_direct, encode_direct_rgb8, gen_u8,
    libjxl_distance_from_quality,
};
use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8, Rgba8};
use gamut_jxl::{
    AlphaDistance, DecodingSpeed, Distance, EdgePreservingFilter, Effort, FrameSettings,
    GroupOrder, JxlDecoder, JxlEncoder, ModularGroupSize, ModularPredictor, ProgressiveDc,
    Resampling, Toggle,
};
use gamut_jxl_sys::encode::JxlEncoderFrameSettingId as Id;

// The option ids of libjxl 0.12.0's `jxl/encode.h` (`JXL_ENC_FRAME_SETTING_*`), written as
// literals rather than taken from gamut-jxl-sys's constants: the gamut side forwards through those
// constants, so a mistyped one would otherwise cancel out of the comparison.
/// `JXL_ENC_FRAME_SETTING_DECODING_SPEED`.
const DECODING_SPEED: Id = Id(1);
/// `JXL_ENC_FRAME_SETTING_RESPONSIVE`.
const RESPONSIVE: Id = Id(16);
/// `JXL_ENC_FRAME_SETTING_PROGRESSIVE_AC`.
const PROGRESSIVE_AC: Id = Id(17);
/// `JXL_ENC_FRAME_SETTING_QPROGRESSIVE_AC`.
const QPROGRESSIVE_AC: Id = Id(18);
/// `JXL_ENC_FRAME_SETTING_PROGRESSIVE_DC`.
const PROGRESSIVE_DC: Id = Id(19);
/// `JXL_ENC_FRAME_SETTING_PHOTON_NOISE` (a float option).
const PHOTON_NOISE: Id = Id(5);
/// `JXL_ENC_FRAME_SETTING_KEEP_INVISIBLE`.
const KEEP_INVISIBLE: Id = Id(12);
/// `JXL_ENC_FRAME_SETTING_BROTLI_EFFORT`.
const BROTLI_EFFORT: Id = Id(32);
/// `JXL_ENC_FRAME_SETTING_RESAMPLING`.
const RESAMPLING: Id = Id(2);
/// `JXL_ENC_FRAME_SETTING_NOISE`.
const NOISE: Id = Id(6);
/// `JXL_ENC_FRAME_SETTING_DOTS`.
const DOTS: Id = Id(7);
/// `JXL_ENC_FRAME_SETTING_PATCHES`.
const PATCHES: Id = Id(8);
/// `JXL_ENC_FRAME_SETTING_EPF`.
const EPF: Id = Id(9);
/// `JXL_ENC_FRAME_SETTING_GABORISH`.
const GABORISH: Id = Id(10);
/// `JXL_ENC_FRAME_SETTING_GROUP_ORDER`.
const GROUP_ORDER: Id = Id(13);
/// `JXL_ENC_FRAME_SETTING_GROUP_ORDER_CENTER_X`.
const GROUP_ORDER_CENTER_X: Id = Id(14);
/// `JXL_ENC_FRAME_SETTING_GROUP_ORDER_CENTER_Y`.
const GROUP_ORDER_CENTER_Y: Id = Id(15);
/// `JXL_ENC_FRAME_SETTING_MODULAR_COLOR_SPACE`.
const MODULAR_COLOR_SPACE: Id = Id(25);
/// `JXL_ENC_FRAME_SETTING_MODULAR_GROUP_SIZE`.
const MODULAR_GROUP_SIZE: Id = Id(26);
/// `JXL_ENC_FRAME_SETTING_MODULAR_PREDICTOR`.
const MODULAR_PREDICTOR: Id = Id(27);
/// `JXL_ENC_FRAME_SETTING_MODULAR_MA_TREE_LEARNING_PERCENT` (a float option).
const MODULAR_MA_TREE_LEARNING_PERCENT: Id = Id(28);
/// `JXL_ENC_FRAME_SETTING_MODULAR_NB_PREV_CHANNELS`.
const MODULAR_NB_PREV_CHANNELS: Id = Id(29);

/// Large enough to span several 256×256 groups and a non-trivial DC image, so progression has
/// passes to split and the decoding-speed tiers have groups to resize.
const W: u32 = 300;
/// See [`W`].
const H: u32 = 280;

/// The two modes every setting is checked in: lossless (Modular) and lossy at distance 1 (VarDCT).
const MODES: [Option<f32>; 2] = [None, Some(1.0)];

/// The image every test encodes.
fn pixels() -> Vec<u8> {
    gen_u8(W, H, 3)
}

/// Encodes through gamut with the given mode and frame settings at the default effort.
fn gamut(pixels: &[u8], distance: Option<f32>, settings: FrameSettings) -> Vec<u8> {
    let image = ImageRef::<Rgb8>::new(pixels, Dimensions::new(W, H).unwrap()).unwrap();
    let encoder = match distance {
        None => JxlEncoder::lossless(),
        Some(d) => JxlEncoder::lossy(Distance::new(d).unwrap()),
    };
    encoder
        .with_frame_settings(settings)
        .encode_to_vec(image)
        .unwrap()
}

/// Encodes directly through libjxl with the given mode and frame settings at the same effort.
fn direct(pixels: &[u8], distance: Option<f32>, options: &[(Id, i64)]) -> Vec<u8> {
    let effort = i64::from(Effort::default().level());
    encode_direct_rgb8(W, H, pixels, distance, effort, options)
}

/// An RGBA image whose alpha is `0` on a 32-pixel checkerboard and the [`gen_u8`] pattern
/// elsewhere, so both invisible pixels (for `KEEP_INVISIBLE`) and graded alpha (for the alpha
/// distance) are present.
fn rgba_pixels() -> Vec<u8> {
    let mut px = gen_u8(W, H, 4);
    for (i, pixel) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (i as u32 % W, i as u32 / W);
        if (x / 32 + y / 32) % 2 == 0 {
            pixel[3] = 0;
        }
    }
    px
}

/// Encodes the RGBA `pixels` through gamut with the given mode, alpha distance and frame settings
/// at the default effort.
fn gamut_rgba(
    pixels: &[u8],
    distance: Option<f32>,
    alpha_distance: Option<f32>,
    settings: FrameSettings,
) -> Vec<u8> {
    let image = ImageRef::<Rgba8>::new(pixels, Dimensions::new(W, H).unwrap()).unwrap();
    let mut encoder = match distance {
        None => JxlEncoder::lossless(),
        Some(d) => JxlEncoder::lossy(Distance::new(d).unwrap()),
    };
    if let Some(a) = alpha_distance {
        encoder = encoder.with_alpha_distance(AlphaDistance::new(a).unwrap());
    }
    encoder
        .with_frame_settings(settings)
        .encode_to_vec(image)
        .unwrap()
}

/// Encodes the RGB or RGBA `pixels` directly through libjxl with the given mode, alpha distance
/// and integer and float frame settings at the default effort.
fn direct_with(
    pixels: &[u8],
    alpha: bool,
    distance: Option<f32>,
    alpha_distance: Option<f32>,
    options: &[(Id, i64)],
    float_options: &[(Id, f32)],
) -> Vec<u8> {
    encode_direct(&DirectEncode {
        width: W,
        height: H,
        alpha,
        pixels,
        distance,
        alpha_distance,
        effort: i64::from(Effort::default().level()),
        options,
        float_options,
    })
}

/// Asserts gamut matches the direct encode for each `(settings, libjxl value)` case of option
/// `id`, in both modes, and that at least one case changes the stream in the mode named
/// `observable_in`.
fn assert_matches_direct(id: Id, cases: &[(FrameSettings, i64)], observable_in: Option<f32>) {
    let px = pixels();
    for distance in MODES {
        for &(settings, value) in cases {
            assert!(
                gamut(&px, distance, settings) == direct(&px, distance, &[(id, value)]),
                "{settings:?} (libjxl {id:?} = {value}) diverged from the direct encode at \
                 distance {distance:?}"
            );
        }
    }
    let baseline = direct(&px, observable_in, &[]);
    assert!(
        cases
            .iter()
            .any(|&(_, value)| direct(&px, observable_in, &[(id, value)]) != baseline),
        "no value of {id:?} changed the stream at distance {observable_in:?}; the comparison \
         above could not tell a dropped setting from a forwarded one"
    );
}

#[test]
fn default_settings_match_a_direct_encode_that_sets_nothing() {
    let px = pixels();
    for distance in MODES {
        assert!(
            gamut(&px, distance, FrameSettings::default()) == direct(&px, distance, &[]),
            "default frame settings diverged from an untouched libjxl at distance {distance:?}"
        );
    }
}

#[test]
fn progressive_ac_matches_a_direct_encode() {
    let base = FrameSettings::default();
    assert_matches_direct(
        PROGRESSIVE_AC,
        &[
            (base.with_progressive_ac(Toggle::Off), 0),
            (base.with_progressive_ac(Toggle::On), 1),
        ],
        Some(1.0),
    );
}

#[test]
fn qprogressive_ac_matches_a_direct_encode() {
    let base = FrameSettings::default();
    assert_matches_direct(
        QPROGRESSIVE_AC,
        &[
            (base.with_qprogressive_ac(Toggle::Off), 0),
            (base.with_qprogressive_ac(Toggle::On), 1),
        ],
        Some(1.0),
    );
}

#[test]
fn progressive_dc_matches_a_direct_encode() {
    let base = FrameSettings::default();
    assert_matches_direct(
        PROGRESSIVE_DC,
        &[
            (base.with_progressive_dc(ProgressiveDc::Off), 0),
            (base.with_progressive_dc(ProgressiveDc::OneLevel), 1),
            (base.with_progressive_dc(ProgressiveDc::TwoLevels), 2),
        ],
        Some(1.0),
    );
}

#[test]
fn responsive_matches_a_direct_encode() {
    let base = FrameSettings::default();
    assert_matches_direct(
        RESPONSIVE,
        &[
            (base.with_responsive(Toggle::Off), 0),
            (base.with_responsive(Toggle::On), 1),
        ],
        None,
    );
}

#[test]
fn decoding_speed_matches_a_direct_encode() {
    let base = FrameSettings::default();
    assert_matches_direct(
        DECODING_SPEED,
        &[
            (base.with_decoding_speed(DecodingSpeed::Tier0), 0),
            (base.with_decoding_speed(DecodingSpeed::Tier1), 1),
            (base.with_decoding_speed(DecodingSpeed::Tier2), 2),
            (base.with_decoding_speed(DecodingSpeed::Tier3), 3),
            (base.with_decoding_speed(DecodingSpeed::Tier4), 4),
        ],
        Some(1.0),
    );
}

#[test]
fn all_settings_together_match_a_direct_encode_setting_all_of_them() {
    // One encode with every field set at once, so a setting forwarded under another's id — which
    // a one-at-a-time comparison could miss if the two happened to coincide — still diverges. Both
    // AC progressions stay off: libjxl turns responsive on (and, lossless, the quantized
    // progression too) whenever one is on, which would overwrite the other values sent here.
    let px = pixels();
    let settings = FrameSettings::default()
        .with_progressive_ac(Toggle::Off)
        .with_qprogressive_ac(Toggle::Off)
        .with_progressive_dc(ProgressiveDc::TwoLevels)
        .with_responsive(Toggle::On)
        .with_decoding_speed(DecodingSpeed::Tier3);
    let options = [
        (PROGRESSIVE_AC, 0),
        (QPROGRESSIVE_AC, 0),
        (PROGRESSIVE_DC, 2),
        (RESPONSIVE, 1),
        (DECODING_SPEED, 3),
    ];
    for distance in MODES {
        assert!(
            gamut(&px, distance, settings) == direct(&px, distance, &options),
            "combined frame settings diverged from the direct encode at distance {distance:?}"
        );
    }
}

#[test]
fn keep_invisible_matches_a_direct_encode() {
    // Invisible pixels exist only under alpha, so this one is compared on the RGBA image.
    let px = rgba_pixels();
    let base = FrameSettings::default();
    let cases = [
        (base.with_keep_invisible(Toggle::Off), 0),
        (base.with_keep_invisible(Toggle::On), 1),
    ];
    for distance in MODES {
        for (settings, value) in cases {
            assert!(
                gamut_rgba(&px, distance, None, settings)
                    == direct_with(&px, true, distance, None, &[(KEEP_INVISIBLE, value)], &[]),
                "{settings:?} diverged from the direct encode at distance {distance:?}"
            );
        }
    }
    // Lossy drops invisible colour by default, so keeping it changes the stream.
    assert!(
        direct_with(&px, true, Some(1.0), None, &[(KEEP_INVISIBLE, 1)], &[])
            != direct_with(&px, true, Some(1.0), None, &[], &[]),
        "KEEP_INVISIBLE = 1 did not change the lossy stream"
    );
}

#[test]
fn photon_noise_matches_a_direct_encode_through_the_float_setter() {
    let px = pixels();
    let base = FrameSettings::default();
    // Lossless takes only ISO 0; a noisy lossless encode is refused (below).
    for (distance, iso) in [(None, 0u32), (Some(1.0), 0), (Some(1.0), 3200)] {
        let settings = base.with_photon_noise_iso(iso);
        assert!(
            gamut(&px, distance, settings)
                == direct_with(
                    &px,
                    false,
                    distance,
                    None,
                    &[],
                    &[(PHOTON_NOISE, iso as f32)]
                ),
            "photon noise ISO {iso} diverged from the direct encode at distance {distance:?}"
        );
    }
    assert!(
        direct_with(&px, false, Some(1.0), None, &[], &[(PHOTON_NOISE, 3200.0)])
            != direct(&px, Some(1.0), &[]),
        "PHOTON_NOISE = 3200 did not change the lossy stream"
    );
}

#[test]
fn photon_noise_on_lossless_is_refused_because_libjxl_decodes_it_noisy() {
    // The premise: libjxl's own lossless frame with photon noise does not decode bit-exact.
    let px = pixels();
    let noisy = direct_with(&px, false, None, None, &[], &[(PHOTON_NOISE, 3200.0)]);
    assert!(decode(&noisy).samples != DecodedSamples::U8(px.clone()));
    // So gamut refuses the combination rather than break lossless's promise.
    let image = ImageRef::<Rgb8>::new(&px, Dimensions::new(W, H).unwrap()).unwrap();
    let error = JxlEncoder::lossless()
        .with_frame_settings(FrameSettings::default().with_photon_noise_iso(3200))
        .encode_to_vec(image)
        .unwrap_err();
    assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
}

#[test]
fn brotli_effort_matches_a_direct_encode_on_the_pixel_path() {
    // No pixel-path byte depends on Brotli (gamut writes no compressed boxes), so this pins only
    // that the value is forwarded and accepted; its effect is shown on `recompress_jpeg` below.
    let px = pixels();
    let base = FrameSettings::default();
    for distance in MODES {
        for effort in [0u8, 11] {
            assert!(
                gamut(&px, distance, base.with_brotli_effort(effort))
                    == direct(&px, distance, &[(BROTLI_EFFORT, i64::from(effort))]),
                "Brotli effort {effort} diverged from the direct encode at distance {distance:?}"
            );
        }
    }
}

#[test]
fn brotli_effort_shapes_the_jpeg_reconstruction_data() {
    // The fixture's own reconstruction data is a few bytes, too little for the Brotli effort to
    // matter, so a comment segment of compressible text is spliced in after SOI: libjxl carries
    // it in the `jbrd` box, Brotli-compressed.
    let fixture: &[u8] = include_bytes!("fixtures/tiny_baseline.jpg");
    let text: Vec<u8> = (0..4000u32)
        .map(|i| b"gamut jxl brotli "[(i * 7 % 17) as usize])
        .collect();
    let length = u16::try_from(text.len() + 2).unwrap().to_be_bytes();
    let mut jpeg = fixture[..2].to_vec();
    jpeg.extend_from_slice(&[0xFF, 0xFE, length[0], length[1]]);
    jpeg.extend_from_slice(&text);
    jpeg.extend_from_slice(&fixture[2..]);
    let recompress = |settings: FrameSettings| {
        let mut out = Vec::new();
        JxlEncoder::new()
            .with_frame_settings(settings)
            .recompress_jpeg(&jpeg, &mut out)
            .unwrap();
        out
    };
    let fastest = recompress(FrameSettings::default().with_brotli_effort(0));
    let densest = recompress(FrameSettings::default().with_brotli_effort(11));
    assert_ne!(
        fastest, densest,
        "Brotli effort did not reach the jbrd data"
    );
    // Either way the original JPEG is still reconstructed bit for bit.
    for stream in [&fastest, &densest] {
        assert_eq!(common::reconstruct_jpeg(stream), jpeg);
    }
}

#[test]
fn alpha_distance_matches_a_direct_encode() {
    let px = rgba_pixels();
    for alpha_distance in [0.0, 3.0] {
        assert!(
            gamut_rgba(
                &px,
                Some(2.0),
                Some(alpha_distance),
                FrameSettings::default()
            ) == direct_with(&px, true, Some(2.0), Some(alpha_distance), &[], &[]),
            "alpha distance {alpha_distance} diverged from the direct encode"
        );
    }
    // Lossless alpha agrees with a lossless frame, which libjxl codes losslessly anyway.
    assert!(
        gamut_rgba(&px, None, Some(0.0), FrameSettings::default())
            == direct_with(&px, true, None, Some(0.0), &[], &[])
    );
    assert!(
        direct_with(&px, true, Some(2.0), Some(0.0), &[], &[])
            != direct_with(&px, true, Some(2.0), Some(3.0), &[], &[]),
        "the alpha distance did not change the stream"
    );
}

#[test]
fn lossless_alpha_decodes_exactly_at_every_colour_distance() {
    let px = rgba_pixels();
    let alpha = |s: &[u8]| -> Vec<u8> { s.as_chunks::<4>().0.iter().map(|p| p[3]).collect() };
    let direct = |d, options: &[_]| direct_with(&px, true, Some(d), Some(0.0), options, &[]);
    let oracle = |stream: &[u8]| match decode(stream).samples {
        DecodedSamples::U8(samples) => samples,
        DecodedSamples::U16(_) => panic!("an 8-bit stream decoded to 16-bit samples"),
    };
    // From distance 10 an unset resampling is sent as off; below it nothing is sent.
    let off = &[(RESAMPLING, 1)][..];
    for (distance, options) in [(2.0, &[][..]), (9.9, &[]), (10.0, off), (25.0, off)] {
        let stream = gamut_rgba(&px, Some(distance), Some(0.0), FrameSettings::default());
        assert!(stream == direct(distance, options), "distance {distance}");
        let samples = oracle(&stream);
        assert!(alpha(&samples) == alpha(&px), "libjxl at {distance}");
        // The colour really was lossy, so the exact alpha is the alpha distance's doing.
        assert!(samples != px, "colour at {distance} decoded bit-exact");
        let ours: ImageBuf<Rgba8> = JxlDecoder::new().decode_image(&stream).unwrap();
        assert!(alpha(ours.as_samples()) == alpha(&px), "ours at {distance}");
    }
    // The premise: left to itself at distance 10, libjxl loses the alpha it was told to keep.
    assert!(alpha(&oracle(&direct(10.0, &[]))) != alpha(&px));
}

#[test]
fn an_encode_without_lossless_alpha_sends_nothing_for_it() {
    // At distance 10 neither the alpha distance nor the resampling it brings may be sent.
    let px = pixels();
    let image = ImageRef::<Rgb8>::new(&px, Dimensions::new(W, H).unwrap()).unwrap();
    let stream = JxlEncoder::lossy(Distance::new(10.0).unwrap())
        .with_alpha_distance(AlphaDistance::LOSSLESS)
        .encode_to_vec(image)
        .unwrap();
    assert!(stream == direct(&px, Some(10.0), &[]));
    let px = rgba_pixels();
    for alpha in [None, Some(1.0)] {
        let stream = gamut_rgba(&px, Some(10.0), alpha, FrameSettings::default());
        assert!(stream == direct_with(&px, true, Some(10.0), alpha, &[], &[]));
    }
}

#[test]
fn distance_from_quality_equals_libjxl_s_mapping() {
    // Every integer quality the acceptance criterion names, plus quarter steps between them so the
    // `f32` subtraction libjxl performs before widening is exercised off the integers too.
    for step in 0..400u16 {
        let quality = f32::from(step) / 4.0;
        let expected = libjxl_distance_from_quality(quality);
        let ours = Distance::from_quality(quality)
            .unwrap_or_else(|e| panic!("quality {quality} refused: {e}"))
            .get();
        assert_eq!(
            ours.to_bits(),
            expected.to_bits(),
            "quality {quality}: gamut {ours} vs libjxl {expected}"
        );
    }
    // At 100 libjxl answers its lossless sentinel, which the lossy `Distance` refuses.
    assert_eq!(libjxl_distance_from_quality(100.0), 0.0);
    assert!(Distance::from_quality(100.0).is_err());
}

/// An image every coding tool has something to do on, unlike [`pixels`], whose few colours a
/// palette absorbs: three decorrelated channels of gradient and grain, a grid of isolated dark dots
/// on a flat band, and a band of one repeated glyph.
fn textured_pixels() -> Vec<u8> {
    let mut state = 0x9E37_79B9u32;
    let mut px = Vec::with_capacity((W * H * 3) as usize);
    for y in 0..H {
        for x in 0..W {
            let dot = x % 16 == 7 && y % 16 == 7;
            let glyph = x % 24 < 12 && y % 20 < 12 && ((x % 24) ^ (y % 20)) & 3 == 0;
            for c in 0..3 {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                px.push(match y {
                    0..140 => ([x * 2 / 3, y, (x + y) / 3][c] + 20 + state % 16) as u8,
                    140..210 if dot => 10,
                    210.. if glyph => 10,
                    _ => 200,
                });
            }
        }
    }
    px
}

/// Mid-grey under light grain, the one image here libjxl measures noise in: it takes the commonest
/// patch difference as the noise level, and [`textured_pixels`]' flat bands make that zero.
fn grainy_pixels() -> Vec<u8> {
    let mut state = 0x9E37_79B9u32;
    (0..W * H * 3)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (120 + state % 9) as u8
        })
        .collect()
}

/// One frame-settings value and the libjxl options a C client sets for it.
struct Case {
    settings: FrameSettings,
    options: Vec<(Id, i64)>,
    float_options: Vec<(Id, f32)>,
}

/// A [`Case`] of integer options.
fn case(settings: FrameSettings, options: &[(Id, i64)]) -> Case {
    Case {
        settings,
        options: options.to_vec(),
        float_options: Vec::new(),
    }
}

/// Encodes `px` with each case, requires gamut's stream to equal the direct one, and
/// decodes it with the libjxl oracle and the built-in decoder: bit-exact when lossless, within the
/// crate's 2-step agreement bound of each other when lossy. Returns the streams in case order.
fn assert_cases_match_and_decode(px: &[u8], distance: Option<f32>, cases: &[Case]) -> Vec<Vec<u8>> {
    let mut streams = Vec::new();
    for case in cases {
        let what = format!("{:?} at distance {distance:?}", case.settings);
        let stream = gamut(px, distance, case.settings);
        assert!(
            stream
                == direct_with(
                    px,
                    false,
                    distance,
                    None,
                    &case.options,
                    &case.float_options
                ),
            "diverged from the direct encode: {what}"
        );
        let DecodedSamples::U8(oracle) = decode(&stream).samples else {
            panic!("an 8-bit stream decoded to 16-bit samples");
        };
        let ours: ImageBuf<Rgb8> = JxlDecoder::new().decode_image(&stream).unwrap();
        if distance.is_none() {
            assert!(oracle == px, "not lossless in libjxl: {what}");
            assert!(
                ours.as_samples() == px,
                "not lossless in the built-in decoder: {what}"
            );
        } else {
            assert_eq!(oracle.len(), px.len(), "{what}");
            assert!(
                oracle
                    .iter()
                    .zip(ours.as_samples())
                    .all(|(a, b)| a.abs_diff(*b) <= 2),
                "the decoders disagree: {what}"
            );
        }
        streams.push(stream);
    }
    streams
}

/// Asserts every stream differs from the first, so no comparison above passed on a dropped setting.
#[track_caller]
fn assert_all_differ_from_the_first(streams: &[Vec<u8>]) {
    for (i, stream) in streams.iter().enumerate().skip(1) {
        assert!(*stream != streams[0], "case {i} did not change the stream");
    }
}

#[test]
fn group_order_and_its_centre_match_a_direct_encode() {
    let base = FrameSettings::default();
    let centred = base.with_group_order(GroupOrder::CenterFirst);
    let streams = assert_cases_match_and_decode(
        &textured_pixels(),
        Some(1.0),
        &[
            case(
                base.with_group_order(GroupOrder::Scanline),
                &[(GROUP_ORDER, 0)],
            ),
            // The middle of the image, (150, 140), is in the first of the 256×256 groups: moving
            // only the column, or only the row, starts from another one.
            case(centred, &[(GROUP_ORDER, 1)]),
            case(
                centred.with_group_order_center_x(W - 1),
                &[(GROUP_ORDER, 1), (GROUP_ORDER_CENTER_X, i64::from(W) - 1)],
            ),
            case(
                centred.with_group_order_center_y(H - 1),
                &[(GROUP_ORDER, 1), (GROUP_ORDER_CENTER_Y, i64::from(H) - 1)],
            ),
        ],
    );
    assert_all_differ_from_the_first(&streams);
    assert!(streams[1] != streams[2] && streams[1] != streams[3] && streams[2] != streams[3]);
}

#[test]
fn libjxl_counts_the_group_order_centre_in_the_downsampled_frame() {
    // libjxl fails on the first column gamut refuses and encodes the last one it accepts, halved by
    // request or, from distance 10, by default (-1). With fewer than two groups it reads no centre.
    let px = gen_u8(600, 8, 3);
    for (distance, resampling, factor) in [
        (1.0, Resampling::By2, 2),
        (10.0, Resampling::EncoderDefault, -1),
    ] {
        let settings = FrameSettings::default().with_resampling(resampling);
        let gamut = |x| centred_on(&px, 600, distance, settings, x);
        let direct = |x: u32| {
            let centre = (GROUP_ORDER_CENTER_X, i64::from(x));
            let options = [(RESAMPLING, factor), (GROUP_ORDER, 1), centre];
            encode_direct_rgb8(600, 8, &px, Some(distance), 7, &options)
        };
        assert!(gamut(299).unwrap() == direct(299));
        let kind = gamut(300).unwrap_err().kind();
        assert_eq!(kind, gamut_core::ErrorKind::InvalidInput);
        assert!(std::panic::catch_unwind(|| direct(300)).is_err());
    }
}

/// Encodes the 8-row RGB `px` with its groups ordered outwards from column `x`.
fn centred_on(px: &[u8], w: u32, d: f32, fs: FrameSettings, x: u32) -> gamut_core::Result<Vec<u8>> {
    let fs = fs.with_group_order(GroupOrder::CenterFirst);
    JxlEncoder::lossy(Distance::new(d).unwrap())
        .with_frame_settings(fs.with_group_order_center_x(x))
        .encode_to_vec(ImageRef::<Rgb8>::new(px, Dimensions::new(w, 8).unwrap()).unwrap())
}

#[test]
fn libjxl_applies_the_group_order_centre_to_its_progressive_dc_frame_too() {
    // What `with_group_order_center_x` documents: the DC frame of this image is 512 columns wide.
    let px = gen_u8(4096, 8, 3);
    let fs = FrameSettings::default().with_patches(Toggle::Off);
    let one_level = fs.with_progressive_dc(ProgressiveDc::OneLevel);
    assert!(centred_on(&px, 4096, 1.0, one_level, 511).is_ok());
    assert!(centred_on(&px, 4096, 1.0, one_level, 512).is_err());
    assert!(centred_on(&px, 4096, 1.0, fs, 512).is_ok());
}

#[test]
fn resampling_matches_a_direct_encode() {
    let base = FrameSettings::default();
    let streams = assert_cases_match_and_decode(
        &textured_pixels(),
        Some(1.0),
        &[
            case(base.with_resampling(Resampling::Off), &[(RESAMPLING, 1)]),
            case(base.with_resampling(Resampling::By2), &[(RESAMPLING, 2)]),
            case(base.with_resampling(Resampling::By4), &[(RESAMPLING, 4)]),
            case(base.with_resampling(Resampling::By8), &[(RESAMPLING, 8)]),
        ],
    );
    assert_all_differ_from_the_first(&streams);
    // From distance 10 libjxl downsamples by itself, which `Off` turns off.
    let streams = assert_cases_match_and_decode(
        &textured_pixels(),
        Some(12.0),
        &[
            case(base, &[]),
            case(base.with_resampling(Resampling::Off), &[(RESAMPLING, 1)]),
        ],
    );
    assert_all_differ_from_the_first(&streams);
}

/// The `Off` and `On` cases of a toggle built by `with` and sent as option `id`.
fn off_on(id: Id, with: impl Fn(FrameSettings, Toggle) -> FrameSettings) -> [Case; 2] {
    let base = FrameSettings::default();
    [
        case(with(base, Toggle::Off), &[(id, 0)]),
        case(with(base, Toggle::On), &[(id, 1)]),
    ]
}

#[test]
fn adaptive_noise_matches_a_direct_encode() {
    let px = grainy_pixels();
    let cases = off_on(NOISE, FrameSettings::with_adaptive_noise);
    assert_all_differ_from_the_first(&assert_cases_match_and_decode(&px, Some(1.0), &cases));
    // libjxl adds noise to VarDCT frames only, so a lossless one stays lossless when asked for it.
    assert_cases_match_and_decode(&px, None, &cases);
}

#[test]
fn patches_match_a_direct_encode() {
    let px = textured_pixels();
    let cases = off_on(PATCHES, FrameSettings::with_patches);
    for distance in MODES {
        assert_all_differ_from_the_first(&assert_cases_match_and_decode(&px, distance, &cases));
    }
}

#[test]
fn dots_match_a_direct_encode() {
    // libjxl looks for dots only where it found no patches, so those are off here, which in turn
    // rules dots out of a VarDCT frame: only the lossless streams can differ.
    let px = textured_pixels();
    let patchless = FrameSettings::default().with_patches(Toggle::Off);
    let cases = [
        case(patchless.with_dots(Toggle::Off), &[(PATCHES, 0), (DOTS, 0)]),
        case(patchless.with_dots(Toggle::On), &[(PATCHES, 0), (DOTS, 1)]),
    ];
    assert_all_differ_from_the_first(&assert_cases_match_and_decode(&px, None, &cases));
    assert_cases_match_and_decode(&px, Some(1.0), &cases);
}

#[test]
fn gaborish_matches_a_direct_encode() {
    let cases = off_on(GABORISH, FrameSettings::with_gaborish);
    let streams = assert_cases_match_and_decode(&textured_pixels(), Some(1.0), &cases);
    assert_all_differ_from_the_first(&streams);
}

#[test]
fn edge_preserving_filter_matches_a_direct_encode() {
    let base = FrameSettings::default();
    let streams = assert_cases_match_and_decode(
        &textured_pixels(),
        Some(1.0),
        &[
            case(
                base.with_edge_preserving_filter(EdgePreservingFilter::Off),
                &[(EPF, 0)],
            ),
            case(
                base.with_edge_preserving_filter(EdgePreservingFilter::Level1),
                &[(EPF, 1)],
            ),
            case(
                base.with_edge_preserving_filter(EdgePreservingFilter::Level2),
                &[(EPF, 2)],
            ),
            case(
                base.with_edge_preserving_filter(EdgePreservingFilter::Level3),
                &[(EPF, 3)],
            ),
        ],
    );
    assert_all_differ_from_the_first(&streams);
}

#[test]
fn decoder_side_filters_are_refused_on_lossless_because_libjxl_decodes_them_inexact() {
    // The premise, on libjxl's own streams: either filter makes a lossless frame decode inexact.
    let px = pixels();
    let image = || ImageRef::<Rgb8>::new(&px, Dimensions::new(W, H).unwrap()).unwrap();
    let base = FrameSettings::default();
    for (settings, option) in [
        (
            base.with_edge_preserving_filter(EdgePreservingFilter::Level3),
            (EPF, 3),
        ),
        (base.with_gaborish(Toggle::On), (GABORISH, 1)),
    ] {
        let filtered = direct(&px, None, &[option]);
        assert!(
            decode(&filtered).samples != DecodedSamples::U8(px.clone()),
            "{option:?} decoded exact"
        );
        let error = JxlEncoder::lossless()
            .with_frame_settings(settings)
            .encode_to_vec(image())
            .unwrap_err();
        assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
    }
}

#[test]
fn downsampling_is_refused_under_lossless_alpha_only_where_there_is_alpha() {
    let settings = FrameSettings::default().with_resampling(Resampling::By2);
    let encoder = JxlEncoder::lossy(Distance::new(1.0).unwrap()).with_frame_settings(settings);
    let dims = Dimensions::new(W, H).unwrap();
    let rgba = rgba_pixels();
    let rgba = || ImageRef::<Rgba8>::new(&rgba, dims).unwrap();
    let lossless_alpha = encoder.clone().with_alpha_distance(AlphaDistance::LOSSLESS);
    assert_eq!(
        lossless_alpha.encode_to_vec(rgba()).unwrap_err().kind(),
        gamut_core::ErrorKind::InvalidInput
    );
    let px = pixels();
    let rgb = ImageRef::<Rgb8>::new(&px, dims).unwrap();
    assert!(lossless_alpha.encode_to_vec(rgb).is_ok());
    assert!(encoder.encode_to_vec(rgba()).is_ok());
}

#[test]
fn modular_color_space_matches_a_direct_encode() {
    let cases: Vec<Case> = [0u8, 1, 6, 41]
        .map(|rct| {
            case(
                FrameSettings::default().with_modular_color_space(rct),
                &[(MODULAR_COLOR_SPACE, i64::from(rct))],
            )
        })
        .into();
    assert_all_differ_from_the_first(&assert_cases_match_and_decode(
        &textured_pixels(),
        None,
        &cases,
    ));
}

#[test]
fn modular_group_size_matches_a_direct_encode() {
    // The 300×280 image fits one 512×512 group, so the two larger sizes differ only in the header.
    let cases = [
        ModularGroupSize::Size128,
        ModularGroupSize::Size256,
        ModularGroupSize::Size512,
        ModularGroupSize::Size1024,
    ]
    .map(|size| {
        let value = i64::from(size.option_value().unwrap());
        case(
            FrameSettings::default().with_modular_group_size(size),
            &[(MODULAR_GROUP_SIZE, value)],
        )
    });
    assert_all_differ_from_the_first(&assert_cases_match_and_decode(
        &textured_pixels(),
        None,
        &cases,
    ));
}

#[test]
fn modular_predictor_matches_a_direct_encode() {
    let cases = [
        ModularPredictor::Zero,
        ModularPredictor::Left,
        ModularPredictor::Top,
        ModularPredictor::Average0,
        ModularPredictor::Select,
        ModularPredictor::Gradient,
        ModularPredictor::Weighted,
        ModularPredictor::TopRight,
        ModularPredictor::TopLeft,
        ModularPredictor::LeftLeft,
        ModularPredictor::Average1,
        ModularPredictor::Average2,
        ModularPredictor::Average3,
        ModularPredictor::Average4,
        ModularPredictor::Best,
        ModularPredictor::Variable,
    ]
    .map(|predictor| {
        let value = i64::from(predictor.option_value().unwrap());
        case(
            FrameSettings::default().with_modular_predictor(predictor),
            &[(MODULAR_PREDICTOR, value)],
        )
    });
    assert_all_differ_from_the_first(&assert_cases_match_and_decode(
        &textured_pixels(),
        None,
        &cases,
    ));
}

#[test]
fn modular_nb_prev_channels_matches_a_direct_encode() {
    let cases = [0u8, 2, 11].map(|channels| {
        case(
            FrameSettings::default().with_modular_nb_prev_channels(channels),
            &[(MODULAR_NB_PREV_CHANNELS, i64::from(channels))],
        )
    });
    assert_all_differ_from_the_first(&assert_cases_match_and_decode(
        &textured_pixels(),
        None,
        &cases,
    ));
}

#[test]
fn modular_ma_tree_learning_percent_matches_a_direct_encode_through_the_float_setter() {
    let cases = |percents: &[f32]| -> Vec<Case> {
        percents
            .iter()
            .map(|&percent| Case {
                settings: FrameSettings::default().with_modular_ma_tree_learning_percent(percent),
                options: Vec::new(),
                float_options: vec![(MODULAR_MA_TREE_LEARNING_PERCENT, percent)],
            })
            .collect()
    };
    let lossless =
        assert_cases_match_and_decode(&textured_pixels(), None, &cases(&[0.0, 1.0, 100.0]));
    assert_all_differ_from_the_first(&lossless);
    let lossy = assert_cases_match_and_decode(&textured_pixels(), Some(1.0), &cases(&[1.0, 100.0]));
    assert_all_differ_from_the_first(&lossy);
}

#[test]
fn a_zero_learning_percentage_is_refused_on_lossy_because_libjxl_fails_on_it() {
    // The premise: libjxl codes the patches of a VarDCT frame as lossy Modular data, which it
    // cannot do without a learned tree, so whether a zero percentage encodes depends on the image.
    let px = textured_pixels();
    let direct = || {
        let options = [(MODULAR_MA_TREE_LEARNING_PERCENT, 0.0)];
        direct_with(&px, false, Some(1.0), None, &[], &options)
    };
    assert!(std::panic::catch_unwind(direct).is_err());
    let image = ImageRef::<Rgb8>::new(&px, Dimensions::new(W, H).unwrap()).unwrap();
    let error = JxlEncoder::lossy(Distance::new(1.0).unwrap())
        .with_frame_settings(FrameSettings::default().with_modular_ma_tree_learning_percent(0.0))
        .encode_to_vec(image)
        .unwrap_err();
    assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
}

#[test]
fn all_tuning_settings_together_match_a_direct_encode_setting_all_of_them() {
    let settings = FrameSettings::default()
        .with_group_order(GroupOrder::CenterFirst)
        .with_group_order_center_x(W - 1)
        .with_group_order_center_y(H - 1)
        .with_resampling(Resampling::Off)
        .with_adaptive_noise(Toggle::On)
        .with_dots(Toggle::On)
        .with_patches(Toggle::Off)
        .with_edge_preserving_filter(EdgePreservingFilter::Off)
        .with_gaborish(Toggle::Off)
        .with_modular_color_space(6)
        .with_modular_group_size(ModularGroupSize::Size128)
        .with_modular_predictor(ModularPredictor::Gradient)
        .with_modular_nb_prev_channels(2)
        .with_modular_ma_tree_learning_percent(25.0);
    let all = Case {
        settings,
        options: vec![
            (GROUP_ORDER, 1),
            (GROUP_ORDER_CENTER_X, i64::from(W) - 1),
            (GROUP_ORDER_CENTER_Y, i64::from(H) - 1),
            (RESAMPLING, 1),
            (NOISE, 1),
            (DOTS, 1),
            (PATCHES, 0),
            (EPF, 0),
            (GABORISH, 0),
            (MODULAR_COLOR_SPACE, 6),
            (MODULAR_GROUP_SIZE, 0),
            (MODULAR_PREDICTOR, 5),
            (MODULAR_NB_PREV_CHANNELS, 2),
        ],
        float_options: vec![(MODULAR_MA_TREE_LEARNING_PERCENT, 25.0)],
    };
    for distance in MODES {
        assert_cases_match_and_decode(&textured_pixels(), distance, std::slice::from_ref(&all));
    }
}

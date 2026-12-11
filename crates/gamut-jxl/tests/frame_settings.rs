//! Differential tests for [`FrameSettings`] against a **direct libjxl C-API encode**: for every
//! value of every setting, in both lossless and lossy mode, gamut's stream must be byte-identical to
//! the one libjxl produces when a plain C client sets the same frame setting (issue #1018). Each
//! setting is also shown to be observable — some value changes the stream — so the equality is not
//! vacuous, and the all-default settings must match a direct encode that sets nothing. The direct
//! side names each option by its literal `encode.h` id, so the comparison also pins
//! gamut-jxl-sys's constants.
//!
//! The rate knobs beside the frame settings are held to libjxl here too: `Distance::from_quality`
//! against `JxlEncoderDistanceFromQuality` (issue #1242).
//!
//! Cost: about 70 libjxl encodes of a 300×280 image at the default effort, a few seconds per run
//! (1.7 s measured on a loaded 16-core host), paid by every gamut-jxl mutant.
//!
//! Encoder-only (no decoder involved); compiled wherever the libjxl encoder is.
#![cfg(all(
    feature = "encode",
    any(not(target_arch = "wasm32"), target_os = "emscripten")
))]

mod common;

use common::{
    DecodedSamples, DirectEncode, decode, encode_direct, encode_direct_rgb8, gen_u8,
    libjxl_distance_from_quality,
};
use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8, Rgba8};
use gamut_jxl::{
    AlphaDistance, DecodingSpeed, Distance, Effort, FrameSettings, JxlEncoder, ProgressiveDc,
    Toggle,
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
fn lossless_alpha_under_lossy_colour_decodes_with_exact_alpha_in_libjxl() {
    // The acceptance case: colour at distance 2, alpha at distance 0.
    let px = rgba_pixels();
    let stream = gamut_rgba(&px, Some(2.0), Some(0.0), FrameSettings::default());
    let decoded = decode(&stream);
    assert_eq!(decoded.num_channels, 4);
    let DecodedSamples::U8(samples) = decoded.samples else {
        panic!("an 8-bit stream decoded to 16-bit samples");
    };
    let alpha = |s: &[u8]| {
        s.as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[3])
            .collect::<Vec<_>>()
    };
    assert_eq!(alpha(&samples), alpha(&px), "alpha was not lossless");
    // The colour really was lossy, so the exact alpha is the alpha distance's doing.
    assert_ne!(samples, px, "colour at distance 2 decoded bit-exact");
}

#[test]
fn alpha_distance_is_not_sent_for_a_layout_without_alpha() {
    let px = pixels();
    let image = ImageRef::<Rgb8>::new(&px, Dimensions::new(W, H).unwrap()).unwrap();
    let stream = JxlEncoder::lossy(Distance::new(1.0).unwrap())
        .with_alpha_distance(AlphaDistance::LOSSLESS)
        .encode_to_vec(image)
        .unwrap();
    assert!(stream == direct(&px, Some(1.0), &[]));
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

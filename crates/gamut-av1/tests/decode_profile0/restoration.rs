//! Loop restoration (§7.17) and superres (§7.16) against libaom and dav1d (#1324).
//!
//! libaom-encoded stills with deblocking, CDEF and loop restoration on: its restoration search
//! picks each plane's `FrameRestorationType` and each unit's filter, so every fixture pins the
//! frame types it codes. On this content libaom's search codes self-guided restoration, on luma
//! and (in the wide fixture) on both chroma planes, at 8, 10 and 12 bits, at 4:2:0 and 4:4:4, and
//! across two restoration units and two stripes. One more still is encoded at libaom's all-intra
//! defaults, which keep it decodable as libaom's default users meet it.
//!
//! The Wiener filter is held to the oracles by `gamut-av1`'s own encodes, which code luma Wiener
//! units: the encoder's oracle tests in `encoder::pipeline` decode each one with `Av1Decoder`.
//! Those units all carry the default taps for both passes, so which pass runs which taps is
//! pinned by `decode::restoration`'s unit test instead. The superres stills are `gamut-av1`
//! encodes as well, since the libaom fixture generator sets no superres mode: three with
//! restoration off, for the upscale alone, and two that turn superres and luma Wiener on
//! together over a frame three restoration units wide, for `read_lr`'s superres-scaled unit
//! columns (§5.11.57) and the upscaled stripe boundaries restoration reads (§7.16). That encoder
//! codes superres only at 8 bits, 4:4:4 and one tile column, so the subsampled, deeper and
//! multi-tile superres paths have no oracle fixture yet.

use gamut_av1::{Av1Decoder, Av1EncodeConfig, RestorationType};

use super::formats::deep_source;
use super::{BitDepth, Filters, Fixture, Layout, ctrl, natural};

/// Deblocking, CDEF and loop restoration on over the common set, which turns all three off.
const RESTORE: &[(aom_oracle::ControlId, i32)] = &[
    (ctrl::AV1E_SET_LOOPFILTER_CONTROL, 1),
    (ctrl::AV1E_SET_ENABLE_CDEF, 1),
    (ctrl::AV1E_SET_ENABLE_RESTORATION, 1),
];

/// A fixture with deblocking, CDEF and loop restoration turned on.
const fn restored(filters: Filters, f: Fixture) -> Fixture {
    Fixture {
        extra: RESTORE,
        filters,
        ..f
    }
}

/// Deblocking on at sharpness 0 with one CDEF strength set.
const FILTERED: Filters = Filters {
    deblock: true,
    sharpness: 0,
    cdef_bits: Some(0),
};

use RestorationType::{None as Off, SgrProj};

/// Self-guided restoration on luma alone.
const LUMA_SGR: [RestorationType; 3] = [SgrProj, Off, Off];

/// Every fixture, its depth, and the `FrameRestorationType` per plane it must code.
const RESTORED: &[(BitDepth, Fixture, [RestorationType; 3])] = &[
    (
        BitDepth::Eight,
        restored(
            FILTERED,
            natural("lr-q40-64x64", (64, 64), 40, 60, (&[0, 16], &[0, 16])),
        ),
        LUMA_SGR,
    ),
    (
        BitDepth::Eight,
        restored(
            FILTERED,
            Fixture {
                layout: Layout::Yuv444,
                ..natural("lr-q36-64x48-444", (64, 48), 36, 61, (&[0, 16], &[0, 12]))
            },
        ),
        LUMA_SGR,
    ),
    // Two luma restoration units across (libaom codes 256-sample units) and two stripes down,
    // with four CDEF strength sets; chroma restored too.
    (
        BitDepth::Eight,
        restored(
            Filters {
                cdef_bits: Some(2),
                ..FILTERED
            },
            natural("lr-q32-400x72", (400, 72), 32, 62, (&[0, 100], &[0, 18])),
        ),
        [SgrProj; 3],
    ),
    (
        BitDepth::Ten,
        restored(
            FILTERED,
            natural("d10-lr-q40-64x64", (64, 64), 40, 63, (&[0, 16], &[0, 16])),
        ),
        LUMA_SGR,
    ),
    (
        BitDepth::Twelve,
        restored(
            FILTERED,
            Fixture {
                layout: Layout::Yuv444,
                ..natural(
                    "d12-lr-q40-48x48-444",
                    (48, 48),
                    40,
                    64,
                    (&[0, 12], &[0, 12]),
                )
            },
        ),
        LUMA_SGR,
    ),
];

/// The name of the still encoded at libaom's all-intra defaults.
const DEFAULTS: (&str, (u32, u32), u8) = ("defaults-q30-64x64", (64, 64), 30);

/// The defaults still's fixture: natural 4:2:0 content.
const fn defaults_fixture() -> Fixture {
    let (name, size, q) = DEFAULTS;
    natural(name, size, q, 50, (&[0, 16], &[0, 16]))
}

#[test]
#[ignore = "rewrites the committed fixtures with libaom; run by hand after changing RESTORED"]
fn regenerate_restoration_decode_fixtures() {
    for (bit_depth, f, _) in RESTORED {
        let encoded = if *bit_depth == BitDepth::Eight {
            let [y, u, v] = super::source(f);
            aom_oracle::encode_still_with(
                f.width,
                f.height,
                f.layout,
                [&y, &u, &v],
                f.cq_level,
                &super::controls(f),
                None,
            )
        } else {
            let [y, u, v] = deep_source(f, *bit_depth);
            aom_oracle::encode_still16_with(
                f.width,
                f.height,
                f.layout,
                bit_depth.bits(),
                [&y, &u, &v],
                f.cq_level,
                &super::controls(f),
                None,
            )
        };
        let obus = encoded.unwrap_or_else(|e| panic!("{}: libaom encode failed: {e}", f.name));
        super::write_fixture(f.name, &obus);
    }
    let f = defaults_fixture();
    let [y, u, v] = super::source(&f);
    let obus = aom_oracle::encode_still_with(
        f.width,
        f.height,
        f.layout,
        [&y, &u, &v],
        f.cq_level,
        &[],
        None,
    )
    .unwrap_or_else(|e| panic!("{}: libaom encode failed: {e}", f.name));
    super::write_fixture(f.name, &obus);
}

/// Decodes a fixture at its depth.
fn decode(bit_depth: BitDepth, name: &str, obus: &[u8]) -> gamut_color::Planar16 {
    if bit_depth == BitDepth::Eight {
        super::decode_8bit(name, obus)
    } else {
        Av1Decoder::new()
            .decode16(obus)
            .unwrap_or_else(|e| panic!("{name}: gamut decode16 failed: {e}"))
    }
}

#[test]
fn decoded_planes_equal_libaom_and_dav1d_on_libaom_restored_stills() {
    for (bit_depth, f, types) in RESTORED {
        let obus = super::read_fixture(f, *bit_depth);
        let lr = Av1Decoder::new().inspect(&obus).expect("headers").frame.lr;
        assert_eq!(lr.frame_restoration_type, *types, "{}", f.name);
        super::assert_matches_oracles(f.name, &decode(*bit_depth, f.name, &obus), &obus);
    }
}

#[test]
fn decoded_planes_equal_libaom_and_dav1d_on_a_libaom_default_settings_still() {
    let (name, ..) = DEFAULTS;
    let obus = std::fs::read(super::fixture_path(name)).expect("fixture");
    super::assert_matches_oracles(name, &super::decode_8bit(name, &obus), &obus);
}

#[test]
fn decoded_planes_equal_libaom_and_dav1d_on_gamut_encoded_superres_stills() {
    // gamut-av1 codes superres at 4:4:4; on this content its restoration search codes no unit, so
    // these hold the upscale alone (the next test turns restoration on with it). 72×72 at the
    // coded denominator 7 (SuperresDenom 16) halves the coded width to 36, crossing a 4×4 column
    // the MiCols padding reaches; 136×80 at denominator 3 crosses two stripes.
    for (w, h, denom, q) in [
        (72u32, 72u32, 7u8, 80u8),
        (136, 80, 3, 120),
        (64, 40, 0, 40),
    ] {
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                let v = ((x * 29 + y * 53) ^ (x * y / 3)) as u8;
                rgb.extend_from_slice(&[v, (x * 4) as u8, 255 - v / 2]);
            }
        }
        let dims = gamut_core::Dimensions::new(w, h).expect("dims");
        let planes = gamut_color::Planar8::from_rgb8_identity(&rgb, dims).expect("planes");
        let config = Av1EncodeConfig::new(q).with_superres(denom);
        let obus = gamut_av1::encode_still(&planes, &config)
            .expect("encode")
            .obus;
        let frame = Av1Decoder::new().inspect(&obus).expect("headers").frame;
        let name = format!("gamut superres {w}x{h} denom {denom}");
        assert!(frame.use_superres && frame.frame_width < w, "{name}");
        super::assert_matches_oracles(&name, &super::decode_8bit(&name, &obus), &obus);
    }
}

#[test]
fn decoded_planes_equal_libaom_and_dav1d_on_gamut_encoded_superres_wiener_stills() {
    // Superres and loop restoration together: 640×64 upscaled from 427 (coded denominator 3,
    // SuperresDenom 12) and from 320 (7, SuperresDenom 16) is three 256-sample luma units wide,
    // where the coded width alone would count two, so `read_lr` must scale each superblock's
    // columns up onto the unit grid (§5.11.57), and the Wiener filter reads its stripe boundaries
    // from the upscaled pre-CDEF frame (§7.16). A smooth field, which the encoder restores.
    // That at least two of the units are restored is asserted by the encoder's own unit test
    // `superres_wiener_stills_restore_at_least_two_units`, which codes the same field, size,
    // quantizer and denominators: change them there too when changing them here.
    let (w, h) = (640u32, 64u32);
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (f64::from(x), f64::from(y));
            let g = 128.0 + 60.0 * (fx / 23.0).sin() * (fy / 31.0).cos();
            rgb.extend_from_slice(&[(g * 0.9) as u8, g as u8, (255.0 - g) as u8]);
        }
    }
    let dims = gamut_core::Dimensions::new(w, h).expect("dims");
    let planes = gamut_color::Planar8::from_rgb8_identity(&rgb, dims).expect("planes");
    for denom in [3u8, 7] {
        let config = Av1EncodeConfig::new(200).with_superres(denom);
        let obus = gamut_av1::encode_still(&planes, &config)
            .expect("encode")
            .obus;
        let frame = Av1Decoder::new().inspect(&obus).expect("headers").frame;
        let name = format!("gamut superres + Wiener {w}x{h} denom {denom}");
        assert!(frame.use_superres && frame.frame_width < 512, "{name}");
        assert_eq!(frame.upscaled_width, w, "{name}");
        assert_eq!(
            frame.lr.frame_restoration_type[0],
            RestorationType::Wiener,
            "{name}"
        );
        assert_eq!(frame.lr.loop_restoration_size[0], 256, "{name}");
        super::assert_matches_oracles(&name, &super::decode_8bit(&name, &obus), &obus);
    }
}

//! Loop restoration (§7.17) and superres (§7.16) against libaom and dav1d (#1324, #1330).
//!
//! libaom-encoded stills with deblocking, CDEF and loop restoration on: its restoration search
//! picks each plane's `FrameRestorationType` and each unit's filter, so every fixture pins the
//! frame types it codes.
//!
//! - [`RESTORED`] is the suite's natural content, on which libaom codes self-guided restoration: on
//!   luma and (in the wide fixture) on both chroma planes, at 8, 10 and 12 bits, at 4:2:0 and
//!   4:4:4, and across two restoration units and two stripes.
//! - [`TEXTURED`] is content built so that a linear filter pays, on which it codes Wiener units,
//!   with their taps subexp-coded against the running `RefLrWiener`, on luma and on chroma (the
//!   5-tap form), and `RESTORE_SWITCHABLE` planes that mix Wiener, self-guided and unrestored
//!   units. Most of these turn superres on too, at 4:2:0 and 4:2:2 and at every depth, over one
//!   tile column and over two.
//! - One more still is encoded at libaom's all-intra defaults, which keep it decodable as libaom's
//!   default users meet it.
//!
//! `gamut-av1`'s own encodes add the 8-bit 4:4:4 superres stills: three with restoration off, for
//! the upscale alone, and two that turn superres and luma Wiener on together over a frame three
//! restoration units wide, for `read_lr`'s superres-scaled unit columns (§5.11.57) and the
//! upscaled stripe boundaries restoration reads (§7.16). Every Wiener unit that encoder codes
//! carries the default taps, in both passes.

use aom_oracle::Samples;
use gamut_av1::{Av1Decoder, Av1EncodeConfig, RestorationType};

use super::formats::encode;
use super::{BitDepth, Filters, Fixture, Layout, Tiling, ctrl, natural};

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

use RestorationType::{None as Off, SgrProj, Switchable, Wiener};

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

/// The content of a [`Textured`] still.
#[derive(Clone, Copy)]
enum Texture {
    /// Dense noise around mid-grey, which coarse quantizing blurs evenly: libaom restores it with
    /// Wiener filters.
    Grain,
    /// A fine two-way ripple across the frame, so that every tile has something to restore.
    Ripple,
    /// The ripple in the left half and a grainy ramp in the right, so that neighbouring
    /// restoration units want different filters.
    Split,
}

/// A still of a [`Texture`], encoded with superres where `superres_denom` is set.
struct Textured {
    bit_depth: BitDepth,
    /// Everything but the frame's content: `texture` stands in for `fixture.content`.
    fixture: Fixture,
    texture: Texture,
    /// `SuperresDenom`.
    superres_denom: Option<u8>,
    /// The `FrameRestorationType` each plane must code.
    types: [RestorationType; 3],
}

/// The in-loop filters libaom chose for a [`Textured`] still, at sharpness 0.
const fn filters(deblock: bool, cdef_bits: u32) -> Filters {
    Filters {
        deblock,
        sharpness: 0,
        cdef_bits: Some(cdef_bits),
    }
}

/// Two tile columns, the first two superblocks wide. 128 coded samples is the narrowest a tile
/// left of the last may be with superres on (Annex A.3), and libaom's decoder refuses a narrower
/// one.
const WIDE_LEFT_TILE: Tiling = Tiling::Explicit {
    widths: &[2],
    heights: &[2],
};

/// The Wiener, switchable and superres stills. The `MiColStarts` of a superres still count the
/// coded width, `(8 * width + denom / 2) / denom`.
const TEXTURED: &[Textured] = &[
    // One Wiener unit per plane.
    Textured {
        bit_depth: BitDepth::Eight,
        fixture: restored(
            FILTERED,
            natural("lr-wiener-q48-64x64", (64, 64), 48, 0, (&[0, 16], &[0, 16])),
        ),
        texture: Texture::Grain,
        superres_denom: None,
        types: [Wiener; 3],
    },
    // 64-sample luma units, four across. The luma width is odd, so chroma's rounds up.
    Textured {
        bit_depth: BitDepth::Eight,
        fixture: restored(
            filters(true, 1),
            Fixture {
                layout: Layout::Yuv422,
                ..natural(
                    "lr-switchable-q30-251x61-422",
                    (251, 61),
                    30,
                    0,
                    (&[0, 64], &[0, 16]),
                )
            },
        ),
        texture: Texture::Split,
        superres_denom: None,
        types: [Switchable; 3],
    },
    Textured {
        bit_depth: BitDepth::Ten,
        fixture: restored(
            filters(true, 1),
            natural(
                "d10-lr-switchable-q42-251x61",
                (251, 61),
                42,
                0,
                (&[0, 64], &[0, 16]),
            ),
        ),
        texture: Texture::Split,
        superres_denom: None,
        types: [Switchable, Wiener, Wiener],
    },
    // Superres on one tile column, at 4:2:0 and 4:2:2 and at each depth.
    Textured {
        bit_depth: BitDepth::Eight,
        fixture: restored(
            filters(true, 1),
            natural("sr16-q38-192x64", (192, 64), 38, 0, (&[0, 24], &[0, 16])),
        ),
        texture: Texture::Split,
        superres_denom: Some(16),
        types: [Switchable, Wiener, SgrProj],
    },
    Textured {
        bit_depth: BitDepth::Eight,
        fixture: restored(
            filters(false, 1),
            Fixture {
                layout: Layout::Yuv422,
                ..natural(
                    "sr15-q52-192x64-422",
                    (192, 64),
                    52,
                    0,
                    (&[0, 26], &[0, 16]),
                )
            },
        ),
        texture: Texture::Split,
        superres_denom: Some(15),
        types: [Switchable, Wiener, Wiener],
    },
    Textured {
        bit_depth: BitDepth::Ten,
        fixture: restored(
            filters(false, 0),
            natural(
                "d10-sr12-q42-192x64",
                (192, 64),
                42,
                0,
                (&[0, 32], &[0, 16]),
            ),
        ),
        texture: Texture::Split,
        superres_denom: Some(12),
        types: [Switchable, SgrProj, Wiener],
    },
    Textured {
        bit_depth: BitDepth::Ten,
        fixture: restored(
            filters(false, 0),
            Fixture {
                layout: Layout::Yuv422,
                ..natural(
                    "d10-sr13-q42-192x64-422",
                    (192, 64),
                    42,
                    0,
                    (&[0, 30], &[0, 16]),
                )
            },
        ),
        texture: Texture::Split,
        superres_denom: Some(13),
        types: [SgrProj, Wiener, Wiener],
    },
    Textured {
        bit_depth: BitDepth::Twelve,
        fixture: restored(
            FILTERED,
            natural(
                "d12-sr11-q46-187x61",
                (187, 61),
                46,
                0,
                (&[0, 34], &[0, 16]),
            ),
        ),
        texture: Texture::Split,
        superres_denom: Some(11),
        types: [SgrProj, Wiener, Wiener],
    },
    Textured {
        bit_depth: BitDepth::Twelve,
        fixture: restored(
            FILTERED,
            Fixture {
                layout: Layout::Yuv422,
                ..natural(
                    "d12-sr14-q46-187x61-422",
                    (187, 61),
                    46,
                    0,
                    (&[0, 28], &[0, 16]),
                )
            },
        ),
        texture: Texture::Split,
        superres_denom: Some(14),
        types: [SgrProj, Wiener, Wiener],
    },
    // Superres over two tile columns: §7.16 upscales the frame as one, across the tile edge. The
    // second tile of the first two stills codes no restored unit; the third's codes Wiener and
    // self-guided luma units and self-guided chroma ones after a first tile that does too, so it
    // is the one that holds each tile to restarting `RefLrWiener` and `RefSgrXqd` (§5.11.2).
    Textured {
        bit_depth: BitDepth::Eight,
        fixture: restored(
            filters(false, 1),
            Fixture {
                tiling: WIDE_LEFT_TILE,
                ..natural(
                    "sr12-q42-264x72-2tiles",
                    (264, 72),
                    42,
                    0,
                    (&[0, 32, 44], &[0, 18]),
                )
            },
        ),
        texture: Texture::Split,
        superres_denom: Some(12),
        types: [SgrProj, Wiener, Wiener],
    },
    Textured {
        bit_depth: BitDepth::Ten,
        fixture: restored(
            FILTERED,
            Fixture {
                tiling: WIDE_LEFT_TILE,
                layout: Layout::Yuv422,
                ..natural(
                    "d10-sr12-q42-251x61-422-2tiles",
                    (251, 61),
                    42,
                    0,
                    (&[0, 32, 42], &[0, 16]),
                )
            },
        ),
        texture: Texture::Split,
        superres_denom: Some(12),
        types: [Switchable, Switchable, Wiener],
    },
    Textured {
        bit_depth: BitDepth::Eight,
        fixture: restored(
            filters(false, 0),
            Fixture {
                tiling: WIDE_LEFT_TILE,
                ..natural(
                    "sr16-q24-512x64-2tiles",
                    (512, 64),
                    24,
                    0,
                    (&[0, 32, 64], &[0, 16]),
                )
            },
        ),
        texture: Texture::Ripple,
        superres_denom: Some(16),
        types: [Switchable, SgrProj, SgrProj],
    },
];

/// A [`Textured`] still's source planes, computed at its depth so the low bits carry detail.
fn textured_source(t: &Textured) -> [Vec<u16>; 3] {
    let f = &t.fixture;
    let bits = t.bit_depth.bits();
    let scale = f64::from(1u32 << (bits - 8));
    let max = f64::from((1u32 << bits) - 1);
    let (cw, ch) = f.layout.chroma_dimensions(f.width, f.height);
    let planes = [(f.width, f.height, 1), (cw, ch, 2), (cw, ch, 3)];
    planes.map(|(w, h, seed)| {
        let (sx, sy) = (f.width.div_ceil(w), f.height.div_ceil(h));
        let mut state = 0x9E37_79B9_u32.wrapping_mul(seed);
        let mut plane = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let grain = f64::from(state >> 20) / 16.0 - 128.0;
                let (fx, fy) = (f64::from(x * sx), f64::from(y * sy));
                let level = match t.texture {
                    Texture::Grain => grain / 2.0,
                    Texture::Split if 2 * x >= w => grain / 4.0 + fx / 4.0 - 20.0,
                    Texture::Ripple | Texture::Split => {
                        40.0 * (fx * 1.1 + fy * 0.3).sin() + 25.0 * (fy * 0.9 - fx * 0.2).cos()
                    }
                };
                plane.push(((128.0 + level) * scale).clamp(0.0, max) as u16);
            }
        }
        plane
    })
}

/// Encodes a [`Textured`] still with libaom.
fn encode_textured(t: &Textured) -> Vec<u8> {
    let f = &t.fixture;
    let deep = textured_source(t);
    let narrow = deep
        .each_ref()
        .map(|plane| plane.iter().map(|&s| s as u8).collect::<Vec<u8>>());
    let samples = if t.bit_depth == BitDepth::Eight {
        Samples::Eight(narrow.each_ref().map(Vec::as_slice))
    } else {
        Samples::Deep {
            bit_depth: t.bit_depth.bits(),
            planes: deep.each_ref().map(Vec::as_slice),
        }
    };
    let (controls, tiles) = (super::controls(f), super::explicit_tiles(f));
    aom_oracle::encode_samples_with(
        f.width,
        f.height,
        f.layout,
        samples,
        f.cq_level,
        &controls,
        tiles,
        t.superres_denom,
    )
    .unwrap_or_else(|e| panic!("{}: libaom encode failed: {e}", f.name))
}

/// The name of the still encoded at libaom's all-intra defaults.
const DEFAULTS: (&str, (u32, u32), u8) = ("defaults-q30-64x64", (64, 64), 30);

/// The defaults still's fixture: natural 4:2:0 content.
const fn defaults_fixture() -> Fixture {
    let (name, size, q) = DEFAULTS;
    natural(name, size, q, 50, (&[0, 16], &[0, 16]))
}

#[test]
#[ignore = "rewrites the committed fixtures with libaom; run by hand after changing RESTORED or TEXTURED"]
fn regenerate_restoration_decode_fixtures() {
    for (bit_depth, f, _) in RESTORED {
        let obus = encode(*bit_depth, f);
        super::write_fixture(f.name, &obus);
    }
    for t in TEXTURED {
        super::write_fixture(t.fixture.name, &encode_textured(t));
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
pub(super) fn decode(bit_depth: BitDepth, name: &str, obus: &[u8]) -> gamut_color::Planar16 {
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
fn decoded_planes_equal_libaom_and_dav1d_on_libaom_wiener_switchable_and_superres_stills() {
    for t in TEXTURED {
        let f = &t.fixture;
        let obus = super::read_fixture(f, t.bit_depth);
        let frame = Av1Decoder::new().inspect(&obus).expect("headers").frame;
        assert_eq!(frame.lr.frame_restoration_type, t.types, "{}", f.name);
        let denom = frame.use_superres.then_some(frame.superres_denom);
        assert_eq!(denom, t.superres_denom.map(u32::from), "{}", f.name);
        super::assert_matches_oracles(f.name, &decode(t.bit_depth, f.name, &obus), &obus);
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
        assert_eq!(frame.lr.frame_restoration_type[0], Wiener, "{name}");
        assert_eq!(frame.lr.loop_restoration_size[0], 256, "{name}");
        super::assert_matches_oracles(&name, &super::decode_8bit(&name, &obus), &obus);
    }
}

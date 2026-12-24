//! The rest of the pixel-format matrix against libaom and dav1d (#1297): libaom-encoded 10- and
//! 12-bit stills through `Av1Decoder::decode16`, and 4:2:2 (Professional profile) and monochrome
//! stills at every depth.
//!
//! The sample depth reaches the decoder's arithmetic in the quantizer lookup (`Dc_Qlookup` /
//! `Ac_Qlookup` by `BitDepth`), the dequantizer's and inverse transform's clamps, the unavailable
//! edges' `1 << (BitDepth - 1)` base, every predictor's pixel clip, the coded palette colours'
//! width, and the deblocking thresholds' and CDEF strengths' `BitDepth - 8` shift. 4:2:2 reaches
//! the chroma block and transform sizes (`get_plane_residual_size`), chroma-from-luma's
//! subsampled average, the chroma palette map, the deblocking edge grid and CDEF's `Cdef_Uv_Dir`
//! remap; monochrome drops every chroma syntax element. So each fixture is one of the parent
//! module's 8-bit ones in a new depth or layout; a deeper one is encoded from the same content
//! with each sample's top bits replicated into the new low bits.

use super::{
    BitDepth, Content, DEBLOCK_CDEF, Filters, Fixture, Layout, NO_TOOLS, PALETTE, Tools, ctrl,
    natural, source,
};

/// [`DEBLOCK_CDEF`]'s header signalling: deblocking on at sharpness 0, one CDEF strength set.
const FILTERED: Filters = Filters {
    deblock: true,
    sharpness: 0,
    cdef_bits: Some(0),
};

/// A fixture with deblocking and CDEF turned on.
const fn filtered(f: Fixture) -> Fixture {
    Fixture {
        extra: DEBLOCK_CDEF,
        filters: FILTERED,
        ..f
    }
}

/// A fixture at another layout.
const fn laid_out(layout: Layout, f: Fixture) -> Fixture {
    Fixture { layout, ..f }
}

/// Every fixture with its coded depth.
const FORMATS: &[(BitDepth, Fixture)] = &[
    // 10-bit 4:2:0 (Main): the plain intra tools, a frame edge, both in-loop filters, filter
    // intra with TX_SET_INTRA_1, palette and lossless.
    (
        BitDepth::Ten,
        natural("d10-q20-64x64", (64, 64), 20, 1, (&[0, 16], &[0, 16])),
    ),
    (
        BitDepth::Ten,
        natural("d10-q50-37x23", (37, 23), 50, 3, (&[0, 10], &[0, 6])),
    ),
    (
        BitDepth::Ten,
        filtered(natural(
            "d10-q32-96x80-filters",
            (96, 80),
            32,
            14,
            (&[0, 24], &[0, 20]),
        )),
    ),
    (
        BitDepth::Ten,
        Fixture {
            extra: &[
                (ctrl::AV1E_SET_ENABLE_FILTER_INTRA, 1),
                (ctrl::AV1E_SET_REDUCED_TX_TYPE_SET, 0),
            ],
            ..natural(
                "d10-q16-128x96-filter-intra-intra1",
                (128, 96),
                16,
                20,
                (&[0, 32], &[0, 24]),
            )
        },
    ),
    (
        BitDepth::Ten,
        Fixture {
            content: Content::Glyphs,
            extra: PALETTE,
            ..natural(
                "d10-q16-90x70-palette-glyphs",
                (90, 70),
                16,
                23,
                (&[0, 24], &[0, 18]),
            )
        },
    ),
    (
        BitDepth::Ten,
        Fixture {
            extra: &[(ctrl::AV1E_SET_LOSSLESS, 1)],
            tools: Tools {
                lossless_segments: 8,
                ..NO_TOOLS
            },
            ..natural(
                "d10-q0-48x40-lossless",
                (48, 40),
                0,
                26,
                (&[0, 12], &[0, 10]),
            )
        },
    ),
    // 10-bit 4:4:4 (High).
    (
        BitDepth::Ten,
        laid_out(
            Layout::Yuv444,
            filtered(natural(
                "d10-q36-40x24-444-filters",
                (40, 24),
                36,
                15,
                (&[0, 10], &[0, 6]),
            )),
        ),
    ),
    // 12-bit (Professional) at 4:2:0 and, with palette, 4:4:4.
    (
        BitDepth::Twelve,
        filtered(natural(
            "d12-q40-64x48-filters",
            (64, 48),
            40,
            14,
            (&[0, 16], &[0, 12]),
        )),
    ),
    (
        BitDepth::Twelve,
        Fixture {
            layout: Layout::Yuv444,
            content: Content::Glyphs,
            extra: PALETTE,
            ..natural(
                "d12-q24-60x44-444-palette",
                (60, 44),
                24,
                22,
                (&[0, 16], &[0, 12]),
            )
        },
    ),
    // 4:2:2 (Professional) at 8 bits: the plain tools, both filters on an odd size, TX_SET_INTRA_1
    // with filter intra, palette, and lossless.
    (
        BitDepth::Eight,
        laid_out(
            Layout::Yuv422,
            natural("q24-96x80-422", (96, 80), 24, 6, (&[0, 24], &[0, 20])),
        ),
    ),
    (
        BitDepth::Eight,
        laid_out(
            Layout::Yuv422,
            filtered(natural(
                "q36-69x45-422-filters",
                (69, 45),
                36,
                34,
                (&[0, 18], &[0, 12]),
            )),
        ),
    ),
    (
        BitDepth::Eight,
        Fixture {
            layout: Layout::Yuv422,
            extra: &[
                (ctrl::AV1E_SET_ENABLE_FILTER_INTRA, 1),
                (ctrl::AV1E_SET_REDUCED_TX_TYPE_SET, 0),
            ],
            ..natural(
                "q16-64x48-422-filter-intra-intra1",
                (64, 48),
                16,
                35,
                (&[0, 16], &[0, 12]),
            )
        },
    ),
    (
        BitDepth::Eight,
        Fixture {
            layout: Layout::Yuv422,
            content: Content::Glyphs,
            extra: PALETTE,
            ..natural(
                "q20-64x48-422-palette",
                (64, 48),
                20,
                36,
                (&[0, 16], &[0, 12]),
            )
        },
    ),
    (
        BitDepth::Eight,
        Fixture {
            layout: Layout::Yuv422,
            extra: &[(ctrl::AV1E_SET_LOSSLESS, 1)],
            tools: Tools {
                lossless_segments: 8,
                ..NO_TOOLS
            },
            ..natural(
                "q0-48x40-422-lossless",
                (48, 40),
                0,
                37,
                (&[0, 12], &[0, 10]),
            )
        },
    ),
    // 4:2:2 at 10 and 12 bits.
    (
        BitDepth::Ten,
        laid_out(
            Layout::Yuv422,
            filtered(natural(
                "d10-q32-80x48-422-filters",
                (80, 48),
                32,
                38,
                (&[0, 20], &[0, 12]),
            )),
        ),
    ),
    (
        BitDepth::Twelve,
        laid_out(
            Layout::Yuv422,
            natural("d12-q24-48x40-422", (48, 40), 24, 39, (&[0, 12], &[0, 10])),
        ),
    ),
    // Monochrome at 8 and 10 bits: one plane, so no chroma mode, CfL, chroma palette, chroma
    // residual, chroma loop-filter level or chroma CDEF strength is coded.
    (
        BitDepth::Eight,
        laid_out(
            Layout::Monochrome,
            natural("q24-96x80-mono", (96, 80), 24, 40, (&[0, 24], &[0, 20])),
        ),
    ),
    (
        BitDepth::Eight,
        laid_out(
            Layout::Monochrome,
            filtered(natural(
                "q36-64x48-mono-filters",
                (64, 48),
                36,
                41,
                (&[0, 16], &[0, 12]),
            )),
        ),
    ),
    (
        BitDepth::Ten,
        laid_out(
            Layout::Monochrome,
            filtered(natural(
                "d10-q30-64x48-mono-filters",
                (64, 48),
                30,
                42,
                (&[0, 16], &[0, 12]),
            )),
        ),
    ),
];

/// A fixture's source at `bit_depth`: the 8-bit source with each sample's top bits replicated
/// into the low bits the deeper depth adds, so they are not all zero.
fn deep_source(f: &Fixture, bit_depth: BitDepth) -> [Vec<u16>; 3] {
    let shift = u32::from(bit_depth.bits()) - 8;
    source(f).map(|plane| {
        plane
            .into_iter()
            .map(|s| (u16::from(s) << shift) | (u16::from(s) >> (8 - shift)))
            .collect()
    })
}

/// Encodes a fixture's source at its depth with libaom.
pub(super) fn encode(bit_depth: BitDepth, f: &Fixture) -> Vec<u8> {
    let encoded = if bit_depth == BitDepth::Eight {
        let [y, u, v] = source(f);
        aom_oracle::encode_still_with(
            f.width,
            f.height,
            f.layout,
            [&y, &u, &v],
            f.cq_level,
            &super::controls(f),
            super::explicit_tiles(f),
        )
    } else {
        let [y, u, v] = deep_source(f, bit_depth);
        aom_oracle::encode_still16_with(
            f.width,
            f.height,
            f.layout,
            bit_depth.bits(),
            [&y, &u, &v],
            f.cq_level,
            &super::controls(f),
            super::explicit_tiles(f),
        )
    };
    encoded.unwrap_or_else(|e| panic!("{}: libaom encode failed: {e}", f.name))
}

#[test]
#[ignore = "rewrites the committed fixtures with libaom; run by hand after changing FORMATS"]
fn regenerate_format_decode_fixtures() {
    for (bit_depth, f) in FORMATS {
        let obus = encode(*bit_depth, f);
        super::write_fixture(f.name, &obus);
    }
}

#[test]
fn decoded_planes_equal_libaom_and_dav1d_on_libaom_deep_422_and_monochrome_stills() {
    let decoder = gamut_av1::Av1Decoder::new();
    for (bit_depth, f) in FORMATS {
        let obus = super::read_fixture(f, *bit_depth);
        let ours = if *bit_depth == BitDepth::Eight {
            super::decode_8bit(f.name, &obus)
        } else {
            decoder
                .decode16(&obus)
                .unwrap_or_else(|e| panic!("{}: gamut decode16 failed: {e}", f.name))
        };
        assert_eq!(ours.bit_depth(), *bit_depth, "{}", f.name);
        super::assert_matches_oracles(f.name, &ours, &obus);
    }
}

#[test]
fn decode_refuses_a_deep_still_that_decode16_accepts() {
    // `decode` returns 8-bit planes, so it refuses a deeper stream rather than drop its low bits.
    let (bit_depth, f) = &FORMATS[0];
    let obus = super::read_fixture(f, *bit_depth);
    let err = gamut_av1::Av1Decoder::new()
        .decode(&obus)
        .expect_err("a 10-bit still is refused by decode");
    assert_eq!(
        (err.kind(), err.static_message()),
        (
            gamut_core::ErrorKind::Unsupported,
            Some(
                "AV1 decode: decode returns 8-bit planes; decode a 10- or 12-bit stream with \
                 decode16"
            )
        )
    );
}

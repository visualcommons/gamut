//! Quantizer matrices (`using_qmatrix`, §7.12.3 step b) against libaom and dav1d (#1328).
//!
//! libaom picks a matrix level per plane from the quantizer index, inside the range its
//! `AV1E_SET_QM_MIN` / `AV1E_SET_QM_MAX` give; a range of one level pins it. The fixtures span
//! the levels from the steepest matrix, 0, to 14 and to 15, which selects none, over the layouts
//! and depths whose transform sizes and quantizer steps differ. That the matrices of the levels in
//! between are right is `decode::dequant`'s unit test, which reads libaom's own table.
//!
//! No fixture codes `qm_u` and `qm_v` apart, so the separate V level is pinned by unit
//! tests only.

use gamut_av1::Av1Decoder;

use super::formats::encode;
use super::restoration::decode;
use super::{
    BitDepth, Content, Filters, Fixture, Layout, NO_FILTERS, NO_TOOLS, Tools, ctrl, natural,
};

/// The controls that turn the quantizer matrices on, at levels `min..=max`.
const fn levels(min: i32, max: i32) -> [(aom_oracle::ControlId, i32); 3] {
    [
        (ctrl::AV1E_SET_ENABLE_QM, 1),
        (ctrl::AV1E_SET_QM_MIN, min),
        (ctrl::AV1E_SET_QM_MAX, max),
    ]
}

/// Every fixture, its depth, and the `[qm_y, qm_u, qm_v]` it must code.
const MATRICES: &[(BitDepth, Fixture, [u8; 3])] = &[
    (
        BitDepth::Eight,
        Fixture {
            extra: &levels(0, 0),
            ..natural("qm0-q12-96x80", (96, 80), 12, 70, (&[0, 24], &[0, 20]))
        },
        [0; 3],
    ),
    // Smooth superblocks, for the 64-point transforms and their 32-point matrices.
    (
        BitDepth::Eight,
        Fixture {
            content: Content::SmoothLeft,
            layout: Layout::Yuv444,
            extra: &levels(5, 5),
            ..natural(
                "qm5-q40-256x128-444",
                (256, 128),
                40,
                71,
                (&[0, 64], &[0, 32]),
            )
        },
        [5; 3],
    ),
    // `reduced_tx_set = 0` on hard-edged content: identity, V_DCT and H_DCT blocks, which take no
    // matrix, beside two-dimensional ones, which do.
    (
        BitDepth::Eight,
        Fixture {
            content: Content::Screen,
            extra: &[
                (ctrl::AV1E_SET_ENABLE_QM, 1),
                (ctrl::AV1E_SET_QM_MIN, 2),
                (ctrl::AV1E_SET_QM_MAX, 2),
                (ctrl::AV1E_SET_REDUCED_TX_TYPE_SET, 0),
            ],
            ..natural(
                "qm2-q8-64x64-intra1-screen",
                (64, 64),
                8,
                72,
                (&[0, 16], &[0, 16]),
            )
        },
        [2; 3],
    ),
    // 4:2:2: tall chroma transforms.
    (
        BitDepth::Eight,
        Fixture {
            layout: Layout::Yuv422,
            extra: &levels(3, 3),
            ..natural("qm3-q24-96x80-422", (96, 80), 24, 73, (&[0, 24], &[0, 20]))
        },
        [3; 3],
    ),
    (
        BitDepth::Ten,
        Fixture {
            extra: &levels(8, 8),
            ..natural("d10-qm8-q20-96x80", (96, 80), 20, 74, (&[0, 24], &[0, 20]))
        },
        [8; 3],
    ),
    (
        BitDepth::Twelve,
        Fixture {
            layout: Layout::Yuv444,
            extra: &levels(11, 11),
            ..natural(
                "d12-qm11-q24-60x44-444",
                (60, 44),
                24,
                75,
                (&[0, 16], &[0, 12]),
            )
        },
        [11; 3],
    ),
    // One plane; §5.9.12 still codes all three levels.
    (
        BitDepth::Eight,
        Fixture {
            layout: Layout::Monochrome,
            extra: &levels(14, 14),
            ..natural(
                "qm14-q16-64x64-mono",
                (64, 64),
                16,
                76,
                (&[0, 16], &[0, 16]),
            )
        },
        [14; 3],
    ),
    // `using_qmatrix = 1` at level 15, which selects no matrix.
    (
        BitDepth::Eight,
        Fixture {
            extra: &levels(15, 15),
            ..natural("qm15-q24-64x64", (64, 64), 24, 77, (&[0, 16], &[0, 16]))
        },
        [15; 3],
    ),
    // libaom's own choice inside its default all-intra range, 4 to 10, with per-superblock
    // `delta_q`: the step changes by superblock and the level does not.
    (
        BitDepth::Eight,
        Fixture {
            content: Content::SmoothLeft,
            extra: &[
                (ctrl::AV1E_SET_ENABLE_QM, 1),
                (ctrl::AV1E_SET_DELTAQ_MODE, 6),
            ],
            delta_q_present: true,
            ..natural(
                "qm-q30-128x64-deltaq",
                (128, 64),
                30,
                78,
                (&[0, 32], &[0, 16]),
            )
        },
        [8; 3],
    ),
    // libaom's still-image tune at 4:4:4 picks the chroma level apart from luma's.
    (
        BitDepth::Eight,
        Fixture {
            layout: Layout::Yuv444,
            extra: &[
                (ctrl::AOME_SET_TUNING, ctrl::AOM_TUNE_IQ as i32),
                (ctrl::AV1E_SET_DELTAQ_MODE, 0),
                (ctrl::AV1E_SET_ENABLE_CDEF, 0),
            ],
            // The tune's adaptive sharpness is coded although deblocking stays off.
            filters: Filters {
                sharpness: 1,
                ..NO_FILTERS
            },
            tools: Tools {
                plane_delta_q: true,
                ..NO_TOOLS
            },
            ..natural(
                "qm-q40-64x48-444-tune-iq",
                (64, 48),
                40,
                79,
                (&[0, 16], &[0, 12]),
            )
        },
        [8, 2, 2],
    ),
];

#[test]
#[ignore = "rewrites the committed fixtures with libaom; run by hand after changing MATRICES"]
fn regenerate_quantizer_matrix_decode_fixtures() {
    for (bit_depth, f, _) in MATRICES {
        super::write_fixture(f.name, &encode(*bit_depth, f));
    }
}

#[test]
fn decoded_planes_equal_libaom_and_dav1d_on_libaom_quantizer_matrix_stills() {
    for (bit_depth, f, levels) in MATRICES {
        let obus = super::read_fixture(f, *bit_depth);
        let quant = Av1Decoder::new()
            .inspect(&obus)
            .expect("headers")
            .frame
            .quant;
        assert_eq!(
            (quant.using_qmatrix, quant.qm),
            (true, *levels),
            "{}",
            f.name
        );
        super::assert_matches_oracles(f.name, &decode(*bit_depth, f.name, &obus), &obus);
    }
}

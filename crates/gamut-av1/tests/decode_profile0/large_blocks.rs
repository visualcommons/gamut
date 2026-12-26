//! Blocks with a side past 64 samples against libaom and dav1d (#1300).
//!
//! `residual` (§5.11.34) codes such a block in 64×64 chunks, each with all its planes in turn, so
//! 128×128, 128×64 and 64×128 blocks each walk their chunks differently. libaom codes them only on
//! smooth 128×128 superblocks at a coarse quantizer, and no other fixture holds one.

use super::{BitDepth, Fixture, Layout, NO_TOOLS, SB_128, Tools, controls, ctrl, natural};

/// A still whose last 64 columns and rows lie past a 128×128 superblock, so of the four
/// superblocks one codes a whole block, one a 64×128 and one a 128×64.
const fn still(name: &'static str, layout: Layout) -> Fixture {
    Fixture {
        layout,
        extra: &[(ctrl::AV1E_SET_SUPERBLOCK_SIZE, SB_128)],
        tools: Tools {
            sb128: true,
            ..NO_TOOLS
        },
        ..natural(name, (192, 192), 60, 0, (&[0, 48], &[0, 48]))
    }
}

const LARGE: &[Fixture] = &[
    still("q60-192x192-large-blocks", Layout::Yuv420),
    still("q60-192x192-444-large-blocks", Layout::Yuv444),
];

/// A gentle ramp, each plane from its own level.
fn large_source(f: &Fixture) -> [Vec<u8>; 3] {
    let (cw, ch) = f.layout.chroma_dimensions(f.width, f.height);
    let plane = |w: u32, h: u32, base: u32| -> Vec<u8> {
        (0..h)
            .flat_map(|y| (0..w).map(move |x| (base + 60 * x / w + 40 * y / h) as u8))
            .collect()
    };
    [
        plane(f.width, f.height, 60),
        plane(cw, ch, 40),
        plane(cw, ch, 100),
    ]
}

#[test]
#[ignore = "rewrites the committed fixtures with libaom; run by hand after changing LARGE"]
fn regenerate_large_block_decode_fixtures() {
    for f in LARGE {
        let [y, u, v] = large_source(f);
        let size = (f.width, f.height);
        let obus = aom_oracle::encode_still_with(
            size.0,
            size.1,
            f.layout,
            [&y, &u, &v],
            f.cq_level,
            &controls(f),
            None,
        )
        .unwrap_or_else(|e| panic!("{}: libaom encode failed: {e}", f.name));
        super::write_fixture(f.name, &obus);
    }
}

#[test]
fn decoded_planes_equal_libaom_and_dav1d_on_blocks_past_64_samples() {
    for f in LARGE {
        let obus = super::read_fixture(f, BitDepth::Eight);
        super::assert_matches_oracles(f.name, &super::decode_8bit(f.name, &obus), &obus);
    }
}

//! Block shapes no other fixture codes, against libaom and dav1d (#1300): blocks with a side past
//! 64 samples, and a `PARTITION_HORZ_4` or `PARTITION_VERT_4` whose last strip lies past the frame.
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

/// 24 rows are three of a 32×32 block's four 32×8 strips, so `decode_partition` (§5.11.4) must
/// decode three blocks for each `PARTITION_HORZ_4`; a fourth would misread the next 32×32 block.
const ROWS: Fixture = natural("q30-128x24-horz4", (128, 24), 30, 0, (&[0, 32], &[0, 6]));
/// The same down the frame, for `PARTITION_VERT_4`.
const COLUMNS: Fixture = natural("q30-24x128-vert4", (24, 128), 30, 0, (&[0, 6], &[0, 32]));

/// Draws a fixture's source planes.
type Source = fn(&Fixture) -> [Vec<u8>; 3];

const FIXTURES: &[(Fixture, Source)] = &[
    (still("q60-192x192-large-blocks", Layout::Yuv420), ramp),
    (still("q60-192x192-444-large-blocks", Layout::Yuv444), ramp),
    (ROWS, strips),
    (COLUMNS, strips),
];

/// A gentle ramp, each plane from its own level.
fn ramp(f: &Fixture) -> [Vec<u8>; 3] {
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

/// Strips 8 luma samples wide along the frame's longer side, each a gentle ramp running the other
/// way from the one before it.
fn strips(f: &Fixture) -> [Vec<u8>; 3] {
    let (cw, ch) = f.layout.chroma_dimensions(f.width, f.height);
    let plane = |w: u32, h: u32| -> Vec<u8> {
        let scale = f.width / w;
        (0..h)
            .flat_map(|y| (0..w).map(move |x| (x * scale, y * scale)))
            .map(|(x, y)| if f.width > f.height { (x, y) } else { (y, x) })
            .map(|(along, across)| {
                let (ramp, strip) = (3 * along / 16, across / 8);
                let level = 120 + 12 * strip;
                (if strip % 2 == 0 {
                    level + ramp
                } else {
                    level - ramp
                }) as u8
            })
            .collect()
    };
    [plane(f.width, f.height), plane(cw, ch), plane(cw, ch)]
}

#[test]
#[ignore = "rewrites the committed fixtures with libaom; run by hand after changing FIXTURES"]
fn regenerate_partition_decode_fixtures() {
    for (f, source) in FIXTURES {
        let [y, u, v] = source(f);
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
fn decoded_planes_equal_libaom_and_dav1d_on_libaom_large_and_strip_blocks() {
    for (f, _) in FIXTURES {
        let obus = super::read_fixture(f, BitDepth::Eight);
        super::assert_matches_oracles(f.name, &super::decode_8bit(f.name, &obus), &obus);
    }
}

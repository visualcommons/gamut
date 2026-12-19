//! `Av1Decoder::decode` against dav1d on libaom-encoded 8-bit stills: 4:2:0 (Main profile), plus
//! one 4:4:4 (High profile) still for the unsubsampled chroma path (#1013).
//!
//! AV1 reconstruction is normative, so the decoder's planes must equal dav1d's sample for sample.
//! The fixtures under `tests/data/av1-decode/` are libaom all-intra encodes of small synthetic
//! frames, committed so the suite never runs the reference encoder; `regenerate_decode_fixtures`
//! rebuilds them. They are encoded with the in-loop filters off (deblocking, CDEF, loop
//! restoration), filter-intra and palette disabled and `reduced_tx_set` on — the tool set this
//! slice of the decoder reconstructs — and otherwise at libaom's defaults, so they exercise every
//! partition, intra mode, angle delta, chroma-from-luma, the intra edge filter and upsampling, and
//! every intra transform size libaom chooses.
//!
//! dav1d is the oracle for the planes; libaom only produces the bitstreams.

use std::path::PathBuf;

use aom_oracle::{Layout, ctrl};
use gamut_av1::Av1Decoder;
use gamut_color::ChromaSubsampling;

/// One committed fixture: a synthetic frame, the quantizer it was coded at, and its tile layout.
struct Fixture {
    name: &'static str,
    width: u32,
    height: u32,
    /// libaom's constant-quality level (`0..=63`).
    cq_level: u8,
    /// `log2` of the tile-column count.
    tile_cols_log2: i32,
    /// Seed for the synthetic content.
    seed: u32,
    /// Chroma layout, which fixes `seq_profile`.
    layout: Layout,
}

const FIXTURES: &[Fixture] = &[
    Fixture {
        name: "q16-40x24-444",
        width: 40,
        height: 24,
        cq_level: 16,
        tile_cols_log2: 0,
        seed: 7,
        layout: Layout::Yuv444,
    },
    Fixture {
        name: "q10-64x64",
        width: 64,
        height: 64,
        cq_level: 10,
        tile_cols_log2: 0,
        seed: 1,
        layout: Layout::Yuv420,
    },
    Fixture {
        name: "q32-48x40",
        width: 48,
        height: 40,
        cq_level: 32,
        tile_cols_log2: 0,
        seed: 2,
        layout: Layout::Yuv420,
    },
    Fixture {
        name: "q50-37x23",
        width: 37,
        height: 23,
        cq_level: 50,
        tile_cols_log2: 0,
        seed: 3,
        layout: Layout::Yuv420,
    },
    Fixture {
        name: "q20-128x32-2tiles",
        width: 128,
        height: 32,
        cq_level: 20,
        tile_cols_log2: 1,
        seed: 4,
        layout: Layout::Yuv420,
    },
    Fixture {
        name: "q24-96x80",
        width: 96,
        height: 80,
        cq_level: 24,
        tile_cols_log2: 0,
        seed: 6,
        layout: Layout::Yuv420,
    },
    Fixture {
        name: "q2-16x16",
        width: 16,
        height: 16,
        cq_level: 2,
        tile_cols_log2: 0,
        seed: 5,
        layout: Layout::Yuv420,
    },
];

/// Where a fixture's temporal unit is stored.
fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/av1-decode")
        .join(format!("{name}.obu"))
}

/// A deterministic synthetic 4:2:0 frame mixing what drives different intra tools: a smooth
/// gradient, a diagonal edge, a hard-edged checker patch and a noisy patch.
fn source(width: u32, height: u32, layout: Layout, seed: u32) -> [Vec<u8>; 3] {
    let mut state = seed.wrapping_mul(0x9E37_79B9) | 1;
    let mut noise = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 24) as i32
    };
    let (w, h) = (width as i32, height as i32);
    let sample = |x: i32, y: i32, n: i32| -> u8 {
        let gradient = 40 + (150 * x) / w.max(1) + (40 * y) / h.max(1);
        let v = if x < w / 4 && y < h / 4 {
            // Flat, so whole blocks code no residual.
            128
        } else if x > w / 2 && y > h / 2 {
            gradient + n / 2 - 32
        } else if x < w / 3 && y > h / 2 {
            if ((x / 3) + (y / 3)) % 2 == 0 {
                30
            } else {
                220
            }
        } else if x > 2 * w / 3 && y < h / 3 {
            // Oblique stripes, for the directional modes.
            if ((2 * x + y) / 5) % 2 == 0 { 60 } else { 190 }
        } else if x + y < w / 2 {
            gradient
        } else {
            gradient + 40
        };
        v.clamp(0, 255) as u8
    };
    let luma: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| sample(x, y, noise()))
        .collect();
    // Chroma follows the luma it covers (so chroma-from-luma pays) in the left half, and is a
    // plain ramp in the right half.
    let (cw, ch) = layout.chroma_dimensions(width, height);
    let (cw, ch) = (cw as i32, ch as i32);
    let (sx, sy) = (1 + i32::from(cw < w), 1 + i32::from(ch < h));
    let chroma = |gain: i32, bias: i32| -> Vec<u8> {
        (0..ch)
            .flat_map(|y| (0..cw).map(move |x| (x, y)))
            .map(|(x, y)| {
                let l = i32::from(luma[((sy * y).min(h - 1) * w + (sx * x).min(w - 1)) as usize]);
                let v = if x < cw / 2 {
                    128 + gain * (l - 128) / 4
                } else {
                    bias + (60 * x) / cw - (30 * y) / ch
                };
                v.clamp(0, 255) as u8
            })
            .collect()
    };
    let (u, v) = (chroma(1, 100), chroma(-1, 150));
    [luma, u, v]
}

/// The libaom controls every fixture is encoded with: the tools this decoder slice does not
/// reconstruct are turned off, everything else stays at libaom's all-intra defaults.
fn controls(tile_cols_log2: i32) -> Vec<(aom_oracle::ControlId, i32)> {
    vec![
        // The slowest preset searches the most tools (CfL, rectangular partitions and transform
        // splits among them), which is what a fixture is for; the frames are tiny.
        (ctrl::AOME_SET_CPUUSED, 0),
        (ctrl::AV1E_SET_LOOPFILTER_CONTROL, 0),
        (ctrl::AV1E_SET_ENABLE_CDEF, 0),
        (ctrl::AV1E_SET_ENABLE_RESTORATION, 0),
        (ctrl::AV1E_SET_ENABLE_FILTER_INTRA, 0),
        (ctrl::AV1E_SET_ENABLE_PALETTE, 0),
        (ctrl::AV1E_SET_ENABLE_INTRABC, 0),
        (ctrl::AV1E_SET_ENABLE_SUPERRES, 0),
        (ctrl::AV1E_SET_DELTAQ_MODE, 0),
        (ctrl::AV1E_SET_REDUCED_TX_TYPE_SET, 1),
        // AOM_SUPERBLOCK_SIZE_64X64 (`aom_superblock_size_t`'s first value).
        (ctrl::AV1E_SET_SUPERBLOCK_SIZE, 0),
        (ctrl::AV1E_SET_TILE_COLUMNS, tile_cols_log2),
    ]
}

#[test]
#[ignore = "rewrites the committed fixtures with libaom; run by hand after changing FIXTURES"]
fn regenerate_decode_fixtures() {
    for f in FIXTURES {
        let [y, u, v] = source(f.width, f.height, f.layout, f.seed);
        let obus = aom_oracle::encode_still_with(
            f.width,
            f.height,
            f.layout,
            [&y, &u, &v],
            f.cq_level,
            &controls(f.tile_cols_log2),
        )
        .unwrap_or_else(|e| panic!("{}: libaom encode failed: {e}", f.name));
        let path = fixture_path(f.name);
        std::fs::create_dir_all(path.parent().expect("fixture directory")).expect("mkdir");
        std::fs::write(&path, obus).expect("write fixture");
    }
}

#[test]
fn decoded_planes_equal_dav1d_on_libaom_8bit_stills() {
    for f in FIXTURES {
        let obus = std::fs::read(fixture_path(f.name))
            .unwrap_or_else(|e| panic!("{}: missing fixture ({e})", f.name));
        let info = Av1Decoder::new().inspect(&obus).expect("headers parse");
        let (profile, subsampling) = match f.layout {
            Layout::Yuv420 => (0, ChromaSubsampling::Cs420),
            Layout::Yuv444 => (1, ChromaSubsampling::Cs444),
        };
        assert_eq!(info.sequence.seq_profile, profile, "{}", f.name);
        assert_eq!(info.sequence.color.subsampling, subsampling, "{}", f.name);
        assert_eq!(info.tile_count, 1 << f.tile_cols_log2, "{}", f.name);

        let ours = Av1Decoder::new()
            .decode(&obus)
            .unwrap_or_else(|e| panic!("{}: gamut decode failed: {e}", f.name));
        let theirs = dav1d_oracle::decode_obu(&obus)
            .unwrap_or_else(|e| panic!("{}: dav1d decode failed: {e}", f.name));
        assert_eq!(
            (ours.width(), ours.height()),
            (theirs.width, theirs.height),
            "{}",
            f.name
        );
        for (p, (mine, reference)) in ours.planes().iter().zip(&theirs.planes).enumerate() {
            let reference: Vec<u8> = reference.iter().map(|&s| s as u8).collect();
            assert_eq!(mine.len(), reference.len(), "{} plane {p} size", f.name);
            if let Some(i) = mine.iter().zip(&reference).position(|(a, b)| a != b) {
                let (pw, _) = ours.plane_dimensions(p).expect("plane");
                panic!(
                    "{} plane {p}: first mismatch at ({}, {}): gamut {} vs dav1d {}",
                    f.name,
                    i % pw as usize,
                    i / pw as usize,
                    mine[i],
                    reference[i]
                );
            }
        }
    }
}

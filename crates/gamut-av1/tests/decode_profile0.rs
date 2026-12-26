//! `Av1Decoder::decode` against libaom and dav1d on libaom-encoded 8-bit stills: 4:2:0 (Main
//! profile), plus one 4:4:4 (High profile) still for the unsubsampled chroma path (#1013). Every
//! one also decodes through `Av1Decoder::decode16` to the same samples; the deeper depths, 4:2:2
//! and monochrome are the `formats` module's (#1297).
//!
//! AV1 reconstruction is normative, so the decoder's planes must equal the reference decoders'
//! sample for sample. The fixtures under `tests/data/av1-decode/` are libaom all-intra encodes of
//! small synthetic frames, committed so the suite never runs the reference encoder;
//! `regenerate_decode_fixtures` rebuilds them. They are encoded with the in-loop filters off
//! (deblocking, CDEF, loop restoration), filter-intra and palette disabled and `reduced_tx_set`
//! on, and otherwise at libaom's defaults, so they exercise every partition, intra mode, angle
//! delta, chroma-from-luma, the intra edge filter and upsampling, and every intra transform size
//! libaom chooses. Single fixtures then turn one control each: per-superblock `delta_q`,
//! non-adapting CDFs, tile rows, an explicit tile layout, and `reduced_tx_set = 0` (the
//! `TX_SET_INTRA_1` transform types, on natural and on screen content), filter intra (alone and
//! with `reduced_tx_set = 0`), and palette (on screen content, at 4:4:4, past the frame edges,
//! across tile edges, and beside filter intra and `TX_SET_INTRA_1`). The last set turns
//! deblocking and CDEF back on (#1294) — at 4:2:0 and 4:4:4, with several CDEF strength sets, and
//! at two loop-filter sharpness levels — with loop restoration and superres off (those are the
//! `restoration` module's, #1324). Then
//! lossless stills (4:2:0 and 4:4:4), per-superblock `delta_lf` and 128×128 superblocks (#1296). libaom's one-pass
//! all-intra encoder never enables segmentation (its variance AQ runs only in the recode loop, which
//! one pass disallows), so the segmented streams the decoder is held to are `gamut-av1`'s own
//! syntax-exercise encodes, in `encoder::pipeline`'s tests.
//!
//! libaom's decoder is the definitive oracle for the planes (`references/av1/README.md`); dav1d
//! must agree with it too, as an independent corroboration, the same pairing `tests/recon.rs`
//! holds the encoder to.

use std::path::PathBuf;

use aom_oracle::{ControlId, ExplicitTiles, Layout, ctrl};
use gamut_av1::Av1Decoder;
use gamut_color::{BitDepth, ChromaSubsampling, Planar16};

/// The 10- and 12-bit, 4:2:2 and monochrome fixtures.
#[path = "decode_profile0/formats.rs"]
mod formats;
/// The stills of block shapes the 8-bit ones never code.
#[path = "decode_profile0/partitions.rs"]
mod partitions;
/// The quantizer-matrix stills.
#[path = "decode_profile0/quantizer_matrix.rs"]
mod quantizer_matrix;
/// The loop-restoration and superres stills.
#[path = "decode_profile0/restoration.rs"]
mod restoration;

/// A fixture's tile layout.
#[derive(Clone, Copy)]
enum Tiling {
    /// `uniform_tile_spacing_flag = 1`: `log2` of the tile-column count, then of the tile-row count.
    Uniform(i32, i32),
    /// `uniform_tile_spacing_flag = 0`: tile widths and heights in 64×64 superblocks.
    Explicit {
        widths: &'static [i32],
        heights: &'static [i32],
    },
}

/// The single tile every fixture but the tiling ones codes.
const ONE_TILE: Tiling = Tiling::Uniform(0, 0);

/// What a fixture's frame content is built to provoke.
#[derive(Clone, Copy)]
enum Content {
    /// Gradients, edges, a checker and noise: the natural-image intra tools.
    Natural,
    /// A few flat colours in hard-edged shapes: what libaom codes with palette.
    Screen,
    /// [`Content::Natural`] with its left half replaced by a gentle ramp, so superblocks differ
    /// in variance — what libaom's variance-boost delta-q codes a per-superblock delta for.
    SmoothLeft,
    /// Small cells of 2 to 8 flat levels each, sharing levels with their neighbours: palettes of
    /// every size on small blocks, and colour-cache reuse.
    Glyphs,
}

/// One committed fixture: a synthetic frame, the quantizer it was coded at, its tile layout, and
/// the libaom controls it turns beyond [`controls`]' common set.
struct Fixture {
    name: &'static str,
    width: u32,
    height: u32,
    /// libaom's constant-quality level (`0..=63`).
    cq_level: u8,
    tiling: Tiling,
    /// `MiColStarts` / `MiRowStarts` (§5.9.15) the tile layout must parse to.
    mi_col_starts: &'static [u32],
    mi_row_starts: &'static [u32],
    /// Seed for the synthetic content.
    seed: u32,
    content: Content,
    /// Chroma layout, which fixes `seq_profile`.
    layout: Layout,
    /// Controls applied after the common set, each overriding it.
    extra: &'static [(ControlId, i32)],
    /// The `delta_q_present` and `disable_cdf_update` the frame header must carry, so a fixture
    /// built to exercise either cannot silently stop doing so.
    delta_q_present: bool,
    disable_cdf_update: bool,
    filters: Filters,
    tools: Tools,
}

/// The superblock size, `delta_lf` and lossless signalling a fixture's headers must carry, so a
/// fixture built to exercise one cannot silently stop doing so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tools {
    /// `use_128x128_superblock`.
    sb128: bool,
    /// `delta_lf_present`.
    delta_lf: bool,
    /// How many of the eight `LosslessArray` entries are set: 8 is `CodedLossless`.
    lossless_segments: usize,
    /// Whether any `delta_q_{y_dc,u_dc,u_ac,v_dc,v_ac}` is non-zero.
    plane_delta_q: bool,
}

/// None of [`Tools`]: what the common controls code.
const NO_TOOLS: Tools = Tools {
    sb128: false,
    delta_lf: false,
    lossless_segments: 0,
    plane_delta_q: false,
};

/// The in-loop filter signalling a fixture's frame header must carry, so a fixture built to
/// exercise a filter cannot silently stop doing so.
#[derive(Clone, Copy)]
struct Filters {
    /// Whether `loop_filter_level[0]` or `[1]` is non-zero (§7.4 step 1 runs the loop filter).
    deblock: bool,
    /// `loop_filter_sharpness`.
    sharpness: u8,
    /// `cdef_bits` when some signalled CDEF strength is non-zero; `None` when all are zero.
    cdef_bits: Option<u32>,
}

/// Every in-loop filter off: what the common controls code.
const NO_FILTERS: Filters = Filters {
    deblock: false,
    sharpness: 0,
    cdef_bits: None,
};

/// The controls that turn deblocking and CDEF back on over the common set, which turns them off.
const DEBLOCK_CDEF: &[(ControlId, i32)] = &[
    (ctrl::AV1E_SET_LOOPFILTER_CONTROL, 1),
    (ctrl::AV1E_SET_ENABLE_CDEF, 1),
];

/// The controls that turn palette on, with libaom's screen-content tuning that searches it.
const PALETTE: &[(ControlId, i32)] = &[
    (ctrl::AV1E_SET_ENABLE_PALETTE, 1),
    (ctrl::AV1E_SET_TUNE_CONTENT, ctrl::AOM_CONTENT_SCREEN as i32),
];

/// A one-tile, 4:2:0, natural-content fixture with no extra controls;
/// the others override fields of it.
const fn natural(
    name: &'static str,
    (width, height): (u32, u32),
    cq_level: u8,
    seed: u32,
    (mi_col_starts, mi_row_starts): (&'static [u32], &'static [u32]),
) -> Fixture {
    Fixture {
        name,
        width,
        height,
        cq_level,
        tiling: ONE_TILE,
        mi_col_starts,
        mi_row_starts,
        seed,
        content: Content::Natural,
        layout: Layout::Yuv420,
        extra: &[],
        delta_q_present: false,
        disable_cdf_update: false,
        filters: NO_FILTERS,
        tools: NO_TOOLS,
    }
}

const FIXTURES: &[Fixture] = &[
    Fixture {
        layout: Layout::Yuv444,
        ..natural("q16-40x24-444", (40, 24), 16, 7, (&[0, 10], &[0, 6]))
    },
    natural("q10-64x64", (64, 64), 10, 1, (&[0, 16], &[0, 16])),
    natural("q32-48x40", (48, 40), 32, 2, (&[0, 12], &[0, 10])),
    natural("q50-37x23", (37, 23), 50, 3, (&[0, 10], &[0, 6])),
    Fixture {
        tiling: Tiling::Uniform(1, 0),
        ..natural(
            "q20-128x32-2tiles",
            (128, 32),
            20,
            4,
            (&[0, 16, 32], &[0, 8]),
        )
    },
    natural("q24-96x80", (96, 80), 24, 6, (&[0, 24], &[0, 20])),
    natural("q2-16x16", (16, 16), 2, 5, (&[0, 4], &[0, 4])),
    // Two tile rows: the left contexts reset, and AvailU is false, at the row boundary.
    Fixture {
        tiling: Tiling::Uniform(0, 1),
        ..natural(
            "q28-32x128-2rows",
            (32, 128),
            28,
            8,
            (&[0, 8], &[0, 16, 32]),
        )
    },
    // Explicit spacing: one- and two-superblock columns, which no uniform layout produces.
    Fixture {
        tiling: Tiling::Explicit {
            widths: &[1, 2],
            heights: &[1],
        },
        ..natural(
            "q24-192x24-explicit",
            (192, 24),
            24,
            9,
            (&[0, 16, 48], &[0, 6]),
        )
    },
    // libaom's variance-boost delta-q (DELTA_Q_VARIANCE_BOOST = 6), its all-intra mode: the
    // smooth superblock codes a non-zero delta_qindex against the busy one (libaom clears
    // delta_q_present when no superblock's delta is non-zero, so the header check below pins it).
    Fixture {
        content: Content::SmoothLeft,
        extra: &[(ctrl::AV1E_SET_DELTAQ_MODE, 6)],
        delta_q_present: true,
        ..natural("q30-128x64-deltaq", (128, 64), 30, 10, (&[0, 32], &[0, 16]))
    },
    // CDF update mode 0: disable_cdf_update = 1, so every symbol decodes against static CDFs.
    Fixture {
        extra: &[(ctrl::AV1E_SET_CDF_UPDATE_MODE, 0)],
        disable_cdf_update: true,
        ..natural(
            "q20-48x40-static-cdf",
            (48, 40),
            20,
            11,
            (&[0, 12], &[0, 10]),
        )
    },
    // Palette (§5.11.46, §7.11.4) on few-colour screen content: luma and chroma palettes, the
    // neighbour colour cache, and the anti-diagonal colour index maps.
    Fixture {
        content: Content::Screen,
        extra: PALETTE,
        ..natural("q20-64x64-palette", (64, 64), 20, 12, (&[0, 16], &[0, 16]))
    },
    // Glyph cells code palettes of every size from 2 to 8 on blocks down to 8×8, 4×16 and 16×4,
    // mostly from the neighbours' colour cache; at 4:4:4 a chroma map is the luma block's size.
    Fixture {
        content: Content::Glyphs,
        layout: Layout::Yuv444,
        extra: PALETTE,
        ..natural(
            "q24-60x44-palette-444",
            (60, 44),
            24,
            22,
            (&[0, 16], &[0, 12]),
        )
    },
    Fixture {
        content: Content::Glyphs,
        extra: PALETTE,
        ..natural(
            "q16-90x70-palette-glyphs",
            (90, 70),
            16,
            23,
            (&[0, 24], &[0, 18]),
        )
    },
    // Palette in a 2×2 tile grid: luma palette blocks touch both sides of every tile edge, so
    // a `has_palette_y` context read across either edge, or a colour cache read across the column
    // edge (`get_palette_cache` never reads above a 64-row boundary), desynchronises.
    Fixture {
        content: Content::Glyphs,
        tiling: Tiling::Uniform(1, 1),
        extra: PALETTE,
        ..natural(
            "q16-128x128-2x2tiles-palette",
            (128, 128),
            16,
            34,
            (&[0, 16, 32], &[0, 16, 32]),
        )
    },
    // 104 samples leave 26 MI columns and rows, so a block in the last superblock may be wider
    // or taller than what is left of the frame: luma and chroma palette blocks there decode only
    // their on-screen indices and copy the last on-screen column and row past the edge.
    Fixture {
        content: Content::Screen,
        extra: PALETTE,
        ..natural(
            "q20-104x104-palette-offscreen",
            (104, 104),
            20,
            25,
            (&[0, 26], &[0, 26]),
        )
    },
    // Palette with filter intra and TX_SET_INTRA_1 both enabled: `use_filter_intra` is read on
    // exactly the DC_PRED blocks that code no palette (libaom sets it on none here), and a palette
    // block's residual keys the TX_SET_INTRA_1 CDFs by DC_PRED. Deblocking and CDEF stay off:
    // libaom's screen-content tuning signals neither on this content anyway.
    Fixture {
        content: Content::Glyphs,
        extra: &[
            (ctrl::AV1E_SET_ENABLE_PALETTE, 1),
            (ctrl::AV1E_SET_TUNE_CONTENT, ctrl::AOM_CONTENT_SCREEN as i32),
            (ctrl::AV1E_SET_ENABLE_FILTER_INTRA, 1),
            (ctrl::AV1E_SET_REDUCED_TX_TYPE_SET, 0),
        ],
        ..natural(
            "q32-128x64-palette-filter-intra-intra1",
            (128, 64),
            32,
            24,
            (&[0, 32], &[0, 16]),
        )
    },
    // `reduced_tx_set = 0`: a transform whose shorter side is under 16 codes its type from
    // TX_SET_INTRA_1, whose V_DCT / H_DCT take the one-dimensional scans and contexts.
    Fixture {
        extra: &[(ctrl::AV1E_SET_REDUCED_TX_TYPE_SET, 0)],
        ..natural("q20-32x32-intra1", (32, 32), 20, 13, (&[0, 8], &[0, 8]))
    },
    // The same on hard-edged screen content at a fine quantizer (palette still off), where most
    // small transforms pick V_DCT or H_DCT — natural content picks them only a handful of times.
    Fixture {
        content: Content::Screen,
        extra: &[(ctrl::AV1E_SET_REDUCED_TX_TYPE_SET, 0)],
        ..natural(
            "q8-64x64-intra1-screen",
            (64, 64),
            8,
            19,
            (&[0, 16], &[0, 16]),
        )
    },
    // Recursive filter intra (§7.11.2.3) on DC_PRED luma blocks up to 32×32, rectangles included;
    // a filter-intra block's transform type CDF is keyed by its filter mode's direction.
    Fixture {
        extra: &[(ctrl::AV1E_SET_ENABLE_FILTER_INTRA, 1)],
        ..natural(
            "q12-128x96-filter-intra",
            (128, 96),
            12,
            20,
            (&[0, 32], &[0, 24]),
        )
    },
    // The same with `reduced_tx_set = 0`, so filter-intra blocks also key the TX_SET_INTRA_1 CDFs.
    Fixture {
        extra: &[
            (ctrl::AV1E_SET_ENABLE_FILTER_INTRA, 1),
            (ctrl::AV1E_SET_REDUCED_TX_TYPE_SET, 0),
        ],
        ..natural(
            "q28-48x40-filter-intra-intra1",
            (48, 40),
            28,
            21,
            (&[0, 12], &[0, 10]),
        )
    },
    // Deblocking (§7.14) and CDEF (§7.15) at libaom's all-intra choices: its default
    // `loop_filter_delta_enabled = 1` with `loop_filter_ref_deltas[INTRA_FRAME] = 1` raises every
    // edge's level, and the frame's partitions put 4-, 8- and 16-sample transform edges side by
    // side.
    Fixture {
        extra: DEBLOCK_CDEF,
        filters: Filters {
            deblock: true,
            sharpness: 0,
            cdef_bits: Some(0),
        },
        ..natural("q40-64x48-filters", (64, 48), 40, 14, (&[0, 16], &[0, 12]))
    },
    // The same at 4:4:4: chroma edges fall on the luma grid but keep the 8-sample filter cap, and
    // the chroma CDEF block is a full 8×8.
    Fixture {
        layout: Layout::Yuv444,
        extra: DEBLOCK_CDEF,
        filters: Filters {
            deblock: true,
            sharpness: 0,
            cdef_bits: Some(0),
        },
        ..natural(
            "q36-40x24-444-filters",
            (40, 24),
            36,
            15,
            (&[0, 10], &[0, 6]),
        )
    },
    // Two superblock rows of two: enough 64×64 units for libaom to signal four CDEF strength
    // sets (`cdef_bits = 2`), so `cdef_idx` selects per superblock.
    Fixture {
        extra: DEBLOCK_CDEF,
        filters: Filters {
            deblock: true,
            sharpness: 0,
            cdef_bits: Some(2),
        },
        ..natural(
            "q32-128x128-cdef-sets",
            (128, 128),
            32,
            16,
            (&[0, 32], &[0, 32]),
        )
    },
    // `loop_filter_sharpness` 7 (`shift = 2`, `limit` clipped to `9 - 7`) on a frame whose odd
    // size leaves edges that `onScreen` must drop at the right and bottom.
    Fixture {
        extra: &[
            (ctrl::AV1E_SET_LOOPFILTER_CONTROL, 1),
            (ctrl::AV1E_SET_ENABLE_CDEF, 1),
            (ctrl::AOME_SET_SHARPNESS, 7),
        ],
        filters: Filters {
            deblock: true,
            sharpness: 7,
            cdef_bits: Some(0),
        },
        ..natural("q50-37x23-sharp7", (37, 23), 50, 17, (&[0, 10], &[0, 6]))
    },
    // `loop_filter_sharpness` 3 (`shift = 1`, `limit` clipped to `9 - 3`).
    Fixture {
        extra: &[
            (ctrl::AV1E_SET_LOOPFILTER_CONTROL, 1),
            (ctrl::AV1E_SET_ENABLE_CDEF, 1),
            (ctrl::AOME_SET_SHARPNESS, 3),
        ],
        filters: Filters {
            deblock: true,
            sharpness: 3,
            cdef_bits: Some(0),
        },
        ..natural("q44-48x40-sharp3", (48, 40), 44, 18, (&[0, 12], &[0, 10]))
    },
    // Lossless (`base_q_idx = 0`, every delta 0, so `CodedLossless`): every block is TX_4X4 under
    // the Walsh–Hadamard transform, and a chroma block allows CfL only where its residual is 4×4.
    Fixture {
        extra: &[(ctrl::AV1E_SET_LOSSLESS, 1)],
        tools: Tools {
            lossless_segments: 8,
            ..NO_TOOLS
        },
        ..natural("q0-48x40-lossless", (48, 40), 0, 26, (&[0, 12], &[0, 10]))
    },
    // The same at 4:4:4, where every chroma residual of a 4×4 block is 4×4 too.
    Fixture {
        layout: Layout::Yuv444,
        extra: &[(ctrl::AV1E_SET_LOSSLESS, 1)],
        tools: Tools {
            lossless_segments: 8,
            ..NO_TOOLS
        },
        ..natural(
            "q0-40x24-444-lossless",
            (40, 24),
            0,
            27,
            (&[0, 10], &[0, 6]),
        )
    },
    // Per-superblock `delta_lf` beside `delta_q` (libaom's `deltalf_mode`), feeding the
    // deblocking level of every edge.
    Fixture {
        content: Content::SmoothLeft,
        extra: &[
            (ctrl::AV1E_SET_DELTAQ_MODE, 6),
            (ctrl::AV1E_SET_DELTALF_MODE, 1),
            (ctrl::AV1E_SET_LOOPFILTER_CONTROL, 1),
            (ctrl::AV1E_SET_ENABLE_CDEF, 1),
        ],
        delta_q_present: true,
        filters: Filters {
            deblock: true,
            sharpness: 0,
            cdef_bits: Some(0),
        },
        tools: Tools {
            delta_lf: true,
            ..NO_TOOLS
        },
        ..natural(
            "q30-128x64-delta-lf",
            (128, 64),
            30,
            29,
            (&[0, 32], &[0, 16]),
        )
    },
    // 128×128 superblocks (`use_128x128_superblock`): the 8-symbol W128 partition CDF, its
    // `split_or_horz` / `split_or_vert` at the frame's right and bottom edges, the 32-MI
    // `BlockDecoded` grid and per-64×64 residual chunks, under deblocking and CDEF with one
    // `cdef_idx` per 64×64 unit.
    Fixture {
        extra: &[
            (ctrl::AV1E_SET_SUPERBLOCK_SIZE, SB_128),
            (ctrl::AV1E_SET_LOOPFILTER_CONTROL, 1),
            (ctrl::AV1E_SET_ENABLE_CDEF, 1),
        ],
        filters: Filters {
            deblock: true,
            sharpness: 0,
            cdef_bits: Some(2),
        },
        tools: Tools {
            sb128: true,
            ..NO_TOOLS
        },
        ..natural(
            "q24-200x136-sb128-filters",
            (200, 136),
            24,
            30,
            (&[0, 50], &[0, 34]),
        )
    },
    // The same superblock size at 4:4:4 on screen content with palette, whose neighbour palettes
    // a 128-row superblock indexes.
    Fixture {
        content: Content::Glyphs,
        layout: Layout::Yuv444,
        extra: &[
            (ctrl::AV1E_SET_SUPERBLOCK_SIZE, SB_128),
            (ctrl::AV1E_SET_ENABLE_PALETTE, 1),
            (ctrl::AV1E_SET_TUNE_CONTENT, ctrl::AOM_CONTENT_SCREEN as i32),
        ],
        tools: Tools {
            sb128: true,
            ..NO_TOOLS
        },
        ..natural(
            "q20-136x72-444-sb128-palette",
            (136, 72),
            20,
            31,
            (&[0, 34], &[0, 18]),
        )
    },
    // Per-superblock `delta_q` and `delta_lf` under 128×128 superblocks: `ReadDeltas` once per
    // 128×128, and a skipped 128×128 block reads neither.
    Fixture {
        content: Content::SmoothLeft,
        extra: &[
            (ctrl::AV1E_SET_SUPERBLOCK_SIZE, SB_128),
            (ctrl::AV1E_SET_DELTAQ_MODE, 6),
            (ctrl::AV1E_SET_DELTALF_MODE, 1),
            (ctrl::AV1E_SET_LOOPFILTER_CONTROL, 1),
        ],
        delta_q_present: true,
        filters: Filters {
            deblock: true,
            sharpness: 0,
            cdef_bits: None,
        },
        tools: Tools {
            sb128: true,
            delta_lf: true,
            ..NO_TOOLS
        },
        ..natural(
            "q30-256x128-sb128-deltas",
            (256, 128),
            30,
            32,
            (&[0, 64], &[0, 32]),
        )
    },
    // Per-plane DC/AC quantizer deltas (`delta_q_u_dc`, `delta_q_u_ac`, ...): libaom's still-image
    // tune codes a chroma delta_q at 4:2:0 (`enable-chroma-deltaq`), here with its quantizer
    // matrices, variance-boost delta-q and CDEF turned back off.
    Fixture {
        extra: &[
            (ctrl::AOME_SET_TUNING, ctrl::AOM_TUNE_IQ as i32),
            (ctrl::AV1E_SET_ENABLE_QM, 0),
            (ctrl::AV1E_SET_DELTAQ_MODE, 0),
            (ctrl::AV1E_SET_ENABLE_CDEF, 0),
        ],
        // The tune's adaptive sharpness is coded although deblocking stays off.
        filters: Filters {
            deblock: false,
            sharpness: 1,
            cdef_bits: None,
        },
        tools: Tools {
            plane_delta_q: true,
            ..NO_TOOLS
        },
        ..natural(
            "q40-64x48-chroma-deltaq",
            (64, 48),
            40,
            33,
            (&[0, 16], &[0, 12]),
        )
    },
];

/// `AOM_SUPERBLOCK_SIZE_128X128` (`aom_superblock_size_t`'s second value).
const SB_128: i32 = 1;

/// Where a fixture's temporal unit is stored.
fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/av1-decode")
        .join(format!("{name}.obu"))
}

/// A fixture's source frame, in its layout.
fn source(f: &Fixture) -> [Vec<u8>; 3] {
    match f.content {
        Content::Natural => natural_source(f.width, f.height, f.layout, f.seed),
        Content::Screen => screen_source(f.width, f.height, f.layout),
        Content::Glyphs => glyph_source(f.width, f.height, f.layout, f.seed),
        Content::SmoothLeft => {
            let mut planes = natural_source(f.width, f.height, f.layout, f.seed);
            let (cw, ch) = f.layout.chroma_dimensions(f.width, f.height);
            for (p, plane) in planes.iter_mut().enumerate() {
                let (w, h) = if p == 0 {
                    (f.width, f.height)
                } else {
                    (cw, ch)
                };
                for y in 0..h {
                    for x in 0..w / 2 {
                        plane[(y * w + x) as usize] = (90 + x / 4 + y / 8) as u8;
                    }
                }
            }
            planes
        }
    }
}

/// A frame of four flat colours in hard-edged shapes — a background, bars, a grid of glyph-like
/// dots and a diagonal band — the few-colour content palette coding exists for.
fn screen_source(width: u32, height: u32, layout: Layout) -> [Vec<u8>; 3] {
    const Y: [u8; 4] = [235, 40, 120, 180];
    const U: [u8; 4] = [128, 90, 200, 60];
    const V: [u8; 4] = [128, 220, 70, 150];
    let index = |x: u32, y: u32| -> usize {
        if y % 16 < 3 {
            1
        } else if x % 6 < 2 && y % 7 < 4 {
            2
        } else if (x + y) % 23 < 5 {
            3
        } else {
            0
        }
    };
    let plane = |w: u32, h: u32, sx: u32, sy: u32, colours: [u8; 4]| -> Vec<u8> {
        (0..h)
            .flat_map(|y| (0..w).map(move |x| colours[index(x * sx, y * sy)]))
            .collect()
    };
    let (cw, ch) = layout.chroma_dimensions(width, height);
    let (sx, sy) = (width.div_ceil(cw), height.div_ceil(ch));
    [
        plane(width, height, 1, 1, Y),
        plane(cw, ch, sx, sy, U),
        plane(cw, ch, sx, sy, V),
    ]
}

/// A frame of [`Content::Glyphs`]: 8×8 cells, each drawing a blocky pattern from 2 to 8 levels of
/// a shared 16-level ramp. Neighbouring cells start their levels one apart, so most of a cell's
/// colours are already in its neighbours' palettes.
fn glyph_source(width: u32, height: u32, layout: Layout, seed: u32) -> [Vec<u8>; 3] {
    let plane = |w: u32, h: u32, s: u32, base: u32, step: u32| -> Vec<u8> {
        (0..h)
            .flat_map(|y| {
                (0..w).map(move |x| {
                    let (cx, cy) = (x * s / 8, y * s / 8);
                    let n = 2 + (cx * 3 + cy * 5 + seed) % 7;
                    let (bx, by) = (x * s / 2, y * s / 2);
                    let k = ((bx * 7 + by * 13) ^ (bx * by)) % n;
                    (base + step * ((cx + cy + k) % 16)) as u8
                })
            })
            .collect()
    };
    let (cw, ch) = layout.chroma_dimensions(width, height);
    let s = width.div_ceil(cw);
    [
        plane(width, height, 1, 20, 14),
        plane(cw, ch, s, 60, 9),
        plane(cw, ch, s, 50, 11),
    ]
}

/// A deterministic synthetic frame mixing what drives different intra tools: a smooth gradient, a
/// diagonal edge, a hard-edged checker patch and a noisy patch.
fn natural_source(width: u32, height: u32, layout: Layout, seed: u32) -> [Vec<u8>; 3] {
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

/// The libaom controls a fixture is encoded with: the tools this decoder slice does not
/// reconstruct are turned off, everything else stays at libaom's all-intra defaults, and then
/// the fixture's own `extra` controls override that.
fn controls(f: &Fixture) -> Vec<(ControlId, i32)> {
    let (cols_log2, rows_log2) = match f.tiling {
        Tiling::Uniform(cols_log2, rows_log2) => (cols_log2, rows_log2),
        Tiling::Explicit { .. } => (0, 0),
    };
    let mut controls = vec![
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
        (ctrl::AV1E_SET_TILE_COLUMNS, cols_log2),
        (ctrl::AV1E_SET_TILE_ROWS, rows_log2),
    ];
    controls.extend_from_slice(f.extra);
    controls
}

#[test]
#[ignore = "rewrites the committed fixtures with libaom; run by hand after changing FIXTURES"]
fn regenerate_decode_fixtures() {
    for f in FIXTURES {
        let [y, u, v] = source(f);
        let obus = aom_oracle::encode_still_with(
            f.width,
            f.height,
            f.layout,
            [&y, &u, &v],
            f.cq_level,
            &controls(f),
            explicit_tiles(f),
        )
        .unwrap_or_else(|e| panic!("{}: libaom encode failed: {e}", f.name));
        write_fixture(f.name, &obus);
    }
}

/// The explicit tile layout libaom is handed, for a [`Tiling::Explicit`] fixture.
fn explicit_tiles(f: &Fixture) -> Option<ExplicitTiles<'static>> {
    match f.tiling {
        Tiling::Uniform { .. } => None,
        Tiling::Explicit { widths, heights } => Some(ExplicitTiles { widths, heights }),
    }
}

/// Commits a regenerated fixture.
fn write_fixture(name: &str, obus: &[u8]) {
    let path = fixture_path(name);
    std::fs::create_dir_all(path.parent().expect("fixture directory")).expect("mkdir");
    std::fs::write(&path, obus).expect("write fixture");
}

/// A fixture's temporal unit, after checking its headers carry what the fixture was built for:
/// `bit_depth`, and the `seq_profile` it and the layout fix.
fn read_fixture(f: &Fixture, bit_depth: BitDepth) -> Vec<u8> {
    let obus = std::fs::read(fixture_path(f.name))
        .unwrap_or_else(|e| panic!("{}: missing fixture ({e})", f.name));
    let info = Av1Decoder::new().inspect(&obus).expect("headers parse");
    let (profile, subsampling) = match f.layout {
        Layout::Yuv420 => (0, ChromaSubsampling::Cs420),
        Layout::Yuv444 => (1, ChromaSubsampling::Cs444),
        Layout::Yuv422 => (2, ChromaSubsampling::Cs422),
        Layout::Monochrome => (0, ChromaSubsampling::Cs400),
    };
    // Annex A: 12 bits is profile 2 whatever the layout.
    let profile = if bit_depth == BitDepth::Twelve {
        2
    } else {
        profile
    };
    let (sequence, frame) = (&info.sequence, &info.frame);
    assert_eq!(sequence.seq_profile, profile, "{}", f.name);
    assert_eq!(sequence.color.bit_depth, bit_depth, "{}", f.name);
    assert_eq!(sequence.color.subsampling, subsampling, "{}", f.name);
    let tiles = &frame.tile_info;
    assert_eq!(
        tiles.mi_col_starts, f.mi_col_starts,
        "{} tile columns",
        f.name
    );
    assert_eq!(tiles.mi_row_starts, f.mi_row_starts, "{} tile rows", f.name);
    assert_eq!(frame.delta_q_present, f.delta_q_present, "{}", f.name);
    assert_eq!(frame.disable_cdf_update, f.disable_cdf_update, "{}", f.name);
    let tools = Tools {
        sb128: sequence.use_128x128_superblock,
        delta_lf: frame.delta_lf_present,
        lossless_segments: frame.lossless_array.iter().filter(|&&l| l).count(),
        plane_delta_q: {
            let q = &frame.quant;
            [
                q.delta_q_y_dc,
                q.delta_q_u_dc,
                q.delta_q_u_ac,
                q.delta_q_v_dc,
                q.delta_q_v_ac,
            ]
            .iter()
            .any(|&d| d != 0)
        },
    };
    assert_eq!(tools, f.tools, "{}", f.name);
    let lf = &frame.loop_filter;
    let deblock = lf.level[0] != 0 || lf.level[1] != 0;
    assert_eq!(deblock, f.filters.deblock, "{} deblocking", f.name);
    assert_eq!(lf.sharpness, f.filters.sharpness, "{} sharpness", f.name);
    let cdef = &frame.cdef;
    let sets = 1 << cdef.bits;
    let strengths = [&cdef.y_pri, &cdef.y_sec, &cdef.uv_pri, &cdef.uv_sec];
    let cdef_on = strengths.iter().any(|s| s[..sets].iter().any(|&v| v != 0));
    assert_eq!(
        cdef_on.then_some(cdef.bits),
        f.filters.cdef_bits,
        "{} CDEF",
        f.name
    );
    obus
}

/// Decodes an 8-bit still both ways and returns [`Av1Decoder::decode16`]'s planes, after asserting
/// they are tagged 8-bit and that [`Av1Decoder::decode`]'s are the same samples narrowed.
fn decode_8bit(name: &str, obus: &[u8]) -> Planar16 {
    let decoder = Av1Decoder::new();
    let narrow = decoder
        .decode(obus)
        .unwrap_or_else(|e| panic!("{name}: gamut decode failed: {e}"));
    let wide = decoder
        .decode16(obus)
        .unwrap_or_else(|e| panic!("{name}: gamut decode16 failed: {e}"));
    assert_eq!(wide.bit_depth(), BitDepth::Eight, "{name}");
    for (p, (n, w)) in narrow.planes().iter().zip(wide.planes()).enumerate() {
        let widened: Vec<u16> = n.iter().map(|&s| u16::from(s)).collect();
        assert!(widened == w, "{name} plane {p}: decode and decode16 differ");
    }
    wide
}

/// Asserts `ours` equals each reference decoder's picture — libaom's, then dav1d's — sample for
/// sample.
fn assert_matches_oracles(name: &str, ours: &Planar16, obus: &[u8]) {
    let aom = aom_oracle::decode_av1(obus)
        .unwrap_or_else(|e| panic!("{name}: libaom decode failed: {e}"));
    assert_planes_equal(name, "libaom", ours, (aom.width, aom.height, &aom.planes));
    let dav1d = dav1d_oracle::decode_obu(obus)
        .unwrap_or_else(|e| panic!("{name}: dav1d decode failed: {e}"));
    assert_planes_equal(
        name,
        "dav1d",
        ours,
        (dav1d.width, dav1d.height, &dav1d.planes),
    );
}

/// Asserts `ours` equals one reference decoder's picture sample for sample.
fn assert_planes_equal(
    name: &str,
    oracle: &str,
    ours: &Planar16,
    (width, height, planes): (u32, u32, &[Vec<u16>; 3]),
) {
    assert_eq!(
        (ours.width(), ours.height()),
        (width, height),
        "{name} vs {oracle}"
    );
    // A monochrome picture is its luma plane alone; libaom still hands back mid-grey chroma.
    let coded = ours.subsampling().num_planes();
    for (p, (mine, reference)) in ours
        .planes()
        .into_iter()
        .zip(planes)
        .enumerate()
        .take(coded)
    {
        assert_eq!(
            mine.len(),
            reference.len(),
            "{name} plane {p} size vs {oracle}"
        );
        if let Some(i) = mine.iter().zip(reference).position(|(a, b)| a != b) {
            let (pw, _) = ours.plane_dimensions(p).expect("plane");
            panic!(
                "{name} plane {p}: first mismatch at ({}, {}): gamut {} vs {oracle} {}",
                i % pw as usize,
                i / pw as usize,
                mine[i],
                reference[i]
            );
        }
    }
}

#[test]
fn decoded_planes_equal_libaom_and_dav1d_on_libaom_8bit_stills() {
    for f in FIXTURES {
        let obus = read_fixture(f, BitDepth::Eight);
        assert_matches_oracles(f.name, &decode_8bit(f.name, &obus), &obus);
    }
}

#[test]
fn decoded_planes_equal_libaom_and_dav1d_on_gamut_encoded_skip_blocks() {
    // libaom's all-intra encoder codes `skip = 0` on every block of every fixture above, so the
    // `skip` context (§8.3.2: the above and left `Skips`) is held here instead, on a `gamut-av1`
    // encode — which codes `skip = 1` on a flat, DC-predicted block — of a frame whose flat left
    // column meets a textured top-right superblock and a flat area below it: skipped blocks below
    // and beside skipped ones, beside coded ones, and on the frame's left column.
    let (w, h) = (128u32, 192u32);
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let textured = x >= 64 && y < 64;
            let v = if textured {
                ((x * 37 + y * 91) ^ (x * y)) as u8
            } else {
                128
            };
            rgb.extend_from_slice(&[v, v / 2 + 40, 255 - v]);
        }
    }
    let dims = gamut_core::Dimensions::new(w, h).unwrap();
    let planes = gamut_color::Planar8::from_rgb8_identity(&rgb, dims).unwrap();
    let obus = gamut_av1::encode_still(&planes, &gamut_av1::Av1EncodeConfig::new(60))
        .unwrap()
        .obus;
    let name = "gamut-encoded skip blocks";
    assert_matches_oracles(name, &decode_8bit(name, &obus), &obus);
}

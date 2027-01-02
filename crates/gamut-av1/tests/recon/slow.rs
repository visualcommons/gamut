//! The widest cross-checks of `recon.rs`, each several seconds of searching: a pull request leaves
//! them to the `coverage` run (`docs/testing.md`, "Slow tests").

use super::*;

#[test]
fn mixed_4x4_and_8x8_blocks_match_dav1d() {
    // Content with both smooth regions (low local range ⇒ the encoder codes a single 8×8 block with
    // TX_8X8) and high-frequency regions (⇒ split to 4×4). An 8×8 transform spans two MI cells, so its
    // coefficient contexts that accumulate over neighbours — `dc_sign`, `txb_skip`, the level context
    // — must sum across both cells. When an 8×8 block borders 4×4 blocks with non-uniform DC signs,
    // reading a single cell diverges from a conformant decoder, so this is the gate for that mix.
    let mixed = |x: u32, y: u32| {
        // 16×16 smooth tiles (each a flat-ish gradient) separated by sharp seams every 16 px.
        let smooth = (((x % 16) + (y % 16)) * 2) as i32 + 40;
        let seam = if x.is_multiple_of(16) || y.is_multiple_of(16) {
            200
        } else {
            0
        };
        let v = (smooth + seam).clamp(0, 255);
        let r = (v / 2 + 90).clamp(0, 255); // chroma tracks luma (drives CfL on 8×8 blocks)
        let b = (210 - v / 2).clamp(0, 255);
        [r as u8, v as u8, b as u8]
    };
    for &q in &[21u8, 64, 130, 220] {
        // Sizes that force the partial-superblock / padding paths around the 8×8 blocks.
        for &(w, h) in &[(40, 40), (100, 70), (90, 96)] {
            check(&planes(w, h, mixed), q);
        }
    }
}

#[test]
fn directional_and_filter_intra_8x8_match_dav1d() {
    // Smooth low-amplitude ramps keep each 8×8 block below the split threshold, so the encoder codes
    // them as single TX_8X8 blocks — and their oriented gradients drive the 8×8 directional search,
    // where MiSize ≥ BLOCK_8X8 signals `angle_delta_y` (§5.11.42) and prediction follows the general
    // directional process (§7.11.2.4). Three orientations sweep the angle space across all four zones
    // (cardinal / zone-1 / zone-2 / zone-3) and non-zero angle deltas; the residual texture also
    // selects 8×8 recursive filter-intra. Byte-equality with dav1d validates the new angle signaling,
    // the 16-sample reference extension, and the size-generic filter-intra predictor.
    let tilted_h = |x: u32, y: u32| {
        let v = (50 + (x as i32 * 4 + y as i32) / 3).clamp(0, 255);
        [
            (v / 2 + 80).clamp(0, 255) as u8,
            v as u8,
            (200 - v / 2).clamp(0, 255) as u8,
        ]
    };
    let diagonal = |x: u32, y: u32| {
        let v = (40 + (x as i32 + y as i32) / 2).clamp(0, 255);
        [
            (v / 2 + 80).clamp(0, 255) as u8,
            v as u8,
            (200 - v / 2).clamp(0, 255) as u8,
        ]
    };
    let tilted_v = |x: u32, y: u32| {
        let v = (50 + (y as i32 * 4 + x as i32) / 3).clamp(0, 255);
        [
            (v / 2 + 80).clamp(0, 255) as u8,
            v as u8,
            (200 - v / 2).clamp(0, 255) as u8,
        ]
    };
    for f in [
        &tilted_h as &dyn Fn(u32, u32) -> [u8; 3],
        &diagonal,
        &tilted_v,
    ] {
        for &q in &[21u8, 64, 130, 220] {
            for &(w, h) in &[(64u32, 64u32), (40, 40), (90, 72)] {
                check(&planes(w, h, f), q);
            }
        }
    }
}

#[test]
fn transform_16x16_blocks_match_dav1d() {
    // Very-low-amplitude ramps keep each 16×16 block under the split threshold, so the encoder codes
    // them as single TX_16X16 blocks (PARTITION_NONE at BLOCK_16X16) — exercising the 256-coefficient
    // scan/CDFs (Eob_Pt_256, the txSzCtx-2 coeff tables), the per-`intraDir` 16×16 transform-type CDF,
    // 16×16 directional/filter-intra prediction, and — between adjacent 16×16 luma blocks — the wide
    // `filterSize == 16` deblock filter (§7.14.6.4 with log2Size = 4) plus its flatMask2. The three
    // orientations sweep the angle space; byte-equality with dav1d validates every new path. Sizes
    // are ≥ a superblock fraction so 16×16 blocks form in the interior at offsets that are multiples
    // of four MI cells.
    let diagonal = |x: u32, y: u32| {
        let v = (40 + (x as i32 + y as i32) / 8).clamp(0, 255);
        [
            (v / 2 + 80).clamp(0, 255) as u8,
            v as u8,
            (200 - v / 2).clamp(0, 255) as u8,
        ]
    };
    let tilted = |x: u32, y: u32| {
        let v = (50 + (x as i32 * 2 + y as i32) / 6).clamp(0, 255);
        [
            (v / 2 + 80).clamp(0, 255) as u8,
            v as u8,
            (200 - v / 2).clamp(0, 255) as u8,
        ]
    };
    let patches = |x: u32, y: u32| {
        let v = (60 + ((x / 16 + y / 16) % 3) as i32 * 6).clamp(0, 255);
        [
            (v / 2 + 80).clamp(0, 255) as u8,
            v as u8,
            (200 - v / 2).clamp(0, 255) as u8,
        ]
    };
    // Every content at every quantizer and at every size, not at every pair of the two.
    for f in [&diagonal as &dyn Fn(u32, u32) -> [u8; 3], &tilted, &patches] {
        for (i, q) in [21u8, 64, 130, 220].into_iter().enumerate() {
            let (w, h) = [(96u32, 96u32), (64, 64), (100, 80)][i % 3];
            check(&planes(w, h, f), q);
        }
    }
}

#[test]
fn transform_32x32_blocks_match_dav1d() {
    // Near-flat ramps (slope < 1/px over 32 px) keep whole 32×32 regions below the split threshold,
    // so the encoder codes them as single TX_32X32 blocks (PARTITION_NONE at BLOCK_32X32). This
    // exercises the 1024-coefficient scan/CDFs (Eob_Pt_1024 — which, unlike the smaller eob classes,
    // has no neighbour-context dimension — and the txSzCtx-3 coeff tables), the `dqDenom = 2`
    // dequantization divisor unique to 32×32 (§7.12.3), DCT_DCT-only coding (TX_SET_DCTONLY ⇒ no
    // transform-type symbol), and 32×32 DC/smooth/directional/filter-intra prediction. Adjacent 32×32
    // luma edges deblock at filterSize 16 (the cap). Byte-equality with dav1d validates every path.
    let diagonal = |x: u32, y: u32| {
        let v = (48 + (x as i32 + y as i32) / 16).clamp(0, 255);
        [
            (v / 2 + 80).clamp(0, 255) as u8,
            v as u8,
            (200 - v / 2).clamp(0, 255) as u8,
        ]
    };
    let tilted = |x: u32, y: u32| {
        let v = (40 + (x as i32 * 2 + y as i32) / 20).clamp(0, 255);
        [
            (v / 2 + 80).clamp(0, 255) as u8,
            v as u8,
            (200 - v / 2).clamp(0, 255) as u8,
        ]
    };
    let patches = |x: u32, y: u32| {
        let v = (70 + ((x / 32 + y / 32) % 3) as i32 * 5).clamp(0, 255);
        [
            (v / 2 + 80).clamp(0, 255) as u8,
            v as u8,
            (200 - v / 2).clamp(0, 255) as u8,
        ]
    };
    // Every content at every quantizer and at every size, not at every pair of the two.
    for f in [&diagonal as &dyn Fn(u32, u32) -> [u8; 3], &tilted, &patches] {
        for (i, q) in [21u8, 64, 130, 220].into_iter().enumerate() {
            let (w, h) = [(96u32, 96u32), (72, 68), (128, 96)][i % 3];
            check(&planes(w, h, f), q);
        }
    }
}

#[test]
fn variable_tx_size_match_dav1d() {
    // Moderately-textured smooth blocks (low enough range to stay PARTITION_NONE, high enough that
    // the encoder splits the transform): under TX_MODE_SELECT a ≥8×8 luma block signals tx_depth and
    // uses one block-size prediction mode with several smaller square sub-transforms, while 4:4:4
    // chroma keeps one block-size transform. Exercises tx_depth 1 and 2 across 8×8/16×16/32×32 blocks,
    // the per-transform-block BlockDecoded update (directional sub-transforms see their just-coded
    // siblings), the luma txb_skip neighbour context, and the per-plane deblock (luma at the sub-tx
    // size, chroma at the block size). Byte-equality with dav1d validates all of it.
    let ramp = |x: u32, y: u32| {
        let v = (48 + ((x % 32 + y % 32) as i32) / 2).clamp(0, 255);
        [
            (v / 2 + 80).clamp(0, 255) as u8,
            v as u8,
            (200 - v / 2).clamp(0, 255) as u8,
        ]
    };
    let blocky = |x: u32, y: u32| {
        let v = (40 + ((x % 16 + y % 16) as i32)).clamp(0, 255);
        [
            (v / 2 + 80).clamp(0, 255) as u8,
            v as u8,
            (200 - v / 2).clamp(0, 255) as u8,
        ]
    };
    for f in [&ramp as &dyn Fn(u32, u32) -> [u8; 3], &blocky] {
        for &q in &[14u8, 48, 110, 200] {
            for &(w, h) in &[(64u32, 64u32), (40, 40), (96, 72)] {
                check(&planes(w, h, f), q);
            }
        }
    }
}

#[test]
fn transform_64x64_blocks_match_dav1d() {
    // 64×64 blocks: PARTITION_NONE + TX_64X64 luma (chroma is a 2×2 raster of TX_32X32, since chroma
    // never uses TX_64X64). Solid content is DC-predictable, so interior superblocks code skip = 1
    // (that such a block also codes no delta-q/delta-lf is pinned with the block-variation
    // exercise, beside the encoder). Gradient content codes a multi-coefficient
    // residual instead. The size matrix exercises a single superblock (64×64), the horizontal,
    // vertical, and 2-D multi-superblock layouts (a skip 64×64 SB followed by another SB), and
    // partial superblocks cropped at the frame edge (which split to ≤32×32 rather than code a
    // partial 64×64 block).
    let solid = |_: u32, _: u32| [128u8, 90, 128];
    let grad = |x: u32, y: u32| [128u8, 90 + ((x % 64) / 8 + (y % 64) / 8) as u8, 128];
    for &(w, h) in &[
        (64u32, 64u32),
        (128, 64),
        (64, 128),
        (128, 128),
        (128, 96),
        (96, 128),
    ] {
        for &q in &[16u8, 64, 144] {
            check(&planes(w, h, solid), q);
            check(&planes(w, h, grad), q);
        }
    }
}

#[test]
fn multi_tile_matches_dav1d() {
    // At `Tiling::new(1, 0)` — the pre-#1227 default, asked for explicitly now that the default is
    // one tile — frames ≥ 2 superblocks wide are coded as two tile columns (§5.9.15), the second
    // one narrow at 72 × 16 and 100 × 70, layouts `every_tile_layout_matches_both_decoders` does
    // not reach. Each tile decodes independently: a block at the tile's left edge has no left
    // neighbour, and a block at the tile's right edge must not treat the (not-yet-decoded)
    // adjacent tile as an available above-right. Strong directional structure makes the mode
    // search pick angles that read those edges, so dav1d byte-equality proves the per-tile reset,
    // the tile-boundary neighbour availability, and the tile-group framing across every
    // coefficient-CDF quantizer context.
    let directional = |x: u32, y: u32| {
        let vert = if (x / 2).is_multiple_of(2) { 210 } else { 30 } as u8;
        let horiz = if (y / 2).is_multiple_of(2) { 200 } else { 40 } as u8;
        let diag = (((x + y) * 16) % 256) as u8;
        [vert, horiz, diag]
    };
    for &q in &[2u8, 20, 21, 90, 121, 255] {
        for &(w, h) in &[(72, 16), (100, 70), (130, 96)] {
            let config = Av1EncodeConfig::new(q).with_tiling(Tiling::new(1, 0));
            check_with(
                encode_still_with_recon(&planes(w, h, directional), &config).unwrap(),
                q,
            );
        }
    }
}

#[test]
fn every_tile_layout_matches_both_decoders() {
    // Configurable tiling (#648): tile *rows* as well as columns, layouts the frame clamps, and
    // tiles coded on several threads. A tile row's top edge is an above edge the decoder treats as
    // unavailable (`AvailU`, §7.3.1) and resets the above contexts at (`clear_above_context`), so a
    // block there must predict and code its contexts as if at the frame top. Directional content
    // makes the mode search read those edges; libaom and dav1d reproducing the reconstruction
    // byte-for-byte proves the availability, the per-tile resets, the `tile_info()` climb and the
    // tile-group framing. Each layout is coded on three threads, so the reconstruction compared is
    // also the one merged from worker threads.
    let directional = |x: u32, y: u32| {
        let vert = if (x / 2).is_multiple_of(2) { 210 } else { 30 } as u8;
        let horiz = if (y / 3).is_multiple_of(2) { 200 } else { 40 } as u8;
        let diag = (((x + 2 * y) * 12) % 256) as u8;
        [vert, horiz, diag]
    };
    let three = NonZeroUsize::new(3).unwrap();
    let tilings = [
        Tiling::SINGLE,
        Tiling::new(0, 1),
        Tiling::new(1, 1),
        Tiling::new(2, 2),
        Tiling::new(6, 6),
    ];
    for (i, tiling) in tilings.into_iter().enumerate() {
        let layout = Av1EncodeConfig::new(0)
            .with_tiling(tiling)
            .with_threads(three);
        // Every layout at every quantizer and at every size, neighbouring layouts pairing the two
        // differently.
        for (j, q) in [0u8, 20, 90, 200].into_iter().enumerate() {
            let (w, h) = [(200, 150), (130, 200), (64, 129)][(i + j) % 3];
            let p = planes(w, h, directional);
            check_with(
                encode_still_with_recon(&p, &layout.with_qindex(q)).unwrap(),
                q,
            );
        }
    }
    // 4:2:0, 4:2:2 and monochrome carry the tile edges into subsampled and absent chroma. Two
    // layouts cover that on three superblocks by three: one with a single edge each way, and one
    // the frame clamps to a tile per superblock.
    let (w, h) = (130, 136);
    for tiling in [Tiling::new(1, 1), Tiling::new(6, 6)] {
        let layout = Av1EncodeConfig::new(0)
            .with_tiling(tiling)
            .with_threads(three);
        let colour = colour_for(MatrixCoefficients::Bt709, ColorRange::Full);
        for ss in [ChromaSubsampling::Cs420, ChromaSubsampling::Cs422] {
            let p = planes_subsampled(
                w,
                h,
                ss,
                MatrixCoefficients::Bt709,
                ColorRange::Full,
                directional,
            );
            check_with(
                encode_still_with_recon(&p, &layout.with_qindex(60).with_color(colour)).unwrap(),
                60,
            );
        }
        let mono = mono_planes(w, h, |x, y| directional(x, y)[0] ^ directional(x, y)[2]);
        check_with(
            encode_still_with_recon(
                &mono,
                &layout.with_qindex(60).with_color(Av1Color::monochrome()),
            )
            .unwrap(),
            60,
        );
        // The high-bit-depth entry point takes the same layout.
        let deep = planes16(w, h, BitDepth::Ten, texture16(BitDepth::Ten));
        check_with(
            encode_still16_with_recon(&deep, &layout.with_qindex(40)).unwrap(),
            40,
        );
    }
}

#[test]
fn loop_restoration_matches_dav1d() {
    // Luma Wiener loop restoration (§7.17), on the frames whose restoration units the encoder
    // finds it improves. Tall frames span several 64-row restoration stripes (56 + 64 + …); each
    // stripe's top/bottom boundary rows come from the deblocked (pre-CDEF) reconstruction. Heights
    // 70/130/200 exercise 2/3/4 stripes, and the wide cases also cross a tile-column boundary —
    // dav1d byte-equality proves the stripe-boundary sourcing, the per-superblock unit signaling
    // (use_wiener + subexp coefficients), and the filter math end-to-end. Frames where no unit
    // is restored prove the other half: RESTORE_NONE, with no unit coded in the tiles.
    let texture = |x: u32, y: u32| {
        let r = (x.wrapping_mul(5).wrapping_add(y.wrapping_mul(3)) % 256) as u8;
        let g = ((x.wrapping_add(y).wrapping_mul(2)) % 256) as u8;
        let b = (64 + ((x.wrapping_mul(7) ^ y) % 128)) as u8;
        [r, g, b]
    };
    let mut restored = Vec::new();
    for content in [&texture as &dyn Fn(u32, u32) -> [u8; 3], &smooth_field] {
        for &q in &[8u8, 40, 120, 200] {
            for &(w, h) in &[(48, 130), (100, 200), (24, 60)] {
                restored.push(check_filters(&planes(w, h, content), q).wiener);
            }
        }
    }
    assert!(
        restored.contains(&true) && restored.contains(&false),
        "the cases must both restore and not: {restored:?}"
    );
}

#[test]
fn restoration_unit_rows_are_each_signalled_once_in_both_decoders() {
    // Units side by side and in a grid are decoded beside the encoder, in
    // `src/encoder/pipeline.rs`, where the units it decided can be read too. Here they are stacked:
    // 640 rows make three 256-high units, so the superblock rows at 256 and 320 samples both lie in
    // the second unit's span. §5.11.57 codes a unit at the superblock row its top falls in, counted
    // from the superblock's first sample row (`r * 4` over the 256-sample unit), so the second unit
    // is coded at row 256 and not again at 320 — a row counted any other way codes it twice or
    // never, and both decoders lose sync.
    let encoded = encode_still_with_recon(
        &planes(64, 640, |x, y| smooth_field(y, x)),
        &Av1EncodeConfig::new(160).with_effort(Effort::Thorough),
    )
    .unwrap();
    let header = gamut_av1::Av1Decoder::new()
        .inspect(&encoded.still.obus)
        .unwrap();
    assert_eq!(
        header.frame.lr.frame_restoration_type[0],
        gamut_av1::RestorationType::Wiener
    );
    check_with(encoded, 160);
}

#[test]
fn non_identity_colour_config_matches_dav1d() {
    // Signalling a real matrix leaves the AV1 §5.5.2 sRGB shortcut, so `color_config()` codes an
    // extra `color_range` bit before `separate_uv_delta_q`. Every later syntax element shifts by
    // that one bit, so a wrong branch — the bit emitted when it should be inferred, omitted when it
    // should be coded, or written in the wrong position — desyncs the whole sequence header and
    // both reference decoders diverge or fail outright. The coding tools themselves are
    // matrix-agnostic (the planes are the same bytes either way), which is exactly why this test
    // isolates the header change.
    let texture = |x: u32, y: u32| {
        let r = (x.wrapping_mul(5).wrapping_add(y.wrapping_mul(3)) % 256) as u8;
        let g = ((x.wrapping_add(y).wrapping_mul(2)) % 256) as u8;
        let b = (64 + ((x.wrapping_mul(7) ^ y) % 128)) as u8;
        [r, g, b]
    };
    let colours = [
        // BT.709 full range — what the AVIF encoder's lossy default signals.
        Av1Color::new(
            ColorPrimaries::Bt709,
            TransferCharacteristics::Srgb,
            MatrixCoefficients::Bt709,
            ColorRange::Full,
        ),
        // …and studio range, so the coded bit is exercised at both values.
        Av1Color::new(
            ColorPrimaries::Bt709,
            TransferCharacteristics::Srgb,
            MatrixCoefficients::Bt709,
            ColorRange::Limited,
        ),
        // A non-BT.709 primaries/matrix pair, so the shortcut is missed on more than one field.
        Av1Color::new(
            ColorPrimaries::Bt2020,
            TransferCharacteristics::Srgb,
            MatrixCoefficients::Bt2020Ncl,
            ColorRange::Full,
        ),
    ];
    for colour in colours {
        for &q in &[0u8, 12, 64, 200] {
            for &(w, h) in &[(8, 8), (17, 13), (64, 48), (100, 70)] {
                let p = planes(w, h, texture);
                check_with(
                    encode_still_with_recon(&p, &Av1EncodeConfig::new(q).with_color(colour))
                        .unwrap(),
                    q,
                );
            }
        }
    }
}

#[test]
fn high_bit_depth_lossy_reconstruction_matches_both_decoders() {
    // The lossy path is where the depth actually threads through everything: the dequant and
    // inverse-transform clamps, the `1 << (BitDepth-1)` intra seeds, the deblock centring and
    // threshold scaling, CDEF's `coeffShift` on the direction search and both strengths, the
    // Wiener rounding pair (which differs only at 12 bits), and the palette's `L(BitDepth)` first
    // colour. A mistake in any one of them desynchronises the decoders from the reconstruction.
    //
    // The lossy colour is BT.709 YCbCr, which leaves the §5.5.2 sRGB shortcut — so 12-bit also
    // exercises the coded `subsampling_x` bit that only profile 2 at 12 bits emits.
    let colour = Av1Color::default().with_matrix(MatrixCoefficients::Bt709);
    for bits in [BitDepth::Ten, BitDepth::Twelve] {
        for &q in &[4u8, 20, 40, 90, 160, 255] {
            for &(w, h) in &[(8, 8), (17, 13), (40, 24), (100, 70)] {
                let src = planes16(w, h, bits, texture16(bits));
                check_with(
                    encode_still16_with_recon(&src, &Av1EncodeConfig::new(q).with_color(colour))
                        .unwrap(),
                    q,
                );
            }
        }
    }
}

/// Four content quadrants, one per tool the speed presets prune: texture (partitioning and the
/// transform-type search), a few flat-chroma luma colours (palette), diagonal stripes (directional
/// modes and their angle refinement), and a smooth ramp whose chroma tracks its luma (CfL and
/// filter-intra).
fn speed_mix(w: u32, h: u32) -> impl Fn(u32, u32) -> [u8; 3] {
    move |x: u32, y: u32| match (x < w / 2, y < h / 2) {
        (true, true) => textured(x, y),
        (false, true) => [(((x / 4 + y / 4) % 4) * 60) as u8, 128, 128],
        (true, false) => {
            let v = if ((x * 2 + y) / 5).is_multiple_of(2) {
                40
            } else {
                200
            };
            [v, v / 2, 255 - v]
        }
        (false, false) => {
            let v = (x * 2 + y) as u8;
            [v, v / 2 + 40, 220 - v / 3]
        }
    }
}

#[test]
fn every_speed_preset_matches_both_decoders() {
    // A preset narrows only which candidates the mode decisions *try*; signalling and
    // reconstruction of whatever is chosen are shared. So every preset must still decode
    // bit-exactly — and because each prunes a different set, each reaches a different mix of
    // modes, partitions and transforms, which is exactly what the reconstruction must follow.
    let ycc = colour_for(MatrixCoefficients::Bt709, ColorRange::Full);
    // Every preset codes every layout at every quantizer and at both sizes, neighbouring layouts
    // pairing the two differently.
    for &effort in Effort::ALL {
        for (i, q) in [8u8, 60, 160].into_iter().enumerate() {
            let config = Av1EncodeConfig::new(q).with_effort(effort);
            let size = |layout: usize| [(64, 64), (100, 70)][(i + layout) % 2];
            let (w, h) = size(0);
            let rgb = planes(w, h, speed_mix(w, h));
            check_with(encode_still_with_recon(&rgb, &config).unwrap(), q);
            for (layout, ss) in [(1, ChromaSubsampling::Cs420), (2, ChromaSubsampling::Cs422)] {
                let (w, h) = size(layout);
                let src = planes_subsampled(
                    w,
                    h,
                    ss,
                    MatrixCoefficients::Bt709,
                    ColorRange::Full,
                    speed_mix(w, h),
                );
                check_with(
                    encode_still_with_recon(&src, &config.with_color(ycc)).unwrap(),
                    q,
                );
            }
            let (w, h) = size(3);
            let mix = speed_mix(w, h);
            let mono = mono_planes(w, h, |x, y| mix(x, y)[0]);
            check_with(
                encode_still_with_recon(&mono, &config.with_color(Av1Color::monochrome())).unwrap(),
                q,
            );
            let (w, h) = size(4);
            let mix = speed_mix(w, h);
            let deep = planes16(w, h, BitDepth::Ten, |x, y| {
                mix(x, y).map(|v| u16::from(v) << 2)
            });
            check_with(
                encode_still16_with_recon(&deep, &config.with_color(ycc)).unwrap(),
                q,
            );
        }
    }
}

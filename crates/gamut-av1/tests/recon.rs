//! Bit-exact reconstruction cross-check for the lossy intra path (P6 keystone).
//!
//! The encoder maintains a reconstruction buffer that must equal, sample for sample, what a
//! conformant decoder produces. Each case encodes a still, then decodes the raw AV1 OBU stream
//! (a Section-5 low-overhead stream — each OBU carries its size) with **two independent reference
//! decoders** and asserts both reproduce the encoder's exported reconstruction byte-for-byte:
//!
//! - **libaom** — the AV1 *reference* codec — is the primary, definitive conformance oracle.
//! - **dav1d** corroborates as an independent second decoder (and is libavif's backend in the
//!   AVIF container cross-check elsewhere). Two independent decoders agreeing is a strictly
//!   stronger signal than either alone.
//!
//! Both are linked in from `third_party/` submodules via the `aom-oracle` / `dav1d-oracle`
//! dev-dependencies, so the check is hermetic and always runs — it never depends on a system
//! decoder binary. Building these tests therefore needs cmake/meson/ninja/nasm and the checked-out
//! submodules (`git submodule update --init --recursive`).

use std::num::NonZeroUsize;

use gamut_av1::{
    Av1Color, Av1EncodeConfig, Effort, StillWithRecon, Tiling, encode_still_with_recon,
    encode_still16_with_recon,
};
use gamut_color::cicp::{ColorPrimaries, ColorRange, MatrixCoefficients, TransferCharacteristics};
use gamut_color::{BitDepth, ChromaSubsampling, Planar8, Planar16, RgbToYcbcr};
use gamut_core::{Dimensions, ImageRef, Rgb8};

/// The cases a pull request leaves to `coverage` (docs/testing.md, "Slow tests").
#[path = "recon/slow.rs"]
mod slow;

/// Builds identity planes (Y=G, U=B, V=R) from an RGB generator.
fn planes(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Planar8 {
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 3) as usize;
            rgb[i..i + 3].copy_from_slice(&f(x, y));
        }
    }
    Planar8::from_rgb8_identity(&rgb, dims(w, h)).unwrap()
}

/// Non-zero test dimensions.
fn dims(w: u32, h: u32) -> Dimensions {
    Dimensions::new(w, h).unwrap()
}

/// Builds `Y/Cb/Cr` planes through a real luma-chroma matrix, box-averaging chroma to `ss`.
fn planes_subsampled(
    w: u32,
    h: u32,
    ss: ChromaSubsampling,
    matrix: MatrixCoefficients,
    range: ColorRange,
    f: impl Fn(u32, u32) -> [u8; 3],
) -> Planar8 {
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 3) as usize;
            rgb[i..i + 3].copy_from_slice(&f(x, y));
        }
    }
    let img = ImageRef::<Rgb8>::new(&rgb, Dimensions::new(w, h).unwrap()).unwrap();
    let m = RgbToYcbcr::new(matrix, range, BitDepth::Eight).unwrap();
    Planar8::from_rgb8_matrix_subsampled(img, m, ss).unwrap()
}

/// The colour a subsampled stream must carry: identity is not conformant below 4:4:4 (§6.4.2).
fn colour_for(matrix: MatrixCoefficients, range: ColorRange) -> Av1Color {
    Av1Color::new(
        ColorPrimaries::Bt709,
        TransferCharacteristics::Srgb,
        matrix,
        range,
    )
}

/// Encodes `planes` at `qindex`, then decodes the OBU stream with both reference decoders and
/// asserts each reproduces the encoder's reconstruction byte-for-byte.
fn check(planes: &Planar8, qindex: u8) {
    check_with(
        encode_still_with_recon(planes, &Av1EncodeConfig::new(qindex)).unwrap(),
        qindex,
    );
}

/// The in-loop filters a stream signals, as gamut's own header parser reads them back: the
/// encoder chooses each against the source, so a filter's oracle case proves its math only where
/// the encoder actually chose to run it.
#[derive(Clone, Copy, Debug, Default)]
struct Filters {
    /// `loop_filter_level[0]`.
    deblock: u8,
    /// `cdef_{y,uv}_{pri,sec}_strength[0]`, secondary strengths remapped.
    cdef: [u8; 4],
    /// Whether luma loop restoration is `RESTORE_WIENER`.
    wiener: bool,
}

/// [`check`], returning the in-loop filters the stream signals. 8-bit 4:4:4 only: that is the
/// header parser's scope.
fn check_filters(planes: &Planar8, qindex: u8) -> Filters {
    let encoded = encode_still_with_recon(planes, &Av1EncodeConfig::new(qindex)).unwrap();
    let frame = gamut_av1::Av1Decoder::new()
        .inspect(&encoded.still.obus)
        .unwrap()
        .frame;
    check_with(encoded, qindex);
    let c = &frame.cdef;
    Filters {
        deblock: frame.loop_filter.level[0],
        cdef: [c.y_pri[0], c.y_sec[0], c.uv_pri[0], c.uv_sec[0]],
        wiener: frame.lr.frame_restoration_type[0] == gamut_av1::RestorationType::Wiener,
    }
}

/// The body of [`check`], over an already-encoded still, so colour-parameterized cases share it.
fn check_with(encoded: StillWithRecon, qindex: u8) {
    let StillWithRecon { still, recon, .. } = encoded;
    let (w, h) = (recon.width as usize, recon.height as usize);

    // A standalone Section-5 OBU stream needs a temporal-delimiter OBU first (AVIF omits it inside
    // the container). TD = obu_type 2, has_size_field, empty payload.
    let mut stream = vec![0x12u8, 0x00];
    stream.extend_from_slice(&still.obus);

    // Assert one decoder's output equals the encoder's reconstruction.
    let assert_match = |decoder: &str, dw: usize, dh: usize, dplanes: &[Vec<u16>]| {
        assert_eq!(
            (dw, dh),
            (w, h),
            "{decoder}: decoded dimensions differ from reconstruction for {w}x{h} q{qindex}"
        );
        // Only the coded planes are compared. The two oracles disagree about how to *present* an
        // absent plane — dav1d returns an empty buffer, libaom materialises a neutral-filled one —
        // so the presentation is checked separately below rather than folded into byte equality.
        let coded = recon.subsampling.num_planes();
        for (p, (dec, enc)) in dplanes.iter().zip(&recon.planes).take(coded).enumerate() {
            if dec != enc && std::env::var("GAMUT_DBG").is_ok() {
                let k = dec
                    .iter()
                    .zip(enc.iter())
                    .position(|(d, e)| d != e)
                    .unwrap();
                eprintln!(
                    "DIFF {decoder} p{p} idx{k} dec={} enc={} [{w}x{h} q{qindex}]",
                    dec[k], enc[k]
                );
            }
            assert_eq!(
                dec, enc,
                "{decoder}: plane {p} mismatch (decoder vs encoder reconstruction) for {w}x{h} q{qindex}"
            );
        }
        // A monochrome stream must carry no chroma *detail*. Asserting emptiness alone would only
        // hold for dav1d; asserting nothing would let a stream that accidentally coded real chroma
        // pass, since the loop above never looks at those planes. Neutral-or-absent is the property
        // both decoders can express, and it is exactly what `mono_chrome = 1` means.
        if coded == 1 {
            let neutral = 1u16 << (recon.bit_depth.bits() - 1);
            for (p, dec) in dplanes.iter().enumerate().skip(1) {
                assert!(
                    dec.iter().all(|&v| v == neutral),
                    "{decoder}: monochrome stream produced chroma detail in plane {p} for {w}x{h} q{qindex}"
                );
            }
        }
    };

    // libaom — the AV1 reference codec — is the primary, definitive conformance oracle.
    let aom = aom_oracle::decode_av1(&stream)
        .unwrap_or_else(|e| panic!("libaom decode failed for {w}x{h} q{qindex}: {e}"));
    assert_match(
        "libaom",
        aom.width as usize,
        aom.height as usize,
        &aom.planes,
    );

    // dav1d corroborates as an independent second decoder.
    let dav1d = dav1d_oracle::decode_obu(&stream)
        .unwrap_or_else(|e| panic!("dav1d decode failed for {w}x{h} q{qindex}: {e}"));
    assert_match(
        "dav1d",
        dav1d.width as usize,
        dav1d.height as usize,
        &dav1d.planes,
    );
}

#[test]
fn lossy_reconstruction_matches_dav1d() {
    // A photographic-ish gradient with texture: exercises non-trivial residuals, DC prediction
    // across block boundaries, and the all-zero (txb_skip) path on flat regions.
    let texture = |x: u32, y: u32| {
        let r = (x.wrapping_mul(3).wrapping_add(y) % 256) as u8;
        let g = ((x + y.wrapping_mul(2)) % 256) as u8;
        let b = (128 + ((x ^ y) % 64)) as u8;
        [r, g, b]
    };
    // qindex stays in 1..=20 so the coefficient-CDF quantizer context is 0 (matches the static CDFs).
    for &q in &[4u8, 12, 20] {
        for &(w, h) in &[(8, 8), (17, 13), (32, 32), (64, 48), (100, 70)] {
            check(&planes(w, h, texture), q);
        }
    }
}

#[test]
fn lossy_reconstruction_matches_dav1d_all_qctx() {
    // The same textured content, but at quantizers spanning every coefficient-CDF quantizer
    // context: qctx 1 (21..=60), qctx 2 (61..=120) and qctx 3 (121..=255). A wrong CDF table makes
    // the arithmetic decode diverge, so dav1d byte-equality is a hard correctness gate per qctx.
    let texture = |x: u32, y: u32| {
        let r = (x.wrapping_mul(5).wrapping_add(y.wrapping_mul(3)) % 256) as u8;
        let g = ((x.wrapping_add(y).wrapping_mul(2)) % 256) as u8;
        let b = (64 + ((x.wrapping_mul(7) ^ y) % 128)) as u8;
        [r, g, b]
    };
    // One representative qindex per context boundary, plus the extremes.
    for &q in &[21u8, 40, 60, 61, 90, 120, 121, 200, 255] {
        for &(w, h) in &[(8, 8), (17, 13), (40, 24), (100, 70)] {
            check(&planes(w, h, texture), q);
        }
    }
}

#[test]
fn tx_type_selection_matches_dav1d() {
    // Content engineered so the encoder's per-block transform-type search picks non-DCT_DCT types
    // from TX_SET_INTRA_2 (ADST on directional ramps). dav1d must decode whatever type was signaled
    // to the encoder's reconstruction byte-for-byte, so this exercises the ADST inverse transforms
    // end-to-end through the real decoder. IDTX cannot be chosen here: a default lossy frame has
    // quantizer matrices, under which it is not tried. The block-variation exercise tests in
    // `src/encoder/pipeline.rs`, which code without matrices, keep it under libaom and dav1d.
    let screen = |x: u32, y: u32| {
        // 1-pixel-wide vertical bars + a diagonal ramp: high-frequency, impulse-like residuals.
        let bar = if x.is_multiple_of(2) { 235 } else { 20 } as u8;
        let ramp = ((x.wrapping_add(y)).wrapping_mul(9) % 256) as u8;
        let diag = if (x + y).is_multiple_of(7) { 250 } else { 40 } as u8;
        [bar, ramp, diag]
    };
    for &q in &[10u8, 32, 80, 160] {
        for &(w, h) in &[(8, 8), (16, 16), (37, 21), (64, 40)] {
            check(&planes(w, h, screen), q);
        }
    }
}

#[test]
fn directional_modes_match_dav1d() {
    // Strong vertical, horizontal and diagonal structure so the mode search picks the directional
    // modes (V/H/D135/D113/D157). dav1d must decode each signaled angle to the encoder
    // reconstruction byte-for-byte, exercising the directional prediction process end-to-end.
    let directional = |x: u32, y: u32| {
        let vert = if (x / 2).is_multiple_of(2) { 210 } else { 30 } as u8; // vertical bars
        let horiz = if (y / 2).is_multiple_of(2) { 200 } else { 40 } as u8; // horizontal bars
        let diag = (((x + y) * 16) % 256) as u8; // 45° ramp
        [vert, horiz, diag]
    };
    for &q in &[8u8, 28, 96, 180] {
        for &(w, h) in &[(8, 8), (16, 16), (37, 21), (64, 40)] {
            check(&planes(w, h, directional), q);
        }
    }
}

#[test]
fn filter_intra_modes_match_dav1d() {
    // Mixed flat-plus-fine-texture content: the encoder's per-block search picks recursive
    // filter-intra (§7.11.2.3, signaled as a DC_PRED block + `use_filter_intra` + a
    // `filter_intra_mode`) on many blocks. dav1d must run the same recursive predictor and reach the
    // encoder's reconstruction byte-for-byte. (The encoder selects all five filter modes on this
    // content, so it covers FILTER_DC/V/H/D157/PAETH through the real decoder.)
    let textured = |x: u32, y: u32| {
        let r = (x.wrapping_mul(3).wrapping_add(y) % 256) as u8;
        let g = ((x + y.wrapping_mul(2)) % 256) as u8;
        let b = (128 + ((x ^ y) % 64)) as u8;
        [r, g, b]
    };
    for &q in &[6u8, 24, 88, 170] {
        for &(w, h) in &[(8, 8), (16, 16), (37, 21), (64, 40)] {
            check(&planes(w, h, textured), q);
        }
    }
}

#[test]
fn cfl_chroma_from_luma_matches_dav1d() {
    // Chroma that tracks the luma high-frequency: U falls as luma rises (negative alpha), V rises
    // with it (positive alpha). The encoder's per-block CfL search then signals uv_mode = UV_CFL_PRED
    // with non-zero CflAlphaU/CflAlphaV, and dav1d must run §7.11.5 chroma-from-luma to the encoder's
    // reconstruction byte-for-byte — exercising both alpha signs and read_cfl_alphas end-to-end.
    let cfl = |x: u32, y: u32| {
        let base = ((x.wrapping_mul(7).wrapping_add(y.wrapping_mul(5))) % 200) as i32 + 28; // luma
        let g = base as u8;
        let r = (base / 2 + 100).clamp(0, 255) as u8; // tracks +luma
        let b = (220 - base / 2).clamp(0, 255) as u8; // tracks -luma
        [r, g, b]
    };
    for &q in &[6u8, 24, 88, 170] {
        for &(w, h) in &[(8, 8), (16, 16), (37, 21), (64, 40)] {
            check(&planes(w, h, cfl), q);
        }
    }
}

#[test]
fn deblock_matches_dav1d() {
    // Block-aligned flat tiles with moderate steps between them: after quantization the 4×4 block
    // boundaries carry exactly the small discontinuities the deblocking loop filter (§7.14) smooths.
    // The encoder applies the filter to its reconstruction and dav1d applies it on decode, so the
    // byte-for-byte match validates the narrow-filter math, masks, and the vertical-then-horizontal
    // pass ordering. The level is chosen against the source, and on these tiles — whose 4-sample
    // steps are real edges — the encoder mostly declines to deblock; the smooth field, whose block
    // edges are quantization artefacts, is deblocked at levels from low to high.
    let tiles = |x: u32, y: u32| {
        let step = ((x / 4 + y / 4) % 6) as u8; // changes every 4 px ⇒ on the block grid
        let v = 60u8.wrapping_add(step.wrapping_mul(18));
        [
            v,
            v.wrapping_add(20),
            200u8.wrapping_sub(step.wrapping_mul(12)),
        ]
    };
    let mut levels = Vec::new();
    for content in [&tiles as &dyn Fn(u32, u32) -> [u8; 3], &smooth_field] {
        for &q in &[16u8, 48, 110, 200, 255] {
            for &(w, h) in &[(8, 8), (16, 16), (35, 23), (64, 40)] {
                levels.push(check_filters(&planes(w, h, content), q).deblock);
            }
        }
    }
    assert!(
        levels.iter().any(|&l| (1..16).contains(&l)) && levels.iter().any(|&l| l >= 32),
        "the cases must deblock at both low and high levels: {levels:?}"
    );
}

/// A smooth, low-frequency field: its block edges after quantization are artefacts the in-loop
/// filters remove, so the encoder chooses to run them.
fn smooth_field(x: u32, y: u32) -> [u8; 3] {
    let (fx, fy) = (f64::from(x), f64::from(y));
    let g = 128.0 + 60.0 * (fx / 23.0).sin() * (fy / 31.0).cos();
    [(g * 0.9) as u8, g as u8, (255.0 - g) as u8]
}

#[test]
fn cdef_matches_dav1d() {
    // Strong directional structure (diagonal/edged content) gives the CDEF direction search (§7.15.2)
    // distinct per-8×8 directions and non-trivial variance, so the primary+secondary deringing filter
    // (§7.15.3) actually fires. The encoder runs deblock → CDEF on its reconstruction and dav1d does
    // the same on decode, so byte-equality validates the direction search, constrain, taps, and the
    // out-of-frame sample availability. The strengths are chosen against the source; across these
    // cases every one of the four — luma and chroma, primary and secondary — is non-zero somewhere.
    let edged = |x: u32, y: u32| {
        let d = ((x + y) % 16) as u8; // 45° structure on the 8×8 CDEF grid
        let r = if d < 8 { 40 } else { 210 };
        let g = (30u8).wrapping_add(d.wrapping_mul(13));
        let b = if (x.wrapping_sub(y)) % 12 < 6 {
            70
        } else {
            190
        };
        [r, g, b]
    };
    let mut strengths = Vec::new();
    for &q in &[32u8, 80, 128, 220, 255] {
        for &(w, h) in &[(8, 8), (16, 16), (35, 23), (64, 40)] {
            strengths.push(check_filters(&planes(w, h, edged), q).cdef);
        }
    }
    for (i, name) in ["y_pri", "y_sec", "uv_pri", "uv_sec"].iter().enumerate() {
        assert!(
            strengths.iter().any(|s| s[i] > 0),
            "no case runs CDEF with a non-zero {name}: {strengths:?}"
        );
    }
}

#[test]
fn flat_lossy_reconstruction_matches_dav1d() {
    // A solid color: every residual quantizes to zero, so the reconstruction is the DC prediction
    // chain — a clean test that prediction-from-reconstruction tracks the decoder exactly.
    check(&planes(48, 40, |_, _| [200, 100, 50]), 16);
}

#[test]
fn skip_blocks_match_dav1d() {
    // Large flat regions: interior blocks are perfectly DC-predicted (residual identically zero), so
    // the encoder codes them with skip = 1 (no residual; reconstruction = prediction). This exercises
    // the skip flag + its neighbour context, the reset of the level/dc coefficient contexts, and the
    // CDEF rule that an all-skip 8×8 block is not filtered (§7.15.1). A solid colour makes most
    // interior blocks skip; a two-region split adds skip/non-skip neighbour-context variety.
    let solid = |_x: u32, _y: u32| [180u8, 90, 40];
    let halves = |x: u32, _y: u32| {
        if x < 48 {
            [180u8, 90, 40]
        } else {
            [60, 150, 200]
        }
    };
    for &q in &[16u8, 48, 110, 200] {
        for &(w, h) in &[(64u32, 64u32), (96, 80), (128, 96)] {
            check(&planes(w, h, solid), q);
            check(&planes(w, h, halves), q);
        }
    }
}

#[test]
fn palette_blocks_match_dav1d() {
    // Screen-content luma: a small global color set arranged so each 8×8..32×32 block sees 2..=8
    // distinct values, with flat chroma (U = V = 128 everywhere) so the block is DC-skippable on
    // chroma. The encoder codes such blocks with luma palette + skip = 1; dav1d decodes the palette,
    // the wavefront color-index map, and the cached colors back to the encoder reconstruction. This
    // exercises palette_mode_info (size/colors), the color cache, palette_tokens (the color context),
    // and predict_palette.
    // `from_rgb8_identity` maps G → luma, so the variation is in the G channel; R = B = 128 keeps
    // both chroma planes flat (DC-skippable). The number of distinct luma colors per 32×32 region is
    // `2 + ((x/32)+(y/32))%7` ∈ 2..=8, so different regions select different palette sizes (exercising
    // every `Default_Palette_Size_N_Y_Color_Cdf`), and the wavefront index map sees varied contexts.
    let lut = [20u8, 50, 80, 110, 140, 170, 200, 230];
    let screen = move |x: u32, y: u32| {
        let n = 2 + ((x / 32) + (y / 32)) as usize % 7;
        let idx = ((x / 4) + 2 * (y / 4)) as usize % n;
        [128, lut[idx], 128]
    };
    for &q in &[20u8, 64, 130, 210] {
        for &(w, h) in &[(64u32, 64u32), (96, 80), (160, 96)] {
            check(&planes(w, h, screen), q);
        }
    }
}

#[test]
fn rectangular_partitions_match_dav1d() {
    // A single horizontal or vertical luma+chroma edge over a 16×16 or 32×32 region makes the encoder
    // pick PARTITION_HORZ / PARTITION_VERT, coding two rectangular halves each as one rectangular
    // transform (TX_16X8/8X16/32X16/16X32). Exercises the rect scan, the aspect-specific coeff-base
    // offset, the rect prediction, and the rect deblock edges — all bit-exact against dav1d.
    for &q in &[16u8, 64, 144] {
        // 32×32 → HORZ (TX_32X16) and VERT (TX_16X32), with a chroma edge so chroma codes a residual.
        check(
            &planes(32, 32, |_, y| {
                if y < 16 {
                    [50, 60, 50]
                } else {
                    [200, 150, 200]
                }
            }),
            q,
        );
        check(
            &planes(32, 32, |x, _| {
                if x < 16 {
                    [50, 60, 50]
                } else {
                    [200, 150, 200]
                }
            }),
            q,
        );
        // 16×16 blocks across a larger frame → HORZ (TX_16X8) / VERT (TX_8X16) with neighbours on all
        // sides (so the rect tx-depth and deblock neighbour contexts are exercised).
        check(
            &planes(64, 64, |_, y| {
                let v = if (y % 16) < 8 { 50 } else { 160 };
                [128, v, 128]
            }),
            q,
        );
        check(
            &planes(64, 64, |x, _| {
                let v = if (x % 16) < 8 { 50 } else { 160 };
                [128, v, 128]
            }),
            q,
        );
    }
}

#[test]
fn a_default_config_codes_one_tile_that_both_decoders_reproduce() {
    // #1227: the default layout is libaom's, one tile. A 200 × 150 frame is four superblocks wide
    // and three high, so any multi-tile default would split it; the stream must carry exactly one
    // tile, and libaom and dav1d must reconstruct it to the encoder's own reconstruction.
    let p = planes(200, 150, |x, y| {
        [(x * 3) as u8, (y * 5) as u8, (x ^ y) as u8]
    });
    let encoded = encode_still_with_recon(&p, &Av1EncodeConfig::new(40)).unwrap();
    let info = gamut_av1::Av1Decoder::new()
        .inspect(&encoded.still.obus)
        .unwrap();
    assert_eq!(info.tile_count, 1);
    check_with(encoded, 40);
}

#[test]
fn superres_matches_dav1d() {
    // Horizontal superres (§7.16): the source is coded at FrameWidth = UpscaledWidth*8/denom and the
    // reconstruction is upscaled back. dav1d must upscale the coded frame identically — this exercises
    // the 8-tap polyphase filter, the subpel geometry, and the superres frame-header signaling.
    let texture = |x: u32, y: u32| {
        let r = (x.wrapping_mul(5).wrapping_add(y.wrapping_mul(3)) % 256) as u8;
        let g = ((x.wrapping_add(y).wrapping_mul(2)) % 256) as u8;
        let b = (64 + ((x.wrapping_mul(7) ^ y) % 128)) as u8;
        [r, g, b]
    };
    for &denom in &[0u8, 3, 7] {
        for &(w, h) in &[(64, 32), (100, 48), (33, 20), (80, 130)] {
            let p = planes(w, h, texture);
            let StillWithRecon { still, recon, .. } =
                encode_still_with_recon(&p, &Av1EncodeConfig::new(40).with_superres(denom))
                    .unwrap();
            let mut stream = vec![0x12u8, 0x00];
            stream.extend_from_slice(&still.obus);
            let decoded = dav1d_oracle::decode_obu(&stream)
                .unwrap_or_else(|e| panic!("dav1d failed {w}x{h} denom{denom}: {e}"));
            assert_eq!(
                (decoded.width as usize, decoded.height as usize),
                (recon.width as usize, recon.height as usize),
                "dims {w}x{h} denom{denom}"
            );
            for (pl, (dec, enc)) in decoded.planes.iter().zip(&recon.planes).enumerate() {
                assert_eq!(dec, enc, "plane {pl} mismatch {w}x{h} denom{denom}");
            }
        }
    }
}

#[test]
fn smooth_modes_match_dav1d() {
    // Smooth, low-frequency content (a non-separable bilinear/quadratic field) so the per-block
    // mode search prefers the non-directional SMOOTH family over DC and the directional copies:
    // the SMOOTH blend (§7.11.2.6) reproduces a smooth ramp, while DC leaves the whole gradient as
    // residual and a directional mode can only copy one edge. The SMOOTH predictors live in
    // `intra_pred.rs`, so dav1d byte-equality exercises that path end-to-end. Mode choice is a
    // rate–distortion decision, so it moves with `qindex`, and the SMOOTH family is not reached at
    // every quantizer and geometry: tracing the mode search over these geometries (one superblock,
    // at the commit that introduced RD mode choice) found SMOOTH-family blocks at every `q` of the
    // ladder — at 8 only in 31×17, at 40 in 31×17 and 17×31, at 120 also in 40×36 — and none in
    // 16×16, 32×32 or 24×40. Nothing here re-checks that, so an encoder change can move the
    // ladder off the SMOOTH predictors while this test stays green.
    let smooth = |x: u32, y: u32| {
        let (x, y) = (x as i32, y as i32);
        let r = (40 + (x * 3 + y * 2) / 2).clamp(0, 255) as u8;
        let g = (30 + (x * y) / 16).clamp(0, 255) as u8; // bilinear cross term (non-separable)
        let b = (210 - (x * 2 + y * 3) / 3).clamp(0, 255) as u8;
        [r, g, b]
    };
    // The non-square cases also pin a partition-edge regression: a smooth region keeps a single
    // large PARTITION_NONE block, and at the frame edge that block extends past the MI-frame, so it
    // must be force-split rather than coded whole (otherwise its block-size transform writes out of
    // the reconstruction buffer). The geometries cover both overhang axes and block sizes: 31×17 →
    // coded 32×24 overhangs a 32×32 block's rows; 17×31 → coded 24×32 overhangs its columns; 40×36 →
    // coded 40×40 overhangs a 64×64 superblock. dav1d byte-equality proves the forced split is
    // signaled correctly.
    for &q in &[8u8, 40, 120] {
        for &(w, h) in &[(16, 16), (32, 32), (24, 40), (31, 17), (17, 31), (40, 36)] {
            check(&planes(w, h, smooth), q);
        }
    }
}

#[test]
fn paeth_mode_matches_dav1d() {
    // Separable additive content `f(x,y) = u(x) + v(y)` (no clamping, so it stays planar): PAETH's
    // predictor `left + above - aboveleft` is then near-exact, while DC/SMOOTH/directional all leave
    // a growing residual, so the mode search selects PAETH (§7.11.2). PAETH is the fourth
    // non-directional mode in `intra_pred.rs`; dav1d byte-equality validates its reconstruction.
    let separable = |x: u32, y: u32| {
        let (x, y) = (x as i32, y as i32);
        let r = (20 + x + 2 * y) as u8; // ≤ ~130 over the sizes below: stays planar, no clamp/wrap
        let g = (30 + 2 * x + y) as u8;
        let b = (60 + x + y) as u8;
        [r, g, b]
    };
    for &q in &[6u8, 40, 120] {
        for &(w, h) in &[(16, 16), (32, 32), (24, 40), (31, 17)] {
            check(&planes(w, h, separable), q);
        }
    }
}

/// A textured generator: strong local variation so residuals are non-trivial, the partition search
/// splits, and chroma actually carries signal rather than sitting flat.
fn textured(x: u32, y: u32) -> [u8; 3] {
    let r = ((x * 7 + y * 3) % 251) as u8;
    let g = ((x * 3 + y * 11) % 241) as u8;
    let b = ((x ^ y).wrapping_mul(5) % 239) as u8;
    [r, g, b]
}

#[test]
fn subsampled_420_reconstruction_matches_both_decoders() {
    // The gate for 4:2:0: every chroma derivation — HasChroma, the plane residual size, the chroma
    // transform, the entropy-context grids, the CfL box average, and the chroma deblock/CDEF grids
    // — is only proved correct by two independent decoders reproducing the encoder's own
    // reconstruction. Odd dimensions exercise the ceiling division on both chroma axes; the small
    // sizes force sub-8x8 blocks, where a 4x4 luma block codes no chroma of its own.
    for (w, h) in [
        (16, 16),
        (17, 13),
        (9, 9),
        (8, 8),
        (4, 4),
        (1, 1),
        (3, 5),
        (33, 17),
        (64, 64),
        (40, 24),
        // Wide enough for two tile columns at the `Tiling::new(1, 0)` this test asks for (the
        // default is one tile since #1227), where the tile's left edge is a *luma* position that
        // prediction availability must compare against in each plane's own coordinates. A frame
        // narrower than this either has one tile or a second tile just one chroma block wide, and
        // passes either way.
        (100, 80),
        (128, 72),
    ] {
        let p = planes_subsampled(
            w,
            h,
            ChromaSubsampling::Cs420,
            MatrixCoefficients::Bt709,
            ColorRange::Full,
            textured,
        );
        check_with(
            encode_still_with_recon(
                &p,
                &Av1EncodeConfig::new(40)
                    .with_tiling(Tiling::new(1, 0))
                    .with_color(colour_for(MatrixCoefficients::Bt709, ColorRange::Full)),
            )
            .unwrap(),
            40,
        );
    }
}

#[test]
fn subsampled_420_reconstruction_matches_at_every_quantizer_context() {
    // The eob-position CDFs — including the 32-coefficient table this work added, which only a
    // subsampled stream reaches — are selected per quantizer context, so a single quantizer would
    // leave three of the four rows unexercised.
    for q in [4u8, 40, 90, 200] {
        let p = planes_subsampled(
            24,
            24,
            ChromaSubsampling::Cs420,
            MatrixCoefficients::Bt709,
            ColorRange::Full,
            textured,
        );
        check_with(
            encode_still_with_recon(
                &p,
                &Av1EncodeConfig::new(q)
                    .with_color(colour_for(MatrixCoefficients::Bt709, ColorRange::Full)),
            )
            .unwrap(),
            q,
        );
    }
}

#[test]
fn subsampled_420_reconstruction_matches_across_matrices_and_ranges() {
    for matrix in [
        MatrixCoefficients::Bt601,
        MatrixCoefficients::Bt709,
        MatrixCoefficients::Bt2020Ncl,
    ] {
        for range in [ColorRange::Full, ColorRange::Limited] {
            let p = planes_subsampled(20, 20, ChromaSubsampling::Cs420, matrix, range, textured);
            check_with(
                encode_still_with_recon(
                    &p,
                    &Av1EncodeConfig::new(60).with_color(colour_for(matrix, range)),
                )
                .unwrap(),
                60,
            );
        }
    }
}

#[test]
fn subsampled_422_reconstruction_matches_both_decoders() {
    // 4:2:2 is the only layout where `subsampling_x != subsampling_y`, so it is the only one that
    // can catch an x/y transposition anywhere in the chroma derivations — 4:2:0 is blind to those
    // by construction. It is also the only one with a non-identity `Cdef_Uv_Dir` and a constrained
    // partition set (§6.10.4 forbids taller-than-wide blocks).
    for (w, h) in [
        (16, 16),
        (17, 13),
        (9, 9),
        (8, 8),
        (4, 4),
        (1, 1),
        (3, 5),
        (33, 17),
        (64, 64),
        (40, 24),
        (100, 80),
        (128, 72),
    ] {
        let p = planes_subsampled(
            w,
            h,
            ChromaSubsampling::Cs422,
            MatrixCoefficients::Bt709,
            ColorRange::Full,
            textured,
        );
        check_with(
            encode_still_with_recon(
                &p,
                &Av1EncodeConfig::new(40)
                    .with_color(colour_for(MatrixCoefficients::Bt709, ColorRange::Full)),
            )
            .unwrap(),
            40,
        );
    }
}

#[test]
fn subsampled_422_reconstruction_matches_at_every_quantizer_context() {
    for q in [4u8, 40, 90, 200] {
        let p = planes_subsampled(
            24,
            24,
            ChromaSubsampling::Cs422,
            MatrixCoefficients::Bt709,
            ColorRange::Full,
            textured,
        );
        check_with(
            encode_still_with_recon(
                &p,
                &Av1EncodeConfig::new(q)
                    .with_color(colour_for(MatrixCoefficients::Bt709, ColorRange::Full)),
            )
            .unwrap(),
            q,
        );
    }
}

#[test]
fn subsampled_422_reconstruction_matches_on_a_period_two_vertical_stripe() {
    // The test 4:2:0 cannot substitute for. A stripe with period 2 in x is collapsed entirely by
    // the 2x1 horizontal box average and left intact by a 2x2 one, so any derivation that swapped
    // the x and y shifts produces visibly different chroma here and identical chroma at 4:2:0.
    let stripe = |x: u32, _y: u32| {
        if x.is_multiple_of(2) {
            [220, 30, 40]
        } else {
            [30, 220, 210]
        }
    };
    for (w, h) in [(32, 32), (17, 13), (64, 16)] {
        let p = planes_subsampled(
            w,
            h,
            ChromaSubsampling::Cs422,
            MatrixCoefficients::Bt709,
            ColorRange::Full,
            stripe,
        );
        check_with(
            encode_still_with_recon(
                &p,
                &Av1EncodeConfig::new(30)
                    .with_color(colour_for(MatrixCoefficients::Bt709, ColorRange::Full)),
            )
            .unwrap(),
            30,
        );
    }
}

#[test]
fn subsampled_422_reconstruction_matches_on_every_cdef_direction() {
    // `Cdef_Uv_Dir[1][0]` is the only non-identity row, and a wrong chroma direction on smooth
    // content is nearly invisible. Diagonal ramps at a range of gradients drive the direction
    // search across all eight of its outputs, so a rotated or offset remap diverges from both
    // reference decoders.
    for (dx, dy) in [
        (1i32, 0i32),
        (1, 1),
        (0, 1),
        (2, 1),
        (1, 2),
        (3, 1),
        (1, 3),
        (-1, 1),
    ] {
        let ramp = move |x: u32, y: u32| {
            let v = ((x as i32 * dx + y as i32 * dy) * 9).rem_euclid(256) as u8;
            [v, 255 - v, v / 2 + 40]
        };
        let p = planes_subsampled(
            32,
            32,
            ChromaSubsampling::Cs422,
            MatrixCoefficients::Bt709,
            ColorRange::Full,
            ramp,
        );
        check_with(
            encode_still_with_recon(
                &p,
                &Av1EncodeConfig::new(80)
                    .with_color(colour_for(MatrixCoefficients::Bt709, ColorRange::Full)),
            )
            .unwrap(),
            80,
        );
    }
}

#[test]
fn subsampled_420_reconstruction_matches_on_palette_content() {
    // Screen-content blocks take the palette path, where chroma is a flat DC and no CfL is
    // signalled. That interaction is chroma-specific — a palette block still has chroma of its own
    // — and only shows up when the encoder actually selects a palette, which photographic content
    // never does. Few distinct colours in large flat runs is what triggers it.
    // Greyscale on purpose: a palette block must also match its chroma DC prediction, and neutral
    // chroma everywhere is what lets that converge. Coloured runs vary the chroma per block and the
    // palette path is then never taken, leaving the interaction untested.
    let flat_runs = |x: u32, y: u32| {
        let v = match ((x / 8) + (y / 8)) % 3 {
            0 => 20u8,
            1 => 128,
            _ => 210,
        };
        [v, v, v]
    };
    for (w, h) in [(32u32, 32u32), (64, 48), (17, 13)] {
        let p = planes_subsampled(
            w,
            h,
            ChromaSubsampling::Cs420,
            MatrixCoefficients::Bt709,
            ColorRange::Full,
            flat_runs,
        );
        check_with(
            encode_still_with_recon(
                &p,
                &Av1EncodeConfig::new(60)
                    .with_color(colour_for(MatrixCoefficients::Bt709, ColorRange::Full)),
            )
            .unwrap(),
            60,
        );
    }
}

#[test]
fn subsampled_422_reconstruction_matches_on_palette_content() {
    // The same screen-content path at 4:2:2, where the palette block's chroma residual is
    // rectangular rather than square.
    // Greyscale for the same reason as the 4:2:0 case: neutral chroma everywhere is what lets a
    // palette block match its chroma DC prediction, and without that the palette path is never
    // taken.
    let flat_runs = |x: u32, y: u32| {
        let v = match ((x / 8) + (y / 8)) % 3 {
            0 => 20u8,
            1 => 128,
            _ => 210,
        };
        [v, v, v]
    };
    for (w, h) in [(32u32, 32u32), (64, 48), (17, 13)] {
        let p = planes_subsampled(
            w,
            h,
            ChromaSubsampling::Cs422,
            MatrixCoefficients::Bt709,
            ColorRange::Full,
            flat_runs,
        );
        check_with(
            encode_still_with_recon(
                &p,
                &Av1EncodeConfig::new(60)
                    .with_color(colour_for(MatrixCoefficients::Bt709, ColorRange::Full)),
            )
            .unwrap(),
            60,
        );
    }
}
/// Builds a monochrome (`Cs400`) buffer — one luma plane, no chroma — from a gray generator.
fn mono_planes(w: u32, h: u32, f: impl Fn(u32, u32) -> u8) -> Planar8 {
    let mut y = vec![0u8; (w * h) as usize];
    for row in 0..h {
        for col in 0..w {
            y[(row * w + col) as usize] = f(col, row);
        }
    }
    Planar8::from_planes_subsampled(
        dims(w, h),
        ChromaSubsampling::Cs400,
        [y, Vec::new(), Vec::new()],
    )
    .expect("valid monochrome planes")
}

#[test]
fn monochrome_reconstruction_matches_both_decoders() {
    // A monochrome still is `seq_profile = 0` with `mono_chrome = 1`: one coded luma plane and, per
    // §5.5.2, no `subsampling_x`/`subsampling_y`/`separate_uv_delta_q` bits at all. Every chroma
    // syntax element the frame header would otherwise carry — the U delta-Q pair (§5.9.12), the two
    // chroma deblock levels (§5.9.11), the CDEF UV strengths (§5.9.19) and two of the three
    // `lr_type`s (§5.9.20) — disappears with it, and `HasChroma` (§5.11.5) turns off `uv_mode`,
    // `read_cfl_alphas` and `has_palette_uv` in the tile.
    //
    // A single wrong bit anywhere in that set desynchronises the arithmetic decoder, so byte
    // equality against both reference decoders is what proves the whole set is right.
    let texture = |x: u32, y: u32| (x.wrapping_mul(3).wrapping_add(y.wrapping_mul(5)) % 256) as u8;
    for &q in &[0u8, 4, 20, 40, 90, 160, 255] {
        for &(w, h) in &[(8, 8), (17, 13), (32, 32), (64, 48), (100, 70)] {
            let p = mono_planes(w, h, texture);
            check_with(
                encode_still_with_recon(
                    &p,
                    &Av1EncodeConfig::new(q).with_color(Av1Color::monochrome()),
                )
                .unwrap(),
                q,
            );
        }
    }
}

#[test]
fn monochrome_flat_and_two_tone_content_matches_both_decoders() {
    // Flat content drives the `skip = 1` path, whose skippability test now consults only the coded
    // planes; two-tone content drives luma palette mode, whose chroma-flatness precondition is
    // vacuous without chroma, so a monochrome frame reaches palette on content a 4:4:4 frame would
    // not. Both are reconstruction paths a plane-count mistake would corrupt silently.
    let two_tone = |x: u32, y: u32| {
        if (x / 4 + y / 4).is_multiple_of(2) {
            30
        } else {
            210
        }
    };
    for &q in &[0u8, 8, 64, 200] {
        for &(w, h) in &[(16, 16), (33, 21), (64, 64)] {
            check_with(
                encode_still_with_recon(
                    &mono_planes(w, h, |_, _| 137),
                    &Av1EncodeConfig::new(q).with_color(Av1Color::monochrome()),
                )
                .unwrap(),
                q,
            );
            check_with(
                encode_still_with_recon(
                    &mono_planes(w, h, two_tone),
                    &Av1EncodeConfig::new(q).with_color(Av1Color::monochrome()),
                )
                .unwrap(),
                q,
            );
        }
    }
}

#[test]
fn monochrome_rejects_the_identity_matrix() {
    // §5.5.2 infers `subsampling_x = subsampling_y = 1` for a monochrome stream and §6.4.2 allows
    // MC_IDENTITY only at 0/0, so the default colour is non-conformant here. Rejecting it keeps
    // `Av1Color::default()` from silently producing a stream a decoder may refuse.
    let p = mono_planes(16, 16, |x, _| x as u8);
    let err = encode_still_with_recon(&p, &Av1EncodeConfig::new(40))
        .expect_err("identity is not conformant when monochrome");
    assert!(
        err.static_message()
            .is_some_and(|m| m.contains("monochrome stream cannot signal the identity matrix")),
        "unexpected diagnostic: {err:?}"
    );
    // The same buffer encodes once the matrix is a conformant one.
    assert!(
        encode_still_with_recon(
            &p,
            &Av1EncodeConfig::new(40).with_color(Av1Color::monochrome())
        )
        .is_ok()
    );
}

#[test]
fn monochrome_rejects_superres() {
    // The superres downscale is written for three luma-sized planes and relabels its output 4:4:4,
    // which would give the plane count two disagreeing sources of truth on a monochrome source.
    // The combination is refused rather than half-supported, and the check runs before the matrix
    // rule so the reported reason is the one that actually applies.
    let p = mono_planes(32, 16, |x, y| (x ^ y) as u8);
    let err = encode_still_with_recon(&p, &Av1EncodeConfig::new(40).with_superres(0))
        .expect_err("superres over a monochrome source is refused");
    assert_eq!(
        err.static_message(),
        Some("AV1: superres is implemented for 4:4:4 sources only")
    );
    // The same request succeeds for a 4:4:4 source, so the guard keys on the plane count.
    let rgb = planes(32, 16, |x, y| [x as u8, y as u8, 0]);
    assert!(encode_still_with_recon(&rgb, &Av1EncodeConfig::new(40).with_superres(0)).is_ok());
}

// ---- high bit depth (#398) --------------------------------------------------------------------

/// Builds 4:4:4 identity planes at `bits` from a per-plane generator, so a value near the top of
/// the coded range is reachable (the clamps, the palette delta width and the deblock centring are
/// all range-dependent, and an 8-bit-sized pattern would never reach them).
fn planes16(w: u32, h: u32, bits: BitDepth, f: impl Fn(u32, u32) -> [u16; 3]) -> Planar16 {
    let mut p: [Vec<u16>; 3] = std::array::from_fn(|_| vec![0u16; (w * h) as usize]);
    for y in 0..h {
        for x in 0..w {
            let v = f(x, y);
            for (i, plane) in p.iter_mut().enumerate() {
                plane[(y * w + x) as usize] = v[i].min(bits.max_value());
            }
        }
    }
    Planar16::from_planes(dims(w, h), bits, p).expect("valid high-bit-depth planes")
}

/// A textured generator spanning the full `bits` range: the 8-bit pattern the lossy cases use,
/// scaled up so the top of the range is actually exercised.
fn texture16(bits: BitDepth) -> impl Fn(u32, u32) -> [u16; 3] {
    let scale = u32::from(bits.max_value()) / 255;
    move |x: u32, y: u32| {
        let r = (x.wrapping_mul(3).wrapping_add(y) % 256) * scale;
        let g = ((x + y.wrapping_mul(2)) % 256) * scale;
        let b = (128 + ((x ^ y) % 64)) * scale;
        [r as u16, g as u16, b as u16]
    }
}

#[test]
fn high_bit_depth_lossless_reconstruction_matches_both_decoders() {
    // `qindex = 0` is the WHT lossless path: the decoded samples must equal the source exactly, at
    // the coded depth. 12-bit also moves the stream to `seq_profile = 2` with `twelve_bit = 1`, a
    // sequence header shape nothing else in the suite emits.
    for bits in [BitDepth::Ten, BitDepth::Twelve] {
        for &(w, h) in &[(1, 1), (8, 8), (17, 13), (64, 48)] {
            let src = planes16(w, h, bits, texture16(bits));
            let encoded = encode_still16_with_recon(&src, &Av1EncodeConfig::new(0)).unwrap();
            assert_eq!(encoded.recon.bit_depth, bits);
            check_with(encoded, 0);
        }
    }
}

#[test]
fn high_bit_depth_flat_and_two_tone_content_matches_both_decoders() {
    // The skip and palette paths. A two-tone block is coded as a palette whose first colour is
    // `L(BitDepth)` bits and whose deltas are `BitDepth - 3 + 3` bits wide — the widths that were
    // hardcoded to 8. Values at the extremes of the range make a too-narrow delta overflow.
    for bits in [BitDepth::Ten, BitDepth::Twelve] {
        let max = bits.max_value();
        for &q in &[4u8, 40, 160] {
            check_with(
                encode_still16_with_recon(
                    &planes16(48, 32, bits, |_, _| [max, 0, max / 2]),
                    &Av1EncodeConfig::new(q),
                )
                .unwrap(),
                q,
            );
            check_with(
                encode_still16_with_recon(
                    &planes16(48, 32, bits, |x, y| {
                        let v = if (x / 8 + y / 8).is_multiple_of(2) {
                            max
                        } else {
                            0
                        };
                        [v, v, v]
                    }),
                    &Av1EncodeConfig::new(q),
                )
                .unwrap(),
                q,
            );
        }
    }
}

#[test]
fn high_bit_depth_monochrome_matches_both_decoders() {
    // Monochrome at 12 bits is `seq_profile = 2` with both `mono_chrome` and `twelve_bit` coded —
    // the one combination where §5.5.2's depth branch and its monochrome branch both fire.
    for bits in [BitDepth::Ten, BitDepth::Twelve] {
        let max = bits.max_value();
        for &q in &[0u8, 20, 90, 255] {
            let mut y = vec![0u16; 40 * 24];
            for row in 0..24u32 {
                for col in 0..40u32 {
                    y[(row * 40 + col) as usize] =
                        (((col * 37 + row * 11) % 256) * u32::from(max) / 255) as u16;
                }
            }
            let src = Planar16::from_planes_subsampled(
                dims(40, 24),
                ChromaSubsampling::Cs400,
                bits,
                [y, Vec::new(), Vec::new()],
            )
            .unwrap();
            check_with(
                encode_still16_with_recon(
                    &src,
                    &Av1EncodeConfig::new(q).with_color(Av1Color::monochrome()),
                )
                .unwrap(),
                q,
            );
        }
    }
}

#[test]
fn an_eight_bit_planar16_encodes_exactly_as_planar8_does() {
    // The widening is meant to be transparent: `Planar16` at `BitDepth::Eight` carries the same
    // samples through the same coding path, so it must emit the *same bytes* as the 8-bit entry
    // point. This is what pins `PlaneSource` as a carrier choice rather than a behaviour change —
    // any depth-derived constant that leaked a different value at 8 bits would show up here.
    let texture = |x: u32, y: u32| {
        let r = (x.wrapping_mul(3).wrapping_add(y) % 256) as u8;
        let g = ((x + y.wrapping_mul(2)) % 256) as u8;
        let b = (128 + ((x ^ y) % 64)) as u8;
        [r, g, b]
    };
    for &q in &[0u8, 20, 90] {
        for &(w, h) in &[(17, 13), (40, 24)] {
            let eight = planes(w, h, texture);
            // The *same* planes, widened — not the same RGB re-mapped, which would silently permute
            // them (`planes` maps RGB to GBR; `planes16` is plane-direct).
            let wide = Planar16::from_planes(
                dims(w, h),
                BitDepth::Eight,
                std::array::from_fn(|i| eight.planes()[i].iter().copied().map(u16::from).collect()),
            )
            .unwrap();
            let a = encode_still_with_recon(&eight, &Av1EncodeConfig::new(q)).unwrap();
            let b = encode_still16_with_recon(&wide, &Av1EncodeConfig::new(q)).unwrap();
            assert_eq!(a.still.obus, b.still.obus, "{w}x{h} q{q}");
            assert_eq!(a.recon.planes, b.recon.planes, "{w}x{h} q{q}");
        }
    }
}

#[test]
fn sixteen_bit_samples_are_rejected() {
    // `BitDepth::Sixteen` is a `gamut-color` depth for the interleaved 16-bit pipelines, not an AV1
    // one — §6.4.1 defines 8, 10 and 12. It is refused rather than silently coded as 12.
    let src = planes16(8, 8, BitDepth::Sixteen, |_, _| [65535, 0, 30000]);
    let err = encode_still16_with_recon(&src, &Av1EncodeConfig::new(40))
        .expect_err("16-bit samples are not an AV1 depth");
    assert_eq!(
        err.static_message(),
        Some("AV1: only 8-, 10- and 12-bit samples are coded (§6.4.1)")
    );
}

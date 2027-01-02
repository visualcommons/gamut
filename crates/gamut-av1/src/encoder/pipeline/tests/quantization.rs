//! The quantizer matrices of a default encode, and superblock quantizers that follow the variance,
//! held to both reference decoders on every layout that changes which matrix or step a block reads or
//! how the header codes them.

use super::*;
use crate::encoder::Effort;
#[cfg(feature = "decode")]
use crate::quant::matrix::NO_MATRIX;
use crate::tile::BlockVariation;
use crate::variance::VarianceCurve;

/// A quantizer index in each band of [`QuantMatrix::Banded`](crate::policy::QuantMatrix), so that
/// between them the encodes read every level it codes.
const BANDS: [u8; 3] = [100, 165, 220];

/// 160×136 with each corner a different content, so that a frame codes blocks of every size and
/// shape: a gradient, a texture, sharp diagonal edges and a smooth field.
fn mixed(x: u32, y: u32) -> [u8; 3] {
    match (x < 80, y < 68) {
        (true, true) => [128, 60 + (x + y / 2) as u8, 128],
        (false, true) => texture(x, y),
        (true, false) => [((x + 2 * y) / 24 % 2 * 200 + 20) as u8; 3],
        (false, false) => smooth_field(x, y),
    }
}

/// One plane of [`mixed`], `shift` bits deeper than 8.
fn plane(p: usize, w: u32, h: u32, shift: u32) -> Vec<u16> {
    (0..w * h)
        .map(|i| (u16::from(mixed(i % w, i / w)[p]) << shift) + (i % (1 << shift)) as u16)
        .collect()
}

#[test]
fn every_matrix_band_decodes_alike_in_both_decoders_at_10_and_12_bits() {
    let config = Av1EncodeConfig::new(0).with_color(Av1Color {
        matrix: MatrixCoefficients::Bt709,
        ..Av1Color::default()
    });
    let (w, h) = (96u32, 72u32);
    for (depth, shift) in [(BitDepth::Ten, 2), (BitDepth::Twelve, 4)] {
        let planes = [(1, w, h), (2, w / 2, h / 2), (0, w / 2, h / 2)];
        let planes = planes.map(|(p, w, h)| plane(p, w, h, shift));
        let src =
            Planar16::from_planes_subsampled(dims(w, h), ChromaSubsampling::Cs420, depth, planes)
                .unwrap();
        for q in BANDS {
            let coded = encode16_with(&src, &config.with_qindex(q), EncodePolicy::default());
            assert_both_oracles_reconstruct(&coded.unwrap(), &format!("{depth:?} q{q}"));
        }
    }
}

#[test]
fn matrices_weigh_a_block_beside_segments_and_delta_q() {
    // A matrix scales the step the block's own quantizer gives (§7.12.3 `q2`), and a segment's
    // level is the frame's: the block-variation exercise under matrices is that combination.
    let policy = EncodePolicy {
        qmatrix: Default::default(),
        ..EncodePolicy::SYNTAX_EXERCISE
    };
    let p = planes(160, 136, mixed);
    for q in BANDS {
        let config = Av1EncodeConfig::new(q).with_tiling(Tiling::new(1, 1));
        let coded = encode_with(&p, &config, policy).unwrap();
        assert_both_oracles_reconstruct(&coded, &format!("varied blocks q{q}"));
    }
}

/// The matrix levels `obus` codes, as the decoder resolves them.
#[cfg(feature = "decode")]
fn coded_levels(obus: &[u8]) -> Option<[u8; 3]> {
    let quantization = crate::Av1Decoder::new().inspect(obus).unwrap().frame.quant;
    quantization.using_qmatrix.then_some(quantization.qm)
}

#[cfg(feature = "decode")]
#[test]
fn the_header_codes_the_policys_levels_and_none_for_a_lossless_frame() {
    let p = planes(64, 64, mixed);
    let levels = |q| coded_levels(&encode_still(&p, &Av1EncodeConfig::new(q)).unwrap().obus);
    assert_eq!(levels(0), None);
    for q in BANDS {
        let levels = levels(q);
        assert_eq!(
            levels,
            EncodePolicy::default().qmatrix.levels(q, p.subsampling()),
            "q{q}"
        );
        assert!(levels.unwrap().iter().all(|&level| level < NO_MATRIX));
    }
}

/// Every superblock's quantizer following its variance, at each `delta_q_res`.
fn varied(res: u32) -> EncodePolicy {
    EncodePolicy {
        block_variation: BlockVariation::Variance(VarianceCurve {
            strength: 300,
            octile: 5,
            res,
        }),
        ..EncodePolicy::default()
    }
}

/// Superblocks of rising contrast, in raster order, starting from flat ones: under a variance
/// curve neighbours differ by more than `DELTA_Q_SMALL` steps, up and down.
fn contrasts(x: u32, y: u32) -> [u8; 3] {
    let superblock = (x / 64) * 2 + (y / 64) * 3;
    let swing = [0, 40, 3, 90, 1, 12, 60, 0][superblock as usize % 8];
    let v = 90 + (x * 7 + y * 13) % 17 * swing / 16;
    [v as u8, (v + x / 16) as u8, 255 - v as u8]
}

#[test]
fn variance_delta_q_decodes_alike_at_other_depths_and_layouts() {
    let config = Av1EncodeConfig::new(150).with_effort(Effort::Fastest);
    let bt709 = Av1Color {
        matrix: MatrixCoefficients::Bt709,
        ..Av1Color::default()
    };
    let (w, h) = (160u32, 136u32);
    let plane = |p: usize, w: u32, h: u32, shift: u32| -> Vec<u16> {
        (0..w * h)
            .map(|i| u16::from(contrasts(i % w, i / w)[p]) << shift)
            .collect()
    };
    let deep = Planar16::from_planes_subsampled(
        dims(w, h),
        ChromaSubsampling::Cs420,
        BitDepth::Ten,
        [
            plane(1, w, h, 2),
            plane(2, w / 2, h / 2, 2),
            plane(0, w / 2, h / 2, 2),
        ],
    )
    .unwrap();
    let coded = encode16_with(&deep, &config.with_color(bt709), varied(2)).unwrap();
    assert_both_oracles_reconstruct(&coded, "10-bit 4:2:0");

    let luma = plane(1, w, h, 0).into_iter().map(|s| s as u8).collect();
    let mono = Planar8::from_planes_subsampled(
        dims(w, h),
        ChromaSubsampling::Cs400,
        [luma, Vec::new(), Vec::new()],
    )
    .unwrap();
    let mono_config = config.with_color(Av1Color::monochrome());
    let coded = encode_with(&mono, &mono_config, varied(2)).unwrap();
    assert_both_oracles_reconstruct(&coded, "monochrome");

    let p = planes(320, 200, contrasts);
    let coded = encode_with(&p, &config.with_superres(4), varied(2)).unwrap();
    assert_both_oracles_reconstruct(&coded, "superres");
}

#[cfg(feature = "decode")]
#[test]
fn variance_delta_q_survives_the_restoration_pass_and_codes_no_loop_filter_delta() {
    // A frame that restores a unit codes its tiles twice; both passes must read one map.
    let p = planes(640, 64, smooth_field);
    let mut restored = 0;
    for q in [165u8, 250] {
        let config = Av1EncodeConfig::new(q).with_effort(Effort::Fastest);
        let coded = encode_with(&p, &config, varied(2)).unwrap();
        assert_both_oracles_reconstruct(&coded, &format!("640x64 q{q}"));
        assert_eq!(
            block_variation_flags(&coded.still.obus),
            (false, true, false)
        );
        let frame = crate::Av1Decoder::new()
            .inspect(&coded.still.obus)
            .unwrap()
            .frame;
        assert_eq!(frame.delta_q_res, 2);
        restored +=
            usize::from(frame.lr.frame_restoration_type[0] == crate::RestorationType::Wiener);
    }
    assert!(restored > 0, "no case codes its tiles twice");
}

#[test]
fn a_lossless_frame_is_the_same_whatever_the_policy() {
    let p = planes(96, 72, contrasts);
    let plain = encode_with(&p, &Av1EncodeConfig::lossless(), EncodePolicy::default());
    let coded = encode_with(&p, &Av1EncodeConfig::lossless(), varied(2));
    assert!(plain.unwrap().still.obus == coded.unwrap().still.obus);
}

/// The tests a pull request leaves to `coverage` (docs/testing.md, "Slow tests").
mod slow {
    use super::*;

    #[test]
    fn every_matrix_band_decodes_alike_in_both_decoders_at_8_bits() {
        let config = Av1EncodeConfig::new(0).with_color(Av1Color {
            matrix: MatrixCoefficients::Bt709,
            ..Av1Color::default()
        });
        let (w, h) = (160u32, 136u32);
        let narrow = |v: Vec<u16>| v.into_iter().map(|s| s as u8).collect::<Vec<u8>>();
        let src = |ss: ChromaSubsampling| {
            let (cw, ch) = match ss {
                ChromaSubsampling::Cs400 => (0, 0),
                ChromaSubsampling::Cs420 => (w / 2, h / 2),
                ChromaSubsampling::Cs422 => (w / 2, h),
                _ => (w, h),
            };
            let planes = [(1, w, h), (2, cw, ch), (0, cw, ch)];
            let planes = planes.map(|(p, w, h)| narrow(plane(p, w, h, 0)));
            Planar8::from_planes_subsampled(dims(w, h), ss, planes).unwrap()
        };
        for ss in [
            ChromaSubsampling::Cs420,
            ChromaSubsampling::Cs422,
            ChromaSubsampling::Cs444,
        ] {
            for q in BANDS {
                let coded = encode_with(&src(ss), &config.with_qindex(q), EncodePolicy::default());
                assert_both_oracles_reconstruct(&coded.unwrap(), &format!("{ss:?} q{q}"));
            }
        }
        // `qm_u` is coded for a monochrome frame too (§5.9.12).
        let mono = config.with_color(Av1Color::monochrome());
        for q in BANDS {
            let src = src(ChromaSubsampling::Cs400);
            let coded = encode_with(&src, &mono.with_qindex(q), EncodePolicy::default());
            assert_both_oracles_reconstruct(&coded.unwrap(), &format!("monochrome q{q}"));
        }
    }

    #[test]
    fn variance_delta_q_decodes_alike_in_both_decoders() {
        // Large steps go through the `delta_q_abs` escape, of every bit count the curve reaches; the
        // tiles each restart `CurrentQIndex` prediction from the frame's; and the flat superblocks are
        // skipped whole, which codes no `delta_q` and leaves the quantizer where it was.
        // Which quantizer a superblock takes does not depend on the search, so the cheapest one codes
        // them.
        let p = planes(320, 200, contrasts);
        for res in 0..=3 {
            for q in [12u8, 90, 255] {
                let config = Av1EncodeConfig::new(q).with_effort(Effort::Fastest);
                let coded = encode_with(&p, &config, varied(res)).unwrap();
                assert_both_oracles_reconstruct(&coded, &format!("res {res} q{q}"));
            }
        }
        let config = Av1EncodeConfig::new(120)
            .with_effort(Effort::Fastest)
            .with_tiling(Tiling::new(1, 1))
            .with_threads(NonZeroUsize::new(3).unwrap());
        let coded = encode_with(&p, &config, varied(2)).unwrap();
        assert_both_oracles_reconstruct(&coded, "2x2 tiles");
        let one = config.with_threads(NonZeroUsize::MIN);
        let one = encode_with(&p, &one, varied(2)).unwrap();
        assert!(
            coded.still.obus == one.still.obus,
            "the threads moved a byte"
        );
    }

    /// A default lossy encode codes `delta_q` and nothing else that varies by block (#1402): the
    /// position-only segmentation and `delta_lf` stay out of it (#1011). Kills `BlockVariation::exercised`
    /// → `true` (and `frame_header_payload`'s gate on it), which would put those back on every encode,
    /// and pins `BlockVariation::Variance` at each public entry point: the plain one, the options one
    /// `gamut-avif`'s lossy encoder calls (BT.709 4:2:0, the one-tile default, two threads),
    /// superres and the high-bit-depth one.
    #[cfg(feature = "decode")]
    #[test]
    fn every_default_lossy_encode_varies_delta_q_alone() {
        let delta_q = (false, true, false);
        let p = planes(160, 96, texture);
        for q in [1u8, 20, 120, 255] {
            let still = encode_still(&p, &Av1EncodeConfig::new(q)).unwrap();
            assert_eq!(block_variation_flags(&still.obus), delta_q, "plain q{q}");
        }
        let rgb: Vec<u8> = (0..160u32 * 96)
            .flat_map(|i| texture(i % 160, i / 160))
            .collect();
        let img = ImageRef::<Rgb8>::new(&rgb, Dimensions::new(160, 96).unwrap()).unwrap();
        let m =
            RgbToYcbcr::new(MatrixCoefficients::Bt709, ColorRange::Full, BitDepth::Eight).unwrap();
        let yuv = Planar8::from_rgb8_matrix_subsampled(img, m, ChromaSubsampling::Cs420).unwrap();
        let colour = Av1Color {
            matrix: MatrixCoefficients::Bt709,
            ..Av1Color::default()
        };
        let config = Av1EncodeConfig::new(90)
            .with_color(colour)
            .with_threads(NonZeroUsize::new(2).unwrap());
        let still = encode_still(&yuv, &config).unwrap();
        assert_eq!(
            block_variation_flags(&still.obus),
            delta_q,
            "options, 4:2:0"
        );
        let still = encode_still(&p, &Av1EncodeConfig::new(90).with_superres(4)).unwrap();
        assert_eq!(block_variation_flags(&still.obus), delta_q, "superres");
        let deep = Planar16::from_planes(
            dims(64, 48),
            BitDepth::Ten,
            std::array::from_fn(|c| {
                (0..64u32 * 48)
                    .map(|i| u16::from(texture(i % 64, i / 64)[c]) * 4)
                    .collect()
            }),
        )
        .unwrap();
        let still = encode_still16(&deep, &Av1EncodeConfig::new(90)).unwrap();
        assert_eq!(block_variation_flags(&still.obus), delta_q, "10-bit");
    }
}

//! The quantizer matrices of a default encode, held to both reference decoders on every layout
//! that changes which matrix a block reads or how the header codes its level.

use super::*;
#[cfg(feature = "decode")]
use crate::quant::matrix::NO_MATRIX;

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

/// #1011: no default lossy encode varies its quantizer or loop-filter level by block position.
/// Kills `BlockVariation::exercised` → `true` (and `frame_header_payload`'s gate on it), which
/// would put the position-only segmentation, `delta_q` and `delta_lf` back on every encode,
/// and pins `BlockVariation::Frame` at each public entry point: the plain one, the options one
/// `gamut-avif`'s lossy encoder calls (BT.709 4:2:0, the one-tile default, two threads),
/// superres and the high-bit-depth one.
#[cfg(feature = "decode")]
#[test]
fn block_variation_exercised_is_off_in_every_default_lossy_encode() {
    let none = (false, false, false);
    let p = planes(160, 96, texture);
    for q in [1u8, 20, 120, 255] {
        let still = encode_still(&p, &Av1EncodeConfig::new(q)).unwrap();
        assert_eq!(block_variation_flags(&still.obus), none, "plain q{q}");
    }
    let rgb: Vec<u8> = (0..160u32 * 96)
        .flat_map(|i| texture(i % 160, i / 160))
        .collect();
    let img = ImageRef::<Rgb8>::new(&rgb, Dimensions::new(160, 96).unwrap()).unwrap();
    let m = RgbToYcbcr::new(MatrixCoefficients::Bt709, ColorRange::Full, BitDepth::Eight).unwrap();
    let yuv = Planar8::from_rgb8_matrix_subsampled(img, m, ChromaSubsampling::Cs420).unwrap();
    let colour = Av1Color {
        matrix: MatrixCoefficients::Bt709,
        ..Av1Color::default()
    };
    let config = Av1EncodeConfig::new(90)
        .with_color(colour)
        .with_threads(NonZeroUsize::new(2).unwrap());
    let still = encode_still(&yuv, &config).unwrap();
    assert_eq!(block_variation_flags(&still.obus), none, "options, 4:2:0");
    let still = encode_still(&p, &Av1EncodeConfig::new(90).with_superres(4)).unwrap();
    assert_eq!(block_variation_flags(&still.obus), none, "superres");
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
    assert_eq!(block_variation_flags(&still.obus), none, "10-bit");
}

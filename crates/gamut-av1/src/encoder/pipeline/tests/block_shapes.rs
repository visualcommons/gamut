//! The A, B and 4-way partitions and the rectangular blocks' split transforms, which only
//! [`Effort::Thorough`] codes, held to both reference decoders on every layout and depth.

use super::*;
use crate::encoder::Effort;

/// Each 32×32 cell cut as one of the A, B and 4-way partitions cuts it, every block of the cut a ramp
/// of its own level and direction: the partition that follows the cut predicts each ramp whole.
fn cuts(x: u32, y: u32) -> u8 {
    let (u, v) = (x % 32, y % 32);
    let (right, low) = (u / 16, v / 16);
    let block = match (x / 32 + 5 * (y / 32)) % 6 {
        0 => low * 2 + (1 - low) * right,
        1 => low * (1 + right),
        2 => right * 2 + (1 - right) * low,
        3 => right * (1 + low),
        4 => v / 8,
        _ => u / 8,
    };
    let ramp = [u + v, 2 * u, 2 * v, 32 + u - v % 32][block as usize];
    ([40, 120, 180, 80][block as usize] + ramp + (x * 7 + y * 13 + x * y) % 5) as u8
}

/// The planes of a `w × h` image of [`cuts`], each sample `shift` bits deeper than 8.
fn cut_planes(w: u32, h: u32, ss: ChromaSubsampling, shift: u32) -> [Vec<u16>; 3] {
    let (cw, ch) = match ss {
        ChromaSubsampling::Cs400 => (0, 0),
        ChromaSubsampling::Cs420 => (w / 2, h / 2),
        ChromaSubsampling::Cs422 => (w / 2, h),
        _ => (w, h),
    };
    [(w, h), (cw, ch), (cw, ch)].map(|(pw, ph)| {
        (0..pw * ph)
            .map(|i| {
                let (x, y) = (i % pw * (w / pw), i / pw * (h / ph));
                u16::from(cuts(x, y)) << shift
            })
            .collect()
    })
}

fn narrow(planes: [Vec<u16>; 3]) -> [Vec<u8>; 3] {
    planes.map(|p| p.into_iter().map(|s| s as u8).collect())
}

fn config(q: u8) -> Av1EncodeConfig {
    Av1EncodeConfig::new(q)
        .with_effort(Effort::Thorough)
        .with_color(Av1Color {
            matrix: MatrixCoefficients::Bt709,
            ..Av1Color::default()
        })
}

/// Every layout, with the partitions other than `PARTITION_NONE` and `PARTITION_SPLIT` it allows.
const LAYOUTS: [(ChromaSubsampling, &[usize]); 4] = [
    (ChromaSubsampling::Cs400, &[1, 2, 4, 5, 6, 7, 8, 9]),
    (ChromaSubsampling::Cs420, &[1, 2, 4, 5, 6, 7, 8, 9]),
    // §6.10.4: no taller-than-wide block.
    (ChromaSubsampling::Cs422, &[1, 4, 5, 8]),
    (ChromaSubsampling::Cs444, &[1, 2, 4, 5, 6, 7, 8, 9]),
];

/// The 128×128 frame whose encoder `source` makes and whose luma is `luma`, coded under `config` with
/// its partitions dictated: its sixteen 32×32 regions take each of `shapes` in turn, and every third
/// one is split into 16×16 regions that do.
fn dictated<'a, S: Copy + Into<i64>>(
    source: impl Fn() -> FrameEncoder<'a>,
    luma: &[S],
    (ss, depth): (ChromaSubsampling, BitDepth),
    config: &Av1EncodeConfig,
    shapes: &[usize],
) -> StillWithRecon {
    let (w, h) = (128u32, 128u32);
    let mono = ss == ChromaSubsampling::Cs400;
    let config = if mono {
        config.with_color(Av1Color::monochrome())
    } else {
        *config
    };
    let still = still_config(w, h, mono, depth, ss, config.color).unwrap();
    let extent = (w as usize, h as usize);
    let layout = TileLayout::resolve(
        config.tiling,
        extent.0,
        extent.1,
        still.seq_level_idx_0,
        None,
    );
    let policy = EncodePolicy::default();
    let partition = |r: usize, c: usize, side: usize| {
        let cell = r / 8 * 4 + c / 8;
        match side {
            64 => 3,
            32 if cell % 3 == 2 => 3,
            32 => shapes[(cell - cell / 3) % shapes.len()],
            _ => shapes[(cell / 3 + r / 4 % 2 * 2 + c / 4 % 2) % shapes.len()],
        }
    };
    let encoder = || {
        source()
            .with_search(Search::for_effort(Effort::Thorough))
            .with_partitions(partition)
    };
    let frame = CodedFrame::lossy(
        encoder,
        &layout,
        NonZeroUsize::MIN,
        luma,
        None,
        extent,
        policy.distortion,
    );
    let mut payload = headers::frame_header_payload(
        &layout,
        config.qindex,
        None,
        ss,
        frame.filters,
        frame.lr.any(),
        policy,
    );
    append_tiles(&mut payload, &frame.tile_bytes);
    let sequence = headers::sequence_header_payload(&still, w, h, true, false);
    StillWithRecon {
        still: EncodedStill {
            obus: headers::assemble_temporal_unit(&sequence, &payload),
            config: still,
        },
        recon: ReconImage {
            width: w,
            height: h,
            bit_depth: depth,
            subsampling: ss,
            planes: frame.planes,
        },
    }
}

#[test]
fn every_block_shape_decodes_alike_in_both_decoders_at_8_bits() {
    for (ss, shapes) in LAYOUTS {
        let planes = narrow(cut_planes(128, 128, ss, 0));
        let src = Planar8::from_planes_subsampled(dims(128, 128), ss, planes).unwrap();
        for q in [60, 140, 220] {
            let coded = dictated(
                || FrameEncoder::new(&src, q),
                src.planes()[0],
                (ss, BitDepth::Eight),
                &config(q),
                shapes,
            );
            assert_both_oracles_reconstruct(&coded, &format!("{ss:?} q{q}"));
        }
    }
}

#[test]
fn every_block_shape_decodes_alike_in_both_decoders_at_10_and_12_bits() {
    for (ss, shapes) in LAYOUTS {
        for (depth, shift) in [(BitDepth::Ten, 2), (BitDepth::Twelve, 4)] {
            let planes = cut_planes(128, 128, ss, shift);
            let src = Planar16::from_planes_subsampled(dims(128, 128), ss, depth, planes).unwrap();
            for q in [100, 200] {
                let coded = dictated(
                    || FrameEncoder::new16(&src, q),
                    src.planes()[0],
                    (ss, depth),
                    &config(q),
                    shapes,
                );
                assert_both_oracles_reconstruct(&coded, &format!("{ss:?} {depth:?} q{q}"));
            }
        }
    }
}

/// The tests a pull request leaves to `coverage` (docs/testing.md, "Slow tests").
mod slow {
    use super::*;

    #[test]
    fn the_full_searchs_shapes_decode_alike_in_both_decoders_at_10_and_12_bits() {
        let (w, h, ss) = (136u32, 64u32, ChromaSubsampling::Cs420);
        for (depth, shift) in [(BitDepth::Ten, 2), (BitDepth::Twelve, 4)] {
            let planes = cut_planes(w, h, ss, shift);
            let src = Planar16::from_planes_subsampled(dims(w, h), ss, depth, planes).unwrap();
            for q in [100, 200] {
                let still = encode16_with(&src, &config(q), EncodePolicy::default()).unwrap();
                assert_both_oracles_reconstruct(&still, &format!("{depth:?} q{q}"));
            }
        }
    }
}

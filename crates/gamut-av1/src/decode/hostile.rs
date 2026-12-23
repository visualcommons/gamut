//! Module robustness — hostile input never panics the pixel path, nor leaves a sample outside its
//! bit depth: arbitrary frame-header bits and arbitrary tile bytes, over every pixel format and
//! tool, through the block walk, the predictors, reconstruction and the in-loop filters (#1329).
//!
//! The tests build with overflow checks, so an arithmetic wrap a release build would hide fails
//! here too. The generator is seeded with constants: every run decodes the same frames.

use gamut_bitstream::BitReader;
use gamut_color::{BitDepth, ChromaSubsampling};

use super::header::{FrameHeader, SegmentationParams, TxMode};
use super::obu::SequenceHeader;
use super::testutil::StillBuilder;
use super::tile::FrameDecoder;
use super::{Av1Decoder, wrapup};
use crate::intra_pred::{IntraEdges, IntraMode, PlaneRef, predict_intra};

/// Xorshift32: a full-period generator over the non-zero states.
struct Bits(u32);

impl Bits {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    /// A value in `0..n`, from the high bits.
    fn below(&mut self, n: u32) -> u32 {
        (self.next() >> 8) % n
    }

    fn flag(&mut self) -> bool {
        self.below(2) == 1
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| (self.next() >> 24) as u8).collect()
    }
}

/// A sequence header with every tool and pixel format the decoder accepts drawn from `g`, for a
/// frame of at most 200 × 200. The reduced still-picture form, so that few header bits are spent
/// on refusals.
fn sequence(g: &mut Bits) -> SequenceHeader {
    let still = StillBuilder::default().temporal_unit();
    let (mut seq, _, _) = Av1Decoder::new().parse_frame(&still, 1).unwrap();
    seq.reduced_still_picture_header = true;
    (seq.frame_width_bits, seq.frame_height_bits) = (8, 8);
    // One side in four is tiny: a frame narrower than a block, a filter tap or a superblock.
    let mut side = || {
        let most = if g.below(4) == 0 { 9 } else { 200 };
        1 + g.below(most)
    };
    (seq.max_frame_width, seq.max_frame_height) = (side(), side());
    seq.use_128x128_superblock = g.flag();
    seq.enable_filter_intra = g.flag();
    seq.enable_intra_edge_filter = g.flag();
    seq.enable_superres = g.flag();
    seq.enable_cdef = g.flag();
    seq.enable_restoration = g.flag();
    seq.color.separate_uv_delta_q = g.flag();
    seq.color.bit_depth = [BitDepth::Eight, BitDepth::Ten, BitDepth::Twelve][g.below(3) as usize];
    seq.color.subsampling = [
        ChromaSubsampling::Cs420,
        ChromaSubsampling::Cs422,
        ChromaSubsampling::Cs444,
        ChromaSubsampling::Cs400,
    ][g.below(4) as usize];
    seq
}

/// The first frame header the decoder accepts from arbitrary bits; one frame in eight is made
/// lossless, which arbitrary bits almost never code.
fn frame(g: &mut Bits, seq: &SequenceHeader) -> FrameHeader {
    let mut fh = (0..10_000)
        .find_map(|_| {
            let bits = g.bytes(512);
            let fh = FrameHeader::parse(&mut BitReader::new(&bits), seq).ok()?;
            Av1Decoder::new().validate(seq, &fh, 2).ok()?;
            Some(fh)
        })
        .expect("arbitrary bits code an accepted frame header");
    if g.below(8) == 0 {
        fh.quant.base_q_idx = 0;
        (fh.quant.delta_q_y_dc, fh.quant.delta_q_u_dc) = (0, 0);
        (fh.quant.delta_q_u_ac, fh.quant.delta_q_v_dc) = (0, 0);
        fh.quant.delta_q_v_ac = 0;
        (fh.delta_q_present, fh.delta_lf_present) = (false, false);
        fh.segmentation = SegmentationParams::disabled();
        fh.lossless_array = [true; 8];
        fh.coded_lossless = true;
        fh.tx_mode = TxMode::Only4x4;
    }
    fh
}

/// Decodes one hostile frame, filters whatever its tiles left, and checks every sample's range.
/// Returns whether each tile decoded to its last superblock.
fn decode(seed: u32) -> bool {
    let mut g = Bits(seed);
    let seq = sequence(&mut g);
    let fh = frame(&mut g, &seq);
    let mut f = FrameDecoder::new(&seq, &fh).unwrap();
    let mut whole = true;
    for rows in fh.tile_info.mi_row_starts.windows(2) {
        for cols in fh.tile_info.mi_col_starts.windows(2) {
            let len = 1 << (4 + g.below(10));
            let data = g.bytes(len);
            let span = |w: &[u32]| (w[0] as usize, w[1] as usize);
            // A refused tile leaves the frame part-decoded. `decode` stops there; this goes on to
            // the filters, which must hold for that frame too.
            let refusal = f.decode_tile(&data, span(rows), span(cols)).err();
            whole &= refusal.is_none_or(|e| {
                e.static_message()
                    == Some("AV1 decode: tile data does not end in conformant trailing bits")
            });
        }
    }
    wrapup(&mut f, &fh);
    let size = (fh.upscaled_width as usize, fh.frame_height as usize);
    let max = (1u16 << seq.color.bit_depth.bits()) - 1;
    for (p, plane) in f
        .into_planes(size, seq.color.subsampling, |s| s)
        .iter()
        .enumerate()
    {
        let past = plane.iter().find(|&&s| s > max);
        assert_eq!(past, None, "seed {seed}: plane {p} leaves 0..={max}");
    }
    whole
}

#[test]
fn hostile_headers_and_tiles_never_panic_the_pixel_path() {
    let whole = (1..=160u32)
        .filter(|&n| decode(n.wrapping_mul(0x9E37_79B9)))
        .count();
    // The sweep means little if every tile is refused in its first superblock.
    assert!(whole >= 40, "only {whole} frames decoded to their end");
}

#[test]
fn every_directional_angle_reads_only_prepared_edge_samples() {
    // The bound behind `intra_pred::Edges`' unchecked index: over a flat 12-bit neighbourhood
    // every kernel (corner, edge filter, upsampling, blend) returns the level it is fed, so a read
    // past the `w + h` samples the edge preparation wrote finds a zero and moves the prediction,
    // and one past the buffer panics. Exhaustive over what a stream can code: AV1's 19 transform
    // shapes, V_PRED (1) to D67_PRED (8) at every angle delta, each edge-filter setting, and a
    // block whose above-right and below-left samples lie inside the frame or mostly past its edge.
    let level = 4095;
    let samples = vec![level; 256 * 256];
    let plane = PlaneRef {
        samples: &samples,
        stride: 256,
    };
    let shapes = (2..=6u32).flat_map(|w| (2..=6u32).map(move |h| (w, h)));
    for (log2w, log2h) in shapes.filter(|(w, h)| w.abs_diff(*h) <= 2) {
        for far in [255, 63 + (1 << log2w.min(log2h))] {
            let e = IntraEdges {
                x: 64,
                y: 64,
                log2w,
                log2h,
                have_left: true,
                have_above: true,
                have_above_right: true,
                have_below_left: true,
                max_x: far,
                max_y: far,
                bit_depth: 12,
            };
            for (mode, angle_delta) in (1..=8).flat_map(|m| (-3..=3).map(move |a| (m, a))) {
                for (edge_filter, smooth_neighbour) in [(false, false), (true, false), (true, true)]
                {
                    let m = IntraMode {
                        mode,
                        angle_delta,
                        edge_filter,
                        smooth_neighbour,
                        filter_intra: None,
                    };
                    let pred = predict_intra(plane, &e, &m);
                    assert!(
                        pred.iter().all(|&s| s == level),
                        "mode {mode} delta {angle_delta} at 2^{log2w}x2^{log2h}, \
                         filter {edge_filter} smooth {smooth_neighbour}"
                    );
                }
            }
        }
    }
}

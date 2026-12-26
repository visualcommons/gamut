//! What `transform_block` and `reset_block_context` do at the sample and context level, where a
//! decoded picture shows a defect only by chance (#1300).

use super::super::Av1Decoder;
use super::super::testutil::{BuilderColour, StillBuilder};
use super::*;

/// `BLOCK_16X16`.
const BLOCK_16X16: usize = 6;
/// `V_PRED`.
const V_PRED: u8 = 1;

/// The decoding state of a 72×72 4:2:0 frame: 18 MI cells a side, padded to 32.
fn frame() -> FrameDecoder {
    let still = StillBuilder {
        width: 72,
        height: 72,
        width_bits: 7,
        height_bits: 7,
        colour: BuilderColour::Yuv420,
        ..StillBuilder::default()
    }
    .temporal_unit();
    let (seq, fh, _) = Av1Decoder::new().parse_frame(&still, 1).unwrap();
    FrameDecoder::new(&seq, &fh).unwrap()
}

/// A skipped 16×16 `V_PRED` block at MI `(r, c)`, with the row above it available.
fn block(r: usize, c: usize) -> Block {
    Block {
        r,
        c,
        size: BLOCK_16X16,
        has_chroma: true,
        avail_u: true,
        avail_l: false,
        avail_u_chroma: true,
        avail_l_chroma: false,
        skip: true,
        segment: 0,
        lossless: false,
        y_mode: V_PRED,
        uv_mode: V_PRED,
        angle_y: 0,
        angle_uv: 0,
        cfl_alpha: [0; 2],
        filter_intra: None,
        palette_size: [0; 2],
        palette_colors: [[0; PALETTE_COLORS]; 3],
        color_map: Default::default(),
        color_map_stride: [0; 2],
        tx_size: TxSize::Tx16x16,
        luma_tx_type: TxType::DctDct,
        luma_extent: LumaExtent { max_w: 0, max_h: 0 },
    }
}

#[test]
fn a_block_past_the_right_edge_repeats_the_last_sample_inside_the_frame() {
    // §7.11.2.1 caps `AboveRow` at `maxX = ((MiCols * 4) >> subX) - 1`: 71 in luma, 35 in chroma.
    // The buffer holds samples past it, which an overhanging block above left there.
    for (plane, tx, first, last) in [(0, TxSize::Tx16x16, 64, 71), (1, TxSize::Tx8x8, 32, 35)] {
        let mut f = frame();
        let stride = f.strides[plane];
        for x in 0..stride {
            f.planes[plane][(first - 1) * stride + x] = x as u16;
        }
        let mut t = TileDecoder::new(&mut f, &[], (0, 18), (0, 18));
        t.transform_block(&mut block(16, 16), plane, (first, first), tx, (0, 0))
            .unwrap();
        let row = &f.planes[plane][first * stride..][first..first + tx.width()];
        let want: Vec<u16> = (first..first + tx.width())
            .map(|x| x.min(last) as u16)
            .collect();
        assert_eq!(row, want, "plane {plane}");
    }
}

#[test]
fn a_skipped_block_clears_the_contexts_it_covers_and_no_others() {
    // §5.11.5: a 16×16 block at MI (8, 4) covers four luma units a side and, at 4:2:0, two chroma
    // ones from (4, 2).
    let mut f = frame();
    let mut t = TileDecoder::new(&mut f, &[], (0, 18), (0, 18));
    let contexts = [
        &mut t.above_level,
        &mut t.above_dc,
        &mut t.left_level,
        &mut t.left_dc,
    ];
    for v in contexts.into_iter().flatten() {
        v.fill(1);
    }
    t.reset_block_context(&block(8, 4));
    let cleared = |v: &Vec<u8>| -> Vec<usize> { (0..v.len()).filter(|&i| v[i] == 0).collect() };
    for (plane, above, left) in [(0, 4..8, 8..12), (1, 2..4, 4..6), (2, 2..4, 4..6)] {
        let (above, left): (Vec<_>, Vec<_>) = (above.collect(), left.collect());
        assert_eq!(cleared(&t.above_level[plane]), above, "plane {plane}");
        assert_eq!(cleared(&t.above_dc[plane]), above, "plane {plane}");
        assert_eq!(cleared(&t.left_level[plane]), left, "plane {plane}");
        assert_eq!(cleared(&t.left_dc[plane]), left, "plane {plane}");
    }
}

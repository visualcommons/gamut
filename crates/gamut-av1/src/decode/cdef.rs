//! The CDEF process (§7.15): deringing the deblocked `CurrFrame` into `CdefFrame`.
//!
//! The walk over 8×8 blocks and the per-block decisions (§7.15, §7.15.1) are here; the direction
//! search (§7.15.2) and the filter (§7.15.1 steps 1–14, §7.15.3) are the encoder's, shared through
//! [`CdefPass`].

use super::header::CdefParams;
use super::tile::FrameDecoder;
use crate::filter::{CdefPass, CdefRegion, CdefStrengths};

/// The CDEF process (§7.15) over `f`'s `CurrFrame`, which it replaces with `CdefFrame`, returning
/// `CurrFrame` for loop restoration's stripe boundaries (§7.17.6).
///
/// Invoked for every frame, as §7.4 step 2 does. When `read_cdef` reads nothing (`enable_cdef`
/// clear) every `cdef_idx` stays 0 and `params` holds §5.9.19's all-zero strengths, under which
/// §7.15.3 leaves each sample unchanged — the spec's `-1` copy.
pub(super) fn cdef(f: &mut FrameDecoder, params: &CdefParams) -> [Vec<u16>; 3] {
    let regions = std::array::from_fn(|p| {
        let (sx, sy) = if p == 0 { (0, 0) } else { f.ss };
        CdefRegion {
            stride: f.strides[p],
            w: (f.mi_cols * 4) >> sx,
            h: (f.mi_rows * 4) >> sy,
        }
    });
    let mut out = f.planes.clone();
    let pass = CdefPass {
        input: &f.planes,
        regions,
        ss: f.ss,
        num_planes: f.num_planes,
        damping: params.damping as i32,
        bit_depth: f.bit_depth,
    };
    // `MiRows` and `MiCols` are even (§5.9.9), so every 8×8 block's four cells exist, and so do
    // its samples in each plane. A tap outside the block is read only inside its plane's region
    // (`CdefRegion`), which lies in the padded plane; `cdef_idx` is an `f(cdef_bits <= 3)`.
    for r in (0..f.mi_rows).step_by(2) {
        for c in (0..f.mi_cols).step_by(2) {
            // §7.15.1: a block whose four 4×4 cells all skip is left as copied.
            let skip = f.skip(r, c) && f.skip(r + 1, c) && f.skip(r, c + 1) && f.skip(r + 1, c + 1);
            if skip {
                continue;
            }
            let idx = f.cdef_idx(r, c);
            let strengths = CdefStrengths {
                y_pri: params.y_pri[idx],
                y_sec: params.y_sec[idx],
                uv_pri: params.uv_pri[idx],
                uv_sec: params.uv_sec[idx],
            };
            let at = (c * 4, r * 4);
            pass.filter_block(&mut out, at, pass.direction(at), strengths);
        }
    }
    std::mem::replace(&mut f.planes, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::Av1Decoder;
    use crate::decode::testutil::StillBuilder;

    /// A 64×64 4:4:4 frame of noise around mid-grey, which strong CDEF strengths visibly smooth.
    fn noisy() -> FrameDecoder {
        let still = StillBuilder::default().temporal_unit();
        let (seq, fh, _) = Av1Decoder::new().parse_frame(&still, 1).unwrap();
        let mut f = FrameDecoder::new(&seq, &fh).unwrap();
        let mut state = 0x1234_5678u32;
        for plane in &mut f.planes {
            for s in plane.iter_mut() {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                *s = 120 + (state >> 28) as u16;
            }
        }
        f
    }

    /// Whether the 8×8 luma block at MI `(r, c)` differs between `a` and `b`.
    fn block_differs(a: &FrameDecoder, b: &FrameDecoder, r: usize, c: usize) -> bool {
        let stride = a.strides[0];
        (0..8).any(|i| {
            let at = (r * 4 + i) * stride + c * 4;
            a.planes[0][at..at + 8] != b.planes[0][at..at + 8]
        })
    }

    #[test]
    fn a_block_is_skipped_only_when_all_four_cells_skip() {
        let before = noisy();
        let mut f = noisy();
        // Block (0, 0): all four cells skip. Blocks (0, 2), (2, 0) and (2, 2): three of four do,
        // each missing a different one of the cells below, right and below-right of the first.
        for (r, c) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            f.set_skip(r, c);
        }
        for (r, c) in [
            (0, 2),
            (0, 3),
            (1, 2),
            (2, 0),
            (2, 1),
            (3, 1),
            (2, 2),
            (3, 2),
            (3, 3),
        ] {
            f.set_skip(r, c);
        }
        let params = CdefParams {
            damping: 6,
            bits: 0,
            y_pri: [15; 8],
            y_sec: [4; 8],
            uv_pri: [15; 8],
            uv_sec: [4; 8],
        };
        cdef(&mut f, &params);
        assert!(!block_differs(&f, &before, 0, 0));
        assert!(block_differs(&f, &before, 0, 2));
        assert!(block_differs(&f, &before, 2, 0));
        assert!(block_differs(&f, &before, 2, 2));
        assert!(block_differs(&f, &before, 4, 4));
    }
}

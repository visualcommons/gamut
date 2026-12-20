//! The CDEF process (§7.15): deringing the deblocked `CurrFrame` into `CdefFrame`.
//!
//! The walk over 8×8 blocks and the per-block decisions (§7.15, §7.15.1) are here; the direction
//! search (§7.15.2) and the filter (§7.15.1 steps 1–14, §7.15.3) are the encoder's, shared through
//! [`CdefPass`].

use super::header::CdefParams;
use super::tile::FrameDecoder;
use crate::filter::{CdefPass, CdefRegion, CdefStrengths};

/// The CDEF process (§7.15) over `f`'s `CurrFrame`, which it replaces with `CdefFrame`.
///
/// Invoked for every frame, as §7.4 step 2 does. When `read_cdef` reads nothing (`enable_cdef`
/// clear) every `cdef_idx` stays 0 and `params` holds §5.9.19's all-zero strengths, under which
/// §7.15.3 leaves each sample unchanged — the spec's `-1` copy.
pub(super) fn cdef(f: &mut FrameDecoder, params: &CdefParams) {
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
    // `MiRows` and `MiCols` are even (§5.9.9), so every 8×8 block's four cells exist.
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
    f.planes = out;
}

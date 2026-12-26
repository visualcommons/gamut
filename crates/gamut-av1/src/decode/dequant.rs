//! The frame's quantizer parameters as §7.12.3's dequantization reads them per plane: the `DeltaQ*`
//! offsets and the quantizer-matrix level (`SegQMLevel`, §5.9.2). The matrices themselves are
//! [`crate::quant::matrix`]'s, which the encoder shares.

use super::header::QuantizationParams;
use crate::quant::matrix::NO_MATRIX;

/// Each plane's `DeltaQ*` pair, `[dc, ac]`. Luma codes no AC delta.
pub(super) fn plane_delta_q(q: &QuantizationParams) -> [[i32; 2]; 3] {
    [
        [q.delta_q_y_dc, 0],
        [q.delta_q_u_dc, q.delta_q_u_ac],
        [q.delta_q_v_dc, q.delta_q_v_ac],
    ]
}

/// `SegQMLevel[ plane ]` (§5.9.2) of the frame's lossy segments: `qm_y`, `qm_u` and `qm_v`, or
/// [`NO_MATRIX`] without `using_qmatrix`. A lossless segment's level is always 15, which its
/// separate reconstruction path stands for.
pub(super) fn plane_qm_level(q: &QuantizationParams) -> [u8; 3] {
    if q.using_qmatrix {
        q.qm
    } else {
        [NO_MATRIX; 3]
    }
}

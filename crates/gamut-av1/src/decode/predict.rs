//! Intra prediction as the decoder names it: the crate-wide predictors of [`crate::intra_pred`],
//! plus the chroma mode number that only the decoder's mode dispatch reads.

pub(super) use crate::intra_pred::{
    DC_PRED, IntraEdges, IntraMode, LumaExtent, PlaneRef, chroma_from_luma, is_directional,
    is_smooth, predict_intra,
};

/// `UV_CFL_PRED` (§6.10.22), the chroma-only mode. It predicts as [`DC_PRED`] and then adds
/// [`chroma_from_luma`]'s term, so the predictors themselves never see it.
pub(super) const UV_CFL_PRED: u8 = 13;

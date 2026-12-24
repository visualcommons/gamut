//! The upscaling process (§7.16): superres's horizontal upscale of a decoded frame from
//! `FrameWidth` to `UpscaledWidth`.
//!
//! The per-row filter is the encoder's, [`crate::filter::superres_upscale_plane`], which already
//! transcribes §7.16 for its own reconstruction.

use super::header::FrameHeader;
use super::restoration::plane_extent;
use super::tile::FrameDecoder;
use crate::filter::superres_upscale_plane;

/// The upscaling process (§7.16) of `planes`, a frame laid out as `f`'s `CurrFrame`: each plane
/// at `Round2(UpscaledWidth, subX) × Round2(FrameHeight, subY)`, which is its row stride.
///
/// A tap left of column 0 or right of the plane's `MiCols` extent (§7.16's `maxX`) replicates
/// the edge column, so the decoded samples past `FrameWidth` up to the MI grid are read.
///
/// Every width is at most 2¹⁶ and `SuperresDenom` at most 16, so the 1/2¹⁴-sample positions stay
/// under 2³¹ and `down` is at least 1; `FrameDecoder::new` has checked that the upscaled planes
/// can be allocated.
pub(super) fn upscale(
    f: &FrameDecoder,
    planes: &[Vec<u16>; 3],
    frame: &FrameHeader,
) -> ([Vec<u16>; 3], [usize; 3]) {
    let mut out: [Vec<u16>; 3] = Default::default();
    let mut strides = [0; 3];
    for p in 0..f.num_planes {
        let (sx, sy) = if p == 0 { (0, 0) } else { f.ss };
        let down = plane_extent(frame.frame_width as usize, sx);
        let up = plane_extent(frame.upscaled_width as usize, sx);
        let height = plane_extent(frame.frame_height as usize, sy);
        let cols = (f.mi_cols >> sx) * 4;
        out[p] = superres_upscale_plane(
            &planes[p],
            (f.strides[p], cols),
            down,
            up,
            height,
            f.bit_depth,
        );
        strides[p] = up;
    }
    (out, strides)
}

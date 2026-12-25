//! Row and column interleaving (`RowInterleaveFactor` 50975, `ColumnInterleaveFactor` 52547): the
//! factors, and putting a field-concatenated image back in pixel order.

use gamut_core::{Error, Result};

use super::TrackedIfd;

/// Reads a `RowInterleaveFactor`/`ColumnInterleaveFactor` tag, validating it against the image
/// extent (the SDK rejects factors of 0 or beyond the axis length).
pub(super) fn interleave_factor(ifd: &TrackedIfd, tag: u16, limit: usize) -> Result<usize> {
    match ifd.get_u32(tag) {
        None => Ok(1),
        Some(f) => {
            let f = f as usize;
            if f == 0 || f > limit {
                return Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "DNG: interleave factor out of valid range",
                ));
            }
            Ok(f)
        }
    }
}

/// Re-interleaves a stored field-concatenated image into logical pixel order (the decode
/// direction of the SDK's `Interleave2D`).
///
/// With factors `(rf, cf)`, the stored image stacks `rf` row fields (field `i` holds logical
/// rows `r` with `r % rf == i`) and, within each, `cf` column fields likewise; field `i` gets
/// `len / factor` rows/columns, with the first `len % factor` fields one longer. The logical
/// pixel `(r, c)` therefore lives at stored row `offset(r % rf) + r / rf`, column
/// `offset(c % cf) + c / cf`.
///
/// `samples` is exactly `width × height × spp` long — the strip path checks it, the tile path
/// assembles exactly that — and the field offsets map `0..height` and `0..width` onto themselves,
/// so every index below is inside both buffers.
pub(super) fn deinterleave(
    samples: &[u16],
    width: usize,
    height: usize,
    spp: usize,
    row_factor: usize,
    col_factor: usize,
) -> Vec<u16> {
    let field_offset = |index: usize, len: usize, factor: usize| -> usize {
        index * (len / factor) + index.min(len % factor)
    };
    let mut out = vec![0u16; samples.len()];
    for r in 0..height {
        let src_r = field_offset(r % row_factor, height, row_factor) + r / row_factor;
        for c in 0..width {
            let src_c = field_offset(c % col_factor, width, col_factor) + c / col_factor;
            let src = (src_r * width + src_c) * spp;
            let dst = (r * width + c) * spp;
            out[dst..dst + spp].copy_from_slice(&samples[src..src + spp]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use gamut_ifd::{Ifd, Value};

    use super::*;
    use crate::tags;

    /// Hand-computed golden for the SDK's `Interleave2D` decode mapping: fields are concatenated
    /// in storage, with the first `len % factor` fields one row/column longer.
    #[test]
    fn deinterleave_reassembles_fields_row_major() {
        // 4x4, both factors 2: stored rows are [row-field 0 | row-field 1], each with column
        // fields likewise. The stored image below maps back to the logical 0..16 raster.
        let stored = [
            0u16, 2, 1, 3, //
            8, 10, 9, 11, //
            4, 6, 5, 7, //
            12, 14, 13, 15,
        ];
        let logical: Vec<u16> = (0..16).collect();
        assert_eq!(deinterleave(&stored, 4, 4, 1, 2, 2), logical);

        // Uneven split: width 3, column factor 2 — field 0 gets two columns, field 1 one.
        assert_eq!(deinterleave(&[10, 30, 20], 3, 1, 1, 1, 2), vec![10, 20, 30]);

        // Factor 1 on both axes is the identity.
        assert_eq!(deinterleave(&[1, 2, 3, 4], 2, 2, 1, 1, 1), vec![1, 2, 3, 4]);
    }

    #[test]
    fn interleave_factor_validates_range() {
        let mut ifd = Ifd::new();
        assert_eq!(
            interleave_factor(&TrackedIfd::new(&ifd), tags::ROW_INTERLEAVE_FACTOR, 8).unwrap(),
            1
        );
        ifd.set(tags::ROW_INTERLEAVE_FACTOR, Value::Short(vec![2]));
        assert_eq!(
            interleave_factor(&TrackedIfd::new(&ifd), tags::ROW_INTERLEAVE_FACTOR, 8).unwrap(),
            2
        );
        ifd.set(tags::ROW_INTERLEAVE_FACTOR, Value::Short(vec![0]));
        assert!(interleave_factor(&TrackedIfd::new(&ifd), tags::ROW_INTERLEAVE_FACTOR, 8).is_err());
        ifd.set(tags::ROW_INTERLEAVE_FACTOR, Value::Short(vec![9]));
        assert!(interleave_factor(&TrackedIfd::new(&ifd), tags::ROW_INTERLEAVE_FACTOR, 8).is_err());
    }
}

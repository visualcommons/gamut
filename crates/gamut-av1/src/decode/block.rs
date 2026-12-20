//! Block-size and transform-size tables the tile syntax reads (§9.3), keyed the spec's way.
//!
//! A block size is its `BLOCK_*` index (`BLOCK_4X4 = 0` … `BLOCK_64X16 = 21`), not its dimensions,
//! because the syntax compares indices: `MiSize >= BLOCK_8X8` holds for `BLOCK_4X16` and
//! `BLOCK_16X4` (indices 16 and 17) although neither is 8 samples on both sides.

use crate::tile::max_tx_size_rect;
use crate::transform::TxSize;

/// `BLOCK_4X4`.
pub(super) const BLOCK_4X4: usize = 0;
/// `BLOCK_8X8`.
pub(super) const BLOCK_8X8: usize = 3;
/// `BLOCK_64X64`, the smaller superblock size.
pub(super) const BLOCK_64X64: usize = 12;
/// `BLOCK_128X128`, the superblock size under `use_128x128_superblock`.
pub(super) const BLOCK_128X128: usize = 15;

/// `Num_4x4_Blocks_Wide[BLOCK_SIZES]`.
const NUM_4X4_WIDE: [usize; 22] = [
    1, 1, 2, 2, 2, 4, 4, 4, 8, 8, 8, 16, 16, 16, 32, 32, 1, 4, 2, 8, 4, 16,
];
/// `Num_4x4_Blocks_High[BLOCK_SIZES]`.
const NUM_4X4_HIGH: [usize; 22] = [
    1, 2, 1, 2, 4, 2, 4, 8, 4, 8, 16, 8, 16, 32, 16, 32, 4, 1, 8, 2, 16, 4,
];
/// `Max_Tx_Depth[BLOCK_SIZES]` (§5.11.15).
const MAX_TX_DEPTH: [usize; 22] = [
    0, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 4, 4, 4, 4, 2, 2, 3, 3, 4, 4,
];

/// `Num_4x4_Blocks_Wide[bsize]`.
pub(super) const fn w4(bsize: usize) -> usize {
    NUM_4X4_WIDE[bsize]
}

/// `Num_4x4_Blocks_High[bsize]`.
pub(super) const fn h4(bsize: usize) -> usize {
    NUM_4X4_HIGH[bsize]
}

/// `Mi_Width_Log2[bsize]`.
pub(super) const fn mi_width_log2(bsize: usize) -> usize {
    NUM_4X4_WIDE[bsize].trailing_zeros() as usize
}

/// `Mi_Height_Log2[bsize]`.
pub(super) const fn mi_height_log2(bsize: usize) -> usize {
    NUM_4X4_HIGH[bsize].trailing_zeros() as usize
}

/// `Max_Tx_Depth[bsize]`.
pub(super) const fn max_tx_depth(bsize: usize) -> usize {
    MAX_TX_DEPTH[bsize]
}

/// The `BLOCK_*` index of a `w4 × h4` (4×4-unit) block, `None` for a shape AV1 has no block for.
pub(super) fn block_of(w4: usize, h4: usize) -> Option<usize> {
    (0..22).find(|&b| NUM_4X4_WIDE[b] == w4 && NUM_4X4_HIGH[b] == h4)
}

/// `Max_Tx_Size_Rect[bsize]`: the transform matching the block, each side capped at 64.
pub(super) fn max_tx_size(bsize: usize) -> TxSize {
    max_tx_size_rect(4 * w4(bsize), 4 * h4(bsize))
}

/// `Split_Tx_Size[txSz]`: a square transform halves both sides, a rectangular one its longer side.
pub(super) fn split_tx_size(tx: TxSize) -> TxSize {
    let (w, h) = (tx.width(), tx.height());
    let (w, h) = match w.cmp(&h) {
        std::cmp::Ordering::Equal => ((w / 2).max(4), (h / 2).max(4)),
        std::cmp::Ordering::Greater => (w / 2, h),
        std::cmp::Ordering::Less => (w, h / 2),
    };
    max_tx_size_rect(w, h)
}

/// `Tx_Size_Sqr[txSz]` as a `TX_4X4`-based index: `log2` of the shorter side, less 2.
pub(super) fn tx_size_sqr(tx: TxSize) -> usize {
    (tx.log2_width().min(tx.log2_height()) - 2) as usize
}

/// `Tx_Size_Sqr_Up[txSz]` as a `TX_4X4`-based index: `log2` of the longer side, less 2.
pub(super) fn tx_size_sqr_up(tx: TxSize) -> usize {
    (tx.log2_width().max(tx.log2_height()) - 2) as usize
}

/// The partition types (§6.10.4), in symbol order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Partition {
    None,
    Horz,
    Vert,
    Split,
    HorzA,
    HorzB,
    VertA,
    VertB,
    Horz4,
    Vert4,
}

impl Partition {
    /// The partition a decoded `partition` symbol names.
    pub(super) const fn from_symbol(symbol: usize) -> Self {
        match symbol {
            0 => Self::None,
            1 => Self::Horz,
            2 => Self::Vert,
            3 => Self::Split,
            4 => Self::HorzA,
            5 => Self::HorzB,
            6 => Self::VertA,
            7 => Self::VertB,
            8 => Self::Horz4,
            _ => Self::Vert4,
        }
    }

    /// `Partition_Subsize[partition][bSize]` for a square `bsize`, `None` for `BLOCK_INVALID`.
    pub(super) fn subsize(self, bsize: usize) -> Option<usize> {
        let n = w4(bsize);
        let (w, h) = match self {
            Self::None => (n, n),
            Self::Horz | Self::HorzA | Self::HorzB => (n, n / 2),
            Self::Vert | Self::VertA | Self::VertB => (n / 2, n),
            Self::Split => (n / 2, n / 2),
            Self::Horz4 => (n, n / 4),
            Self::Vert4 => (n / 4, n),
        };
        block_of(w, h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_indices_follow_the_spec_order() {
        assert_eq!(block_of(1, 1), Some(BLOCK_4X4));
        assert_eq!(block_of(2, 2), Some(BLOCK_8X8));
        assert_eq!(block_of(16, 16), Some(BLOCK_64X64));
        assert_eq!(block_of(1, 4), Some(16));
        assert_eq!(block_of(16, 4), Some(21));
        assert_eq!(block_of(1, 8), None);
        assert_eq!((mi_width_log2(21), mi_height_log2(21)), (4, 2));
    }

    #[test]
    fn partition_subsizes_match_the_spec_table() {
        // BLOCK_8X8: HORZ is 8x4, SPLIT 4x4; the 4-way splits would be 8x2 / 2x8, BLOCK_INVALID.
        assert_eq!(Partition::Horz.subsize(BLOCK_8X8), block_of(2, 1));
        assert_eq!(Partition::Split.subsize(BLOCK_8X8), Some(BLOCK_4X4));
        assert_eq!(Partition::Horz4.subsize(BLOCK_8X8), None);
        // BLOCK_64X64: HORZ_A's subsize is the 64x32 half, VERT_4 is 16x64.
        assert_eq!(Partition::HorzA.subsize(BLOCK_64X64), Some(11));
        assert_eq!(Partition::Vert4.subsize(BLOCK_64X64), Some(20));
        assert_eq!(Partition::from_symbol(9), Partition::Vert4);
        assert_eq!(Partition::from_symbol(5), Partition::HorzB);
    }

    #[test]
    fn transform_splits_halve_the_longer_side() {
        assert_eq!(split_tx_size(TxSize::Tx64x64), TxSize::Tx32x32);
        assert_eq!(split_tx_size(TxSize::Tx8x8), TxSize::Tx4x4);
        assert_eq!(split_tx_size(TxSize::Tx4x4), TxSize::Tx4x4);
        assert_eq!(split_tx_size(TxSize::Tx16x4), TxSize::Tx8x4);
        assert_eq!(split_tx_size(TxSize::Tx16x64), TxSize::Tx16x32);
        assert_eq!(split_tx_size(TxSize::Tx4x8), TxSize::Tx4x4);
    }

    #[test]
    fn max_tx_depth_counts_the_splits_to_four_by_four() {
        // Max_Tx_Depth is the number of Split_Tx_Size steps from Max_Tx_Size_Rect to TX_4X4.
        for bsize in 0..22 {
            let mut tx = max_tx_size(bsize);
            let mut depth = 0;
            while tx != TxSize::Tx4x4 {
                tx = split_tx_size(tx);
                depth += 1;
            }
            assert_eq!(depth, max_tx_depth(bsize), "bsize {bsize}");
        }
    }

    #[test]
    fn square_classes_take_the_shorter_and_longer_side() {
        assert_eq!(
            (tx_size_sqr(TxSize::Tx4x16), tx_size_sqr_up(TxSize::Tx4x16)),
            (0, 2)
        );
        assert_eq!(
            (
                tx_size_sqr(TxSize::Tx64x64),
                tx_size_sqr_up(TxSize::Tx64x64)
            ),
            (4, 4)
        );
    }
}

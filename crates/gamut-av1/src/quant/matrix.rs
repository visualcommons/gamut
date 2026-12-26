//! The `Quantizer_Matrix` weights (§9.5) that scale each coefficient's quantizer step in §7.12.3's
//! dequantization. The decoder reads one weight at a time; the encoder, which dequantizes the same
//! block many times over while it searches, reads whole matrices from a [`FrameMatrices`].

use std::cmp::Ordering;

use crate::transform::{TxSize, TxType};

/// The matrix level that selects no matrix (`SegQMLevel = 15`): one past the last level [`MATRICES`] holds.
#[cfg(any(test, feature = "decode"))]
pub(crate) const NO_MATRIX: u8 = 15;

/// The entries of a symmetric 32×32 matrix's lower triangle, diagonal included.
const TRIANGLE: usize = 528;

/// The bytes of one level's matrices for luma or for chroma: the triangle, then the 32×16 matrix.
const MATRIX_BYTES: usize = 1040;

/// The fundamental matrices of `Quantizer_Matrix` (§9.5.3), for each level `0..15` luma then
/// chroma: the lower triangle of the 32×32 matrix, row by row, then the 32×16 matrix (32 wide),
/// row by row.
///
/// The spec prints 3,344 weights for each, one matrix per transform size, but only these 1,040 are
/// independent: the 32×32 matrix is symmetric, the 16×32 one is the 32×16 one transposed, and
/// §9.5.2 subsamples every smaller size from the fundamental matrix of its shape. Extracted
/// programmatically from the vendored spec, and checked entry by entry by the unit tests.
static MATRICES: &[u8; 31_200] = include_bytes!("quantizer_matrix.bin");

/// The quantizer matrix of one transform block.
#[derive(Debug, Clone, Copy)]
pub(crate) struct QuantizerMatrix {
    /// Its level and plane type's entry in [`MATRICES`].
    weights: &'static [u8; MATRIX_BYTES],
    /// `tw` and `th` (§7.12.3): the coded coefficients' width and height, at most 32.
    size: (usize, usize),
}

impl QuantizerMatrix {
    /// The matrix §7.12.3 step b applies to a `tx`-sized block of `plane` at `level`, or `None`
    /// when it applies none: at level 15, and to every transform type from `IDTX` on (the
    /// identity and one-dimensional ones).
    pub(crate) fn new(level: u8, plane: usize, tx: TxSize, tx_type: TxType) -> Option<Self> {
        if !tx_type.takes_matrix() {
            return None;
        }
        let set = 2 * usize::from(level) + usize::from(plane > 0);
        // Level 15 is past the last matrix.
        let weights = MATRICES.as_chunks::<MATRIX_BYTES>().0.get(set)?;
        let size = (tx.width().min(32), tx.height().min(32));
        Some(Self { weights, size })
    }

    /// `Quantizer_Matrix[ level ][ plane > 0 ][ Qm_Offset[ txSz ] + i * tw + j ]`: the weight of
    /// the coefficient in row `i`, column `j`, where 32 is one.
    ///
    /// Inside the level's [`MATRIX_BYTES`]: `i < th` and `j < tw`, so `subsample` keeps each
    /// position inside its fundamental matrix, whose last entry is 527 (the triangle) or 1039.
    fn weight(self, i: usize, j: usize) -> u8 {
        let (tw, th) = self.size;
        let at = match tw.cmp(&th) {
            Ordering::Equal => {
                let (i, j) = (subsample(32, th, i), subsample(32, tw, j));
                let (row, col) = (i.max(j), i.min(j));
                row * (row + 1) / 2 + col
            }
            Ordering::Greater => wide_index(subsample(16, th, i), subsample(32, tw, j)),
            Ordering::Less => wide_index(subsample(16, tw, j), subsample(32, th, i)),
        };
        self.weights[at]
    }

    /// `q2` (§7.12.3 step b): the step `q` of the coefficient in row `i`, column `j`, weighted.
    #[cfg(any(test, feature = "decode"))]
    pub(crate) fn scale(self, q: i32, (i, j): (usize, usize)) -> i32 {
        weighted_step(q, self.weight(i, j))
    }

    /// Every weight, row by row.
    fn weights(self) -> Vec<u8> {
        let (tw, th) = self.size;
        (0..th)
            .flat_map(|i| (0..tw).map(move |j| self.weight(i, j)))
            .collect()
    }
}

/// Every matrix a frame's transform blocks can take, expanded to one weight per coded coefficient.
///
/// Reading a weight out of [`MATRICES`] costs an index computation, which the encoder would repeat
/// for every coefficient of every candidate it reconstructs. A frame has one level per plane, so
/// its matrices are at most 3 × 5,392 bytes, built once.
#[derive(Debug, Clone)]
pub(crate) struct FrameMatrices {
    /// Per plane, the row-major weights of each [`TxSize`] in `TX_SIZES_ALL` order.
    planes: [[Vec<u8>; 19]; 3],
}

impl FrameMatrices {
    /// The matrices of a frame whose planes are at the levels `qm` (`qm_y`, `qm_u`, `qm_v`). A
    /// plane at [`NO_MATRIX`] has none.
    pub(crate) fn new(qm: [u8; 3]) -> Self {
        Self {
            planes: std::array::from_fn(|plane| {
                TxSize::ALL.map(|tx| {
                    QuantizerMatrix::new(qm[plane], plane, tx, TxType::DctDct)
                        .map_or_else(Vec::new, QuantizerMatrix::weights)
                })
            }),
        }
    }

    /// The weights of a `tx`-sized, `tx_type` block's coded coefficients (at most 32×32), row by
    /// row, or `None` where §7.12.3 step b applies no matrix.
    pub(crate) fn weights(&self, plane: usize, tx: TxSize, tx_type: TxType) -> Option<&[u8]> {
        let weights = &self.planes[plane][tx as usize];
        (tx_type.takes_matrix() && !weights.is_empty()).then_some(weights)
    }
}

/// `q2` (§7.12.3 step b): the step `q` scaled by a matrix weight, where 32 is one.
pub(crate) fn weighted_step(q: i32, weight: u8) -> i32 {
    (q * i32::from(weight) + 16) >> 5
}

/// Where the 32×16 matrix's row `row`, column `col` lies in a level's weights.
fn wide_index(row: usize, col: usize) -> usize {
    TRIANGLE + row * 32 + col
}

/// The position along a `full`-long side of a fundamental matrix that §9.5.2 samples for position
/// `k` of a `len`-long side: every `ratio`-th entry from the phase `(ratio + 1) / 2 - 1`.
fn subsample(full: usize, len: usize, k: usize) -> usize {
    let ratio = full / len;
    ratio * k + ratio.div_ceil(2) - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Quantizer_Matrix[ level ][ plane > 0 ]` for `tx`, row by row.
    fn matrix(level: u8, plane: usize, tx: TxSize) -> Vec<i32> {
        let m = QuantizerMatrix::new(level, plane, tx, TxType::DctDct).expect("a matrix");
        m.weights().into_iter().map(i32::from).collect()
    }

    #[test]
    fn the_first_luma_matrices_are_the_specs() {
        // §9.5.3, the first entries of level 0's luma tables.
        assert_eq!(
            matrix(0, 0, TxSize::Tx4x4),
            [
                32, 43, 73, 97, 43, 67, 94, 110, 73, 94, 137, 150, 97, 110, 150, 200
            ]
        );
        assert_eq!(
            matrix(0, 0, TxSize::Tx8x8)[..16],
            [
                32, 32, 38, 51, 68, 84, 95, 109, 32, 35, 40, 49, 63, 76, 89, 102
            ]
        );
        assert_eq!(
            matrix(0, 0, TxSize::Tx4x8),
            [
                32, 42, 75, 91, 33, 42, 69, 86, 37, 58, 84, 91, 49, 71, 103, 110, 65, 84, 125, 128,
                80, 97, 142, 152, 91, 100, 145, 178, 104, 112, 146, 190
            ]
        );
        assert_eq!(
            matrix(0, 0, TxSize::Tx8x4),
            [
                32, 33, 37, 49, 65, 80, 91, 104, 42, 42, 58, 71, 84, 97, 100, 112, 75, 69, 84, 103,
                125, 142, 145, 146, 91, 86, 91, 110, 128, 152, 178, 190
            ]
        );
    }

    #[test]
    fn every_weight_equals_libaoms() {
        // libaom's `iwt_matrix_ref` is the spec's `Quantizer_Matrix` with each rectangular matrix
        // transposed (libaom stores coefficients column by column). It is `static` in C, so it is
        // read from the vendored source the oracle is built from.
        let source = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../third_party/aom/av1/common/quant_common.c"
        ))
        .expect("libaom's source: run `mise run fetch-av1-oracles`");
        let name = "iwt_matrix_ref[NUM_QM_LEVELS - 1][2][QM_TOTAL_SIZE] = {";
        let table = source.split_once(name).expect("the table").1;
        let table = table.split_once("};").expect("its end").0;
        let mut libaom = table
            .lines()
            .filter(|line| !line.contains("/*"))
            .flat_map(|line| line.split(|c: char| !c.is_ascii_digit()))
            .filter_map(|entry| entry.parse::<i32>().ok());
        // The sizes with a matrix of their own, in TX_SIZES_ALL order: a 64-point side takes the
        // 32-point matrix.
        use TxSize::*;
        let own = [
            Tx4x4, Tx8x8, Tx16x16, Tx32x32, Tx4x8, Tx8x4, Tx8x16, Tx16x8, Tx16x32, Tx32x16, Tx4x16,
            Tx16x4, Tx8x32, Tx32x8,
        ];
        for level in 0..NO_MATRIX {
            for plane in 0..2 {
                for tx in own {
                    let (tw, th) = (tx.width(), tx.height());
                    let ours = matrix(level, plane, tx);
                    let theirs: Vec<i32> = libaom.by_ref().take(tw * th).collect();
                    let transposed: Vec<i32> = (0..tw)
                        .flat_map(|j| (0..th).map(move |i| i * tw + j))
                        .map(|at| ours[at])
                        .collect();
                    assert_eq!(transposed, theirs, "level {level} plane {plane} {tx:?}");
                }
            }
        }
        assert_eq!(libaom.next(), None);
    }

    #[test]
    fn a_64_point_transform_takes_the_32_point_matrix() {
        // Qm_Offset (§9.5.3) gives these pairs one offset.
        for (tx, shared) in [
            (TxSize::Tx64x64, TxSize::Tx32x32),
            (TxSize::Tx32x64, TxSize::Tx32x32),
            (TxSize::Tx64x32, TxSize::Tx32x32),
            (TxSize::Tx16x64, TxSize::Tx16x32),
            (TxSize::Tx64x16, TxSize::Tx32x16),
        ] {
            assert_eq!(matrix(7, 1, tx), matrix(7, 1, shared), "{tx:?}");
        }
    }

    #[test]
    fn both_chroma_planes_take_the_chroma_matrix() {
        let tx = TxSize::Tx8x8;
        assert_eq!(matrix(3, 2, tx), matrix(3, 1, tx));
        assert_ne!(matrix(3, 1, tx), matrix(3, 0, tx));
    }

    #[test]
    fn a_frames_matrices_are_each_planes_at_its_own_level() {
        let frame = FrameMatrices::new([2, 8, NO_MATRIX]);
        for (index, tx) in TxSize::ALL.into_iter().enumerate() {
            assert_eq!(tx as usize, index);
            for (plane, level) in [(0, 2), (1, 8)] {
                let weights = frame.weights(plane, tx, TxType::AdstDct).unwrap();
                let weights: Vec<i32> = weights.iter().map(|&w| i32::from(w)).collect();
                assert_eq!(weights, matrix(level, plane, tx), "{tx:?}, plane {plane}");
            }
            assert_eq!(frame.weights(0, tx, TxType::Idtx), None);
            assert_eq!(frame.weights(2, tx, TxType::DctDct), None);
        }
    }

    #[test]
    fn only_two_dimensional_transforms_below_level_15_take_a_matrix() {
        let has = |level, tx_type| QuantizerMatrix::new(level, 2, TxSize::Tx4x4, tx_type).is_some();
        for tx_type in [TxType::DctDct, TxType::AdstAdst, TxType::FlipadstAdst] {
            assert!(has(14, tx_type), "{tx_type:?}");
            assert!(!has(15, tx_type), "{tx_type:?} at level 15");
        }
        for tx_type in [TxType::Idtx, TxType::VDct, TxType::HDct] {
            assert!(!has(0, tx_type), "{tx_type:?}");
        }
    }

    #[test]
    fn a_step_scales_by_its_weight_over_32_rounding_half_up() {
        // Level 0's luma 4×4 weights 32, 43 and 67: 43 * 8 / 32 = 10.75, 67 * 8 / 32 = 16.75 and
        // 43 * 16 / 32 = 21.5.
        let m = QuantizerMatrix::new(0, 0, TxSize::Tx4x4, TxType::DctDct).expect("a matrix");
        assert_eq!(m.scale(21387, (0, 0)), 21387);
        assert_eq!(m.scale(8, (0, 1)), 11);
        assert_eq!(m.scale(8, (1, 1)), 17);
        assert_eq!(m.scale(16, (0, 1)), 22);
        assert_eq!(m.scale(4, (0, 1)), 5);
    }
}

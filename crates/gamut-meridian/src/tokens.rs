//! High-frequency coefficients as symbols in contexts (ISO/IEC 18181-1, I.4).
//!
//! The context tables are the format's; they are taken from libjxl v0.13.0, `lib/jxl/ac_context.h`.

use gamut_bitstream::jxl::Symbol;

use crate::xyb::BLOCK;

/// The coefficients of one block, quantised, in the order X, Y and B.
pub type Block = [[i32; BLOCK * BLOCK]; 3];

/// How many block contexts the default map has.
const BLOCK_CONTEXTS: usize = 15;
/// The contexts of a block's number of non-zero coefficients, for each block context.
const COUNT_CONTEXTS: usize = 37;
/// The contexts of a coefficient, for each block context.
const COEFFICIENT_CONTEXTS: usize = 458;
/// All contexts.
pub const CONTEXTS: usize = BLOCK_CONTEXTS * (COUNT_CONTEXTS + COEFFICIENT_CONTEXTS);

/// The channels in coding order, each with the default map's context for an 8 × 8 transform.
const CHANNELS: [(usize, usize); 3] = [(1, 0), (0, 7), (2, 7)];

/// The count a block is predicted to have where it has no neighbour before it.
const DEFAULT_COUNT: usize = 32;

/// The part of a coefficient's context its place in the scan gives, by place less 1.
const PLACE: [u8; 63] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 15, 16, 16, 17, 17, 18, 18, 19, 19, 20,
    20, 21, 21, 22, 22, 23, 23, 23, 23, 24, 24, 24, 24, 25, 25, 25, 25, 26, 26, 26, 26, 27, 27, 27,
    27, 28, 28, 28, 28, 29, 29, 29, 29, 30, 30, 30, 30,
];

/// The part the number of non-zero coefficients still to come gives.
const fn remaining(count: usize) -> usize {
    match count {
        0 | 1 => 0,
        2 => 31,
        3 | 4 => 62,
        5..=8 => 93,
        9..=12 => 123,
        13..=20 => 152,
        21..=32 => 180,
        _ => 206,
    }
}

/// The indices of a block's coefficients in the order they are coded: diagonals from the lowest
/// frequency, turning back at each end.
pub fn scan() -> [usize; BLOCK * BLOCK] {
    let mut order = core::array::from_fn(|i| i);
    order.sort_by_key(|&i| {
        let (y, x) = (i / BLOCK, i % BLOCK);
        let diagonal = x + y;
        (diagonal, if diagonal % 2 == 0 { x } else { y })
    });
    order
}

/// Maps signed to unsigned so that small magnitudes stay small.
const fn zigzag(value: i32) -> u32 {
    ((value << 1) ^ (value >> 31)) as u32
}

/// The symbols of one group: `blocks` row by row, `columns` to a row.
pub fn group(blocks: &[Block], columns: usize, mut emit: impl FnMut(Symbol)) {
    let order = scan();
    // The counts of the row above and, up to the current block, of its own row.
    let mut above: Option<Vec<[usize; 3]>> = None;
    for row in blocks.chunks(columns) {
        let mut counts: Vec<[usize; 3]> = Vec::with_capacity(columns);
        for (x, block) in row.iter().enumerate() {
            let mut count = [0; 3];
            for (c, context) in CHANNELS {
                let coefficients = order[1..].iter().map(|&i| block[c][i]);
                count[c] = coefficients.clone().filter(|&v| v != 0).count();
                let north = above.as_ref().map(|row| row[x][c]);
                let predicted = match (north, counts.last().map(|west| west[c])) {
                    (None, None) => DEFAULT_COUNT,
                    (Some(count), None) | (None, Some(count)) => count,
                    (Some(north), Some(west)) => (north + west).div_ceil(2),
                };
                emit(Symbol {
                    context: count_context(predicted) * BLOCK_CONTEXTS + context,
                    value: count[c] as u32,
                });
                let first = BLOCK_CONTEXTS * COUNT_CONTEXTS + context * COEFFICIENT_CONTEXTS;
                let mut left = count[c];
                // Whether the coefficient before was not zero; for the first, whether few are.
                let mut previous = left <= 4;
                for (coefficient, place) in coefficients.zip(PLACE) {
                    if left == 0 {
                        break;
                    }
                    let pair = remaining(left) + usize::from(place);
                    emit(Symbol {
                        context: first + 2 * pair + usize::from(previous),
                        value: zigzag(coefficient),
                    });
                    previous = coefficient != 0;
                    left -= usize::from(previous);
                }
            }
            counts.push(count);
        }
        above = Some(counts);
    }
}

/// The context of a count, from the one predicted.
const fn count_context(predicted: usize) -> usize {
    match predicted {
        0..=7 => predicted,
        _ => 4 + predicted / 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scan_starts_along_the_first_row_and_turns_back() {
        let scan = scan();
        // libjxl's natural order: down the second diagonal from (1, 0), and up the third.
        assert_eq!(scan[..10], [0, 1, 8, 16, 9, 2, 3, 10, 17, 24]);
        assert_eq!(scan[62..], [62, 63]);
    }

    /// Every symbol of `blocks`, as its context and value.
    fn symbols(blocks: &[Block], columns: usize) -> Vec<(usize, u32)> {
        let mut symbols = Vec::new();
        group(blocks, columns, |s| symbols.push((s.context, s.value)));
        symbols
    }

    /// A block whose Y has `coefficients`, each at a place of the scan, and whose X and B are zero.
    fn luma(coefficients: &[(usize, i32)]) -> Block {
        let mut block = [[0; 64]; 3];
        for &(place, value) in coefficients {
            block[1][scan()[place]] = value;
        }
        block
    }

    /// The context of Y's coefficients that a remaining count's part, a place's and the flag give.
    const fn y(remaining: usize, place: usize, previous: usize) -> usize {
        15 * 37 + 2 * (remaining + place) + previous
    }

    #[test]
    fn a_block_is_its_count_and_its_coefficients_up_to_the_last() {
        // The LF coefficient, at place 0, is not among them.
        let block = luma(&[(0, 99), (1, 2), (3, -1)]);
        // A count of 32 is predicted: context 4 + 32 / 2 = 20, for block contexts 0 and 7.
        let expected = [
            (20 * 15, 2),
            (y(31, 0, 1), 4),
            (y(0, 1, 1), 0),
            (y(0, 2, 0), 1),
            (20 * 15 + 7, 0),
            (20 * 15 + 7, 0),
        ];
        assert_eq!(symbols(&[block], 1), expected);
    }

    #[test]
    fn a_first_coefficient_among_more_than_four_has_the_other_context() {
        for (count, remaining, previous) in [(4, 62, 1), (5, 93, 0)] {
            let coefficients: Vec<_> = (1..=count).map(|place| (place, 1)).collect();
            let symbols = symbols(&[luma(&coefficients)], 1);
            assert_eq!(symbols[1], (y(remaining, 0, previous), 2), "{count}");
        }
    }

    /// X and B are coded after Y, each with block context 7 and its own values.
    #[test]
    fn x_comes_before_b() {
        let mut block = luma(&[]);
        block[0][1] = 1;
        block[2][1] = -1;
        let first = 15 * 37 + 7 * 458 + 1;
        assert_eq!(
            symbols(&[block], 1)[1..],
            [(20 * 15 + 7, 1), (first, 2), (20 * 15 + 7, 1), (first, 1)]
        );
    }

    /// The count is predicted from the west, from the north, or as their mean rounded up.
    #[test]
    fn a_count_is_predicted_from_its_neighbours() {
        let with = |count: usize| {
            let coefficients: Vec<_> = (1..=count).map(|place| (place, 1)).collect();
            luma(&coefficients)
        };
        let blocks = [with(1), with(9), with(6), with(0)];
        let counts: Vec<_> = symbols(&blocks, 2)
            .into_iter()
            .filter(|(context, _)| *context < 15 * 37 && context % 15 == 0)
            .collect();
        // None; 1 to the west; 1 to the north; 6 to the west and 9 to the north, so 8, in context 8.
        assert_eq!(counts, [(20 * 15, 1), (15, 9), (15, 6), (8 * 15, 0)]);
    }

    /// Each class of the remaining count, at both of its ends.
    #[test]
    fn the_remaining_count_has_eight_classes() {
        let classes = [
            (1..=1, 0),
            (2..=2, 31),
            (3..=4, 62),
            (5..=8, 93),
            (9..=12, 123),
            (13..=20, 152),
            (21..=32, 180),
            (33..=63, 206),
        ];
        for (counts, class) in classes {
            for count in counts {
                assert_eq!(remaining(count), class, "{count}");
            }
        }
        // The last context of the last block context is the last of all.
        assert_eq!(15 * 37 + 14 * 458 + 2 * (206 + 22) + 1 + 1, CONTEXTS);
    }
}

//! High-frequency coefficients as symbols in contexts (ISO/IEC 18181-1, I.4).
//!
//! The context tables are the format's; they are taken from libjxl v0.13.0, `lib/jxl/ac_context.h`.

use gamut_bitstream::jxl::Symbol;

use crate::shape::{SIZES, Shape};

/// One transform, quantised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transform {
    /// The column and row of its first block, in the image.
    pub x: usize,
    pub y: usize,
    pub shape: Shape,
    /// The multiple of the global scale its quantisers have.
    pub hf: u32,
    /// The coefficients of X, Y and B, in the format's layout. The lowest frequencies are not used.
    pub coefficients: [Vec<i32>; 3],
}

/// The order the coefficients of each size are coded in, for X, Y and B.
pub type Orders = [[Vec<usize>; 3]; SIZES];

/// The format's default orders.
pub fn default_orders() -> Orders {
    let mut orders: Orders = Default::default();
    for shape in Shape::ALL {
        orders[shape.size()] = [0; 3].map(|_| shape.scan());
    }
    orders
}

/// How many block contexts the default map has.
const BLOCK_CONTEXTS: usize = 15;
/// The default map: the block context of each size, for Y and for the other two.
const OF_LUMA: [usize; SIZES] = [0, 2, 2, 3, 3, 4, 5, 6, 1];
const OF_CHROMA: [usize; SIZES] = [7, 9, 9, 10, 11, 12, 13, 14, 8];
/// The contexts of a block's number of non-zero coefficients, for each block context.
const COUNT_CONTEXTS: usize = 37;
/// The contexts of a coefficient, for each block context.
const COEFFICIENT_CONTEXTS: usize = 458;
/// All contexts.
pub const CONTEXTS: usize = BLOCK_CONTEXTS * (COUNT_CONTEXTS + COEFFICIENT_CONTEXTS);

/// The block context of channel `c` of a transform.
pub fn block_context(shape: Shape, c: usize) -> usize {
    let map = if c == 1 { OF_LUMA } else { OF_CHROMA };
    map[shape.size()]
}

/// The channels in coding order.
const CHANNELS: [usize; 3] = [1, 0, 2];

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

/// Maps signed to unsigned so that small magnitudes stay small.
pub const fn zigzag(value: i32) -> u32 {
    ((value << 1) ^ (value >> 31)) as u32
}

/// The count that is expected of `steps` where its neighbours are not known: that they are alike.
pub fn expected(shape: Shape, steps: &[i32]) -> usize {
    let count = shape.coded().filter(|&i| steps[i] != 0).count();
    count.div_ceil(shape.blocks())
}

/// The context of the count of coefficients that are not zero, where `predicted` is expected.
pub const fn counted(block: usize, predicted: usize) -> usize {
    count_context(predicted) * BLOCK_CONTEXTS + block
}

/// The context of the coefficient at `place` of the order, from 0 for the first that is coded, where
/// `left` are not zero from there on. `previous` is whether the one before was not zero.
pub fn coefficient(shape: Shape, block: usize, place: usize, left: usize, previous: bool) -> usize {
    // Both are shared out among the blocks.
    let blocks = shape.blocks();
    let pair = remaining(left.div_ceil(blocks)) + usize::from(PLACE[place / blocks]);
    BLOCK_CONTEXTS * COUNT_CONTEXTS
        + block * COEFFICIENT_CONTEXTS
        + 2 * pair
        + usize::from(previous)
}

/// What stands for the coefficient before the first: whether few of `count` are not zero.
pub const fn few(shape: Shape, count: usize) -> bool {
    count <= 4 * shape.blocks()
}

/// The symbols of one channel of a transform. Gives its count of coefficients that are not zero.
pub fn channel(
    shape: Shape,
    block: usize,
    order: &[usize],
    coefficients: &[i32],
    predicted: usize,
    emit: &mut impl FnMut(Symbol),
) -> usize {
    let coefficients = order[shape.blocks()..].iter().map(|&i| coefficients[i]);
    let count = coefficients.clone().filter(|&v| v != 0).count();
    emit(Symbol {
        context: counted(block, predicted),
        value: count as u32,
    });
    let mut left = count;
    let mut previous = few(shape, count);
    for (place, value) in coefficients.enumerate() {
        if left == 0 {
            break;
        }
        emit(Symbol {
            context: coefficient(shape, block, place, left, previous),
            value: zigzag(value),
        });
        previous = value != 0;
        left -= usize::from(previous);
    }
    count
}

/// The symbols of one group, whose transforms are in the order of their first blocks, row by row.
/// `columns` is the width of the group, and `x` and `y` are its first block's.
pub fn group<'a>(
    transforms: impl Iterator<Item = &'a Transform>,
    (x, y): (usize, usize),
    columns: usize,
    orders: &Orders,
    mut emit: impl FnMut(Symbol),
) {
    // The counts of the blocks so far, each its transform's shared out among its blocks.
    let mut counts: Vec<[usize; 3]> = Vec::new();
    for transform in transforms {
        let shape = transform.shape;
        let (x, y) = (transform.x - x, transform.y - y);
        let blocks = shape.blocks();
        let shared = |count: usize| count.div_ceil(blocks);
        counts.resize(counts.len().max((y + shape.rows()) * columns), [0; 3]);
        let mut count = [0; 3];
        for c in CHANNELS {
            let north = (y > 0).then(|| counts[(y - 1) * columns + x][c]);
            let west = (x > 0).then(|| counts[y * columns + x - 1][c]);
            let predicted = match (north, west) {
                (None, None) => DEFAULT_COUNT,
                (Some(count), None) | (None, Some(count)) => count,
                (Some(north), Some(west)) => (north + west).div_ceil(2),
            };
            let order = &orders[shape.size()][c];
            let coefficients = &transform.coefficients[c];
            let block = block_context(shape, c);
            count[c] = channel(shape, block, order, coefficients, predicted, &mut emit);
        }
        for row in counts[y * columns..].chunks_mut(columns).take(shape.rows()) {
            row[x..x + shape.columns()].fill(count.map(shared));
        }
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

    /// Every symbol of `transforms` in a group of `columns`, as its context and value.
    fn symbols(transforms: &[Transform], columns: usize) -> Vec<(usize, u32)> {
        let mut symbols = Vec::new();
        let orders = default_orders();
        group(transforms.iter(), (0, 0), columns, &orders, |s| {
            symbols.push((s.context, s.value));
        });
        symbols
    }

    /// A transform whose Y has `coefficients`, each at a place of the scan, and whose X and B are zero.
    fn shaped(shape: Shape, coefficients: &[(usize, i32)]) -> Transform {
        let mut all = [0; 3].map(|_| vec![0; shape.area()]);
        for &(place, value) in coefficients {
            all[1][shape.scan()[place]] = value;
        }
        Transform {
            x: 0,
            y: 0,
            shape,
            hf: 1,
            coefficients: all,
        }
    }

    fn luma(coefficients: &[(usize, i32)]) -> Transform {
        shaped(Shape::ONE, coefficients)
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
        block.coefficients[0][1] = 1;
        block.coefficients[2][1] = -1;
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
        let mut blocks = [with(1), with(9), with(6), with(0)];
        for (i, block) in blocks.iter_mut().enumerate() {
            (block.x, block.y) = (i % 2, i / 2);
        }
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

    #[test]
    fn a_count_is_expected_to_be_shared_by_the_blocks() {
        let mut steps = [0; 256];
        // The four lowest, which are not coded, and seven others.
        for i in [0, 1, 16, 17, 2, 3, 4, 5, 6, 7, 255] {
            steps[i] = -1;
        }
        assert_eq!(expected(Shape::new(1, 1), &steps), 2);
        assert_eq!(expected(Shape::new(1, 1), &[0; 256]), 0);
    }

    /// A transform of 2 blocks counts pairs of places as one, and lends both blocks half its count.
    #[test]
    fn a_larger_transform_shares_its_numbers_out() {
        let coefficients: Vec<_> = (2..=10).map(|place| (place, 1)).collect();
        let mut below = luma(&[]);
        below.y = 1;
        let mut beside = below.clone();
        beside.x = 1;
        let wide = shaped(Shape::new(1, 0), &coefficients);
        let symbols = symbols(&[wide, below, beside], 2);
        // Block context 3: 9 are more than 8, and half of 9 is 5.
        let first = 15 * 37 + 3 * 458;
        assert_eq!(symbols[..2], [(20 * 15 + 3, 9), (first + 2 * 93, 2)]);
        // The second place has part 0 too, 4 pairs being left, and the third part 1.
        assert_eq!(
            symbols[2..4],
            [(first + 2 * 62 + 1, 2), (first + 2 * 63 + 1, 2)]
        );
        // Both blocks below are predicted from 5: alone, and with 0 to the west, 3.
        let counts: Vec<_> = symbols[10..].iter().filter(|(c, _)| c % 15 == 0).collect();
        assert_eq!(counts, [&(5 * 15, 0), &(3 * 15, 0)]);
    }
}

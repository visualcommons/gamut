//! The kinds of transform, and how the coefficients of each are laid out (ISO/IEC 18181-1, I.2.5).

use crate::xyb::BLOCK;

/// How a transform of one block divides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    /// Not at all: one DCT.
    Whole,
    /// Averages and differences of 2 × 2 pixels, then of 2 × 2 of the averages, and again.
    Pairs,
    /// Four DCTs of 4 × 4 pixels.
    Quarters,
    /// Two DCTs, one above the other, each 8 pixels wide and 4 high.
    Above,
    /// Two DCTs side by side, each 4 pixels wide and 8 high.
    Beside,
}

/// A transform by its size in blocks, or, of one block, by how it divides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    /// The base-2 logarithms of the width and the height, 0 to 3.
    width: u8,
    height: u8,
    split: Split,
}

/// How many sizes there are when a block and its transpose count as one, which is what the
/// orders and contexts go by. The transforms that divide a block count as one more.
pub const SIZES: usize = 9;
/// How many quantisation tables there are: one for each size, and more for the divided blocks.
pub const TABLES: usize = 11;

impl Shape {
    pub const ONE: Self = Self::new(0, 0);
    /// Every shape.
    pub const ALL: [Self; 16] = [
        Self::ONE,
        Self::new(0, 1),
        Self::new(1, 0),
        Self::new(1, 1),
        Self::new(0, 2),
        Self::new(2, 0),
        Self::new(1, 2),
        Self::new(2, 1),
        Self::new(2, 2),
        Self::new(3, 3),
        Self::new(2, 3),
        Self::new(3, 2),
        Self::split(Split::Pairs),
        Self::split(Split::Quarters),
        Self::split(Split::Above),
        Self::split(Split::Beside),
    ];

    /// The shape of 2^`width` by 2^`height` blocks.
    pub const fn new(width: u8, height: u8) -> Self {
        Self {
            width,
            height,
            split: Split::Whole,
        }
    }

    /// One block, divided.
    pub const fn split(split: Split) -> Self {
        Self {
            width: 0,
            height: 0,
            split,
        }
    }

    /// How it divides its block.
    pub const fn division(self) -> Split {
        self.split
    }

    /// The width in blocks.
    pub const fn columns(self) -> usize {
        1 << self.width
    }

    /// The height in blocks.
    pub const fn rows(self) -> usize {
        1 << self.height
    }

    /// The number of blocks, which is that of the lowest frequencies, coded in the LF image.
    pub const fn blocks(self) -> usize {
        self.columns() * self.rows()
    }

    /// The number of coefficients.
    pub const fn area(self) -> usize {
        self.blocks() * BLOCK * BLOCK
    }

    /// The length of a line of coefficients: the longer side, in blocks.
    pub fn long(self) -> usize {
        self.columns().max(self.rows())
    }

    /// The number of those lines, in blocks.
    pub fn short(self) -> usize {
        self.blocks() / self.long()
    }

    /// Whether a line holds the frequencies along the width, rather than along the height.
    pub const fn lies(self) -> bool {
        self.width > self.height
    }

    /// The format's number for it.
    pub const fn code(self) -> i32 {
        match (self.width, self.height) {
            (0, 0) => match self.split {
                Split::Whole => 0,
                Split::Pairs => 2,
                Split::Quarters => 3,
                Split::Above => 12,
                Split::Beside => 13,
            },
            (1, 1) => 4,
            (0, 1) => 6,
            (1, 0) => 7,
            (0, 2) => 8,
            (2, 0) => 9,
            (1, 2) => 10,
            (2, 1) => 11,
            (3, 3) => 18,
            (2, 3) => 19,
            (3, 2) => 20,
            _ => 5,
        }
    }

    /// The number of its size, below [`SIZES`]: 8 × 8, 16 × 16, 32 × 32, 16 × 8, 32 × 8, 32 × 16,
    /// 64 × 64, 64 × 32, and 8 × 8 divided.
    pub fn size(self) -> usize {
        match (self.long(), self.short()) {
            (1, _) if self.split == Split::Whole => 0,
            (1, _) => 8,
            (2, 2) => 1,
            (4, 4) => 2,
            (2, _) => 3,
            (4, 1) => 4,
            (4, _) => 5,
            (_, 8) => 6,
            _ => 7,
        }
    }

    /// The number of its quantisation table, below [`TABLES`].
    pub fn table(self) -> usize {
        match self.split {
            Split::Whole => self.size(),
            Split::Quarters => 8,
            Split::Above | Split::Beside => 9,
            Split::Pairs => 10,
        }
    }

    /// The places of the coefficients that are coded: all but the lowest frequencies, one to a block, which
    /// are in the LF image.
    pub fn coded(self) -> impl Iterator<Item = usize> {
        let side = self.long() * BLOCK;
        (0..self.area()).filter(move |i| i / side >= self.short() || i % side >= self.long())
    }

    /// The number the format gives the size's coefficient order.
    pub fn order(self) -> usize {
        match self.size() {
            0 => 0,
            8 => 1,
            size => size + 1,
        }
    }

    /// The places of the coefficients in the order they are coded: the lowest frequencies, which the
    /// LF image holds, and then the diagonals of a square, there and back.
    pub fn scan(self) -> Vec<usize> {
        let (long, short) = (self.long(), self.short());
        let side = long * BLOCK;
        // A shorter side has only some of the square's lines.
        let step = long / short;
        let lowest = (0..short).flat_map(|line| (0..long).map(move |at| line * side + at));
        // The last of these is empty.
        let diagonals = (0..2 * side).flat_map(move |diagonal| {
            let start = diagonal.saturating_sub(side - 1);
            (start..=diagonal.min(side - 1)).map(move |i| {
                // Along the line at the start of each odd diagonal.
                let (line, at) = (diagonal - i, i);
                if diagonal % 2 == 1 {
                    (at, line)
                } else {
                    (line, at)
                }
            })
        });
        let rest = diagonals
            .filter(move |(line, _)| line % step == 0)
            .map(move |(line, at)| (line / step, at))
            .filter(move |&(line, at)| line >= short || at >= long)
            .map(move |(line, at)| line * side + at);
        lowest.chain(rest).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_but_the_lowest_are_coded() {
        let coded: Vec<usize> = Shape::ONE.coded().collect();
        assert_eq!(coded, (1..64).collect::<Vec<_>>());
        // Lines of 16, of which the first has the 2 lowest.
        let coded: Vec<usize> = Shape::new(0, 1).coded().collect();
        assert_eq!(coded, (2..128).collect::<Vec<_>>());
        // Two lines of 32 with 4 each.
        let coded: Vec<usize> = Shape::new(2, 1).coded().collect();
        assert_eq!(coded, (4..32).chain(36..512).collect::<Vec<_>>());
    }

    #[test]
    fn a_scan_has_every_place_once_and_the_lowest_first() {
        for shape in Shape::ALL {
            let scan = shape.scan();
            let mut sorted = scan.clone();
            sorted.sort_unstable();
            assert!(sorted.into_iter().eq(0..shape.area()), "{shape:?}");
            for &place in &scan[..shape.blocks()] {
                assert!(place / (shape.long() * BLOCK) < shape.short(), "{shape:?}");
                assert!(place % (shape.long() * BLOCK) < shape.long(), "{shape:?}");
            }
        }
    }

    #[test]
    fn the_scan_starts_along_the_first_line_and_turns_back() {
        assert_eq!(Shape::ONE.scan()[..10], [0, 1, 8, 16, 9, 2, 3, 10, 17, 24]);
        // Twice as long as wide: every other line of the square of 16. By hand from libjxl's loop.
        assert_eq!(Shape::new(1, 0).scan()[..7], [0, 1, 16, 2, 3, 17, 32]);
        assert_eq!(Shape::new(1, 0).scan(), Shape::new(0, 1).scan());
    }

    #[test]
    fn a_shape_and_its_transpose_share_a_size() {
        let codes = Shape::ALL.map(Shape::code);
        assert_eq!(
            codes,
            [0, 6, 7, 4, 8, 9, 10, 11, 5, 18, 19, 20, 2, 3, 12, 13]
        );
        let sizes = Shape::ALL.map(Shape::size);
        assert_eq!(sizes, [0, 3, 3, 1, 4, 4, 5, 5, 2, 6, 7, 7, 8, 8, 8, 8]);
        let tables = Shape::ALL.map(Shape::table);
        assert_eq!(tables, [0, 3, 3, 1, 4, 4, 5, 5, 2, 6, 7, 7, 10, 8, 9, 9]);
        let orders = Shape::ALL.map(Shape::order);
        assert_eq!(orders, [0, 4, 4, 2, 5, 5, 6, 6, 3, 7, 8, 8, 1, 1, 1, 1]);
    }
}

//! Which transforms share contexts (ISO/IEC 18181-1, I.2.2).
//!
//! The format gives each channel, size of transform and range of the LF image a block context, 16 in
//! all at most. Its default goes by channel and size alone.

use gamut_bitstream::jxl::{BitWriter, Symbol, write_stream};

use crate::shape::{SIZES, Shape};
use crate::tokens::{self, Orders, PER_BLOCK_CONTEXT, Transform};

/// The most block contexts there may be.
const MOST: usize = 16;
/// The numbers the format has for coefficient orders, each a size of transform or several.
const ORDERS: usize = 13;
/// How many ranges Y's LF image is divided into, for a map made for the image.
const RANGES: usize = 4;
/// The classes of a threshold: how many bits follow, and what is added to them.
const THRESHOLD: [(u32, u32); 4] = [(4, 0), (8, 16), (16, 272), (32, 65808)];
/// How many kinds of value the estimate of the bits tells apart.
const KINDS: usize = 24;

/// A map from a transform's channel, size and LF sample to its block context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockContexts {
    /// The ranges end at these values of Y's quantised LF image, each included.
    thresholds: Vec<i32>,
    /// The block context by channel (Y, X and B), size and range.
    map: [[Vec<usize>; SIZES]; 3],
    /// How many there are.
    count: usize,
}

/// Where a channel is in the map.
const fn row(c: usize) -> usize {
    match c {
        0 => 1,
        1 => 0,
        _ => 2,
    }
}

impl BlockContexts {
    /// The format's default map.
    pub fn default_map() -> Self {
        let chroma = [7, 9, 9, 10, 11, 12].map(|context| vec![context]);
        Self {
            thresholds: Vec::new(),
            map: [
                [0, 2, 2, 3, 3, 4].map(|context| vec![context]),
                chroma.clone(),
                chroma,
            ],
            count: 15,
        }
    }

    /// How many block contexts there are.
    pub const fn count(&self) -> usize {
        self.count
    }

    /// How many contexts there are in all.
    pub const fn contexts(&self) -> usize {
        self.count * PER_BLOCK_CONTEXT
    }

    /// The block context of channel `c` of a transform whose first block has `lf` in Y's LF image.
    pub fn of(&self, shape: Shape, c: usize, lf: i32) -> usize {
        let range = self.thresholds.iter().filter(|&&end| lf > end).count();
        self.map[row(c)][shape.size()][range]
    }

    /// A map made for `transforms`: ranges of the LF image with as many transforms each, and then the
    /// pairs merged that lose the least by it, until there are as many as the format has.
    pub fn choose(transforms: &[Transform], orders: &Orders) -> Self {
        let mut levels: Vec<i32> = transforms.iter().map(|t| t.lf).collect();
        levels.sort_unstable();
        let mut thresholds: Vec<i32> = (1..RANGES)
            .map(|i| levels[(levels.len() - 1) * i / RANGES])
            .collect();
        thresholds.dedup();
        let ranges = thresholds.len() + 1;
        // Each cell by itself, to begin with.
        let cell = |row: usize, size: usize, range: usize| (row * SIZES + size) * ranges + range;
        let cells = cell(3, 0, 0);
        let mut all = Self {
            thresholds,
            map: core::array::from_fn(|row| {
                core::array::from_fn(|size| (0..ranges).map(|r| cell(row, size, r)).collect())
            }),
            count: cells,
        };
        let mut counts = vec![Counts::default(); cells];
        for transform in transforms {
            for (c, coefficients) in transform.coefficients.iter().enumerate() {
                let shape = transform.shape;
                let order = &orders[shape.size()][c];
                let own = &mut counts[all.of(shape, c, transform.lf)];
                let expected = tokens::expected(shape, coefficients);
                // As if it were the only block context.
                tokens::channel(
                    shape,
                    (0, 1),
                    order,
                    coefficients,
                    expected,
                    &mut |symbol| {
                        own.add(symbol);
                    },
                );
            }
        }
        let merged = merge(counts);
        for context in all.map.iter_mut().flatten().flatten() {
            *context = merged[*context];
        }
        all.count = merged.iter().max().map_or(0, |last| last + 1);
        all
    }

    /// Writes the map.
    pub fn write(&self, w: &mut BitWriter) {
        if *self == Self::default_map() {
            w.put(1, 1);
            return;
        }
        w.put(0, 1);
        // No thresholds for X, those for Y, and none for B nor for the quantisers.
        w.put(0, 4);
        w.put(self.thresholds.len() as u32, 4);
        for &threshold in &self.thresholds {
            w.put_u32(tokens::zigzag(threshold), THRESHOLD);
        }
        w.put(0, 4 + 4);
        let mut map = Vec::new();
        for sizes in &self.map {
            // The orders that no transform here has share the first context of the channel.
            let mut orders = vec![&sizes[0]; ORDERS];
            for shape in Shape::ALL {
                orders[shape.order()] = &sizes[shape.size()];
            }
            map.extend(orders.into_iter().flatten().map(|&context| Symbol {
                context: 0,
                value: context as u32,
            }));
        }
        // Coded, and without the move-to-front transform.
        w.put(0, 2);
        write_stream(w, &map, 1);
    }
}

/// How often each kind of value was seen in each context.
#[derive(Debug, Clone)]
struct Counts(Vec<[u32; KINDS]>);

impl Default for Counts {
    fn default() -> Self {
        Self(vec![[0; KINDS]; PER_BLOCK_CONTEXT])
    }
}

impl Counts {
    fn add(&mut self, symbol: Symbol) {
        // Values to 15 are kinds of their own, and larger ones go by size.
        let kind = match symbol.value {
            value @ 0..16 => value,
            value => 12 + value.ilog2(),
        };
        self.0[symbol.context][(kind as usize).min(KINDS - 1)] += 1;
    }

    /// How many bits more both take with one distribution for each context than with two.
    fn loss(&self, other: &Self) -> f32 {
        let pairs = self.0.iter().zip(&other.0);
        pairs
            .map(|(a, b)| {
                let (of_a, of_b) = (a.iter().sum::<u32>(), b.iter().sum::<u32>());
                if of_a == 0 || of_b == 0 {
                    return 0.0;
                }
                let both = a.iter().zip(b).map(|(a, b)| weighted(a + b)).sum::<f32>();
                let each: f32 = a.iter().chain(b).map(|&n| weighted(n)).sum();
                weighted(of_a + of_b) - weighted(of_a) - weighted(of_b) - (both - each)
            })
            .sum()
    }

    fn join(&mut self, other: &Self) {
        for (sum, more) in self
            .0
            .as_flattened_mut()
            .iter_mut()
            .zip(other.0.as_flattened())
        {
            *sum += more;
        }
    }
}

/// `n` times its logarithm.
fn weighted(n: u32) -> f32 {
    if n < 2 {
        0.0
    } else {
        n as f32 * (n as f32).log2()
    }
}

/// Merges `counts` to at most [`MOST`], always the pair that loses the least. Gives the number each has
/// in the end, in the order they are first used.
fn merge(mut counts: Vec<Counts>) -> Vec<usize> {
    let mut merged: Vec<usize> = (0..counts.len()).collect();
    let mut left = merged.clone();
    let mut losses: Vec<Vec<f32>> = (0..counts.len())
        .map(|a| (0..a).map(|b| counts[a].loss(&counts[b])).collect())
        .collect();
    while left.len() > MOST {
        let pairs = left
            .iter()
            .enumerate()
            .flat_map(|(i, &a)| left[..i].iter().map(move |&b| (a, b)));
        let Some((from, into)) = pairs.min_by(|x, y| losses[x.0][x.1].total_cmp(&losses[y.0][y.1]))
        else {
            break;
        };
        let taken = core::mem::take(&mut counts[from].0);
        counts[into].join(&Counts(taken));
        left.retain(|&at| at != from);
        for at in &mut merged {
            if *at == from {
                *at = into;
            }
        }
        for &other in left.iter().filter(|&&other| other != into) {
            losses[into.max(other)][into.min(other)] = counts[into].loss(&counts[other]);
        }
    }
    merged
        .into_iter()
        .map(|at| left.partition_point(|&other| other < at))
        .collect()
}

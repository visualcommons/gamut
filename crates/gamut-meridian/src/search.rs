//! Choosing the coefficients by error and bits together, at the prices of the entropy coder.
//!
//! Rounding to the nearest step gives the least error. A coefficient one step nearer to zero often
//! takes fewer bits than its error is worth, most of all where it ends a long run of zeros.

use gamut_bitstream::jxl::{Prices, Symbol};

use crate::quant::{Factors, error, nearest};
use crate::shape::{Shape, frequencies};
use crate::tokens::{self, Orders, block_context, expected};

/// How often the counts that the contexts depend on are taken from the last result.
const PASSES: usize = 2;

/// What a choice is judged by.
#[derive(Clone, Copy)]
pub struct Search<'a> {
    pub prices: &'a Prices,
    /// What the transforms are coded in.
    pub orders: &'a Orders,
    /// What a bit costs, in squared steps of error.
    pub bit_price: f32,
    /// How errors count.
    pub loss: Factors,
    /// What decides instead of the error and the bits, if anything does.
    pub thresholds: Option<Thresholds>,
}

/// Rounding that looks at each coefficient alone: how large it has to be, in steps, to be coded as 1, and to go
/// up from there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thresholds {
    /// What becomes 1, at the lowest frequency.
    pub low: f32,
    /// The same at the highest frequency along both sides. It is a straight line between them.
    pub high: f32,
    /// How much more it takes in X and B.
    pub chroma: f32,
    /// The part of a step that takes a larger one up: half a step is rounding to the nearest.
    pub larger: f32,
}

impl Thresholds {
    /// The number of steps for each of `exact`, the coefficients of channel `c` in steps.
    pub fn round(self, shape: Shape, c: usize, exact: &[f32]) -> Vec<i32> {
        let more = if c == 1 { 0.0 } else { self.chroma };
        exact
            .iter()
            .zip(frequencies(shape))
            .map(|(exact, frequency)| {
                let first = self.low + (self.high - self.low) * frequency as f32 + more;
                let size = exact.abs();
                if size < first {
                    0
                } else {
                    (size + 1.0 - self.larger).max(1.0).copysign(*exact) as i32
                }
            })
            .collect()
    }
}

/// The best way to code the coefficients so far, given whether the last is zero or not.
#[derive(Debug, Clone, Copy)]
struct Way {
    cost: f32,
    /// How many are not zero.
    count: usize,
}

impl Search<'_> {
    /// The same where a bit costs `factor` times as much.
    pub fn at_price(self, factor: f32) -> Self {
        Self {
            bit_price: self.bit_price * factor,
            ..self
        }
    }

    /// The number of steps for each of `exact`, the coefficients of channel `c` in steps, and before it
    /// what that costs. `visible` is how many steps of visibility a step is.
    pub fn round(&self, shape: Shape, c: usize, exact: &[f32], visible: &[f32]) -> (f32, Vec<i32>) {
        if let Some(thresholds) = self.thresholds {
            let steps = thresholds.round(shape, c, exact);
            let expected = expected(shape, &steps);
            return (self.cost(shape, c, exact, visible, &steps, expected), steps);
        }
        let order = &self.orders[shape.size()][c];
        let nearest: Vec<i32> = exact.iter().map(|&v| nearest(v)).collect();
        let expected = expected(shape, &nearest);
        let mut tried = vec![nearest];
        for _ in 0..PASSES {
            let last = &tried[tried.len() - 1];
            let block = block_context(shape, c);
            tried.push(self.pass(shape, block, order, exact, visible, last, expected));
        }
        // Of equals the first.
        cheapest(tried.into_iter().map(|steps| {
            let cost = self.cost(shape, c, exact, visible, &steps, expected);
            (cost, (cost, steps))
        }))
        .unwrap_or_default()
    }

    /// The error of coding `exact` as `steps`, over the area of the transform.
    fn missed(&self, shape: Shape, exact: f32, steps: i32, visible: f32) -> f32 {
        shape.blocks() as f32 * self.loss.missed(exact, steps, visible)
    }

    fn price(&self, context: usize, value: u32) -> f32 {
        self.bit_price * self.prices.of(Symbol { context, value })
    }

    /// The error and the price of `steps`.
    #[allow(clippy::too_many_arguments)]
    pub fn cost(
        &self,
        shape: Shape,
        c: usize,
        exact: &[f32],
        visible: &[f32],
        steps: &[i32],
        expected: usize,
    ) -> f32 {
        let mut cost = shape.blocks() as f32 * error(shape, exact, steps, visible, self.loss);
        let order = &self.orders[shape.size()][c];
        tokens::channel(
            shape,
            block_context(shape, c),
            order,
            steps,
            expected,
            &mut |symbol| {
                cost += self.price(symbol.context, symbol.value);
            },
        );
        cost
    }

    /// The cheapest steps, if the contexts were those that the counts of `last` give.
    #[allow(clippy::too_many_arguments)]
    fn pass(
        &self,
        shape: Shape,
        block: usize,
        order: &[usize],
        exact: &[f32],
        visible: &[f32],
        last: &[i32],
        expected: usize,
    ) -> Vec<i32> {
        let order = &order[shape.blocks()..];
        let total = order.iter().filter(|&&i| last[i] != 0).count();
        let mut left = total;
        // The error of coding nothing from a place on.
        let mut rest: f32 = order
            .iter()
            .map(|&i| self.missed(shape, exact[i], 0, visible[i]))
            .sum();
        let count_price = |count: usize| self.price(tokens::counted(block, expected), count as u32);

        // The ways to end: the cost of each, and the place after the last coefficient. The first has none.
        let mut ends = vec![(rest + count_price(0), 0)];
        let start = Way {
            cost: 0.0,
            count: 0,
        };
        // The ways that end in zero, and in something else; at first only one can be.
        let mut ways = if tokens::few(shape, total) {
            [None, Some(start)]
        } else {
            [Some(start), None]
        };
        // For each place, for both kinds of value there, the value and the kind before.
        let mut back: Vec<[(i32, bool); 2]> = Vec::new();
        for (place, &i) in order.iter().enumerate() {
            // Past the last coefficient that rounding keeps, nothing is worth adding.
            if left == 0 {
                break;
            }
            let nearest = nearest(exact[i]);
            // Each value worth trying, with its error and what stands for it.
            let nearer = (nearest != 0).then(|| nearest - nearest.signum());
            let values = [Some(nearest), nearer].map(|value| {
                let value = value?;
                let error = self.missed(shape, exact[i], value, visible[i]);
                Some((value, error, tokens::zigzag(value)))
            });
            // The ways so far, each with the kind it ends in and the context that gives.
            let befores = [false, true].map(|previous| {
                let way = ways[usize::from(previous)]?;
                let context = tokens::coefficient(shape, block, place, left, previous);
                Some((way, previous, context))
            });
            // For each kind of value here, the cheapest way to it, by value and by the kind before.
            let step = |to: bool| {
                let values = values.iter().flatten().filter(|v| (v.0 != 0) == to);
                cheapest(values.flat_map(|&(value, error, symbol)| {
                    befores
                        .iter()
                        .flatten()
                        .map(move |&(way, previous, context)| {
                            let cost = way.cost + error + self.price(context, symbol);
                            let count = way.count + usize::from(to);
                            (cost, (Way { cost, count }, (value, previous)))
                        })
                }))
            };
            let chosen = [step(false), step(true)];
            back.push(chosen.map(|to| to.map_or((0, false), |(_, from)| from)));
            ways = chosen.map(|to| to.map(|(way, _)| way));
            left -= usize::from(last[i] != 0);
            rest -= self.missed(shape, exact[i], 0, visible[i]);
            if let Some(way) = ways[1] {
                ends.push((way.cost + rest + count_price(way.count), place + 1));
            }
        }

        let end = cheapest(ends.into_iter()).unwrap_or_default();
        let mut steps = vec![0; exact.len()];
        let mut kind = true;
        for (&i, from) in order.iter().zip(&back).take(end).rev() {
            let (value, previous) = from[usize::from(kind)];
            steps[i] = value;
            kind = previous;
        }
        steps
    }
}

/// The first of those that cost the least.
pub fn cheapest<T>(all: impl Iterator<Item = (f32, T)>) -> Option<T> {
    all.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, one)| one)
}

#[cfg(test)]
mod tests {
    use gamut_bitstream::jxl::Histogram;

    use super::*;
    use crate::quant::Loss;
    use crate::tokens::{CONTEXTS, default_orders};

    /// Pseudo-random numbers from 0 to 1.
    struct Noise(u32);

    impl Noise {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 >> 16) as f32 / 65536.0
        }
    }

    /// Prices under which larger values are rarer, by a different measure in each context if `apart`.
    fn prices(apart: bool) -> Prices {
        let mut noise = Noise(7);
        let kinds: Vec<Histogram> = (0..6)
            .map(|_| {
                let fall = if apart { 0.2 + 0.7 * noise.next() } else { 0.5 };
                let mut histogram = Histogram::new();
                for value in 0..16 {
                    for _ in 0..(4000.0 * fall.powi(value)) as u32 {
                        histogram.add(value as u32);
                    }
                }
                histogram
            })
            .collect();
        let histograms: Vec<Histogram> = (0..CONTEXTS).map(|i| kinds[i % 6].clone()).collect();
        Prices::new(&histograms)
    }

    /// The least cost of all ways to take each coefficient at its nearest step or one nearer to zero, and
    /// then none from some place on.
    fn least(search: &Search<'_>, shape: Shape, exact: &[f32], visible: &[f32]) -> f32 {
        let nearest: Vec<i32> = exact.iter().map(|v| v.round() as i32).collect();
        let expected = expected(shape, &nearest);
        let scan = shape.scan().into_iter();
        let places: Vec<usize> = scan.filter(|&i| nearest[i] != 0).collect();
        (0..1 << places.len())
            .flat_map(|choice| (0..=places.len()).map(move |end| (choice, end)))
            .map(|(choice, end)| {
                let mut steps = nearest.clone();
                for (bit, &i) in places.iter().enumerate() {
                    if choice >> bit & 1 == 1 {
                        steps[i] -= steps[i].signum();
                    }
                }
                for &i in &places[end..] {
                    steps[i] = 0;
                }
                search.cost(shape, 1, exact, visible, &steps, expected)
            })
            .fold(f32::INFINITY, f32::min)
    }

    /// How many of 60 searches find the best way of all, and how many millionths more all cost together.
    fn found(shape: Shape, prices: &Prices) -> (usize, u32) {
        let orders = default_orders();
        let mut noise = Noise(1);
        let mut best = 0;
        let mut more = 0.0;
        for _ in 0..60 {
            let search = Search {
                prices,
                orders: &orders,
                bit_price: 0.05 + 0.4 * noise.next(),
                loss: Loss {
                    shrunk: 0.0,
                    zeroed: 0.0,
                }
                .into(),
                thresholds: None,
            };
            let mut exact = vec![0.0; shape.area()];
            // Up to 8 that are not zero, within the first 30 places.
            for _ in 0..8 {
                let place = shape.blocks() + (noise.next() * 30.0) as usize;
                exact[shape.scan()[place]] = 5.0 * noise.next() - 2.5;
            }
            let visible: Vec<f32> = exact.iter().map(|_| 0.5 + noise.next()).collect();
            let steps = search.round(shape, 1, &exact, &visible).1;
            let nearest: Vec<i32> = exact.iter().map(|v| v.round() as i32).collect();
            let expected = expected(shape, &nearest);
            let cost = search.cost(shape, 1, &exact, &visible, &steps, expected);
            let ratio = cost / least(&search, shape, &exact, &visible);
            best += usize::from(ratio < 1.0 + 1e-5);
            more += ratio - 1.0;
        }
        (best, (1e6 * more).round() as u32)
    }

    #[test]
    fn a_factor_on_the_price_is_one_on_every_bit() {
        let (prices, orders) = (prices(true), default_orders());
        let search = Search {
            prices: &prices,
            orders: &orders,
            bit_price: 0.3,
            loss: Loss {
                shrunk: 0.0,
                zeroed: 0.0,
            }
            .into(),
            thresholds: None,
        };
        let bits = prices.of(Symbol {
            context: 0,
            value: 1,
        });
        assert!((search.at_price(3.0).price(0, 1) - 0.9 * bits).abs() < 1e-5);
    }

    /// The count's price is that of the way so far, and the contexts are those of the way before, so that
    /// a few are missed even where the price of a value does not depend on its context.
    #[test]
    fn the_best_way_is_nearly_always_found() {
        for (apart, shape, best, more) in [
            (false, Shape::ONE, 55, 87_100),
            (false, Shape::new(1, 0), 54, 55_000),
            (true, Shape::ONE, 58, 21_400),
            (true, Shape::new(1, 0), 55, 74_200),
        ] {
            let found = found(shape, &prices(apart));
            assert!(
                found.0 >= best && found.1 <= more,
                "{apart} {shape:?}: {found:?}"
            );
        }
    }

    /// One coefficient, the third that is coded.
    #[test]
    fn a_cost_is_the_error_and_the_price_of_each_symbol() {
        let (prices, orders) = (prices(true), default_orders());
        let search = Search {
            prices: &prices,
            orders: &orders,
            bit_price: 0.5,
            loss: Loss {
                shrunk: 0.0,
                zeroed: 0.0,
            }
            .into(),
            thresholds: None,
        };
        let shape = Shape::new(1, 0);
        let (mut exact, mut steps) = (vec![0.0; 128], vec![0; 128]);
        let place = shape.scan()[2 + 2];
        (exact[place], steps[place]) = (1.5, 1);
        // 1.5 less what a decoder takes 1 for, twice as visible, over 2 blocks.
        let error = 2.0 * (2.0f32 * (1.5 - 0.929_945_5)).powi(2);
        // Y's block context for this size is 3. The count 1, where 4 were expected; and then 0, 0 and 1.
        let price = |context, value| prices.of(Symbol { context, value });
        let coefficient = |place, previous| tokens::coefficient(shape, 3, place, 1, previous);
        let bits = price(4 * 15 + 3, 1)
            + price(coefficient(0, true), 0)
            + price(coefficient(1, false), 0)
            + price(coefficient(2, false), 2);
        let cost = search.cost(shape, 1, &exact, &[2.0; 128], &steps, 4);
        assert!(
            (cost - (error + 0.5 * bits)).abs() < 1e-4,
            "{cost} {error} {bits}"
        );
    }

    const THRESHOLDS: Thresholds = Thresholds {
        low: 0.5,
        high: 0.9,
        chroma: 0.05,
        larger: 0.4,
    };

    /// The lowest and the highest frequency of Y and of B, and what lies between two whole numbers.
    #[test]
    fn thresholds_rise_with_the_frequency_and_in_chroma() {
        let ones = |c: usize, size: f32| {
            let steps = THRESHOLDS.round(Shape::ONE, c, &[size; 64]);
            (steps[0], steps[63])
        };
        assert_eq!(
            [0.49, 0.51, 0.89, 0.91].map(|size| ones(1, size)),
            [(0, 0), (1, 0), (1, 0), (1, 1)]
        );
        assert_eq!(
            [0.54, 0.56, 0.94, 0.96].map(|size| ones(2, size)),
            [(0, 0), (1, 0), (1, 0), (1, 1)]
        );
        assert_eq!(
            [1.39, 1.41, 2.39, 2.41].map(|size| ones(1, size)),
            [(1, 1), (2, 2), (2, 2), (3, 3)]
        );
        assert_eq!(ones(1, -1.41), (-2, -2));
        // What passes the first threshold is 1 even where a larger one would not go up.
        let early = Thresholds {
            low: 0.3,
            larger: 0.6,
            ..THRESHOLDS
        };
        assert_eq!(early.round(Shape::ONE, 1, &[0.35; 64])[0], 1);
    }

    /// In place of the search, and at the cost of what is then coded.
    #[test]
    fn thresholds_take_the_place_of_the_search() {
        let (prices, orders) = (prices(true), default_orders());
        let search = Search {
            prices: &prices,
            orders: &orders,
            bit_price: 0.5,
            loss: Loss {
                shrunk: 0.0,
                zeroed: 0.0,
            }
            .into(),
            thresholds: Some(THRESHOLDS),
        };
        let mut noise = Noise(3);
        let exact: Vec<f32> = (0..64).map(|_| 4.0 * noise.next() - 2.0).collect();
        let wanted = THRESHOLDS.round(Shape::ONE, 0, &exact);
        let (cost, steps) = search.round(Shape::ONE, 0, &exact, &[1.0; 64]);
        let expected = expected(Shape::ONE, &wanted);
        let priced = search.cost(Shape::ONE, 0, &exact, &[1.0; 64], &wanted, expected);
        assert_eq!((cost, steps), (priced, wanted));
    }

    #[test]
    fn the_first_of_the_cheapest_is_taken() {
        let ways = [(2.0, 'a'), (1.0, 'b'), (1.0, 'c')];
        assert_eq!(cheapest(ways.into_iter()), Some('b'));
    }

    #[test]
    fn a_free_bit_changes_nothing() {
        let (prices, orders) = (prices(true), default_orders());
        let search = Search {
            prices: &prices,
            orders: &orders,
            bit_price: 0.0,
            loss: Loss {
                shrunk: 0.0,
                zeroed: 0.0,
            }
            .into(),
            thresholds: None,
        };
        let mut noise = Noise(3);
        let exact: Vec<f32> = (0..64).map(|_| 8.0 * noise.next() - 4.0).collect();
        let nearest: Vec<i32> = exact.iter().map(|v| v.round() as i32).collect();
        // The place of the LF sample is not coded, and keeps what it has or is zero.
        let (_, steps) = search.round(Shape::ONE, 0, &exact, &[1.0; 64]);
        assert_eq!(steps[1..], nearest[1..]);
    }
}

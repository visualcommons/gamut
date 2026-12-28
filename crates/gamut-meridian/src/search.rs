//! Choosing the coefficients by error and bits together, at the prices of the entropy coder.
//!
//! Rounding to the nearest step gives the least error. A coefficient one step nearer to zero often
//! takes fewer bits than its error is worth, most of all where it ends a long run of zeros.

use gamut_bitstream::jxl::{Prices, Symbol};

use crate::quant::decoded;
use crate::shape::Shape;
use crate::tokens::{self, Orders, block_context, expected};

/// How often the counts that the contexts depend on are taken from the last result.
const PASSES: usize = 2;

/// What a choice is judged by.
pub struct Search<'a> {
    pub prices: &'a Prices,
    /// What the transforms are coded in.
    pub orders: &'a Orders,
    /// What a bit costs, in squared steps of error.
    pub bit_price: f32,
}

/// The best way to code the coefficients so far, given whether the last is zero or not.
#[derive(Debug, Clone, Copy)]
struct Way {
    cost: f32,
    /// How many are not zero.
    count: usize,
}

impl Search<'_> {
    /// The number of steps for each of `exact`, the coefficients of channel `c` in steps.
    /// `visible` is how many steps of visibility a step is.
    pub fn round(&self, shape: Shape, c: usize, exact: &[f32], visible: &[f32]) -> Vec<i32> {
        let order = &self.orders[shape.size()][c];
        let mut best: Vec<i32> = exact.iter().map(|v| v.round() as i32).collect();
        let expected = expected(shape, &best);
        let mut least = self.cost(shape, c, exact, visible, &best, expected);
        let mut last = best.clone();
        for _ in 0..PASSES {
            last = self.pass(
                shape,
                block_context(shape, c),
                order,
                exact,
                visible,
                &last,
                expected,
            );
            let cost = self.cost(shape, c, exact, visible, &last, expected);
            if cost < least {
                least = cost;
                best.clone_from(&last);
            }
        }
        best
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
        let mut cost: f32 = shape
            .coded()
            .map(|i| missed(shape, exact[i], steps[i], visible[i]))
            .sum();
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
            .map(|&i| missed(shape, exact[i], 0, visible[i]))
            .sum();
        let count_price = |count: usize| self.price(tokens::counted(block, expected), count as u32);

        // The best end so far: the cost, the place after the last coefficient, and none before it.
        let mut end = (rest + count_price(0), 0);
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
            let nearest = exact[i].round() as i32;
            let mut next = [None::<Way>; 2];
            let mut from = [(0, false); 2];
            for (kind, way) in ways.into_iter().enumerate() {
                let Some(way) = way else { continue };
                let previous = kind == 1;
                let context = tokens::coefficient(shape, block, place, left, previous);
                let nearer = nearest - nearest.signum();
                for value in [nearest, nearer] {
                    let to = usize::from(value != 0);
                    let cost = way.cost
                        + missed(shape, exact[i], value, visible[i])
                        + self.price(context, tokens::zigzag(value));
                    if next[to].is_none_or(|best| cost < best.cost) {
                        next[to] = Some(Way {
                            cost,
                            count: way.count + to,
                        });
                        from[to] = (value, previous);
                    }
                }
            }
            back.push(from);
            ways = next;
            left -= usize::from(last[i] != 0);
            rest -= missed(shape, exact[i], 0, visible[i]);
            if let Some(way) = ways[1] {
                let cost = way.cost + rest + count_price(way.count);
                if cost < end.0 {
                    end = (cost, place + 1);
                }
            }
        }

        let mut steps = vec![0; exact.len()];
        let mut kind = true;
        for (&i, from) in order.iter().zip(&back).take(end.1).rev() {
            let (value, previous) = from[usize::from(kind)];
            steps[i] = value;
            kind = previous;
        }
        steps
    }
}

/// The error of coding `exact` as `steps`, over the area of the transform.
fn missed(shape: Shape, exact: f32, steps: i32, visible: f32) -> f32 {
    let missed = (exact - decoded(steps as f32)) * visible;
    shape.blocks() as f32 * missed * missed
}

#[cfg(test)]
mod tests {
    use gamut_bitstream::jxl::Histogram;

    use super::*;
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

    /// The least cost of all ways to take each coefficient at its nearest step or one nearer to zero.
    fn least(search: &Search<'_>, shape: Shape, exact: &[f32], visible: &[f32]) -> f32 {
        let nearest: Vec<i32> = exact.iter().map(|v| v.round() as i32).collect();
        let expected = expected(shape, &nearest);
        let places: Vec<usize> = (0..exact.len()).filter(|&i| nearest[i] != 0).collect();
        (0..1 << places.len())
            .map(|choice| {
                let mut steps = nearest.clone();
                for (bit, &i) in places.iter().enumerate() {
                    if choice >> bit & 1 == 1 {
                        steps[i] -= steps[i].signum();
                    }
                }
                search.cost(shape, 1, exact, visible, &steps, expected)
            })
            .fold(f32::INFINITY, f32::min)
    }

    /// How many of 60 searches find the best way of all, and how much more the others cost at most.
    fn found(shape: Shape, prices: &Prices) -> (usize, f32) {
        let orders = default_orders();
        let mut noise = Noise(1);
        let mut best = 0;
        let mut worst = 1.0f32;
        for _ in 0..60 {
            let search = Search {
                prices,
                orders: &orders,
                bit_price: 0.02 + 0.1 * noise.next(),
            };
            let mut exact = vec![0.0; shape.area()];
            // Up to 8 that are not zero, within the first 30 places.
            for _ in 0..8 {
                let place = shape.blocks() + (noise.next() * 30.0) as usize;
                exact[shape.scan()[place]] = 5.0 * noise.next() - 2.5;
            }
            let visible: Vec<f32> = exact.iter().map(|_| 0.5 + noise.next()).collect();
            let steps = search.round(shape, 1, &exact, &visible);
            let nearest: Vec<i32> = exact.iter().map(|v| v.round() as i32).collect();
            let expected = expected(shape, &nearest);
            let cost = search.cost(shape, 1, &exact, &visible, &steps, expected);
            let ratio = cost / least(&search, shape, &exact, &visible);
            best += usize::from(ratio < 1.0 + 1e-5);
            worst = worst.max(ratio);
        }
        (best, worst)
    }

    /// Where a price does not depend on what came before, nothing is approximate but the price of the
    /// count.
    #[test]
    fn the_best_way_is_found_at_the_same_prices_everywhere() {
        let prices = prices(false);
        for shape in [Shape::ONE, Shape::new(1, 0)] {
            let found = found(shape, &prices);
            assert!(found.0 >= 58 && found.1 < 1.0135, "{shape:?}: {found:?}");
        }
    }

    #[test]
    fn nearly_the_best_way_is_found_where_prices_go_by_context() {
        let prices = prices(true);
        for shape in [Shape::ONE, Shape::new(1, 0)] {
            let found = found(shape, &prices);
            assert!(found.0 >= 58 && found.1 < 1.0135, "{shape:?}: {found:?}");
        }
    }

    #[test]
    fn a_free_bit_changes_nothing() {
        let (prices, orders) = (prices(true), default_orders());
        let search = Search {
            prices: &prices,
            orders: &orders,
            bit_price: 0.0,
        };
        let mut noise = Noise(3);
        let exact: Vec<f32> = (0..64).map(|_| 8.0 * noise.next() - 4.0).collect();
        let nearest: Vec<i32> = exact.iter().map(|v| v.round() as i32).collect();
        // The place of the LF sample is not coded, and keeps what it has or is zero.
        let steps = search.round(Shape::ONE, 0, &exact, &[1.0; 64]);
        assert_eq!(steps[1..], nearest[1..]);
    }
}

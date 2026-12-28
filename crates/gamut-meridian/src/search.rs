//! Choosing the coefficients by error and bits together, at the prices of the entropy coder.
//!
//! Rounding to the nearest step gives the least error. A coefficient one step nearer to zero often
//! takes fewer bits than its error is worth, most of all where it ends a long run of zeros.

use gamut_bitstream::jxl::{Prices, Symbol};

use crate::quant::decoded;
use crate::shape::Shape;
use crate::tokens::{self, Block, Model, expected};

/// How often the counts that the contexts depend on are taken from the last result.
const PASSES: usize = 2;

/// What a choice is judged by.
pub struct Search<'a> {
    pub prices: &'a Prices,
    pub model: &'a Model,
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
    /// The number of steps for each of `exact`, the coefficients of channel `c` in steps, where Y's LF
    /// image has `lf`. `visible` is
    /// how many steps of visibility a step is.
    pub fn round(
        &self,
        shape: Shape,
        c: usize,
        lf: i32,
        exact: &[f32],
        visible: &[f32],
    ) -> Vec<i32> {
        let order = &self.model.orders[shape.size()][c];
        let mut best: Vec<i32> = exact.iter().map(|v| v.round() as i32).collect();
        let expected = expected(shape, &best);
        let mut least = self.cost(shape, c, lf, exact, visible, &best, expected);
        let mut last = best.clone();
        for _ in 0..PASSES {
            last = self.pass(
                shape,
                self.block(shape, c, lf),
                order,
                exact,
                visible,
                &last,
                expected,
            );
            let cost = self.cost(shape, c, lf, exact, visible, &last, expected);
            if cost < least {
                least = cost;
                best.clone_from(&last);
            }
        }
        best
    }

    fn block(&self, shape: Shape, c: usize, lf: i32) -> Block {
        let contexts = &self.model.contexts;
        (contexts.of(shape, c, lf), contexts.count())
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
        lf: i32,
        exact: &[f32],
        visible: &[f32],
        steps: &[i32],
        expected: usize,
    ) -> f32 {
        let mut cost: f32 = shape
            .coded()
            .map(|i| missed(shape, exact[i], steps[i], visible[i]))
            .sum();
        let order = &self.model.orders[shape.size()][c];
        tokens::channel(
            shape,
            self.block(shape, c, lf),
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
        block: Block,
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

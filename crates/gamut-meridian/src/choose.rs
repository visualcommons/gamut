//! Which transforms cover the image.
//!
//! Each square of 64 × 64 pixels is divided the cheapest way, by an estimate of the bits and of the
//! error of every transform that fits. Every division is tried that halving, and halving the halves
//! either way, leads to.

use std::collections::HashMap;

use crate::chroma::{Shares, Spectrum, factors};
use crate::quant::{Factors, Quantizer, error, nearest};
use crate::search::Search;
use crate::shape::{SIZES, Shape, Split};
use crate::tokens::expected;
use crate::tuning::Tuning;

/// The side of the largest transform, in blocks.
pub const SQUARE: usize = 8;

/// The estimated bits of a coefficient of one step, its sign and the zeros before it included, and of
/// each doubling.
const BITS_FOR_ONE: f32 = 3.5;
const BITS_FOR_DOUBLE: f32 = 1.5;
/// The estimated bits of a transform with no coefficients: its kind and three counts.
const BITS_FOR_TRANSFORM: f32 = 6.0;
/// The estimated bits of a transform's kind alone.
const BITS_FOR_KIND: f32 = 2.0;

/// The part of a transform's cost with rounded coefficients that is left when they are searched for, at
/// least. Rarely it is less.
const SEARCHED_AT_LEAST: f32 = 0.85;

/// A transform in its place, relative to the square.
#[derive(Debug, Clone)]
pub struct Placed {
    pub x: usize,
    pub y: usize,
    pub spectrum: Spectrum,
}

/// Judges transforms.
pub struct Judge<'a> {
    quantizer: &'a Quantizer,
    /// How many steps of visibility a step is.
    visible: [[Vec<f32>; 3]; SIZES],
    /// The longest side allowed, in blocks.
    longest: usize,
    /// Whether a block may be two transforms.
    small: bool,
    bit_price: f32,
    /// The estimated bits of a coefficient of each number of steps; the last is for all from there on.
    bits: Vec<f32>,
    only: Option<i32>,
    /// How errors count.
    loss: Factors,
    /// Whether the coefficients are searched for to judge a transform, rather than rounded.
    thorough: bool,
    /// What to price the coefficients with, or `None` for an estimate.
    search: Option<&'a Search<'a>>,
}

impl<'a> Judge<'a> {
    pub fn new(quantizer: &'a Quantizer, tuning: &Tuning, search: Option<&'a Search<'a>>) -> Self {
        Self {
            quantizer,
            visible: quantizer.visibilities(),
            longest: tuning.longest,
            small: tuning.small,
            bit_price: tuning.bit_price,
            bits: core::iter::once(0.0)
                .chain((1..1024).map(|size| BITS_FOR_ONE + BITS_FOR_DOUBLE * (size as f32).log2()))
                .collect(),
            only: tuning.only,
            loss: tuning.loss.into(),
            thorough: tuning.thorough,
            search,
        }
    }

    /// The cost of a transform, in squared steps of error over its area. It is only roughly that if it is
    /// certain, or nearly, to be more than `limit`.
    fn cost(&self, spectrum: &Spectrum, shares: Shares, limit: f32) -> f32 {
        if let Some(search) = self.search {
            let rounded = self.priced(search, spectrum, shares);
            return if self.thorough && SEARCHED_AT_LEAST * rounded < limit {
                let search = search.at_price(spectrum.price);
                self.searched(&search, spectrum, shares)
            } else {
                rounded
            };
        }
        let Spectrum {
            shape,
            hf,
            coefficients,
            ..
        } = spectrum;
        let (_, luma_decoded) = self.quantizer.luma(*shape, *hf, &coefficients[1]);
        let shares = factors(shares);
        let (mut missed, mut bits) = (0.0f32, 0.0f32);
        for (c, values) in coefficients.iter().enumerate() {
            let share = [shares[0], 0.0, shares[1]][c];
            let mut exact = self.quantizer.in_steps(*shape, c, *hf, values);
            if c != 1 {
                let luma = self.quantizer.in_steps(*shape, c, *hf, &luma_decoded);
                for (exact, luma) in exact.iter_mut().zip(luma) {
                    *exact -= share * luma;
                }
            }
            let steps: Vec<i32> = exact.iter().map(|&v| nearest(v)).collect();
            missed += error(
                *shape,
                &exact,
                &steps,
                &self.visible[shape.size()][c],
                self.loss,
            );
            for line in shape.coded_lines() {
                let sizes = steps[line].iter().map(|steps| steps.unsigned_abs());
                bits += sizes
                    .map(|size| self.bits[(size as usize).min(self.bits.len() - 1)])
                    .sum::<f32>();
            }
        }
        shape.blocks() as f32 * missed
            + self.bit_price * spectrum.price * (bits + BITS_FOR_TRANSFORM)
    }

    /// The same, at the prices of the entropy coder.
    fn priced(&self, search: &Search<'_>, spectrum: &Spectrum, shares: Shares) -> f32 {
        let Spectrum {
            shape,
            hf,
            price,
            coefficients: [x, y, b],
        } = spectrum;
        let search = search.at_price(*price);
        let (luma, taken) = self.quantizer.luma(*shape, *hf, y);
        let [in_x, in_b] = factors(shares);
        let rest = |chroma: &[f32], share: f32| -> Vec<f32> {
            let pairs = chroma.iter().zip(&taken);
            pairs.map(|(v, y)| v - share * y).collect()
        };
        let cost = |c: usize, coefficients: &[f32], steps: Option<&[i32]>| {
            let exact = self.quantizer.in_steps(*shape, c, *hf, coefficients);
            let nearest = || exact.iter().map(|&v| nearest(v)).collect();
            let steps = steps.map_or_else(nearest, <[i32]>::to_vec);
            let visible = &self.visible[shape.size()][c];
            search.cost(*shape, c, &exact, visible, &steps, expected(*shape, &steps))
        };
        self.bit_price * price * BITS_FOR_KIND
            + cost(0, &rest(x, in_x), None)
            + cost(1, y, Some(&luma))
            + cost(2, &rest(b, in_b), None)
    }

    /// The same, of the coefficients that a search finds.
    fn searched(&self, search: &Search<'_>, spectrum: &Spectrum, shares: Shares) -> f32 {
        let Spectrum {
            shape,
            hf,
            price,
            coefficients: [x, y, b],
        } = spectrum;
        let round = |c: usize, coefficients: &[f32]| {
            let exact = self.quantizer.in_steps(*shape, c, *hf, coefficients);
            search.round(*shape, c, &exact, &self.visible[shape.size()][c])
        };
        let (luma, steps) = round(1, y);
        let taken = self.quantizer.taken(*shape, *hf, &steps);
        let [in_x, in_b] = factors(shares);
        let chroma = |c: usize, chroma: &[f32], share: f32| {
            let pairs = chroma.iter().zip(&taken);
            let rest: Vec<f32> = pairs.map(|(v, y)| v - share * y).collect();
            round(c, &rest).0
        };
        self.bit_price * price * BITS_FOR_KIND + luma + chroma(0, x, in_x) + chroma(2, b, in_b)
    }

    /// The cheapest division of a `width` by `height` part of the image, of at most [`SQUARE`] blocks a
    /// side. `transform` gives the spectrum of a shape at a place in it.
    ///
    /// Each rectangle is one transform, or is cut in halves, across or down, that are divided the same way.
    pub fn divide(
        &self,
        (width, height): (usize, usize),
        shares: Shares,
        transform: &impl Fn(Shape, usize, usize) -> Spectrum,
    ) -> Vec<Placed> {
        let price = |shape: Shape, x: usize, y: usize, limit: f32| match self.only {
            // The one wanted beats all others.
            Some(only) if only == shape.code() => 0.0,
            Some(_) => shape.blocks() as f32,
            None => self.cost(&transform(shape, x, y), shares, limit),
        };
        let mut division = Division {
            size: (width, height),
            longest: self.longest,
            small: self.small,
            price,
            known: HashMap::new(),
        };
        let mut placed = Vec::new();
        let mut parts = vec![((0, 0), WHOLE)];
        while let Some((at, part)) = parts.pop() {
            match division.cheapest(at, part).1 {
                Some(Cut::None(shape)) => placed.push(Placed {
                    x: at.0,
                    y: at.1,
                    spectrum: transform(shape, at.0, at.1),
                }),
                Some(cut) => {
                    let (half, second) = halves(at, part, cut);
                    parts.extend([(second, half), (at, half)]);
                }
                None => {}
            }
        }
        placed
    }
}

/// The largest part that is divided.
const WHOLE: Shape = Shape::new(3, 3);

/// What becomes of a rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    /// One transform.
    None(Shape),
    /// A left and a right half.
    Across,
    /// An upper and a lower half.
    Down,
}

/// The size of the halves of `part`, and where the second is.
fn halves((x, y): (usize, usize), part: Shape, cut: Cut) -> (Shape, (usize, usize)) {
    let (width, height) = (part.columns().ilog2() as u8, part.rows().ilog2() as u8);
    if cut == Cut::Across {
        let half = Shape::new(width - 1, height);
        (half, (x + half.columns(), y))
    } else {
        let half = Shape::new(width, height - 1);
        (half, (x, y + half.rows()))
    }
}

/// The first block of a rectangle, and its columns and rows.
type Part = ((usize, usize), (usize, usize));

/// The search for a division.
struct Division<F> {
    /// The size of what is divided, which may be less than a square.
    size: (usize, usize),
    longest: usize,
    /// Whether a block may be two transforms.
    small: bool,
    /// The cost of a transform at a place, or anything above a limit if it is more than that.
    price: F,
    /// What was found for each rectangle.
    known: HashMap<Part, (f32, Option<Cut>)>,
}

impl<F: Fn(Shape, usize, usize, f32) -> f32> Division<F> {
    /// The least cost of the rectangle at `at` of the size of `part`, and what becomes of it: `None` if it
    /// is outside the image.
    fn cheapest(&mut self, at: (usize, usize), part: Shape) -> (f32, Option<Cut>) {
        let (x, y) = at;
        let (width, height) = self.size;
        if x >= width || y >= height {
            return (0.0, None);
        }
        let key = (at, (part.columns(), part.rows()));
        if let Some(known) = self.known.get(&key) {
            return *known;
        }
        let mut best = (f32::INFINITY, None);
        // Halves first: a larger transform has to be better.
        let cuts = [
            (part.columns() > 1, Cut::Across),
            (part.rows() > 1, Cut::Down),
        ];
        for (_, cut) in cuts.into_iter().filter(|(can, _)| *can) {
            let (half, second) = halves(at, part, cut);
            let cost = self.cheapest(at, half).0 + self.cheapest(second, half).0;
            if cost < best.0 {
                best = (cost, Some(cut));
            }
        }
        // A part cut by the image's edge can only be divided further.
        let inside = x + part.columns() <= width && y + part.rows() <= height;
        if inside && part.long() <= self.longest && Shape::ALL.contains(&part) {
            let halved = [Split::Above, Split::Beside].map(Shape::split);
            let more = if part == Shape::ONE && self.small {
                &halved[..]
            } else {
                &[]
            };
            for shape in core::iter::once(&part).chain(more) {
                let cost = (self.price)(*shape, x, y, best.0);
                if cost < best.0 {
                    best = (cost, Some(Cut::None(*shape)));
                }
            }
        }
        self.known.insert(key, best);
        best
    }
}

#[cfg(test)]
mod tests {
    use gamut_bitstream::jxl::{Histogram, Prices};

    use super::*;
    use crate::dct::Dct;
    use crate::quant::{Balance, Loss, decoded};
    use crate::tokens::{CONTEXTS, default_orders};
    use crate::xyb::BLOCK;

    const SIDE: usize = SQUARE * BLOCK;

    /// What `tuning` divides a grey picture of Y into, `width` by `height` blocks in size.
    fn placed(
        tuning: &Tuning,
        (width, height): (usize, usize),
        pixel: impl Fn(usize, usize) -> f32,
    ) -> Vec<Placed> {
        let quantizer = Quantizer::new(1.0, &[1.0], Balance::USUAL).0;
        let dct = Dct::new();
        let y: Vec<f32> = (0..SIDE * SIDE)
            .map(|i| pixel(i % SIDE, i / SIDE))
            .collect();
        let transform = |shape: Shape, x: usize, row: usize| {
            let luma = dct.forward(shape, &y, (row * SIDE + x) * BLOCK, SIDE);
            Spectrum {
                shape,
                hf: 10,
                price: 1.0,
                // With the default shares, no X or B is left.
                coefficients: [vec![0.0; shape.area()], luma.clone(), luma],
            }
        };
        let judge = Judge::new(&quantizer, tuning, None);
        let mut placed = judge.divide((width, height), [0; 2], &transform);
        placed.sort_by_key(|p| (p.y, p.x));
        placed
    }

    /// The same, as the place and the size in blocks of each transform.
    fn divided(
        tuning: &Tuning,
        size: (usize, usize),
        pixel: impl Fn(usize, usize) -> f32,
    ) -> Vec<(usize, usize, usize, usize)> {
        placed(tuning, size, pixel)
            .iter()
            .map(|p| {
                (
                    p.x,
                    p.y,
                    p.spectrum.shape.columns(),
                    p.spectrum.shape.rows(),
                )
            })
            .collect()
    }

    fn up_to(longest: usize) -> Tuning {
        Tuning {
            longest,
            ..Tuning::PLAIN
        }
    }

    #[test]
    fn a_cost_is_the_visible_error_and_the_price_of_the_bits() {
        let quantizer = Quantizer::new(1.0, &[1.0], Balance::USUAL).0;
        let shape = Shape::new(1, 0);
        let judge = Judge::new(&quantizer, &Tuning::PLAIN, None);
        let step = |c: usize, i: usize| 1.0 / (quantizer.steps(shape, c)[i] * 10.0);
        let mut spectrum = Spectrum {
            shape,
            hf: 10,
            price: 1.0,
            coefficients: [0; 3].map(|_| vec![0.0; 128]),
        };
        let [x, y, b] = &mut spectrum.coefficients;
        // The lowest frequencies do not count.
        for plane in [&mut *x, y, b] {
            plane[..2].fill(1000.0);
        }
        // 4, which the decoder takes for 4 - 0.145 / 4. All of it is in X and in B too.
        y[17] = 4.25 * step(1, 17);
        x[17] = 3.963_75 * step(1, 17);
        b[17] = 3.963_75 * step(1, 17);
        // None, and -2, taken for -2 + 0.145 / 2.
        x[2] = 0.3 * step(0, 2);
        b[40] = -2.1 * step(2, 40);
        let missed = [(1, 17, 0.286_25), (0, 2, 0.3), (2, 40, 0.172_5f32)].map(|(c, i, steps)| {
            let visible = quantizer.like_the_smallest(shape, c)[i] / quantizer.steps(shape, c)[i];
            (steps * visible).powi(2)
        });
        // 3.5 bits and 1.5 for each doubling, for 4 and for 2, and 6 for the transform.
        let expected = 2.0 * missed.iter().sum::<f32>() + 0.12 * (6.5 + 5.0 + 6.0);
        // A share of 84 / 84 of Y in X, and the default 1 in B.
        let cost = judge.cost(&spectrum, [84, 0], f32::INFINITY);
        assert!((cost - expected).abs() < 1e-3, "{cost} {expected}");
    }

    /// The coder's prices for each channel's coefficients at the nearest step, chroma after its share of Y,
    /// and 2 bits for the kind.
    #[test]
    fn a_priced_cost_is_that_of_the_three_channels() {
        let quantizer = Quantizer::new(1.0, &[1.0], Balance::USUAL).0;
        let shape = Shape::new(1, 0);
        let mut histogram = Histogram::new();
        for value in [0, 0, 0, 0, 1, 1, 2, 3] {
            histogram.add(value);
        }
        let prices = Prices::new(&vec![histogram; CONTEXTS]);
        let orders = default_orders();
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
        let tuning = Tuning {
            bit_price: 0.3,
            ..Tuning::PLAIN
        };
        let judge = Judge::new(&quantizer, &tuning, Some(&search));
        // Steps wanted for each channel, and what is coded for them.
        let step = |c: usize, i: usize| 1.0 / (quantizer.steps(shape, c)[i] * 10.0);
        let wanted = [(17, [1.2f32, 1.9, 0.0]), (40, [0.0, -1.1, 2.3])];
        let mut coefficients = [0; 3].map(|_| vec![0.0; 128]);
        let mut exact = [0; 3].map(|_| vec![0.0; 128]);
        for (i, steps) in wanted {
            let taken = decoded(steps[1].round()) * step(1, i);
            // A share of 42 / 84 of Y in X, and the default 1 in B.
            for (c, share) in [(0, 0.5), (1, 0.0), (2, 1.0)] {
                exact[c][i] = steps[c];
                coefficients[c][i] = steps[c] * step(c, i) + share * taken;
            }
        }
        let mut expected = 0.3 * 2.0;
        for (c, exact) in exact.iter().enumerate() {
            let steps: Vec<i32> = exact.iter().map(|v| v.round() as i32).collect();
            let visible = &quantizer.visibilities()[shape.size()][c];
            // At most two, shared out among two blocks.
            expected += search.cost(shape, c, exact, visible, &steps, 1);
        }
        let spectrum = Spectrum {
            shape,
            hf: 10,
            price: 1.0,
            coefficients,
        };
        let cost = judge.cost(&spectrum, [42, 0], f32::INFINITY);
        assert!((cost - expected).abs() < 1e-3, "{cost} {expected}");
    }

    /// What a search finds for each channel, at twice the price of a bit, with chroma after its share of the
    /// Y that was found. It is only searched for where rounding comes near the limit.
    #[test]
    fn a_thorough_cost_is_that_of_what_a_search_finds() {
        let quantizer = Quantizer::new(1.0, &[1.0], Balance::USUAL).0;
        let shape = Shape::new(1, 0);
        let mut histogram = Histogram::new();
        for value in [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4] {
            histogram.add(value);
        }
        let prices = Prices::new(&vec![histogram; CONTEXTS]);
        let orders = default_orders();
        let none = Loss {
            shrunk: 0.0,
            zeroed: 0.0,
        };
        let search = Search {
            prices: &prices,
            orders: &orders,
            bit_price: 0.1,
            loss: none.into(),
            thresholds: None,
        };
        let tuning = Tuning {
            bit_price: 0.3,
            thorough: true,
            ..Tuning::PLAIN
        };
        let judge = Judge::new(&quantizer, &tuning, Some(&search));
        let search = search.at_price(2.0);
        // Steps of Y, of which the last is not worth its bits, and of what is left of X and B.
        let exact = [[1.8f32, 0.0, 0.6], [1.9, -1.2, 0.6], [0.0, -1.9, 0.6]].map(|steps| {
            let mut exact = vec![0.0; 128];
            for (i, steps) in [17, 40, 120].into_iter().zip(steps) {
                exact[i] = steps;
            }
            exact
        });
        let found = [0, 1, 2].map(|c| {
            let visible = &quantizer.visibilities()[shape.size()][c];
            search.round(shape, c, &exact[c], visible)
        });
        assert_eq!((found[1].1[17], found[1].1[120]), (2, 0));
        let taken = quantizer.taken(shape, 10, &found[1].1);
        let coefficients = [0, 1, 2].map(|c| {
            // A share of 42 / 84 of Y in X, and the default 1 in B.
            let share = [0.5, 0.0, 1.0][c];
            let steps = quantizer.steps(shape, c);
            let all = exact[c].iter().zip(steps).zip(&taken);
            all.map(|((exact, steps), y)| exact / (steps * 10.0) + share * y)
                .collect()
        });
        let spectrum = Spectrum {
            shape,
            hf: 10,
            price: 2.0,
            coefficients,
        };
        let expected = 0.3 * 2.0 * 2.0 + found.iter().map(|(cost, _)| cost).sum::<f32>();
        let cost = judge.cost(&spectrum, [42, 0], f32::INFINITY);
        assert!((cost - expected).abs() < 1e-3, "{cost} {expected}");
        let rounded = judge.cost(&spectrum, [42, 0], 0.0);
        assert!(rounded > cost + 0.1, "{rounded} {cost}");
        // A limit a little below the rounded cost might be met, and one far below not.
        assert_eq!(judge.cost(&spectrum, [42, 0], 0.9 * rounded), cost);
        assert_eq!(judge.cost(&spectrum, [42, 0], 0.8 * rounded), rounded);
    }

    /// All transforms cost nothing here, and the first is as good as any.
    #[test]
    fn a_larger_transform_has_to_be_better() {
        let free = Tuning {
            bit_price: 0.0,
            ..up_to(4)
        };
        assert_eq!(divided(&free, (4, 4), |_, _| 0.0).len(), 16);
    }

    #[test]
    fn a_flat_square_is_one_transform_of_the_longest_allowed() {
        let whole = divided(&up_to(8), (8, 8), |_, _| 0.5);
        assert_eq!(whole, [(0, 0, 8, 8)]);
        let of = |longest| divided(&up_to(longest), (4, 4), |_, _| 0.5);
        assert_eq!(of(4), [(0, 0, 4, 4)]);
        assert_eq!(
            of(2),
            [(0, 0, 2, 2), (2, 0, 2, 2), (0, 2, 2, 2), (2, 2, 2, 2)]
        );
        assert_eq!(of(1).len(), 16);
    }

    /// The edge between two flat halves takes one number where a transform ends at it.
    #[test]
    fn a_block_is_divided_at_an_edge_if_that_is_allowed() {
        for (split, edge) in [
            (Split::Above, (|_, y| y >= 4) as fn(usize, usize) -> bool),
            (Split::Beside, |x, _| x >= 4),
        ] {
            let pixel = |x, y| if edge(x, y) { 0.6 } else { 0.4 };
            for (small, expected) in [(false, Shape::ONE), (true, Shape::split(split))] {
                let tuning = Tuning {
                    small,
                    ..Tuning::PLAIN
                };
                let found = placed(&tuning, (1, 1), pixel);
                assert_eq!(found.len(), 1);
                assert_eq!(found[0].spectrum.shape, expected);
            }
        }
    }

    /// Two columns and three rows of blocks: the last row's transforms cannot be higher than it.
    #[test]
    fn no_transform_crosses_the_edge() {
        let placed = divided(&up_to(4), (2, 3), |_, _| 0.5);
        assert_eq!(placed, [(0, 0, 2, 2), (0, 2, 2, 1)]);
    }

    /// A fine grain in the left half, and nothing in the right.
    #[test]
    fn a_busy_half_is_kept_apart_from_a_smooth_one() {
        let grain = |x: usize, y: usize| {
            let noise = (x * 37 + y * 101 + x * y * 13) % 17;
            if x < 2 * BLOCK {
                0.5 + noise as f32 * 0.01
            } else {
                0.5
            }
        };
        let placed = divided(&up_to(4), (4, 4), grain);
        assert!(
            placed
                .iter()
                .all(|(x, _, width, _)| x + width <= 2 || *x >= 2),
            "{placed:?}"
        );
        assert!(placed.contains(&(2, 0, 2, 4)), "{placed:?}");
    }
}

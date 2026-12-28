//! Coefficient orders made for the image (ISO/IEC 18181-1, I.3.2).

use gamut_bitstream::jxl::{BitWriter, EntropyCode, Histogram, Symbol};

use crate::contexts::BlockContexts;
use crate::shape::{SIZES, Shape, Split};
use crate::tokens::{self, Model, Orders, Transform};

/// The contexts of the numbers that state an order.
const ORDER_CONTEXTS: usize = 8;

/// The orders to code `transforms` in: for each size, one with the coefficients that are most often
/// not zero first, if that is estimated to save more than it takes to state.
pub fn choose(transforms: &[Transform], contexts: &BlockContexts) -> Orders {
    let defaults = tokens::default_orders();
    let mut model = Model {
        orders: defaults.clone(),
        contexts: contexts.clone(),
    };
    for shape in one_of_each_size() {
        let size = shape.size();
        let mine: Vec<&Transform> = transforms
            .iter()
            .filter(|t| t.shape.size() == size)
            .collect();
        if mine.is_empty() {
            continue;
        }
        let order = [0, 1, 2].map(|c| by_frequency(shape, &mine, c, &defaults[size][c]));
        let mut symbols = Vec::new();
        for (order, default) in order.iter().zip(&defaults[size]) {
            state(shape, order, default, |symbol| symbols.push(symbol));
        }
        let before = coefficient_bits(&mine, &model);
        let default = core::mem::replace(&mut model.orders[size], order);
        let after = coefficient_bits(&mine, &model) + estimate(&symbols, ORDER_CONTEXTS);
        if after >= before {
            model.orders[size] = default;
        }
    }
    model.orders
}

/// One shape for each size, in the order of the format's numbers for their orders.
fn one_of_each_size() -> [Shape; SIZES] {
    [
        Shape::ONE,
        Shape::split(Split::Quarters),
        Shape::new(1, 1),
        Shape::new(2, 2),
        Shape::new(0, 1),
        Shape::new(0, 2),
        Shape::new(1, 2),
        Shape::new(3, 3),
        Shape::new(2, 3),
    ]
}

/// The places of the coefficients of channel `c`, the lowest first as in `default` and then by how often
/// each is not zero. Those about equally often keep their default order, which is then cheap to state.
fn by_frequency(
    shape: Shape,
    transforms: &[&Transform],
    c: usize,
    default: &[usize],
) -> Vec<usize> {
    let mut counts = vec![0u32; shape.area()];
    for transform in transforms {
        for (count, value) in counts.iter_mut().zip(&transform.coefficients[c]) {
            *count += u32::from(*value != 0);
        }
    }
    let mut order = default.to_vec();
    order[shape.blocks()..].sort_by_key(|&place| rarity(counts[place], transforms.len()));
    order
}

/// How rare something seen `count` times in `of` is: two classes to each halving.
fn rarity(count: u32, of: usize) -> i32 {
    let share = (count as f32 + 0.5) / of as f32;
    (share.log2() * -2.0).round() as i32
}

/// The symbols that state `order` as a change of `default`: for each place in turn, how many of the
/// ones not yet taken come before it.
fn state(shape: Shape, order: &[usize], default: &[usize], mut emit: impl FnMut(Symbol)) {
    // Bits rather than logarithms: 0, 1, 2 to 3, 4 to 7 and so on.
    let context =
        |value: u32| ((u32::BITS - value.leading_zeros()) as usize).min(ORDER_CONTEXTS - 1);
    let mut rank = vec![0; default.len()];
    for (i, &place) in default.iter().enumerate() {
        rank[place] = i;
    }
    let first = shape.blocks();
    let mut left: Vec<usize> = (first..default.len()).collect();
    let mut skips: Vec<u32> = order[first..]
        .iter()
        .map(|&place| {
            let at = left.partition_point(|&other| other < rank[place]);
            left.remove(at);
            at as u32
        })
        .collect();
    while skips.last() == Some(&0) {
        skips.pop();
    }
    emit(Symbol {
        context: context(default.len() as u32),
        value: skips.len() as u32,
    });
    let mut last = 0;
    for skip in skips {
        emit(Symbol {
            context: context(last),
            value: skip,
        });
        last = skip;
    }
}

/// An estimate of the bits the coefficients of `transforms` take in `orders`. Predictions from
/// neighbours are left out: an order does not change the counts.
fn coefficient_bits(transforms: &[&Transform], model: &Model) -> f32 {
    let mut symbols = Vec::new();
    for transform in transforms {
        let first = (transform.x, transform.y);
        let columns = transform.shape.columns();
        let one = core::iter::once(*transform);
        tokens::group(one, first, columns, model, |symbol| symbols.push(symbol));
    }
    estimate(&symbols, model.contexts.contexts())
}

/// The entropy of `symbols`, each context by itself: values up to 15 as they are, and larger ones by
/// their size with the rest as raw bits.
fn estimate(symbols: &[Symbol], contexts: usize) -> f32 {
    const DIRECT: u32 = 16;
    let mut counts = vec![[0u32; 48]; contexts];
    let mut bits = 0.0;
    for symbol in symbols {
        let kind = if symbol.value < DIRECT {
            symbol.value
        } else {
            bits += symbol.value.ilog2() as f32;
            DIRECT + symbol.value.ilog2()
        };
        counts[symbol.context][kind as usize] += 1;
    }
    for counts in counts {
        let total: u32 = counts.iter().sum();
        for count in counts.into_iter().filter(|&count| count > 0) {
            bits -= count as f32 * (count as f32 / total as f32).log2();
        }
    }
    bits
}

/// Writes which orders are not the default, and those.
pub fn write(w: &mut BitWriter, orders: &Orders) {
    let defaults = tokens::default_orders();
    let mut changed = 0;
    let mut symbols = Vec::new();
    for shape in one_of_each_size() {
        let size = shape.size();
        if orders[size] != defaults[size] {
            changed += 1 << shape.order();
            for (order, default) in orders[size].iter().zip(&defaults[size]) {
                state(shape, order, default, |symbol| symbols.push(symbol));
            }
        }
    }
    if changed == 0 {
        w.put(2, 2);
        return;
    }
    w.put(3, 2);
    w.put(changed, 13);
    let histograms = Histogram::of(&symbols, ORDER_CONTEXTS);
    EntropyCode::write(w, &histograms).write_symbols(w, &symbols);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_order_is_stated_by_what_it_skips() {
        let default = Shape::ONE.scan();
        let mut order = default.clone();
        // The fourth coded place comes first, and the rest move up.
        order[1..5].rotate_right(1);
        let mut symbols = Vec::new();
        state(Shape::ONE, &order, &default, |s| {
            symbols.push((s.context, s.value))
        });
        // 64 places have 7 bits, one number is given, and it is 3.
        assert_eq!(symbols, [(7, 1), (0, 3)]);
        // The last two changed over: 62 numbers, all 0 but the last, each in the context of the one
        // before.
        order.clone_from(&default);
        order.swap(62, 63);
        symbols.clear();
        state(Shape::ONE, &order, &default, |s| {
            symbols.push((s.context, s.value))
        });
        assert_eq!(symbols.len(), 63);
        assert_eq!((symbols[0], symbols[62]), ((7, 62), (0, 1)));
        assert!(symbols[1..62].iter().all(|s| *s == (0, 0)));
    }

    #[test]
    fn what_is_often_there_comes_first() {
        let transform = |x: usize, places: &[usize]| {
            let mut coefficients = [0; 3].map(|_| vec![0; 64]);
            for &place in places {
                coefficients[1][place] = 1;
            }
            Transform {
                x,
                y: 0,
                shape: Shape::ONE,
                hf: 1,
                lf: 0,
                coefficients,
            }
        };
        // The last place always, the first only once in four, which is four classes less.
        let transforms: Vec<_> = (0..200)
            .map(|i| transform(i, if i % 4 == 0 { &[63, 1] } else { &[63] }))
            .collect();
        let orders = choose(&transforms, &BlockContexts::default_map());
        assert_eq!(orders[0][1][..4], [0, 63, 1, 8]);
        // Nothing to gain in the channels that are empty, nor for the sizes that are not there.
        assert_eq!(orders[0][0], Shape::ONE.scan());
        assert_eq!(orders[1..], tokens::default_orders()[1..]);
        // With a single transform the order costs more than it saves.
        assert_eq!(
            choose(&transforms[..1], &BlockContexts::default_map()),
            tokens::default_orders()
        );
    }

    #[test]
    fn rarity_has_two_classes_to_a_halving() {
        // log2 of 0.5 / 200, 63.5 / 200 and 200.5 / 200 are -8.64, -1.66 and 0.004.
        assert_eq!([0, 63, 200].map(|count| rarity(count, 200)), [17, 3, 0]);
    }

    #[test]
    fn the_estimate_is_the_entropy() {
        let symbol = |context, value| Symbol { context, value };
        // One bit each for two equally likely values; none where there is one value.
        let symbols = [symbol(0, 1), symbol(0, 2), symbol(1, 5), symbol(1, 5)];
        assert_eq!(estimate(&symbols, 2), 2.0);
        // 40 is a size, 5, and 5 raw bits. No size is taken for a value: 11 is another.
        assert_eq!(estimate(&[symbol(0, 40)], 1), 5.0);
        assert_eq!(estimate(&[symbol(0, 40), symbol(0, 11)], 1), 5.0 + 2.0);
        // 15 is the last to stand for itself, and 16 the first size.
        assert_eq!(estimate(&[symbol(0, 15)], 1), 0.0);
        assert_eq!(estimate(&[symbol(0, 16)], 1), 4.0);
    }
}

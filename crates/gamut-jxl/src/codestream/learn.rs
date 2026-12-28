//! Making a decision tree for the planes it is to code.
//!
//! Greedy, from the root down. The samples in a context are parted in two by the property and threshold
//! that leave the fewest bits, each side with its own predictor. Bits are the entropy of the tokens of
//! the residuals, and the bits below them.

use super::modular::{Channel, ContextTree, PROPERTIES, Place, Predictor, TreeProperty, places};

/// What a decision and one more context cost, in bits: it has to save more. Contexts whose statistics are
/// alike share a distribution, so this is less than a distribution of its own takes.
const BITS_FOR_SPLIT: f32 = 24.0;
/// What a context's statistics cost to learn, for each token in use and each doubling of the samples, in
/// bits. Without it a tree fits the noise: a context of a few samples looks nearly free. In theory it is
/// 1/2; a little less gives the smallest files on whole photographs.
const BITS_TO_LEARN: f32 = 0.4;
/// The most decisions one after the other. Decoders of level 5 take 64.
const DEEPEST: usize = 40;
/// The most values a property is told apart by.
const BUCKETS: usize = 32;
/// How many predictors are tried where samples are parted, of those that do best before it.
const TRIED: usize = 2;
/// More than the tokens of numbers of 32 bits: see [`token`].
const TOKENS: usize = 128;

/// The token of a residual, and the number of bits below it: as in the streams that
/// `gamut_bitstream::jxl` writes, with 16 literal tokens and four for each power of two after them.
fn token(residual: i32) -> (u8, u8) {
    let value = ((residual << 1) ^ (residual >> 31)) as u32;
    if value < 16 {
        return (value as u8, 0);
    }
    let log = value.ilog2();
    let raw = log - 2;
    ((4 * log + (value >> raw) - 4) as u8, raw as u8)
}

/// How often each token occurs, and the bits below them.
#[derive(Clone)]
struct Counts {
    tokens: [u32; TOKENS],
    total: u32,
    raw: u32,
}

impl Counts {
    const NONE: Self = Self {
        tokens: [0; TOKENS],
        total: 0,
        raw: 0,
    };

    fn add(&mut self, (token, raw): (u8, u8)) {
        self.tokens[usize::from(token)] += 1;
        self.total += 1;
        self.raw += u32::from(raw);
    }
}

/// The samples of one channel, by what a tree goes by.
struct Samples {
    /// The bucket of each property of each sample.
    buckets: Vec<[u8; PROPERTIES]>,
    /// The largest value in each bucket but the last.
    thresholds: [Vec<i32>; PROPERTIES],
    /// What each predictor leaves of each sample.
    left: Vec<[(u8, u8); Predictor::ALL.len()]>,
    /// `n * log2(n)` for every count there can be.
    scaled_logs: Vec<f32>,
}

impl Samples {
    fn new(channels: &[Channel<'_>], index: usize) -> Self {
        let (mut values, mut left) = (Vec::new(), Vec::new());
        places(channels, index, |place: Place| {
            values.push(place.properties);
            let residuals = place.predictions.map(|p| place.sample.wrapping_sub(p));
            left.push(residuals.map(token));
        });
        let thresholds: [Vec<i32>; PROPERTIES] = core::array::from_fn(|property| {
            let mut sorted: Vec<i32> = values.iter().map(|v| v[property]).collect();
            sorted.sort_unstable();
            let at = |bucket: usize| sorted[(sorted.len() - 1) * bucket / BUCKETS];
            let mut thresholds: Vec<i32> = (1..BUCKETS).map(at).collect();
            thresholds.dedup();
            // Nothing is above the largest value.
            let largest = sorted[sorted.len() - 1];
            thresholds.retain(|threshold| *threshold < largest);
            thresholds
        });
        let buckets = values
            .iter()
            .map(|values| {
                core::array::from_fn(|p| {
                    thresholds[p].partition_point(|threshold| *threshold < values[p]) as u8
                })
            })
            .collect();
        let logs = (0..=values.len()).map(|n| n as f32 * (n.max(1) as f32).log2());
        Self {
            buckets,
            thresholds,
            left,
            scaled_logs: logs.collect(),
        }
    }

    /// The bits of `counts` less `without`, of which it has all.
    fn bits(&self, counts: &Counts, without: &Counts) -> f32 {
        let log = |n: u32| self.scaled_logs[n as usize];
        let tokens = counts.tokens.iter().zip(&without.tokens);
        let mut used = 0.0f32;
        let apart: f32 = tokens
            .filter(|(a, b)| a > b)
            .map(|(a, b)| {
                used += 1.0;
                log(a - b)
            })
            .sum();
        let total = counts.total - without.total;
        let learning = BITS_TO_LEARN * used * (total.max(1) as f32).log2();
        log(total) - apart + learning + (counts.raw - without.raw) as f32
    }

    /// The bits of the samples `at` with each predictor, the least first.
    fn predictors(&self, at: &[u32]) -> Vec<(f32, usize)> {
        let mut all: Vec<(f32, usize)> = (0..Predictor::ALL.len())
            .map(|p| {
                let mut counts = Counts::NONE;
                for i in at {
                    counts.add(self.left[*i as usize][p]);
                }
                (self.bits(&counts, &Counts::NONE), p)
            })
            .collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        all
    }

    /// The property and bucket at which the samples `at` are best parted, by any of `predictors`, and the
    /// bits of the two sides.
    fn best_split(&self, at: &[u32], predictors: &[(f32, usize)]) -> Option<(f32, usize, usize)> {
        let mut best: Option<(f32, usize, usize)> = None;
        for (property, thresholds) in self.thresholds.iter().enumerate() {
            // The least bits up to each bucket, and after it.
            let mut sides = vec![[f32::INFINITY; 2]; thresholds.len()];
            for (_, predictor) in predictors {
                let mut counts = vec![Counts::NONE; thresholds.len() + 1];
                for i in at {
                    let i = *i as usize;
                    counts[usize::from(self.buckets[i][property])].add(self.left[i][*predictor]);
                }
                let mut all = Counts::NONE;
                for bucket in &counts {
                    all.merge(bucket);
                }
                let mut below = Counts::NONE;
                for (sides, bucket) in sides.iter_mut().zip(&counts) {
                    if bucket.total > 0 {
                        below.merge(bucket);
                    }
                    if bucket.total == 0 || below.total == all.total {
                        continue;
                    }
                    sides[0] = sides[0].min(self.bits(&below, &Counts::NONE));
                    sides[1] = sides[1].min(self.bits(&all, &below));
                }
            }
            for (bucket, [below, above]) in sides.into_iter().enumerate() {
                let bits = below + above;
                if bits.is_finite() && best.is_none_or(|(least, ..)| bits < least) {
                    best = Some((bits, property, bucket));
                }
            }
        }
        best
    }

    /// The tree for the samples `at`.
    fn tree(&self, at: &mut [u32], depth: usize) -> ContextTree {
        let predictors = self.predictors(at);
        let (bits, predictor) = predictors[0];
        let split = if depth < DEEPEST && bits > BITS_FOR_SPLIT {
            self.best_split(at, &predictors[..TRIED])
        } else {
            None
        };
        match split {
            Some((parted, property, bucket)) if parted + BITS_FOR_SPLIT < bits => {
                let is_below = |i: &u32| usize::from(self.buckets[*i as usize][property]) <= bucket;
                at.sort_by_key(|i| !is_below(i));
                let count = at.partition_point(is_below);
                let (below, above) = at.split_at_mut(count);
                ContextTree::split(
                    TreeProperty::EACH[property],
                    self.thresholds[property][bucket],
                    self.tree(above, depth + 1),
                    self.tree(below, depth + 1),
                )
            }
            _ => ContextTree::Leaf(Predictor::ALL[predictor]),
        }
    }
}

impl Counts {
    fn merge(&mut self, other: &Self) {
        for (sum, count) in self.tokens.iter_mut().zip(&other.tokens) {
            *sum += count;
        }
        self.total += other.total;
        self.raw += other.raw;
    }
}

/// A tree for `channels`, each of which has its own part of it.
pub(super) fn tree(channels: &[Channel<'_>]) -> ContextTree {
    let mut trees = (0..channels.len()).map(|index| {
        let samples = Samples::new(channels, index);
        let mut at: Vec<u32> = (0..samples.left.len() as u32).collect();
        samples.tree(&mut at, channels.len())
    });
    let first = trees.next().unwrap_or(ContextTree::Leaf(Predictor::Zero));
    (0i32..).zip(trees).fold(first, |below, (index, own)| {
        ContextTree::split(TreeProperty::Channel, index, own, below)
    })
}

#[cfg(test)]
mod tests {
    use super::super::modular::FlatTree;
    use super::*;

    /// How many contexts the tree for `samples`, 64 to a row, has.
    fn contexts(samples: &[i32]) -> usize {
        FlatTree::new(&tree(&[Channel::rows(64, samples)])).contexts()
    }

    /// 64 rows of 64 numbers from 0 to 7 without a pattern.
    fn noise() -> Vec<i32> {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let next = || {
            // xorshift64*, of which the high bits are good.
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            (state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 61) as i32
        };
        core::iter::repeat_with(next).take(64 * 64).collect()
    }

    #[test]
    fn noise_has_few_contexts() {
        let contexts = contexts(&noise());
        assert!(contexts <= 3, "{contexts}");
    }

    /// Quiet on the left and loud on the right.
    #[test]
    fn unlike_parts_are_told_apart() {
        let loudness = |at: usize| if at % 64 < 32 { 0 } else { 30 };
        let samples = noise().into_iter().enumerate();
        let samples: Vec<i32> = samples.map(|(at, v)| v * loudness(at)).collect();
        assert!(contexts(&samples) >= 2);
    }

    #[test]
    fn the_bits_are_the_entropy_what_is_raw_and_what_is_learned() {
        let samples = Samples::new(&[Channel::rows(4, &[0; 16])], 0);
        let counts = |tokens: &[(u8, u8)]| {
            let mut counts = Counts::NONE;
            for token in tokens {
                counts.add(*token);
            }
            counts
        };
        // Two of each of four tokens: 2 bits each. The 2 of the fourth have 3 raw bits. The 8 are 3
        // doublings, which each token learns from.
        let eight = [0, 0, 1, 1, 2, 2].map(|token| (token, 0));
        let mut all = counts(&[eight.as_slice(), &[(20, 3), (20, 3)]].concat());
        let expected = 8.0 * 2.0 + 6.0 + BITS_TO_LEARN * 4.0 * 3.0;
        assert!((samples.bits(&all, &Counts::NONE) - expected).abs() < 1e-4);
        // The same without what is not to count, of which one token is all there is.
        let without = counts(&[(0, 0), (5, 0), (20, 3)]);
        all.merge(&without);
        assert!((samples.bits(&all, &without) - expected).abs() < 1e-4);
    }

    /// Of parts unlike each other the tree goes by what tells them apart, where they meet, and gives each
    /// the predictor that leaves nothing.
    #[test]
    fn a_split_is_where_the_parts_meet() {
        // 32 rows of noise, and below them a constant.
        let noise = noise();
        let samples: Vec<i32> = (0..64 * 64)
            .map(|at| if at < 32 * 64 { noise[at] * 100 } else { 7 })
            .collect();
        let ContextTree::Split {
            property,
            threshold,
            above,
            ..
        } = tree(&[Channel::rows(64, &samples)])
        else {
            panic!("the parts are unlike")
        };
        assert_eq!(property, TreeProperty::Row);
        // Buckets are two rows, and the first row of the constant still has noise above it.
        assert!((31..=33).contains(&threshold), "{threshold}");
        assert!(matches!(*above, ContextTree::Leaf(_)));
    }

    #[test]
    fn a_token_is_the_one_the_stream_has() {
        assert_eq!(token(0), (0, 0));
        assert_eq!(token(-1), (1, 0));
        assert_eq!(token(-8), (15, 0));
        // 16 and 17 share the first token with a raw bit below it, of which there are 2.
        assert_eq!(token(8), (16, 2));
        assert_eq!(token(-10), (16, 2));
        assert_eq!(token(10), (17, 2));
        assert_eq!(token(i32::MIN), (127, 29));
    }
}

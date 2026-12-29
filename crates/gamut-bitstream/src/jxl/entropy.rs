//! JPEG XL's entropy-coded streams (ISO/IEC 18181-1, C.1 to C.3): integers split into a coded token
//! and raw bits, contexts clustered onto a few distributions, and the tokens coded with
//! rANS.

use super::ans::{ALPHABET, Distribution, LOG_ALPHABET, State, SymbolCoder};
use super::bits::BitWriter;

/// Integers below this are their own token.
const SPLIT: u32 = 16;

/// One integer to code, in the context it is coded in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Symbol {
    /// The context, an index into the stream's histograms.
    pub context: usize,
    /// The integer.
    pub value: u32,
}

/// An integer split by the one hybrid-integer configuration used here: [`SPLIT`] literal tokens,
/// then four tokens per power of two, for the two bits below the leading one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Token {
    /// The entropy-coded part.
    token: u32,
    /// The bits below it, written raw.
    raw: u32,
    /// How many raw bits there are.
    raw_bits: u32,
}

impl Token {
    /// Splits `value`.
    fn new(value: u32) -> Self {
        if value < SPLIT {
            return Self {
                token: value,
                raw: 0,
                raw_bits: 0,
            };
        }
        let log = value.ilog2();
        let raw_bits = log - 2;
        // The leading one and the two bits below it: 4 to 7.
        let top = value >> raw_bits;
        Self {
            token: 4 * log + top - 4,
            raw: value - (top << raw_bits),
            raw_bits,
        }
    }

    /// Writes the split's configuration: 4 literal bits, 2 bits below the leading one in the
    /// token, none of the lowest.
    fn write_configuration(w: &mut BitWriter) {
        w.put(4, 3);
        w.put(2, 3);
        w.put(0, 2);
    }
}

/// How often each token occurs in a context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Histogram([u64; ALPHABET]);

impl Default for Histogram {
    fn default() -> Self {
        Self::new()
    }
}

impl Histogram {
    /// A histogram of nothing.
    #[must_use]
    pub const fn new() -> Self {
        Self([0; ALPHABET])
    }

    /// One histogram per context, counting `symbols`, whose contexts are all below `contexts`.
    #[must_use]
    pub fn of(symbols: &[Symbol], contexts: usize) -> Vec<Self> {
        let mut histograms = vec![Self::new(); contexts];
        for symbol in symbols {
            histograms[symbol.context].add(symbol.value);
        }
        histograms
    }

    /// Counts one more `value`.
    pub fn add(&mut self, value: u32) {
        self.0[Token::new(value).token as usize] += 1;
    }

    /// Both histograms' counts together.
    fn merged(&self, other: &Self) -> Self {
        Self(core::array::from_fn(|token| self.0[token] + other.0[token]))
    }

    /// How many values were counted.
    fn total(&self) -> u64 {
        self.0.iter().sum()
    }

    /// An estimate of the bits a distribution of its own costs these counts: their entropy, and
    /// the coded table at [`TABLE_BITS`] plus [`TOKEN_BITS`] per token in use.
    fn cost(&self) -> f64 {
        let scaled_log = |count: u64| count as f64 * (count as f64).log2();
        let used = || self.0.iter().filter(|&&count| count > 0);
        let entropy = used().fold(scaled_log(self.total().max(1)), |bits, &count| {
            bits - scaled_log(count)
        });
        entropy + TABLE_BITS + TOKEN_BITS * used().count() as f64
    }
}

/// The fixed part of a coded distribution, in bits: its integer configuration and its form,
/// precision and length fields.
const TABLE_BITS: f64 = 20.0;
/// The part of a coded distribution each token in use adds, in bits: a magnitude and some of the
/// bits below it.
const TOKEN_BITS: f64 = 6.0;

/// The most clusters a context map may name (C.2.2).
const MAX_CLUSTERS: usize = 256;

/// Groups `histograms` into clusters that share a distribution. Returns each context's cluster and
/// each cluster's counts.
///
/// Contexts that were placed early met other clusters than there are in the end, so each is then moved to
/// the one that codes it in the fewest bits, for as long as that saves some.
fn cluster(histograms: &[Histogram]) -> (Vec<usize>, Vec<Histogram>) {
    let (mut map, mut clusters) = greedy(histograms);
    let bits = |clusters: &[Histogram]| clusters.iter().map(Histogram::cost).sum::<f64>();
    let mut least = bits(&clusters);
    for _ in 0..REFINEMENTS {
        let (moved, parted) = refined(histograms, &clusters);
        let now = bits(&parted);
        if now >= least {
            break;
        }
        (map, clusters, least) = (moved, parted, now);
    }
    (map, clusters)
}

/// The most times that contexts are moved between clusters.
const REFINEMENTS: usize = 8;

/// Moves every context to the one of `clusters` whose distribution codes it in the fewest bits, and leaves
/// out those that none is left in.
fn refined(histograms: &[Histogram], clusters: &[Histogram]) -> (Vec<usize>, Vec<Histogram>) {
    // The bits of each token. One that a cluster does not have is priced as if seen a quarter of a time.
    let prices: Vec<[f64; ALPHABET]> = clusters
        .iter()
        .map(|cluster| {
            let total = cluster.total().max(1) as f64;
            cluster.0.map(|n| (total / (n as f64).max(0.25)).log2())
        })
        .collect();
    let mut moved = vec![Histogram::new(); clusters.len()];
    let nearest: Vec<usize> = histograms
        .iter()
        .map(|histogram| {
            let used: Vec<(usize, u64)> = (0..).zip(histogram.0).filter(|(_, n)| *n > 0).collect();
            let bits = |prices: &[f64; ALPHABET]| -> f64 {
                used.iter()
                    .map(|(token, n)| *n as f64 * prices[*token])
                    .sum()
            };
            let all = prices.iter().map(bits).enumerate();
            let best = all.min_by(|(_, a), (_, b)| a.total_cmp(b));
            best.map_or(0, |(cluster, _)| cluster)
        })
        .collect();
    for (histogram, cluster) in histograms.iter().zip(&nearest) {
        moved[*cluster] = moved[*cluster].merged(histogram);
    }
    // Contexts without any counts are all in the first cluster, which may have no others.
    let mut kept = vec![false; clusters.len()];
    for cluster in &nearest {
        kept[*cluster] = true;
    }
    let mut numbers = vec![0; clusters.len()];
    let mut next = 0;
    for (number, kept) in numbers.iter_mut().zip(&kept) {
        *number = next;
        next += usize::from(*kept);
    }
    let map = nearest
        .into_iter()
        .map(|cluster| numbers[cluster])
        .collect();
    let left = moved.into_iter().zip(kept).filter(|(_, kept)| *kept);
    (map, left.map(|(histogram, _)| histogram).collect())
}

/// Greedy, from the fullest context down: a context joins the cluster it adds the fewest bits to,
/// unless a distribution of its own costs fewer still and there are not yet [`MAX_CLUSTERS`].
fn greedy(histograms: &[Histogram]) -> (Vec<usize>, Vec<Histogram>) {
    let mut order: Vec<usize> = (0..histograms.len()).collect();
    order.sort_by_key(|&context| core::cmp::Reverse(histograms[context].total()));
    let mut clusters: Vec<(Histogram, f64)> = Vec::new();
    let mut map = vec![0; histograms.len()];
    for context in order {
        let histogram = &histograms[context];
        // What each choice adds, a cluster of the context's own last where one more may be named.
        let joined = clusters
            .iter()
            .map(|(counts, cost)| counts.merged(histogram).cost() - cost);
        let (best, _) = joined
            .chain((clusters.len() < MAX_CLUSTERS).then(|| histogram.cost()))
            .enumerate()
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .unwrap_or_default();
        map[context] = best;
        let merged = clusters
            .get(best)
            .map_or_else(|| histogram.clone(), |(counts, _)| counts.merged(histogram));
        let cost = merged.cost();
        match clusters.get_mut(best) {
            Some(cluster) => *cluster = (merged, cost),
            None => clusters.push((merged, cost)),
        }
    }
    (
        map,
        clusters.into_iter().map(|(counts, _)| counts).collect(),
    )
}

/// Writes which of `clusters` clusters each context uses (C.2.2), in the shorter of the two forms.
fn write_context_map(w: &mut BitWriter, map: &[usize], clusters: usize) {
    // An entropy-coded stream of its own, without the move-to-front transform.
    let mut coded = BitWriter::default();
    coded.put(0, 2);
    let symbols: Vec<Symbol> = map
        .iter()
        .map(|&cluster| Symbol {
            context: 0,
            value: cluster as u32,
        })
        .collect();
    write_stream(&mut coded, &symbols, 1);

    // Simple: a fixed-width field per context, of up to 3 bits.
    let bits = clusters.next_power_of_two().ilog2();
    if bits <= 3 && 3 + map.len() * bits as usize <= coded.bit_len() {
        w.put(1, 1);
        w.put(bits, 2);
        for &cluster in map {
            w.put(cluster as u32, bits);
        }
    } else {
        let len = coded.bit_len();
        w.put_bits(&coded.finish(), len);
    }
}

/// Writes the tables for `symbols` in `contexts` contexts, then the symbols themselves: a stream that
/// carries its own code.
pub fn write_stream(w: &mut BitWriter, symbols: &[Symbol], contexts: usize) {
    EntropyCode::write(w, &Histogram::of(symbols, contexts)).write_symbols(w, symbols);
}

/// The distributions of a stream, ready to code its symbols.
#[derive(Debug, Clone)]
pub struct EntropyCode {
    /// Each context's cluster.
    map: Vec<usize>,
    /// Each cluster's coder, or `None` where the cluster has one token, which costs nothing.
    coders: Vec<Option<SymbolCoder>>,
}

impl EntropyCode {
    /// Chooses distributions for `histograms`, one per context, and writes them.
    pub fn write(w: &mut BitWriter, histograms: &[Histogram]) -> Self {
        // No LZ77.
        w.put(0, 1);
        let (map, clusters) = cluster(histograms);
        if histograms.len() > 1 {
            write_context_map(w, &map, clusters.len());
        }
        // ANS rather than prefix codes, over the alphabet size `LOG_ALPHABET` states from 5 up.
        w.put(0, 1);
        w.put(LOG_ALPHABET - 5, 2);
        for _ in &clusters {
            Token::write_configuration(w);
        }
        let coders = clusters
            .iter()
            .map(|counts| {
                let distribution = Distribution::fit(&counts.0);
                distribution.write(w);
                SymbolCoder::new(&distribution)
            })
            .collect();
        Self { map, coders }
    }

    /// Writes `symbols` as one ANS stream. Each symbol's context and value were counted in the
    /// histograms this code was made for.
    pub fn write_symbols(&self, w: &mut BitWriter, symbols: &[Symbol]) {
        // The state runs backwards, so what each symbol writes is known only once all later ones
        // are in.
        let mut state = State::new();
        let mut written: Vec<(Option<u32>, Token)> = symbols
            .iter()
            .rev()
            .map(|symbol| {
                let token = Token::new(symbol.value);
                let refill = self.coders[self.map[symbol.context]]
                    .as_ref()
                    .and_then(|coder| state.push(coder, token.token as usize));
                (refill, token)
            })
            .collect();
        written.reverse();
        w.put(state.value(), 32);
        for (refill, token) in written {
            if let Some(bits) = refill {
                w.put(bits, 16);
            }
            w.put(token.raw, token.raw_bits);
        }
    }
}

/// What each integer costs in each context, for an encoder that chooses what to code.
#[derive(Debug, Clone)]
pub struct Prices {
    /// Each context's cluster.
    map: Vec<usize>,
    /// The bits of each token in each cluster, and last in a context that has seen nothing.
    tokens: Vec<[f32; ALPHABET]>,
}

/// The bits of a zero where nothing is known.
const UNKNOWN_ZERO: f32 = 0.5;

/// The bits of a token where nothing is known: few for a zero, and else 2 and 2 for each doubling, less
/// those written raw. All of them together are a code that could be.
fn unknown(token: usize) -> f32 {
    match token {
        0 => UNKNOWN_ZERO,
        1..16 => (2 + 2 * (token + 1).ilog2()) as f32,
        // Four to each doubling, which adds a raw bit too.
        _ => (8 + (token - 16) / 4) as f32,
    }
}

impl Prices {
    /// The prices under the distributions that [`EntropyCode::write`] chooses for `histograms`, one per
    /// context. A token that a cluster has not seen is priced as if seen half a time.
    ///
    /// A context without any counts shares the first distribution, whatever that is, so its prices would
    /// say nothing of what it would cost to use. It is priced by a general code instead.
    #[must_use]
    pub fn new(histograms: &[Histogram]) -> Self {
        let (mut map, clusters) = cluster(histograms);
        for (cluster, histogram) in map.iter_mut().zip(histograms) {
            if histogram.total() == 0 {
                *cluster = clusters.len();
            }
        }
        let tokens = clusters
            .iter()
            .map(|counts| {
                let total = counts.total().max(1) as f32;
                counts
                    .0
                    .map(|count| (total / (count as f32).max(0.5)).log2())
            })
            .chain([core::array::from_fn(unknown)])
            .collect();
        Self { map, tokens }
    }

    /// The bits `symbol` takes, those written raw included.
    #[must_use]
    pub fn of(&self, symbol: Symbol) -> f32 {
        let token = Token::new(symbol.value);
        self.tokens[self.map[symbol.context]][token.token as usize] + token.raw_bits as f32
    }
}

#[cfg(test)]
mod tests {
    use super::{Histogram, Prices, Symbol, Token, cluster, refined, write_context_map};
    use crate::jxl::BitWriter;

    #[test]
    fn a_token_keeps_the_leading_three_bits_and_leaves_the_rest_raw() {
        for (value, token, raw, raw_bits) in [
            (0, 0, 0, 0),
            (15, 15, 0, 0),
            (16, 16, 0, 2),
            (19, 16, 3, 2),
            (20, 17, 0, 2),
            (31, 19, 3, 2),
            (32, 20, 0, 3),
            // The widest residual there is: 16-bit samples, a 17-bit chroma plane, one more bit
            // for the difference and one for its sign.
            ((1 << 18) - 1, 71, (1 << 15) - 1, 15),
        ] {
            assert_eq!(
                Token::new(value),
                Token {
                    token,
                    raw,
                    raw_bits
                },
                "{value}"
            );
        }
    }

    /// A histogram counting each `(value, times)`.
    fn histogram(counts: &[(u32, u64)]) -> Histogram {
        let mut histogram = Histogram::new();
        for &(value, times) in counts {
            for _ in 0..times {
                histogram.add(value);
            }
        }
        histogram
    }

    #[test]
    fn the_cost_is_the_entropy_plus_the_table() {
        // Nothing: the table's fixed part. One token: that and the token.
        assert_eq!(histogram(&[]).cost(), 20.0);
        assert_eq!(histogram(&[(3, 9)]).cost(), 26.0);
        // Two equally likely tokens: a bit each. One in four: 0.811 bits each.
        assert_eq!(histogram(&[(3, 8), (5, 8)]).cost(), 16.0 + 32.0);
        let skewed = histogram(&[(3, 12), (5, 4)]).cost();
        assert!(
            (skewed - (16.0 * 0.811_278 + 32.0)).abs() < 1e-3,
            "{skewed}"
        );
    }

    #[test]
    fn contexts_share_a_distribution_where_that_is_cheaper() {
        let low = histogram(&[(0, 400), (1, 100)]);
        let also_low = histogram(&[(0, 41), (1, 9)]);
        let high = histogram(&[(6, 200), (7, 210)]);
        let empty = Histogram::new();
        let (map, clusters) = cluster(&[empty, also_low.clone(), high.clone(), low.clone()]);
        assert_eq!(map, [0, 0, 1, 0]);
        assert_eq!(clusters, [low.merged(&also_low), high]);
    }

    #[test]
    fn a_price_is_the_logarithm_of_how_rare_a_token_is() {
        // Contexts 0 and 2 are alike and share a distribution: 1 in 4 is a 1.
        let few = histogram(&[(0, 300), (1, 100)]);
        let high = histogram(&[(40, 512)]);
        let prices = Prices::new(&[few.clone(), high, few]);
        let of = |context, value| prices.of(Symbol { context, value });
        assert_eq!((of(0, 1), of(2, 1)), (2.0, 2.0));
        assert!((of(0, 0) - 0.415).abs() < 1e-3);
        // 40 to 47 are one token, always there, and 3 raw bits.
        assert_eq!((of(1, 40), of(1, 47)), (3.0, 3.0));
        // Half a time in 512, and in 800.
        assert_eq!(of(1, 0), 10.0);
        assert!((of(0, 5) - 10.644).abs() < 1e-3);
    }

    #[test]
    fn a_context_that_saw_nothing_has_prices_of_its_own() {
        // The fullest context has only zeros, and is the first distribution.
        let prices = Prices::new(&[histogram(&[(0, 5000)]), Histogram::new()]);
        let of = |context, value| prices.of(Symbol { context, value });
        assert_eq!(of(0, 0), 0.0);
        assert!(of(0, 1) > 13.0);
        let unknown = [0, 1, 2, 3, 6, 7, 14, 15, 16, 31, 32, 63, 64].map(|value| of(1, value));
        assert_eq!(
            unknown,
            [
                0.5, 4.0, 4.0, 6.0, 6.0, 8.0, 8.0, 10.0, 10.0, 10.0, 12.0, 12.0, 14.0
            ]
        );
    }

    /// Clusters whose contexts are not where they cost the least: moving them takes fewer bits.
    #[test]
    fn contexts_move_to_the_distribution_that_codes_them_best() {
        let low = histogram(&[(0, 90), (1, 10)]);
        let high = histogram(&[(0, 10), (1, 90)]);
        // Each cluster is one kind and a little of the other. The last has nothing nearest to it.
        let clusters = [
            histogram(&[(0, 100), (1, 40)]),
            histogram(&[(0, 90), (1, 90), (2, 60)]),
            histogram(&[(0, 20), (1, 100)]),
        ];
        let (map, moved) = refined(&[high.clone(), low.clone(), high.clone()], &clusters);
        assert_eq!(map, [1, 0, 1]);
        assert_eq!(moved, [low, high.merged(&high)]);
    }

    #[test]
    fn a_context_map_takes_the_shorter_form() {
        let bits = |map: &[usize], clusters: usize| {
            let mut w = BitWriter::default();
            write_context_map(&mut w, map, clusters);
            let len = w.bit_len();
            (len, w.finish()[0])
        };
        // Few contexts: 3 bits of header, and as many for each as tell 5 clusters apart.
        assert_eq!(bits(&[0, 1, 2, 3, 4], 5), (3 + 5 * 3, 0b111 | 0b1000 << 3));
        // A bit each for 100 contexts of two clusters is less than the coded form, with its table and state.
        let map: Vec<usize> = (0..100).map(|i| i * i / 7 % 2).collect();
        assert_eq!(bits(&map, 2).0, 3 + 100);
        // No field at all for one cluster, however many contexts.
        assert_eq!(bits(&[0; 1000], 1), (3, 1));
        // Many contexts that mostly share one: the coded form, whose first two bits are 0.
        let mut map = [0; 1000];
        map[..5].copy_from_slice(&[0, 1, 2, 3, 4]);
        let (len, first) = bits(&map, 5);
        assert!(len < 400 && first & 0b11 == 0, "{len} {first}");
        // Nine clusters have no fixed-width form.
        assert_eq!(bits(&[0, 1, 2, 3, 4, 5, 6, 7, 8], 9).1 & 0b11, 0);
    }

    /// Contexts that would each take a distribution of their own share once the format's limit is
    /// reached, and none is left out.
    #[test]
    fn the_clusters_stop_at_the_formats_limit() {
        // Every pair of tokens is its own context: two clusters merged cost more than two tables.
        let pairs: Vec<Histogram> = (0..18)
            .flat_map(|low| (18..36).map(move |high| [low, high]))
            .map(|pair| {
                let mut histogram = Histogram::new();
                for token in pair {
                    histogram.0[token] = 500;
                }
                histogram
            })
            .collect();
        for (contexts, expected) in [(255, 255), (256, 256), (257, 256), (324, 256)] {
            let (map, clusters) = cluster(&pairs[..contexts]);
            assert_eq!(clusters.len(), expected, "{contexts} contexts");
            assert_eq!(map.iter().max(), Some(&(expected - 1)));
            let counted: u64 = clusters.iter().map(Histogram::total).sum();
            assert_eq!(counted, 1000 * contexts as u64);
        }
    }
}

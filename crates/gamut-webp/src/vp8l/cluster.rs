//! Clustering of meta-block histograms by estimated bit cost (RFC 9649 §3.7.3, issue #1367).
//!
//! An image coded with several prefix-code groups pays for each group's code descriptions and saves
//! on every symbol a better-fitting code shortens. [`cluster`] finds an assignment of blocks to
//! groups that makes that trade by estimated cost, in three steps:
//!
//! 1. **Bin.** Blocks whose green, red and blue channels cost about the same are pooled, which bounds
//!    the number of starting clusters whatever the image size.
//! 2. **Merge.** The pair of clusters whose union saves the most bits is merged until none saves any.
//! 3. **Reassign.** Every block moves to the cluster it is cheapest to add to. Steps 2 and 3 repeat
//!    [`ROUNDS`] times, each on the histograms the last left.
//!
//! libwebp's `VP8LGetHistoImageSymbols` has the same outline, but it samples pairs at random where
//! the bins leave many clusters, and reassigns once. Everything here is integer arithmetic over
//! ordered vectors, so the output does not depend on the platform or the run.

use super::encoder::Histograms;

/// Bins per channel in the first step, so at most `BINS_PER_CHANNEL³` clusters enter the merge, whose
/// cost is quadratic in them. It also keeps every group id within the entropy image's green channel.
const BINS_PER_CHANNEL: u64 = 6;

/// How many times the clusters are merged and the blocks reassigned.
const ROUNDS: usize = 2;

/// Fraction bits of a cost: costs are in 1/65536 of a bit.
pub(super) const COST_BITS: u32 = 16;

/// `log2(n)` for `n` in `0..=LOG2_TABLE_MAX`, in [`COST_BITS`] fixed point; the entry for 0 is 0.
static LOG2_TABLE: [u32; LOG2_TABLE_MAX + 1] = log2_table();
const LOG2_TABLE_MAX: usize = 2048;

/// Builds [`LOG2_TABLE`] by repeated squaring: each squaring of the mantissa yields one more
/// fraction bit of the logarithm.
const fn log2_table() -> [u32; LOG2_TABLE_MAX + 1] {
    let mut table = [0; LOG2_TABLE_MAX + 1];
    let mut n = 1;
    while n <= LOG2_TABLE_MAX {
        let whole = (n as u32).ilog2();
        let mut log = whole;
        let mut mantissa = (n as u64) << (30 - whole); // In [1, 2), 30 fraction bits.
        let mut bit = 0;
        while bit < COST_BITS {
            mantissa = (mantissa * mantissa) >> 30;
            log *= 2;
            if mantissa >= 2 << 30 {
                mantissa /= 2;
                log += 1;
            }
            bit += 1;
        }
        table[n] = log;
        n += 1;
    }
    table
}

/// `log2(n)` in fixed point, 0 for 0, interpolating [`LOG2_TABLE`] above its end.
pub(super) fn log2(n: u32) -> u32 {
    if n as usize <= LOG2_TABLE_MAX {
        return LOG2_TABLE[n as usize];
    }
    let shift = n.ilog2() - (LOG2_TABLE_MAX.ilog2() - 1);
    let index = (n >> shift) as usize;
    let (low, high) = (LOG2_TABLE[index], LOG2_TABLE[index + 1]);
    let rest = u64::from(n) - ((index as u64) << shift);
    low + (shift << COST_BITS) + ((u64::from(high - low) * rest) >> shift) as u32
}

/// `n · log2(n)` in fixed point.
fn n_log2_n(n: u32) -> u64 {
    u64::from(n) * u64::from(log2(n))
}

/// What the cost of coding one channel's symbols depends on.
#[derive(Clone, Copy, Default)]
struct Symbols {
    sum: u32,
    max: u32,
    /// How many symbols occur.
    used: u32,
    /// The sum of [`n_log2_n`] over the counts.
    weighted: u64,
}

impl Symbols {
    /// Accounts for a symbol whose count rises from `old` to `new`.
    fn raise(&mut self, old: u32, new: u32) {
        self.sum += new - old;
        self.max = self.max.max(new);
        self.used += u32::from(old == 0);
        self.weighted += n_log2_n(new) - n_log2_n(old);
    }

    /// The estimated bits the symbols take: their entropy, raised towards what whole-bit code
    /// lengths can reach. The weights are libwebp's empirical ones (`BitsEntropyRefine` in
    /// `src/enc/histogram_enc.c`).
    fn cost(&self) -> u64 {
        let sum = u64::from(self.sum);
        let entropy = n_log2_n(self.sum) - self.weighted;
        let weight = match self.used {
            0 | 1 => return 0,
            2 => return (99 * (sum << COST_BITS) + entropy) / 100,
            3 => 950,
            4 => 700,
            _ => 627,
        };
        // A prefix code spends a bit on the most frequent symbol and at least two on the others.
        let floor = (2 * sum - u64::from(self.max)) << COST_BITS;
        entropy.max((weight * floor + (1000 - weight) * entropy) / 1000)
    }
}

/// The price of a used symbol outside a run in a prefix code's description, in 1/1024 bit.
const LONE_SYMBOL: u64 = 3360;

/// The symbols of one channel, and the estimated bits to describe its prefix code.
///
/// The description costs a fixed part plus a price per run of equal counts, which stands for the
/// run-length coded code lengths. The prices are libwebp's empirical ones (`FinalHuffmanCost`).
fn summarize(counts: impl Iterator<Item = u32>) -> (Symbols, u64) {
    let mut symbols = Symbols::default();
    // In 1/1024 bit: 57 bits of code-length code, less a bias of 9.1 bits.
    let mut description = 57 * 1024 - 9318;
    let mut run = |zero: bool, len: u64| {
        description += match (zero, len > 3) {
            (_, _) if len == 0 => 0,
            (true, true) => 1600 + 240 * len,
            (true, false) => 1840 * len,
            (false, true) => 2640 + 720 * len,
            (false, false) => LONE_SYMBOL * len,
        };
    };
    let (mut previous, mut len) = (0u32, 0u64);
    for count in counts {
        if count != previous {
            run(previous == 0, len);
            (previous, len) = (count, 0);
        }
        len += 1;
        if count != 0 {
            symbols.raise(0, count);
        }
    }
    run(previous == 0, len);
    (symbols, description << (COST_BITS - 10))
}

/// The estimated bits to describe one channel's prefix code and to code its symbols with it.
fn channel_cost(counts: impl Iterator<Item = u32>) -> u64 {
    let (symbols, description) = summarize(counts);
    symbols.cost() + description
}

/// One prefix-code group in the making.
struct Cluster {
    histograms: Histograms,
    symbols: [Symbols; 5],
    cost: u64,
}

impl Cluster {
    fn new(histograms: Histograms) -> Self {
        let mut cost = 0;
        let symbols = histograms.channels().map(|counts| {
            let (symbols, description) = summarize(counts.iter().copied());
            cost += symbols.cost() + description;
            symbols
        });
        Self {
            histograms,
            symbols,
            cost,
        }
    }

    /// The bits one group saves over two for this cluster and `other`, or `None` if it saves none.
    fn saving(&self, other: &Self) -> Option<u64> {
        let apart = self.cost + other.cost;
        let mut merged = 0;
        for (a, b) in self
            .histograms
            .channels()
            .into_iter()
            .zip(other.histograms.channels())
        {
            merged += channel_cost(a.iter().zip(b).map(|(a, b)| a + b));
            if merged >= apart {
                return None;
            }
        }
        Some(apart - merged)
    }

    /// The estimated bits that `block` adds to this cluster. The description is priced by the
    /// symbols the block introduces, not by its runs: only the block's own symbols are visited.
    fn added_cost(&self, block: &SparseBlock) -> i64 {
        let channels = self.histograms.channels();
        let mut added = 0;
        for (channel, counts) in block.iter().enumerate() {
            let before = self.symbols[channel];
            let mut after = before;
            for &(symbol, count) in counts {
                let old = channels[channel][symbol];
                after.raise(old, old + count);
            }
            let described = u64::from(after.used - before.used) * LONE_SYMBOL;
            added += (after.cost() + (described << (COST_BITS - 10))) as i64;
            added -= before.cost() as i64;
        }
        added
    }
}

/// The symbols that occur in each channel of a block, with their counts.
type SparseBlock = [Vec<(usize, u32)>; 5];

/// The symbols of `histograms` that occur.
fn sparse(histograms: &Histograms) -> SparseBlock {
    histograms.channels().map(|counts| {
        let counts = counts.iter().copied().enumerate();
        counts.filter(|&(_, count)| count != 0).collect()
    })
}

/// The estimated cost of each channel of `histograms`, in bitstream order.
///
/// The extra bits of lengths and distances are left out: no grouping changes them.
fn channel_costs(histograms: &Histograms) -> [u64; 5] {
    histograms
        .channels()
        .map(|counts| channel_cost(counts.iter().copied()))
}

/// Groups `blocks` by estimated cost: the group id of each, numbered from 0 in order of first use.
///
/// A block no token starts in is coded by no group, so it repeats the id before it, which the
/// entropy image codes most cheaply.
pub(super) fn cluster(blocks: &[Histograms], cache_size: usize) -> Vec<u32> {
    let mut used: Vec<(usize, &Histograms)> = blocks.iter().enumerate().collect();
    used.retain(|(_, block)| !block.is_empty());

    let sparse_blocks: Vec<SparseBlock> = used.iter().map(|(_, block)| sparse(block)).collect();

    let mut assignment = bin(&used);
    for _ in 0..ROUNDS {
        let mut clusters = pool(&used, &assignment, cache_size);
        merge(&mut clusters);
        assignment = sparse_blocks
            .iter()
            .map(|block| cheapest(&clusters, block))
            .collect();
    }

    let mut ids: Vec<Option<u32>> = vec![None; assignment.iter().max().map_or(0, |m| m + 1)];
    let mut count = 0;
    let mut groups = vec![0; blocks.len()];
    let mut assigned = used.iter().zip(&assignment).peekable();
    let mut id = 0;
    for (block, group) in groups.iter_mut().enumerate() {
        if let Some((_, &cluster)) = assigned.next_if(|((index, _), _)| *index == block) {
            id = *ids[cluster].get_or_insert_with(|| {
                count += 1;
                count - 1
            });
        }
        *group = id;
    }
    groups
}

/// The first step: a cluster per combination of green, red and blue cost, each cut into
/// [`BINS_PER_CHANNEL`] equal ranges.
fn bin(used: &[(usize, &Histograms)]) -> Vec<usize> {
    let costs: Vec<[u64; 5]> = used.iter().map(|(_, block)| channel_costs(block)).collect();
    let mut bins = vec![0; costs.len()];
    for channel in 0..3 {
        let of = |cost: &[u64; 5]| cost[channel];
        let low = costs.iter().map(of).min().unwrap_or(0);
        let range = costs.iter().map(of).max().unwrap_or(0) - low + 1;
        for (bin, cost) in bins.iter_mut().zip(&costs) {
            let part = (of(cost) - low) * BINS_PER_CHANNEL / range;
            *bin = *bin * BINS_PER_CHANNEL as usize + part as usize;
        }
    }
    bins
}

/// The clusters `assignment` describes, leaving out the empty ones.
fn pool(used: &[(usize, &Histograms)], assignment: &[usize], cache_size: usize) -> Vec<Cluster> {
    let mut pooled: Vec<Option<Histograms>> = Vec::new();
    pooled.resize_with(assignment.iter().max().map_or(0, |m| m + 1), || None);
    for ((_, block), &cluster) in used.iter().zip(assignment) {
        pooled[cluster]
            .get_or_insert_with(|| Histograms::new(cache_size))
            .merge(block);
    }
    pooled.into_iter().flatten().map(Cluster::new).collect()
}

/// The second step: merges the pair of clusters that saves the most bits, until none saves any.
fn merge(clusters: &mut Vec<Cluster>) {
    // `savings[b][a]`, for `a < b`: the bits merging the two saves, if any.
    let mut savings: Vec<Vec<Option<u64>>> = (0..clusters.len())
        .map(|b| (0..b).map(|a| clusters[a].saving(&clusters[b])).collect())
        .collect();
    loop {
        let mut best: Option<(u64, usize, usize)> = None;
        for (b, row) in savings.iter().enumerate() {
            for (a, pair) in row.iter().enumerate() {
                if let Some(saved) = *pair
                    && best.is_none_or(|(most, ..)| saved > most)
                {
                    best = Some((saved, a, b));
                }
            }
        }
        let Some((_, a, b)) = best else {
            return;
        };
        let absorbed = clusters.remove(b);
        let mut union = clusters.remove(a).histograms;
        union.merge(&absorbed.histograms);
        clusters.insert(a, Cluster::new(union));
        savings.remove(b);
        for row in &mut savings[b..] {
            row.remove(b);
        }
        for other in 0..clusters.len() {
            if other != a {
                let (low, high) = (a.min(other), a.max(other));
                savings[high][low] = clusters[low].saving(&clusters[high]);
            }
        }
    }
}

/// The third step: the cluster that `block` adds the fewest bits to, the first of equals.
fn cheapest(clusters: &[Cluster], block: &SparseBlock) -> usize {
    let costs = clusters.iter().map(|cluster| cluster.added_cost(block));
    costs
        .enumerate()
        .min_by_key(|&(_, added)| added)
        .map_or(0, |(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vp8l::bit_io::BitWriter;
    use crate::vp8l::encoder::Token;
    use crate::vp8l::lz77::DistanceCodes;
    use crate::vp8l::prefix::{MAX_CODE_LENGTH, build_length_limited_lengths, write_prefix_code};
    use crate::vp8l::transform::make_argb;

    /// The histograms of a block of literals with these greens, opaque and otherwise black.
    fn block(greens: impl IntoIterator<Item = u8>) -> Histograms {
        let mut histograms = Histograms::new(0);
        for green in greens {
            let token = Token::Literal(make_argb(0xff, 0, green, 0));
            histograms.add(&token, &DistanceCodes::new(1));
        }
        histograms
    }

    #[test]
    fn n_log2_n_matches_the_real_logarithm() {
        assert_eq!(n_log2_n(0), 0);
        for n in (1..5000).chain([65_535, 1 << 20, (1 << 28) - 1, 1 << 28]) {
            let real = f64::from(n) * f64::from(n).log2();
            let got = n_log2_n(n) as f64 / f64::from(1 << COST_BITS);
            // The table truncates at 16 fraction bits, and so does the interpolation.
            let bound = f64::from(n) * 2.0 / f64::from(1 << COST_BITS);
            assert!((got - real).abs() <= bound, "{n}: {got} against {real}");
        }
    }

    #[test]
    fn channel_cost_tracks_the_bits_a_prefix_code_takes() {
        // The estimate has to rank merges, so it must follow the real size, not equal it.
        for (what, counts) in [
            ("one symbol", vec![0, 0, 900, 0]),
            (
                "geometric",
                (0..256u32).map(|i| 40_000 >> (i / 4).min(31)).collect(),
            ),
            ("flat", vec![100; 256]),
            (
                "sparse",
                (0..256u32)
                    .map(|i| if i % 17 == 0 { 300 + i } else { 0 })
                    .collect(),
            ),
        ] {
            let lengths = build_length_limited_lengths(&counts, MAX_CODE_LENGTH as u8);
            let mut w = BitWriter::new();
            write_prefix_code(&mut w, &lengths);
            let mut real = w.bit_len() as f64;
            if counts.iter().filter(|&&count| count > 0).count() > 1 {
                let symbols = counts.iter().zip(&lengths);
                real += symbols
                    .map(|(&count, &len)| f64::from(count) * f64::from(len))
                    .sum::<f64>();
            }
            let cost = channel_cost(counts.iter().copied()) as f64 / f64::from(1 << COST_BITS);
            let bound = 50.0 + real / 50.0;
            assert!((cost - real).abs() < bound, "{what}: {cost} against {real}");
        }
    }

    #[test]
    fn a_merge_needs_a_saving() {
        // One population split in two saves a set of descriptions; two disjoint ones do not repay it.
        let merges = |a, b| {
            let mut clusters = vec![Cluster::new(a), Cluster::new(b)];
            merge(&mut clusters);
            clusters.len() == 1
        };
        let low = || block((0..2560u32).map(|i| (i % 16) as u8));
        let high = || block((0..2560u32).map(|i| 200 + (i % 16) as u8));
        assert!(merges(low(), low()));
        assert!(!merges(low(), high()));
    }

    #[test]
    fn blocks_of_two_populations_form_two_groups_numbered_by_first_use() {
        let low = || block((0..256).map(|i| (i % 16) as u8));
        let high = || block((0..256).map(|i| 128 + (i % 16) as u8));
        let blocks: Vec<_> = (0..40)
            .map(|i| if i % 3 == 0 { high() } else { low() })
            .collect();
        let want: Vec<u32> = (0..40).map(|i| u32::from(i % 3 != 0)).collect();
        assert_eq!(cluster(&blocks, 0), want);
    }

    #[test]
    fn a_block_without_tokens_repeats_the_group_before_it() {
        let blocks: Vec<_> = (0..12)
            .map(|i| match i {
                5 | 11 => block([]),
                0..6 => block((0..999).map(|i| (i % 16) as u8)),
                _ => block((0..999).map(|i| 128 + (i % 16) as u8)),
            })
            .collect();
        let want = [[0; 6], [1; 6]].concat();
        assert_eq!(cluster(&blocks, 0), want);
    }

    #[test]
    fn uniform_blocks_form_one_group() {
        let blocks: Vec<_> = (0..20).map(|_| block((0..64).map(|i| i % 8))).collect();
        assert_eq!(cluster(&blocks, 0), [0; 20]);
        assert_eq!(cluster(&[block([])], 0), [0], "no block has a token");
    }

    #[test]
    fn a_block_joins_the_cluster_it_is_cheapest_in() {
        let clusters = [
            Cluster::new(block((0..4096).map(|i| 128 + (i % 16) as u8))),
            Cluster::new(block((0..4096).map(|i| (i % 16) as u8))),
        ];
        assert_eq!(cheapest(&clusters, &sparse(&block([3; 50]))), 1);
        assert_eq!(cheapest(&clusters, &sparse(&block([130; 50]))), 0);
    }
}

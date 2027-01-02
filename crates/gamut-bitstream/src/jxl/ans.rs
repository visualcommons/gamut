//! The rANS coder of JPEG XL (ISO/IEC 18181-1, C.2): 12-bit symbol distributions, their coded form,
//! and the alias table that ties a distribution to the decoder's state.

use super::bits::BitWriter;

/// Bits of precision of a distribution.
const LOG_TOTAL: u32 = 12;
/// What the frequencies of a distribution add up to.
const TOTAL: u32 = 1 << LOG_TOTAL;

/// Log2 of the alphabet every table here is built over (the format allows 5 to 8).
///
/// 128 symbols hold every token there is: that of the largest 32-bit integer is 127.
pub(super) const LOG_ALPHABET: u32 = 7;
/// The number of symbols in the alphabet.
pub(super) const ALPHABET: usize = 1 << LOG_ALPHABET;
/// State values per alias bucket: one bucket per symbol of the alphabet.
const BUCKET: u32 = TOTAL >> LOG_ALPHABET;

/// The state a decoder must end in, which is therefore the one the encoder starts from.
const FINAL_STATE: u32 = 0x13_0000;

/// The prefix code of a frequency's magnitude, 0 to 12, as `(code, length)`.
const MAGNITUDE_CODES: [(u32, u32); 13] = [
    (0b1_0001, 5),
    (0b1011, 4),
    (0b1111, 4),
    (0b0011, 4),
    (0b1001, 4),
    (0b0111, 4),
    (0b100, 3),
    (0b010, 3),
    (0b101, 3),
    (0b110, 3),
    (0b000, 3),
    (0b10_0001, 6),
    (0b000_0001, 7),
];

/// The most symbols whose frequencies can be scaled to [`TOTAL`] before the ones rounded up to 1 could
/// leave nothing for the remainder: the largest `n` with `n * n < 2 * TOTAL`.
const UNRESERVED_SYMBOLS: usize = 90;

/// The precisions, coarsest to finest, a coded distribution can ask for; at 12 every frequency is
/// exact.
const PRECISIONS: core::ops::RangeInclusive<u32> = 0..=12;

/// How many bits below its leading one a frequency of magnitude `log` keeps at `precision`.
fn mantissa_bits(log: u32, precision: u32) -> u32 {
    precision.saturating_sub((LOG_TOTAL - log) >> 1).min(log)
}

/// The magnitude a frequency is coded with: 0 for an absent symbol, else one more than the
/// position of its leading one.
fn magnitude(freq: u32) -> u32 {
    freq.checked_ilog2().map_or(0, |log| log + 1)
}

/// Symbol frequencies that add up to [`TOTAL`], in the form the stream can state them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Distribution {
    /// One symbol, which then costs no bits at all.
    Single(u32),
    /// Two or more symbols.
    Many {
        /// The frequency of each symbol.
        freqs: Vec<u32>,
        /// The precision the frequencies are stated at.
        precision: u32,
        /// The symbol whose frequency is not stated but left as the remainder: the first of the
        /// largest magnitude, which is how a decoder finds it.
        remainder: usize,
        /// The magnitude that symbol is written with.
        remainder_magnitude: u32,
    },
}

impl Distribution {
    /// The distribution that codes `counts` in the fewest bits, its own coded form included.
    pub(super) fn fit(counts: &[u64]) -> Self {
        let mut used = (0u32..).zip(counts).filter(|&(_, &count)| count > 0);
        let first = used.next().map_or(0, |(symbol, _)| symbol);
        if used.next().is_none() {
            return Self::Single(first);
        }
        // Of equal costs, `min_by` keeps the first: the finer precision.
        PRECISIONS
            .rev()
            .map(|precision| Self::at_precision(counts, precision))
            .map(|candidate| (candidate.cost(counts), candidate))
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
            .map_or(Self::Single(first), |(_, best)| best)
    }

    /// Scales `counts`, at least two of them positive, to [`TOTAL`] at `precision`.
    ///
    /// Every symbol but the remainder is rounded down, and up to 1 where that gives 0. The
    /// remainder has the largest magnitude, so more than half the largest share: with `n` symbols
    /// the others take at most `TOTAL` less that share plus one per rounded-up symbol, which
    /// leaves it positive for every `n * n < 2 * TOTAL`. Above that, a unit per symbol is set aside
    /// before scaling, which pays for all the rounding up.
    fn at_precision(counts: &[u64], precision: u32) -> Self {
        let total: u64 = counts.iter().sum();
        let used = counts.iter().filter(|&&count| count > 0).count();
        let reserved = if used > UNRESERVED_SYMBOLS { used } else { 0 };
        let scale = u64::from(TOTAL) - reserved as u64;
        let mut freqs: Vec<u32> = counts
            .iter()
            .map(|&count| {
                if count == 0 {
                    return 0;
                }
                let freq = ((count * scale / total) as u32).max(1);
                let log = freq.ilog2();
                let dropped = log - mantissa_bits(log, precision);
                freq >> dropped << dropped
            })
            .collect();
        let mut remainder = 0;
        for (symbol, &freq) in freqs.iter().enumerate() {
            if magnitude(freq) > magnitude(freqs[remainder]) {
                remainder = symbol;
            }
        }
        let remainder_magnitude = magnitude(freqs[remainder]);
        let others = freqs.iter().sum::<u32>() - freqs[remainder];
        freqs[remainder] = TOTAL - others;
        Self::Many {
            freqs,
            precision,
            remainder,
            remainder_magnitude,
        }
    }

    /// The bits needed to state this distribution and then code `counts` with it, the raw bits
    /// that follow a token excluded.
    pub(super) fn cost(&self, counts: &[u64]) -> f64 {
        let mut table = BitWriter::default();
        self.write(&mut table);
        let mut bits = table.bit_len() as f64;
        if let Self::Many { freqs, .. } = self {
            for (&count, &freq) in counts.iter().zip(freqs) {
                if count > 0 {
                    bits += count as f64 * (f64::from(LOG_TOTAL) - f64::from(freq).log2());
                }
            }
        }
        bits
    }

    /// Writes the coded form of the distribution.
    pub(super) fn write(&self, w: &mut BitWriter) {
        match self {
            Self::Single(symbol) => {
                // A short form, with one symbol rather than two.
                w.put(0b01, 2);
                w.put_u8(*symbol);
            }
            Self::Many {
                freqs,
                precision,
                remainder,
                remainder_magnitude,
            } => {
                // Neither a short form nor a flat distribution.
                w.put(0b00, 2);
                // The precision, plus one: the length below its leading one in unary, up to 3,
                // then those bits.
                let log = (precision + 1).ilog2();
                w.put((1 << log) - 1, (log + 1).min(3));
                w.put(precision + 1 - (1 << log), log);

                // The form states at least three symbols, absent ones included.
                let stated = freqs
                    .iter()
                    .rposition(|&freq| freq > 0)
                    .map_or(0, |last| last + 1)
                    .max(3);
                w.put_u8(stated as u32 - 3);
                for (symbol, &freq) in freqs[..stated].iter().enumerate() {
                    let magnitude = if symbol == *remainder {
                        *remainder_magnitude
                    } else {
                        magnitude(freq)
                    };
                    let (code, length) = MAGNITUDE_CODES[magnitude as usize];
                    w.put(code, length);
                }
                for (symbol, &freq) in freqs.iter().enumerate() {
                    if symbol != *remainder
                        && let Some(log) = freq.checked_ilog2()
                    {
                        let kept = mantissa_bits(log, *precision);
                        w.put((freq - (1 << log)) >> (log - kept), kept);
                    }
                }
            }
        }
    }
}

/// One alias bucket: the state values below `cutoff` are the bucket's own symbol's, and the rest
/// belong to `alias`.
#[derive(Debug, Clone, Copy)]
struct Bucket {
    /// How many of the bucket's values are its own symbol's.
    cutoff: u32,
    /// The symbol the others belong to.
    alias: usize,
    /// The offset within `alias`'s range of the first of them.
    alias_offset: u32,
}

/// Splits the state range into the decoder's alias buckets (C.2.6): the last over-full bucket
/// repeatedly fills the last under-full one.
fn alias_buckets(freqs: &[u32]) -> Vec<Bucket> {
    let mut buckets: Vec<Bucket> = freqs
        .iter()
        .enumerate()
        .map(|(symbol, &freq)| Bucket {
            cutoff: freq,
            alias: symbol,
            alias_offset: 0,
        })
        .collect();
    let (mut over, mut under) = (Vec::new(), Vec::new());
    let sort = |symbol, cutoff: u32, over: &mut Vec<usize>, under: &mut Vec<usize>| match cutoff
        .cmp(&BUCKET)
    {
        core::cmp::Ordering::Less => under.push(symbol),
        core::cmp::Ordering::Equal => {}
        core::cmp::Ordering::Greater => over.push(symbol),
    };
    for (symbol, &freq) in freqs.iter().enumerate() {
        sort(symbol, freq, &mut over, &mut under);
    }
    // The frequencies average exactly one bucket, so the two lists run out together.
    while let (Some(giver), Some(taker)) = (over.pop(), under.pop()) {
        buckets[giver].cutoff -= BUCKET - buckets[taker].cutoff;
        buckets[taker].alias = giver;
        buckets[taker].alias_offset = buckets[giver].cutoff;
        sort(giver, buckets[giver].cutoff, &mut over, &mut under);
    }
    buckets
}

/// A distribution prepared for coding: the inverse of the decoder's state-to-symbol lookup.
#[derive(Debug, Clone)]
pub(super) struct SymbolCoder {
    /// The frequency of each symbol, and where its range starts in `slots`.
    symbols: Vec<(u32, u32)>,
    /// For each symbol in turn, the state value the decoder maps to each offset of its range.
    slots: Vec<u32>,
}

impl SymbolCoder {
    /// Prepares `distribution`, or `None` where it has a single symbol: that symbol leaves the
    /// state as it is and writes nothing.
    pub(super) fn new(distribution: &Distribution) -> Option<Self> {
        let Distribution::Many { freqs, .. } = distribution else {
            return None;
        };
        let mut start = 0;
        let symbols: Vec<(u32, u32)> = freqs
            .iter()
            .map(|&freq| {
                let this = start;
                start += freq;
                (freq, this)
            })
            .collect();
        let mut slots = vec![0; TOTAL as usize];
        for ((own, bucket), base) in alias_buckets(freqs)
            .iter()
            .enumerate()
            .zip((0..).step_by(BUCKET as usize))
        {
            for position in 0..BUCKET {
                let (symbol, offset) = if position < bucket.cutoff {
                    (own, position)
                } else {
                    (bucket.alias, bucket.alias_offset + position - bucket.cutoff)
                };
                slots[(symbols[symbol].1 + offset) as usize] = base + position;
            }
        }
        Some(Self { symbols, slots })
    }
}

/// The encoder's state. Symbols go in last to first, the reverse of the order they are read in.
#[derive(Debug, Clone, Copy)]
pub(super) struct State(u32);

impl State {
    /// The state the decoder ends in.
    pub(super) const fn new() -> Self {
        Self(FINAL_STATE)
    }

    /// Codes `symbol`, returning the 16 bits the decoder refills its state with after reading it,
    /// if it does.
    pub(super) fn push(&mut self, coder: &SymbolCoder, symbol: usize) -> Option<u32> {
        let (freq, start) = coder.symbols[symbol];
        let refill = (self.0 >> (32 - LOG_TOTAL) >= freq).then(|| {
            let low = self.0 % (1 << 16);
            self.0 >>= 16;
            low
        });
        let slot = coder.slots[(start + self.0 % freq) as usize];
        self.0 = ((self.0 / freq) << LOG_TOTAL) + slot;
        refill
    }

    /// The state the decoder starts from, once every symbol is in.
    pub(super) fn value(self) -> u32 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::{Distribution, TOTAL};

    /// The frequencies `counts` get at the coarsest and the finest precision.
    fn frequencies(counts: &[u64]) -> [Vec<u32>; 2] {
        [0, 12].map(
            |precision| match Distribution::at_precision(counts, precision) {
                Distribution::Many { freqs, .. } => freqs,
                Distribution::Single(symbol) => panic!("only symbol {symbol}"),
            },
        )
    }

    /// Whatever the alphabet in use, the frequencies add up and none that is needed is absent. The
    /// counts are the worst there are for the remainder: many symbols rounded up from nearly
    /// nothing, and the others just below a power of two.
    #[test]
    fn every_symbol_in_use_keeps_a_frequency() {
        for rare in 1..128 {
            for common in 1..=128 - rare {
                let mut counts = vec![1_000_000; common];
                counts.resize(common + rare, 1);
                for freqs in frequencies(&counts) {
                    assert_eq!(freqs.iter().sum::<u32>(), TOTAL, "{common} + {rare}");
                    assert!(freqs.iter().all(|&freq| freq > 0), "{common} + {rare}");
                }
            }
        }
    }

    /// Up to 90 symbols are scaled to the whole total; from 91 on, a unit each is set aside.
    #[test]
    fn only_a_large_alphabet_has_units_set_aside() {
        for (symbols, one_in_1024) in [(90, 4096 / 1024), (91, (4096 - 91) / 1024)] {
            let mut counts = vec![1; symbols];
            counts[0] = 1024 - (symbols as u64 - 1);
            // Those of the alphabet that do not occur are not counted.
            counts.resize(128, 0);
            let [_, finest] = frequencies(&counts);
            assert_eq!(finest[1..symbols], vec![one_in_1024; symbols - 1]);
        }
    }
}

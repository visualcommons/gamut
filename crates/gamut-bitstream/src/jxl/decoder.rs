//! A decoder of the streams this module writes, for its tests alone: ISO/IEC 18181-1, C, read in the
//! decoder's direction. The authorities are libjxl and jxl-rs, which `gamut-jxl`'s tests decode whole
//! images with; this one lets a defect here fail a test here.

use super::{BitWriter, EntropyCode, Histogram, Symbol, write_stream};
use crate::LsbBitReader;

/// Reads the bits a [`BitWriter`] wrote.
struct Bits<'a> {
    reader: LsbBitReader<'a>,
}

impl Bits<'_> {
    fn get(&mut self, n: u32) -> u32 {
        (0..n)
            .map(|bit| self.reader.read_bits(1).unwrap() << bit)
            .sum()
    }

    /// The `U8` form (C.2.5).
    fn get_u8(&mut self) -> u32 {
        if self.get(1) == 0 {
            return 0;
        }
        let log = self.get(3);
        (1 << log) + self.get(log)
    }
}

/// A distribution over 128 symbols (C.2.5), out of 4096.
fn distribution(bits: &mut Bits<'_>) -> Vec<u32> {
    let mut freqs = vec![0; 128];
    if bits.get(1) == 1 {
        assert_eq!(
            bits.get(1),
            0,
            "the encoder writes no two-symbol short form"
        );
        freqs[bits.get_u8() as usize] = 4096;
        return freqs;
    }
    assert_eq!(bits.get(1), 0, "nor a flat distribution");
    let mut len = 0;
    while len < 3 && bits.get(1) == 1 {
        len += 1;
    }
    let shift = bits.get(len) + (1 << len) - 1;
    assert!(shift <= 13);
    let stated = bits.get_u8() as usize + 3;
    // The magnitude's prefix code: Table C.2, as the bits come.
    let logs: Vec<u32> = (0..stated)
        .map(|_| match bits.get(3) {
            0b000 => 10,
            0b100 => 6,
            0b010 => 7,
            0b101 => 8,
            0b110 => 9,
            0b011 => [3, 1][bits.get(1) as usize],
            0b111 => [5, 2][bits.get(1) as usize],
            _ => match bits.get(1) {
                1 => 4,
                _ => match bits.get(1) {
                    1 => 0,
                    _ => match bits.get(1) {
                        1 => 11,
                        _ => 12 + bits.get(1),
                    },
                },
            },
        })
        .collect();
    let largest = *logs.iter().max().unwrap();
    let omitted = logs.iter().position(|&log| log == largest).unwrap();
    for (symbol, &log) in logs.iter().enumerate() {
        if symbol == omitted || log == 0 {
            continue;
        }
        let kept = shift.saturating_sub((12 - (log - 1)) >> 1).min(log - 1);
        freqs[symbol] = (1 << (log - 1)) + (bits.get(kept) << (log - 1 - kept));
    }
    let others: u32 = freqs.iter().sum();
    assert!(others < 4096, "nothing is left for the omitted symbol");
    freqs[omitted] = 4096 - others;
    freqs
}

/// For each value of the state's low 12 bits, the symbol and the offset in its range (C.2.6).
fn lookup(freqs: &[u32]) -> Vec<(usize, u32)> {
    if let Some(symbol) = freqs.iter().position(|&freq| freq == 4096) {
        return (0..4096).map(|offset| (symbol, offset)).collect();
    }
    let mut cutoffs = freqs.to_vec();
    let mut alias: Vec<(usize, u32)> = (0..128).map(|symbol| (symbol, 0)).collect();
    let mut over: Vec<usize> = (0..128).filter(|&s| cutoffs[s] > 32).collect();
    let mut under: Vec<usize> = (0..128).filter(|&s| cutoffs[s] < 32).collect();
    while let Some(o) = over.pop() {
        let u = under.pop().unwrap();
        cutoffs[o] -= 32 - cutoffs[u];
        alias[u] = (o, cutoffs[o]);
        match cutoffs[o] {
            0..32 => under.push(o),
            32 => {}
            _ => over.push(o),
        }
    }
    (0..4096)
        .map(|value| {
            let (bucket, position) = (value as usize / 32, value % 32);
            if position < cutoffs[bucket] {
                (bucket, position)
            } else {
                let (symbol, offset) = alias[bucket];
                (symbol, offset + position - cutoffs[bucket])
            }
        })
        .collect()
}

/// A cluster's frequencies, and its [`lookup`].
type Cluster = (Vec<u32>, Vec<(usize, u32)>);

/// A stream's code: each context's cluster, and the clusters.
struct Code {
    map: Vec<usize>,
    clusters: Vec<Cluster>,
}

impl Code {
    fn read(bits: &mut Bits<'_>, contexts: usize) -> Self {
        assert_eq!(bits.get(1), 0, "no LZ77");
        let map = if contexts == 1 {
            vec![0]
        } else if bits.get(1) == 1 {
            let width = bits.get(2);
            (0..contexts).map(|_| bits.get(width) as usize).collect()
        } else {
            let moved_to_front = bits.get(1) == 1;
            let values = Self::read(bits, 1).symbols(bits, &vec![0; contexts]);
            let mut recent: Vec<usize> = (0..256).collect();
            let cluster = |value: u32| {
                if !moved_to_front {
                    return value as usize;
                }
                let cluster = recent.remove(value as usize);
                recent.insert(0, cluster);
                cluster
            };
            values.into_iter().map(cluster).collect()
        };
        assert_eq!(bits.get(1), 0, "ANS");
        assert_eq!(bits.get(2), 7 - 5, "128 symbols");
        let clusters = map.iter().max().unwrap() + 1;
        for _ in 0..clusters {
            // split_exponent in ceil(log2(7 + 1)) bits, msb_in_token in 3, lsb_in_token in 2.
            assert_eq!((bits.get(3), bits.get(3), bits.get(2)), (4, 2, 0));
        }
        let clusters = (0..clusters)
            .map(|_| {
                let freqs = distribution(bits);
                let lookup = lookup(&freqs);
                (freqs, lookup)
            })
            .collect();
        Self { map, clusters }
    }

    /// Reads one integer per context of `contexts`, and checks the final state.
    fn symbols(&self, bits: &mut Bits<'_>, contexts: &[usize]) -> Vec<u32> {
        let mut state = bits.get(32);
        let values = contexts
            .iter()
            .map(|&context| {
                let (freqs, lookup) = &self.clusters[self.map[context]];
                let (token, offset) = lookup[(state % 4096) as usize];
                state = freqs[token] * (state >> 12) + offset;
                if state < 1 << 16 {
                    state = (state << 16) + bits.get(16);
                }
                let token = token as u32;
                if token < 16 {
                    return token;
                }
                let raw_bits = 4 + (token - 16) / 4 - 2;
                ((4 + token % 4) << raw_bits) + bits.get(raw_bits)
            })
            .collect();
        assert_eq!(state, 0x13_0000, "the final state");
        values
    }
}

/// Pseudo-random 32-bit values.
fn noise() -> impl Iterator<Item = u32> {
    core::iter::successors(Some(0x6A78_6C00_u64), |state| {
        Some(state.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(1))
    })
    .skip(1)
    .map(|state| (state >> 32) as u32)
}

/// Codes `symbols` after an odd number of bits, requires them back, and returns the size in bits.
fn round_trip(symbols: &[Symbol], contexts: usize) -> usize {
    let mut w = BitWriter::default();
    w.put(0b101, 3);
    write_stream(&mut w, symbols, contexts);
    let len = w.bit_len();
    let bytes = w.finish();
    let mut bits = Bits {
        reader: LsbBitReader::new(&bytes),
    };
    assert_eq!(bits.get(3), 0b101);
    let order: Vec<usize> = symbols.iter().map(|symbol| symbol.context).collect();
    let values = Code::read(&mut bits, contexts).symbols(&mut bits, &order);
    assert!(symbols.iter().map(|symbol| symbol.value).eq(values));
    len - 3
}

/// `count` symbols, each in a drawn context, with a value of up to `bits(context)` bits.
fn drawn(count: usize, contexts: usize, bits: impl Fn(usize) -> u32) -> Vec<Symbol> {
    let mut noise = noise();
    (0..count)
        .map(|_| {
            let context = noise.next().unwrap() as usize % contexts;
            let value = noise.next().unwrap();
            // Every magnitude up to the limit is about as likely.
            let shift = 32 - noise.next().unwrap() % (bits(context) + 1);
            Symbol {
                context,
                value: value.checked_shr(shift).unwrap_or(0),
            }
        })
        .collect()
}

#[test]
fn every_integer_comes_back() {
    // One context to several, from a single token to the whole 32-bit range.
    for limit in [0, 1, 4, 5, 9, 18, 32] {
        for contexts in [1, 2, 7] {
            for count in [0, 1, 2, 60, 5000] {
                round_trip(&drawn(count, contexts, |_| limit), contexts);
            }
        }
    }
    let extremes = [0, 15, 16, u32::MAX].map(|value| Symbol { context: 0, value });
    round_trip(&extremes, 1);
}

/// Distributions that differ by context, from one cluster to more than the context map's short form
/// holds.
#[test]
fn every_number_of_clusters_comes_back() {
    for contexts in [2, 3, 8, 9, 40] {
        let symbols: Vec<Symbol> = drawn(contexts * 2000, contexts, |_| 3)
            .into_iter()
            .map(|Symbol { context, value }| Symbol {
                context,
                value: value + 8 * context as u32,
            })
            .collect();
        round_trip(&symbols, contexts);
    }
}

/// More contexts than symbols to fill them, in long runs that are alike: most contexts are empty.
#[test]
fn a_long_context_map_comes_back() {
    for clusters in [2, 5, 20] {
        let symbols: Vec<Symbol> = drawn(6000, 7000, |_| 2)
            .into_iter()
            .map(|Symbol { context, value }| Symbol {
                context,
                value: value + 4 * (context as u32 / 100 % clusters),
            })
            .collect();
        round_trip(&symbols, 7000);
    }
}

/// A flat field costs its table and the state; a skewed one is within a few bits of its entropy.
#[test]
fn a_stream_costs_what_its_statistics_say() {
    let flat = vec![
        Symbol {
            context: 0,
            value: 9
        };
        10_000
    ];
    // LZ77, prefix code, alphabet and integer configuration: 12 bits. The distribution: 2 and 7. The
    // state: 32.
    assert_eq!(round_trip(&flat, 1), 12 + 9 + 32);

    let skewed: Vec<Symbol> = noise()
        .take(40_000)
        .map(|bits| Symbol {
            context: 0,
            value: u32::from(bits % 16 == 0),
        })
        .collect();
    let ones = skewed.iter().filter(|symbol| symbol.value == 1).count() as f64;
    let (p, n) = (ones / 40_000.0, 40_000.0);
    let entropy = -n * (p * p.log2() + (1.0 - p) * (1.0 - p).log2());
    let bits = round_trip(&skewed, 1) as f64;
    assert!(
        (entropy..entropy + 100.0).contains(&bits),
        "{bits} for {entropy}"
    );
}

/// One code for several streams: each reads back on its own.
#[test]
fn streams_share_a_code() {
    let symbols = drawn(3000, 5, |context| 2 * context as u32 + 1);
    let mut histograms = vec![Histogram::default(); 5];
    for symbol in &symbols {
        histograms[symbol.context].add(symbol.value);
    }
    assert_eq!(histograms, Histogram::of(&symbols, 5));
    let mut w = BitWriter::default();
    let code = EntropyCode::write(&mut w, &histograms);
    let parts = [
        &symbols[..1000],
        &symbols[1000..1001],
        &[],
        &symbols[1001..],
    ];
    for part in parts {
        code.write_symbols(&mut w, part);
    }
    let bytes = w.finish();
    let mut bits = Bits {
        reader: LsbBitReader::new(&bytes),
    };
    let code = Code::read(&mut bits, 5);
    for part in parts {
        let order: Vec<usize> = part.iter().map(|symbol| symbol.context).collect();
        let values = code.symbols(&mut bits, &order);
        assert!(part.iter().map(|symbol| symbol.value).eq(values));
    }
}

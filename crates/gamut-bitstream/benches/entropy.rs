//! Bitstream / entropy-coding throughput benchmarks (issue #149).
//!
//! Intentionally tight: the primitives codecs spend real time in — MSB-first bit packing and
//! unpacking, the AV1 range (symbol) coder, and LEB128 length coding. Each bench codes a
//! fixed-length stream and reports symbols (or values) per second. Run with
//! `cargo bench -p gamut-bitstream`.

use divan::counter::ItemsCount;
use divan::{Bencher, black_box};
use gamut_bitstream::{BitReader, BitWriter, SymbolEncoder, write_leb128};

fn main() {
    divan::main();
}

/// Number of symbols/values coded per measured iteration.
const N: usize = 4096;

#[divan::bench]
fn bitwriter_put_bits(bencher: Bencher) {
    // 11-bit values, a width that straddles byte boundaries on every write.
    let values: Vec<u32> = (0..N)
        .map(|i| (i as u32).wrapping_mul(2654435761) & 0x7FF)
        .collect();
    bencher.counter(ItemsCount::new(N)).bench_local(|| {
        let mut w = BitWriter::new();
        for &v in &values {
            w.put_bits(black_box(v), 11);
        }
        w.into_bytes()
    });
}

/// Reading back [`N`] fields of one width. A flag is 1 bit, a TIFF LZW code 9 to 12, and 32 is the
/// widest field `get_bits` accepts. The width reaches the reader through `black_box`, because a
/// decoder's width is a run-time value.
#[divan::bench(args = [1, 8, 12, 32])]
fn bitreader_get_bits(bencher: Bencher, width: u32) {
    let mut w = BitWriter::new();
    // A flag first, so that no width starts on a byte boundary.
    w.put_bits(1, 1);
    for i in 0..N as u32 {
        w.put_bits(i.wrapping_mul(2_654_435_761) >> (32 - width), width);
    }
    let bytes = w.into_bytes();
    bencher.counter(ItemsCount::new(N)).bench_local(|| {
        let mut r = BitReader::new(black_box(&bytes));
        let mut sum = r.get_bits(1).unwrap();
        for _ in 0..N {
            sum = sum.wrapping_add(r.get_bits(black_box(width)).unwrap());
        }
        sum
    });
}

#[divan::bench]
fn symbol_encoder(bencher: Bencher) {
    // Uniform 8-symbol cumulative CDF (each step 4096; `cdf[7] == 32768`).
    let cdf: [u16; 8] = [4096, 8192, 12288, 16384, 20480, 24576, 28672, 32768];
    let symbols: Vec<usize> = (0..N).map(|i| (i * 7 + 3) % 8).collect();
    bencher.counter(ItemsCount::new(N)).bench_local(|| {
        let mut enc = SymbolEncoder::new();
        for &s in &symbols {
            enc.encode_symbol(black_box(s), &cdf);
        }
        enc.finish()
    });
}

#[divan::bench]
fn leb128_write(bencher: Bencher) {
    let values: Vec<u64> = (0..N)
        .map(|i| (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
        .collect();
    bencher.counter(ItemsCount::new(N)).bench_local(|| {
        let mut out = Vec::new();
        for &v in &values {
            write_leb128(&mut out, black_box(v));
        }
        out
    });
}

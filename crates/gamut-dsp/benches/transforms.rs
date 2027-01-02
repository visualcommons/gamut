//! DSP transform throughput benchmarks (issues #149, #1395).
//!
//! Intentionally tight: the forward/inverse 1-D transform kernels codecs invoke per block —
//! DCT and ADST across their supported block sizes, plus the 4×4 Walsh–Hadamard transform used
//! for lossless residuals — and the JPEG 8×8 pair with the fixed-point inverse beside it. Counters report coefficients processed per second. The `n` argument
//! is the transform's size exponent: length `= 1 << n`. Run with `cargo bench -p gamut-dsp`.

use divan::counter::ItemsCount;
use divan::{Bencher, black_box};
use gamut_dsp::av1::{
    forward_adst, forward_dct, forward_wht4x4, inverse_adst, inverse_dct, inverse_wht4x4,
};
use gamut_dsp::jpeg::{forward_dct8x8, inverse_dct8x8, inverse_dct8x8_int};

fn main() {
    divan::main();
}

/// Intermediate clamping range passed to the inverse transforms (matches the unit tests).
const RANGE: u32 = 16;

/// Deterministic, bounded coefficients — small enough to stay clear of the transforms'
/// intermediate-overflow limits while still exercising every butterfly.
fn coeffs(len: usize) -> Vec<i64> {
    (0..len)
        .map(|i| ((i as i64 * 73 + 11) % 511) - 255)
        .collect()
}

#[divan::bench(args = [2, 3, 4, 5, 6])]
fn forward_dct_n(bencher: Bencher, n: u32) {
    let len = 1usize << n;
    bencher
        .counter(ItemsCount::new(len))
        .with_inputs(|| coeffs(len))
        .bench_local_refs(|t| forward_dct(t, n));
}

#[divan::bench(args = [2, 3, 4, 5, 6])]
fn inverse_dct_n(bencher: Bencher, n: u32) {
    let len = 1usize << n;
    bencher
        .counter(ItemsCount::new(len))
        .with_inputs(|| coeffs(len))
        .bench_local_refs(|t| inverse_dct(t, n, RANGE));
}

#[divan::bench(args = [2, 3, 4])]
fn forward_adst_n(bencher: Bencher, n: u32) {
    let len = 1usize << n;
    bencher
        .counter(ItemsCount::new(len))
        .with_inputs(|| coeffs(len))
        .bench_local_refs(|t| forward_adst(t, n));
}

#[divan::bench(args = [2, 3, 4])]
fn inverse_adst_n(bencher: Bencher, n: u32) {
    let len = 1usize << n;
    bencher
        .counter(ItemsCount::new(len))
        .with_inputs(|| coeffs(len))
        .bench_local_refs(|t| inverse_adst(t, n, RANGE));
}

#[divan::bench]
fn forward_wht_4x4(bencher: Bencher) {
    let mut block = [0i32; 16];
    for (i, v) in block.iter_mut().enumerate() {
        *v = ((i as i32 * 37 + 5) % 255) - 127;
    }
    bencher
        .counter(ItemsCount::new(16usize))
        .bench_local(|| forward_wht4x4(black_box(&block)));
}

#[divan::bench]
fn inverse_wht_4x4(bencher: Bencher) {
    let mut residual = [0i32; 16];
    for (i, v) in residual.iter_mut().enumerate() {
        *v = ((i as i32 * 37 + 5) % 255) - 127;
    }
    let quant = forward_wht4x4(&residual);
    bencher
        .counter(ItemsCount::new(16usize))
        .bench_local(|| inverse_wht4x4(black_box(&quant)));
}

/// 64 level-shifted 8-bit samples, `-128..=127`, with energy at every frequency.
fn jpeg_samples() -> [i32; 64] {
    core::array::from_fn(|i| ((i as i32 * 73 + 11) % 256) - 128)
}

/// The coefficients [`forward_dct8x8`] makes of [`jpeg_samples`]. They fit `i16`, as those of
/// any 8-bit image do, so [`inverse_dct8x8_int`] runs its 32-bit path on them.
fn jpeg_coefficients() -> [i32; 64] {
    let mut block = jpeg_samples();
    forward_dct8x8(&mut block);
    block
}

#[divan::bench]
fn jpeg_forward_dct8x8(bencher: Bencher) {
    bencher
        .counter(ItemsCount::new(64usize))
        .with_inputs(jpeg_samples)
        .bench_local_refs(forward_dct8x8);
}

#[divan::bench]
fn jpeg_inverse_dct8x8(bencher: Bencher) {
    bencher
        .counter(ItemsCount::new(64usize))
        .with_inputs(jpeg_coefficients)
        .bench_local_refs(inverse_dct8x8);
}

#[divan::bench]
fn jpeg_inverse_dct8x8_int(bencher: Bencher) {
    bencher
        .counter(ItemsCount::new(64usize))
        .with_inputs(jpeg_coefficients)
        .bench_local_refs(inverse_dct8x8_int);
}

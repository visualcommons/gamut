//! Color-conversion throughput benchmarks (issues #149, #1395).
//!
//! Intentionally tight: the per-pixel hot paths codecs actually lean on — RGB↔YCbCr 4:2:0
//! (chroma subsampling and reconstruction), the H.273 forward matrixing of 8- and 16-bit
//! sources from three- and four-channel pixels, the sRGB transfer function, and the OKLab forward
//! transform. Counters report pixels (or samples) processed per second. Run with
//! `cargo bench -p gamut-color`.

use divan::counter::ItemsCount;
use divan::{Bencher, black_box};
use gamut_color::oklab::linear_rgb_to_oklab;
use gamut_color::transfer::srgb_eotf;
use gamut_color::{
    BitDepth, ChromaDownsampling, ChromaUpsampling, ColorRange, MatrixCoefficients, Planar8,
    Planar16, RgbGamut, RgbToYcbcr,
};
use gamut_core::{Dimensions, ImageRef, Pixel, Rgb8, Rgb16, Rgba8, Rgba16};

fn main() {
    divan::main();
}

/// Side length of the square test image (≈65k pixels).
const SIDE: u32 = 256;

fn gradient_rgb() -> Vec<u8> {
    let side = SIDE;
    let mut buf = vec![0u8; (side * side * 3) as usize];
    for y in 0..side {
        for x in 0..side {
            let i = ((y * side + x) * 3) as usize;
            buf[i] = (x ^ y) as u8;
            buf[i + 1] = x.wrapping_mul(3).wrapping_add(y) as u8;
            buf[i + 2] = x.wrapping_add(y.wrapping_mul(7)) as u8;
        }
    }
    buf
}

fn pixels() -> usize {
    (SIDE * SIDE) as usize
}

fn image<P: Pixel>(samples: &[P::Sample]) -> ImageRef<'_, P> {
    ImageRef::new(samples, Dimensions::new(SIDE, SIDE).unwrap()).unwrap()
}

/// [`gradient_rgb`] with a fourth channel the colour conversions must step over.
fn gradient_rgba() -> Vec<u8> {
    gradient_rgb()
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|&[r, g, b]| [r, g, b, 0x55])
        .collect()
}

/// `samples` on the full 16-bit scale, with low bits that narrowing has to drop.
fn widened(samples: &[u8]) -> Vec<u16> {
    samples.iter().map(|&v| u16::from(v) * 257).collect()
}

fn matrix(depth: BitDepth) -> RgbToYcbcr {
    RgbToYcbcr::new(MatrixCoefficients::Bt709, ColorRange::Full, depth).unwrap()
}

#[divan::bench(args = [ChromaDownsampling::Box, ChromaDownsampling::Sharp])]
fn rgb_to_yuv420(bencher: Bencher, downsampling: ChromaDownsampling) {
    let rgb = gradient_rgb();
    bencher.counter(ItemsCount::new(pixels())).bench_local(|| {
        Planar8::from_rgb8_bt601(image(black_box(&rgb)), ColorRange::Limited, downsampling)
    });
}

#[divan::bench]
fn yuv420_to_rgb(bencher: Bencher) {
    let yuv = Planar8::from_rgb8_bt601(
        image(&gradient_rgb()),
        ColorRange::Limited,
        ChromaDownsampling::Box,
    );
    bencher.counter(ItemsCount::new(pixels())).bench_local(|| {
        black_box(&yuv)
            .to_rgb8_bt601(ColorRange::Limited, ChromaUpsampling::Interpolated)
            .unwrap()
    });
}

#[divan::bench]
fn rgb8_matrix(bencher: Bencher) {
    let (rgb, m) = (gradient_rgb(), matrix(BitDepth::Eight));
    bencher
        .counter(ItemsCount::new(pixels()))
        .bench_local(|| Planar8::from_rgb8_matrix_view(image::<Rgb8>(black_box(&rgb)), m));
}

#[divan::bench]
fn rgba8_matrix(bencher: Bencher) {
    let (rgba, m) = (gradient_rgba(), matrix(BitDepth::Eight));
    bencher
        .counter(ItemsCount::new(pixels()))
        .bench_local(|| Planar8::from_rgba8_matrix_view(image::<Rgba8>(black_box(&rgba)), m));
}

#[divan::bench(args = [BitDepth::Ten, BitDepth::Twelve])]
fn rgb16_matrix(bencher: Bencher, depth: BitDepth) {
    let (rgb, m) = (widened(&gradient_rgb()), matrix(depth));
    bencher
        .counter(ItemsCount::new(pixels()))
        .bench_local(|| Planar16::from_rgb16_matrix_view(image::<Rgb16>(black_box(&rgb)), m));
}

#[divan::bench(args = [BitDepth::Ten, BitDepth::Twelve])]
fn rgba16_matrix(bencher: Bencher, depth: BitDepth) {
    let (rgba, m) = (widened(&gradient_rgba()), matrix(depth));
    bencher
        .counter(ItemsCount::new(pixels()))
        .bench_local(|| Planar16::from_rgba16_matrix_view(image::<Rgba16>(black_box(&rgba)), m));
}

#[divan::bench]
fn srgb_eotf_slice(bencher: Bencher) {
    let samples: Vec<f64> = (0..pixels()).map(|i| (i % 256) as f64 / 255.0).collect();
    bencher
        .counter(ItemsCount::new(samples.len()))
        .bench_local(|| {
            let mut acc = 0.0f64;
            for &x in &samples {
                acc += srgb_eotf(black_box(x));
            }
            acc
        });
}

#[divan::bench]
fn linear_rgb_to_oklab_slice(bencher: Bencher) {
    let rgb: Vec<[f64; 3]> = (0..pixels())
        .map(|i| {
            let v = (i % 256) as f64 / 255.0;
            [v, 1.0 - v, (v * 0.5).fract()]
        })
        .collect();
    bencher.counter(ItemsCount::new(rgb.len())).bench_local(|| {
        let mut acc = [0.0f64; 3];
        for &px in &rgb {
            let lab = linear_rgb_to_oklab(black_box(px), RgbGamut::Srgb);
            acc[0] += lab[0];
            acc[1] += lab[1];
            acc[2] += lab[2];
        }
        acc
    });
}

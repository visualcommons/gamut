//! TIFF encode/decode throughput benchmarks (issue #149).
//!
//! Intentionally tight: TIFF is lossless, so the relevant axis is the compression scheme
//! (a speed/size tradeoff rather than speed/quality). The encode sweep covers uncompressed,
//! PackBits, LZW, and LZW with the horizontal predictor; decode round-trips an LZW file, and
//! compares 16-bit RGB LZW with the `tiff` crate on the same files (issue #1389).
//! Counters report source-pixel bytes per second. Run with `cargo bench -p gamut-tiff`.

use std::io::Cursor;

use divan::counter::BytesCount;
use divan::{Bencher, black_box};
use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8, Rgb16};
use gamut_tiff::{Compression, Predictor, TiffDecoder, TiffEncoder};

fn main() {
    divan::main();
}

/// Side length of the square RGB test image.
const SIDE: u32 = 256;

/// A deterministic, non-trivial RGB gradient — enough local structure that the predictor and
/// run-length schemes have something to work with, without being trivially compressible.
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

fn dims() -> Dimensions {
    Dimensions::new(SIDE, SIDE).unwrap()
}

fn source_bytes() -> usize {
    (SIDE * SIDE * 3) as usize
}

#[divan::bench(args = ["none", "packbits", "lzw", "lzw+predictor"])]
fn encode(bencher: Bencher, scheme: &str) {
    let (compression, predictor) = match scheme {
        "none" => (Compression::None, Predictor::None),
        "packbits" => (Compression::PackBits, Predictor::None),
        "lzw" => (Compression::Lzw, Predictor::None),
        "lzw+predictor" => (Compression::Lzw, Predictor::HorizontalDifferencing),
        other => panic!("unknown scheme {other}"),
    };
    let rgb = gradient_rgb();
    let dims = dims();
    bencher
        .counter(BytesCount::new(source_bytes()))
        .bench_local(|| {
            let mut out = Vec::new();
            let image = ImageRef::<Rgb8>::new(black_box(&rgb), dims).unwrap();
            TiffEncoder::new()
                .with_compression(compression)
                .with_predictor(predictor)
                .encode_image(image, &mut out)
                .unwrap();
            out
        });
}

#[divan::bench]
fn decode_lzw(bencher: Bencher) {
    let rgb = gradient_rgb();
    let mut encoded = Vec::new();
    TiffEncoder::new()
        .with_compression(Compression::Lzw)
        .encode_image(ImageRef::<Rgb8>::new(&rgb, dims()).unwrap(), &mut encoded)
        .unwrap();
    bencher
        .counter(BytesCount::new(source_bytes()))
        .bench_local(|| -> ImageBuf<Rgb8> {
            TiffDecoder::new()
                .decode_image(black_box(&encoded))
                .unwrap()
        });
}

/// Side length of the square 16-bit RGB test image: the size issue #1389 measured.
const SIDE_16: u32 = 1024;

/// A 16-bit RGB gradient under 6 bits of fixed-seed noise, as a photograph's low bits are: the
/// strings LZW finds stay short, so the decoder's cost is per code rather than per copied byte.
fn noisy_gradient_rgb16() -> Vec<u16> {
    let mut state = 1u32;
    (0..SIDE_16 * SIDE_16 * 3)
        .map(|i| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let (x, y) = (i / 3 % SIDE_16, i / 3 / SIDE_16);
            ((x + y) * 24 + i % 3 * 4096 + (state >> 26)) as u16
        })
        .collect()
}

/// The 16-bit image as an LZW TIFF: `gamut` writes a strip of about 8 KiB, `tiff` one of about
/// 1 MB, so between them the string table starts over often and fills completely.
fn lzw_rgb16(writer: &str) -> Vec<u8> {
    let rgb = noisy_gradient_rgb16();
    match writer {
        "gamut" => {
            let mut encoded = Vec::new();
            let dims = Dimensions::new(SIDE_16, SIDE_16).unwrap();
            TiffEncoder::new()
                .with_compression(Compression::Lzw)
                .encode_image(ImageRef::<Rgb16>::new(&rgb, dims).unwrap(), &mut encoded)
                .unwrap();
            encoded
        }
        "tiff" => {
            let mut encoded = Cursor::new(Vec::new());
            tiff::encoder::TiffEncoder::new(&mut encoded)
                .unwrap()
                .with_compression(tiff::encoder::Compression::Lzw)
                .write_image::<tiff::encoder::colortype::RGB16>(SIDE_16, SIDE_16, &rgb)
                .unwrap();
            encoded.into_inner()
        }
        other => panic!("unknown writer {other}"),
    }
}

/// The two decoders over each of [`lzw_rgb16`]'s files.
#[divan::bench_group]
mod decode_lzw_rgb16 {
    use super::*;

    const WRITERS: [&str; 2] = ["gamut", "tiff"];

    fn source() -> BytesCount {
        BytesCount::new((SIDE_16 * SIDE_16 * 6) as usize)
    }

    #[divan::bench(args = WRITERS)]
    fn gamut(bencher: Bencher, writer: &str) {
        let encoded = lzw_rgb16(writer);
        bencher
            .counter(source())
            .bench_local(|| -> ImageBuf<Rgb16> {
                TiffDecoder::new()
                    .decode_image(black_box(&encoded))
                    .unwrap()
            });
    }

    #[divan::bench(args = WRITERS)]
    fn tiff_crate(bencher: Bencher, writer: &str) {
        let encoded = lzw_rgb16(writer);
        bencher.counter(source()).bench_local(|| {
            tiff::decoder::Decoder::new(Cursor::new(black_box(&encoded)))
                .unwrap()
                .read_image()
                .unwrap()
        });
    }
}

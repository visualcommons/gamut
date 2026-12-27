//! TIFF encode/decode throughput benchmarks (issue #149).
//!
//! Intentionally tight: TIFF is lossless, so the relevant axis is the compression scheme
//! (a speed/size tradeoff rather than speed/quality). The encode sweep covers uncompressed,
//! PackBits, LZW, and LZW with the horizontal predictor; decode round-trips an LZW file, and
//! compares three kinds of RGB page with the `tiff` crate on the same files: 16-bit LZW (issue
//! #1389), and 16-bit uncompressed and 8-bit Deflate (issue #1401). The Deflate page is also decoded
//! to 16-bit samples, the step that made it slow.
//! Counters report source-pixel bytes per second. Run with `cargo bench -p gamut-tiff`.

use std::io::Cursor;

use divan::counter::BytesCount;
use divan::{Bencher, black_box};
use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Pixel, Rgb8, Rgb16};
use gamut_tiff::{Compression, Predictor, TiffDecoder, TiffEncoder};
use tiff::decoder::DecodingResult;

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

/// The 16-bit image as a TIFF: `gamut` writes a strip of about 6 KB, `tiff` one of about 1 MB, so
/// between them LZW's string table starts over often and fills completely.
fn rgb16_file(writer: &str, compression: Compression) -> Vec<u8> {
    let rgb = noisy_gradient_rgb16();
    match writer {
        "gamut" => {
            let dims = Dimensions::new(SIDE_16, SIDE_16).unwrap();
            TiffEncoder::new()
                .with_compression(compression)
                .encode_to_vec(ImageRef::<Rgb16>::new(&rgb, dims).unwrap())
                .unwrap()
        }
        "tiff" => tiff_file::<tiff::encoder::colortype::RGB16>(&rgb, compression),
        other => panic!("unknown writer {other}"),
    }
}

/// Bits 4 to 11 of the 16-bit image as a Deflate TIFF, from either writer: a gradient under two
/// bits of noise.
fn deflate_rgb8_file(writer: &str) -> Vec<u8> {
    let rgb: Vec<u8> = noisy_gradient_rgb16()
        .iter()
        .map(|v| (v >> 4) as u8)
        .collect();
    match writer {
        "gamut" => {
            let dims = Dimensions::new(SIDE_16, SIDE_16).unwrap();
            TiffEncoder::new()
                .with_compression(Compression::Deflate)
                .encode_to_vec(ImageRef::<Rgb8>::new(&rgb, dims).unwrap())
                .unwrap()
        }
        "tiff" => tiff_file::<tiff::encoder::colortype::RGB8>(&rgb, Compression::Deflate),
        other => panic!("unknown writer {other}"),
    }
}

/// A `SIDE_16`-square image as the `tiff` crate writes it.
fn tiff_file<C: tiff::encoder::colortype::ColorType>(
    rgb: &[C::Inner],
    compression: Compression,
) -> Vec<u8>
where
    [C::Inner]: tiff::encoder::TiffValue,
{
    let compression = match compression {
        Compression::None => tiff::encoder::Compression::Uncompressed,
        Compression::Lzw => tiff::encoder::Compression::Lzw,
        Compression::Deflate => tiff::encoder::Compression::Deflate(Default::default()),
        other => panic!("no benchmark reads {other:?}"),
    };
    let mut encoded = Cursor::new(Vec::new());
    tiff::encoder::TiffEncoder::new(&mut encoded)
        .unwrap()
        .with_compression(compression)
        .write_image::<C>(SIDE_16, SIDE_16, rgb)
        .unwrap();
    encoded.into_inner()
}

/// The writers whose files the comparisons read.
const WRITERS: [&str; 2] = ["gamut", "tiff"];

/// Times gamut's decode of `encoded`, a `SIDE_16`-square RGB image of `sample_bytes`-byte samples.
fn time_gamut<P: Pixel>(bencher: Bencher, encoded: &[u8], sample_bytes: u32)
where
    TiffDecoder: DecodeImage<P>,
{
    bencher
        .counter(BytesCount::new(SIDE_16 * SIDE_16 * 3 * sample_bytes))
        .bench_local(|| -> ImageBuf<P> {
            TiffDecoder::new().decode_image(black_box(encoded)).unwrap()
        });
}

/// Times the `tiff` crate's decode of the same.
fn time_tiff_crate(bencher: Bencher, encoded: &[u8], sample_bytes: u32) {
    bencher
        .counter(BytesCount::new(SIDE_16 * SIDE_16 * 3 * sample_bytes))
        .bench_local(|| tiff_crate_decode(encoded));
}

fn tiff_crate_decode(encoded: &[u8]) -> DecodingResult {
    tiff::decoder::Decoder::new(Cursor::new(black_box(encoded)))
        .unwrap()
        .read_image()
        .unwrap()
}

/// The two decoders over each writer's 16-bit LZW file.
#[divan::bench_group]
mod decode_lzw_rgb16 {
    use super::*;

    #[divan::bench(args = WRITERS)]
    fn gamut(bencher: Bencher, writer: &str) {
        time_gamut::<Rgb16>(bencher, &rgb16_file(writer, Compression::Lzw), 2);
    }

    #[divan::bench(args = WRITERS)]
    fn tiff_crate(bencher: Bencher, writer: &str) {
        time_tiff_crate(bencher, &rgb16_file(writer, Compression::Lzw), 2);
    }
}

/// The two decoders over each writer's 16-bit uncompressed file, where copying is all the work.
#[divan::bench_group]
mod decode_uncompressed_rgb16 {
    use super::*;

    #[divan::bench(args = WRITERS)]
    fn gamut(bencher: Bencher, writer: &str) {
        time_gamut::<Rgb16>(bencher, &rgb16_file(writer, Compression::None), 2);
    }

    #[divan::bench(args = WRITERS)]
    fn tiff_crate(bencher: Bencher, writer: &str) {
        time_tiff_crate(bencher, &rgb16_file(writer, Compression::None), 2);
    }
}

/// The two decoders over each writer's 8-bit Deflate file, to 8-bit samples and to 16-bit ones.
/// The `tiff` crate converts no layouts, so its caller does the widening, as rawshift does.
#[divan::bench_group]
mod decode_deflate_rgb8 {
    use super::*;

    #[divan::bench(args = WRITERS)]
    fn gamut(bencher: Bencher, writer: &str) {
        time_gamut::<Rgb8>(bencher, &deflate_rgb8_file(writer), 1);
    }

    #[divan::bench(args = WRITERS)]
    fn gamut_to_rgb16(bencher: Bencher, writer: &str) {
        time_gamut::<Rgb16>(bencher, &deflate_rgb8_file(writer), 1);
    }

    #[divan::bench(args = WRITERS)]
    fn tiff_crate(bencher: Bencher, writer: &str) {
        time_tiff_crate(bencher, &deflate_rgb8_file(writer), 1);
    }

    #[divan::bench(args = WRITERS)]
    fn tiff_crate_to_rgb16(bencher: Bencher, writer: &str) {
        let encoded = deflate_rgb8_file(writer);
        bencher
            .counter(BytesCount::new(SIDE_16 * SIDE_16 * 3))
            .bench_local(|| -> Vec<u16> {
                let DecodingResult::U8(samples) = tiff_crate_decode(&encoded) else {
                    panic!("an 8-bit file decodes to 8-bit samples");
                };
                samples.iter().map(|&v| u16::from(v) * 257).collect()
            });
    }
}

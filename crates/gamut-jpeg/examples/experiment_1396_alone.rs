//! Measurement arm for experiment #1396's validity check: one decoder, alone in its process, on one
//! stream.
//!
//! Not a test and not a benchmark: it asserts nothing. Experiment #305's arm times three decoders in
//! one process and encodes its corpus there too, so what one leaves behind (heap, caches) can move
//! another's time. This one reads a finished stream from a file and runs nothing but the decoder it
//! is given. `experiments/1396/isolated.sh` drives it, and `experiments/1396/RESULTS.md` holds the
//! verdict.
//!
//! Usage: `experiment_1396_alone <gamut|zune-jpeg> <file.jpg> <samples> <row prefix>`. After one
//! untimed warm-up it prints a CSV row per decode: the prefix, the sample's index, `decode_ns`, and
//! the FNV-1a fingerprint of the output.

use std::time::Instant;

use gamut_core::{DecodeImage, Rgb8};
use gamut_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;

fn gamut(jpeg: &[u8]) -> Vec<u8> {
    DecodeImage::<Rgb8>::decode_image(&JpegDecoder::new(), jpeg)
        .expect("gamut decode")
        .into_samples()
}

fn zune(jpeg: &[u8]) -> Vec<u8> {
    zune_jpeg::JpegDecoder::new(ZCursor::new(jpeg))
        .decode()
        .expect("zune-jpeg decode")
}

fn fnv64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [decoder, file, samples, prefix] = args.as_slice() else {
        panic!("usage: experiment_1396_alone <gamut|zune-jpeg> <file.jpg> <samples> <row prefix>");
    };
    let decode = match decoder.as_str() {
        "gamut" => gamut,
        "zune-jpeg" => zune,
        _ => panic!("unknown decoder {decoder}"),
    };
    let jpeg = std::fs::read(file).expect("read the stream");
    let fingerprint = fnv64(&decode(&jpeg));
    for sample in 0..samples.parse::<usize>().expect("samples") {
        let start = Instant::now();
        let out = decode(&jpeg);
        let ns = start.elapsed().as_nanos();
        drop(out);
        println!("{prefix},{sample},{ns},{fingerprint:016x}");
    }
}

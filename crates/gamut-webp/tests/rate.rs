//! Lossy rate control (issue #1209): `target_size` and `passes`, through the public encoder.
//!
//! Three contracts:
//!
//! 1. **The pass count bounds the encodes.** Observed through a backend that records each request
//!    and declines it, so the built-in VP8 tail still runs and the output is the crate's own.
//! 2. **The documented tolerance.** Across a range of byte budgets on a fixed corpus, a search run to
//!    completion keeps the file at the quality `q` that fits with `q + 1` not fitting — the closest
//!    any quality step gets from below — and, when no quality fits, the smallest file there is.
//! 3. **No target, no change.** Without a target the encoder runs once at its quality, whatever the
//!    pass count, and writes the bytes it always did.

use std::sync::{Arc, Mutex};

use gamut_core::{Dimensions, EncodeImage, ImageRef, Result, Rgb8};
use gamut_webp::{WebpCodestreamEncoder, WebpEncodeRequest, WebpEncoder, WebpRasterRef};

fn dims(width: u32, height: u32) -> Dimensions {
    Dimensions::new(width, height).unwrap()
}

/// A smooth ramp with a little hashed texture — compressible, with a size that moves at every
/// quality step.
fn textured(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let n = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) >> 9;
            [
                (x * 4 + n % 17) as u8,
                (y * 3 + n % 29) as u8,
                ((x + y) * 2) as u8,
            ]
        })
        .collect()
}

/// Hashed noise — the content whose size grows fastest with quality.
fn noise(w: u32, h: u32) -> Vec<u8> {
    (0..w * h * 3)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect()
}

/// The fixed corpus.
fn corpus() -> Vec<(&'static str, Vec<u8>, Dimensions)> {
    vec![
        ("textured 48x40", textured(48, 40), dims(48, 40)),
        ("noise 32x32", noise(32, 32), dims(32, 32)),
    ]
}

fn encode(encoder: &WebpEncoder, pixels: &[u8], d: Dimensions) -> Vec<u8> {
    let mut out = Vec::new();
    EncodeImage::<Rgb8>::encode_image(encoder, ImageRef::new(pixels, d).unwrap(), &mut out)
        .unwrap();
    out
}

/// Records the quality of every encode request and declines it, so the built-in tail codes it.
#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<u8>>>);

impl WebpCodestreamEncoder for Recorder {
    fn supports(&mut self, req: &WebpEncodeRequest) -> bool {
        self.0.lock().unwrap().push(req.quality());
        false
    }

    fn encode(&mut self, _: &WebpEncodeRequest, _: &WebpRasterRef<'_>) -> Result<Vec<u8>> {
        unreachable!("declined in supports")
    }
}

/// Encodes with `encoder` behind a [`Recorder`], returning the file and the qualities encoded.
fn recorded(encoder: WebpEncoder, pixels: &[u8], d: Dimensions) -> (Vec<u8>, Vec<u8>) {
    let recorder = Recorder::default();
    let file = encode(&encoder.with_backend(recorder.clone()), pixels, d);
    let tried = recorder.0.lock().unwrap().clone();
    (file, tried)
}

#[test]
fn the_pass_count_bounds_the_encodes() {
    let (pixels, d) = (textured(48, 40), dims(48, 40));
    // A one-byte budget fits nothing, so the search walks down from 75 by halving until it has
    // encoded quality 0: eight encodes. Below that, the pass count is what stops it.
    const WALK: [u8; 8] = [75, 37, 18, 9, 4, 2, 1, 0];
    for passes in 0..=9u8 {
        let (_, tried) = recorded(
            WebpEncoder::lossy(75)
                .with_target_size(Some(1))
                .with_passes(passes),
            &pixels,
            d,
        );
        assert_eq!(
            tried,
            WALK[..usize::from(passes.clamp(1, 8))],
            "{passes} passes"
        );
    }
}

#[test]
fn a_size_target_is_met_to_one_quality_step() {
    for (name, pixels, d) in corpus() {
        let sizes: Vec<usize> = (0..=100u8)
            .map(|q| encode(&WebpEncoder::lossy(q), &pixels, d).len())
            .collect();
        let (smallest, largest) = (sizes.iter().min().unwrap(), sizes.iter().max().unwrap());
        // Budgets across the whole range, and past either end of it.
        let budgets = (0..=8).map(|k| smallest + (largest - smallest) * k / 8);
        for budget in budgets.chain([smallest - 1, largest + 100]) {
            let encoder = WebpEncoder::lossy(75)
                .with_target_size(Some(u32::try_from(budget).unwrap()))
                .with_passes(u8::MAX);
            let file = encode(&encoder, &pixels, d);
            let q = (0..=100u8)
                .find(|&q| encode(&WebpEncoder::lossy(q), &pixels, d) == file)
                .expect("the kept file is one quality's encode");
            let at = |q: u8| sizes[usize::from(q)];
            if budget < *smallest {
                assert_eq!(file.len(), *smallest, "{name}: nothing fits {budget}");
            } else {
                assert!(file.len() <= budget, "{name}: q {q} misses {budget}");
                assert!(
                    q == 100 || at(q + 1) > budget,
                    "{name}: q {q} short of {budget}"
                );
            }
        }
    }
}

#[test]
fn the_default_three_passes_land_near_the_budget() {
    // Not the completed search's guarantee, but what three encodes buy on this corpus: within 15%
    // of a budget taken from the middle of the quality range.
    for (name, pixels, d) in corpus() {
        for q in [30u8, 50, 70, 90] {
            let budget = encode(&WebpEncoder::lossy(q), &pixels, d).len();
            let (file, tried) = recorded(
                WebpEncoder::lossy(75).with_target_size(Some(u32::try_from(budget).unwrap())),
                &pixels,
                d,
            );
            assert!(tried.len() <= 3, "{name}: {tried:?}");
            let ratio = file.len() as f64 / budget as f64;
            assert!(
                (0.85..=1.15).contains(&ratio),
                "{name}: {} for {budget}",
                file.len()
            );
        }
    }
}

#[test]
fn no_target_encodes_once_and_writes_the_same_bytes() {
    let (pixels, d) = (textured(48, 40), dims(48, 40));
    let plain = encode(&WebpEncoder::lossy(60), &pixels, d);
    for passes in [0u8, 1, 3, u8::MAX] {
        let (file, tried) = recorded(WebpEncoder::lossy(60).with_passes(passes), &pixels, d);
        assert_eq!(tried, [60], "{passes} passes");
        assert_eq!(file, plain, "{passes} passes");
    }
}

#[test]
fn a_lossless_encode_ignores_the_targets() {
    let (pixels, d) = (textured(48, 40), dims(48, 40));
    let plain = encode(&WebpEncoder::lossless(), &pixels, d);
    let (file, tried) = recorded(
        WebpEncoder::lossless()
            .with_target_size(Some(1))
            .with_target_psnr(gamut_webp::Psnr::from_db(20.0))
            .with_passes(5),
        &pixels,
        d,
    );
    assert_eq!(tried.len(), 1);
    assert_eq!(file, plain);
}

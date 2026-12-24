//! Lossy rate control (issue #1209): `target_size` and `passes`, through the public encoder.
//!
//! Three contracts:
//!
//! 1. **The pass count bounds the encodes.** Observed through a backend that records each request
//!    and declines it, so the built-in VP8 tail still runs and the output is the crate's own.
//! 2. **The documented tolerance.** Across a range of byte budgets on a fixed corpus, a search run to
//!    completion has tried a quality `q` that fits with `q + 1` tried and not fitting, and keeps
//!    the largest fitting file it tried (by size, not by pass order) — and, when no quality fits,
//!    the smallest file there is.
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

/// Flat shapes with hard edges over a soft gradient — the photographic-graphic mix in between.
fn shapes(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let (dx, dy) = (x.abs_diff(w / 3), y.abs_diff(h / 2));
            if dx * dx + dy * dy < (w / 5) * (w / 5) {
                [220, 40, 30]
            } else if x > w / 2 && y > h / 4 && y < h * 3 / 4 {
                [30, 60, (x * 2) as u8]
            } else {
                [(y * 2) as u8, (x + y) as u8, 128]
            }
        })
        .collect()
}

/// The fixed corpus.
fn corpus() -> Vec<(&'static str, Vec<u8>, Dimensions)> {
    vec![
        ("textured 96x80", textured(96, 80), dims(96, 80)),
        ("noise 48x48", noise(48, 48), dims(48, 48)),
        ("shapes 96x96", shapes(96, 96), dims(96, 96)),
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
    // Run to completion, the search for a mid-range budget takes some number of encodes `n`;
    // given fewer passes it stops after exactly that many, at the same qualities in the same
    // order, and given more it still stops at `n`.
    for (name, pixels, d) in corpus() {
        let budget = encode(&WebpEncoder::lossy(55), &pixels, d).len() + 3;
        let search = |passes: u8| {
            WebpEncoder::lossy(75)
                .with_target_size(Some(u32::try_from(budget).unwrap()))
                .with_passes(passes)
        };
        let (_, walk) = recorded(search(u8::MAX), &pixels, d);
        assert!(walk.len() > 3, "{name}: {walk:?} is too short to bound");
        for passes in 0..=walk.len() + 1 {
            let passes = u8::try_from(passes).unwrap();
            let (_, tried) = recorded(search(passes), &pixels, d);
            let n = usize::from(passes).clamp(1, walk.len());
            assert_eq!(tried, walk[..n], "{name}: {passes} passes");
        }
    }
}

#[test]
fn a_size_target_is_met_to_one_quality_step() {
    for (name, pixels, d) in corpus() {
        let files: Vec<Vec<u8>> = (0..=100u8)
            .map(|q| encode(&WebpEncoder::lossy(q), &pixels, d))
            .collect();
        let sizes: Vec<usize> = files.iter().map(Vec::len).collect();
        let (smallest, largest) = (sizes.iter().min().unwrap(), sizes.iter().max().unwrap());
        // Budgets across the whole range, and past either end of it.
        let budgets = (0..=8).map(|k| smallest + (largest - smallest) * k / 8);
        for budget in budgets.chain([smallest - 1, largest + 100]) {
            let encoder = WebpEncoder::lossy(75)
                .with_target_size(Some(u32::try_from(budget).unwrap()))
                .with_passes(u8::MAX);
            let (file, tried) = recorded(encoder, &pixels, d);
            assert!(files.contains(&file), "{name}: one quality's encode");
            let at = |q: u8| sizes[usize::from(q)];
            let fits: Vec<u8> = tried.iter().copied().filter(|&q| at(q) <= budget).collect();
            if budget < *smallest {
                assert!(fits.is_empty());
                assert_eq!(file.len(), *smallest, "{name}: nothing fits {budget}");
                continue;
            }
            // The highest fitting quality tried has the step above it tried and missing — the
            // bracket closed — and the kept file is the largest that fits among all tried, which
            // on these non-monotone curves need not be that quality's.
            let q = *fits.iter().max().expect("some tried quality fits");
            assert!(
                q == 100 || (tried.contains(&(q + 1)) && at(q + 1) > budget),
                "{name}: q {q} short of {budget}, tried {tried:?}"
            );
            let largest_fit = fits.iter().map(|&q| at(q)).max();
            assert_eq!(Some(file.len()), largest_fit, "{name}: {budget}");
        }
    }
}

#[test]
fn four_passes_land_near_the_budget() {
    // Not the completed search's guarantee, but what one encode past the default three buys on this
    // corpus: a budget some quality meets exactly is fitted, with at most 5% of it left unspent
    // (2.0% is the worst case today, `noise` at quality 30's budget). Three do not: `textured`
    // at quality 30's budget is still 2.0% over, and at quality 70's 47% under.
    for (name, pixels, d) in corpus() {
        for q in [30u8, 50, 70, 90] {
            let budget = encode(&WebpEncoder::lossy(q), &pixels, d).len();
            let (file, tried) = recorded(
                WebpEncoder::lossy(75)
                    .with_target_size(Some(u32::try_from(budget).unwrap()))
                    .with_passes(4),
                &pixels,
                d,
            );
            assert!(tried.len() <= 4, "{name}: {tried:?}");
            assert!(file.len() <= budget, "{name}: {} for {budget}", file.len());
            assert!(
                file.len() * 100 >= budget * 95,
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

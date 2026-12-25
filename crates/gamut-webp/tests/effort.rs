//! The compression-effort ladder's contract (issue #261), across every rung `0..=6`.
//!
//! Three properties, in decreasing order of importance:
//!
//! 1. **Correctness is effort-independent.** A lossless encode reproduces its input bit-exactly at
//!    every rung; effort only chooses how hard the encoder searches.
//! 2. **Size is non-increasing in effort.** The VP8L ladder guarantees this *by construction* — a
//!    rung's candidate plans are a superset of the rung below's, and ties resolve to the earlier
//!    plan — so it is asserted exactly, with no tolerance.
//!    Lossless quality is the second axis of the same guarantee (issue #1240).
//! 3. **Encoding is deterministic.** Two encodes at the same rung are byte-identical, which is what
//!    catches floating point or hash-iteration order leaking into an encoder decision.
//!
//! Fixtures stay small on purpose: the top rungs are the slowest code in the crate and this suite
//! runs inside the coverage and mutation-testing lanes.

use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8, Rgba8};
use gamut_webp::{Effort, Exact, LosslessPreset, WebpConfig, WebpDecoder, WebpEncoder};

/// Every rung of the ladder, lowest first.
fn all_efforts() -> Vec<Effort> {
    (0..=6)
        .map(|l| Effort::from_level(l).expect("0..=6"))
        .collect()
}

fn dims(width: u32, height: u32) -> Dimensions {
    Dimensions::new(width, height).unwrap()
}

/// A smooth ramp — compressible, and the case the spatial transforms are for.
fn ramp_rgba(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [
                (x * 3) as u8,
                (y * 5) as u8,
                (x + y) as u8,
                0xff_u8.saturating_sub((x / 4) as u8),
            ]
        })
        .collect()
}

/// A handful of distinct colours — the palette path.
fn palette_rgba(w: u32, h: u32) -> Vec<u8> {
    const COLOURS: [[u8; 4]; 5] = [
        [0, 0, 0, 255],
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 128],
        [255, 255, 255, 255],
    ];
    (0..w * h)
        .flat_map(|i| COLOURS[(i as usize * 7 / 3) % COLOURS.len()])
        .collect()
}

/// High-entropy content: nothing should compress it much, so it exercises the paths that give up.
fn noisy_rgba(w: u32, h: u32) -> Vec<u8> {
    let mut state = 0x1234_5678u32;
    (0..w * h * 4)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect()
}

/// A single flat colour — the degenerate case where every alphabet is single-symbol.
fn flat_rgba(w: u32, h: u32) -> Vec<u8> {
    [0x20u8, 0x40, 0x60, 0xff].repeat((w * h) as usize)
}

/// The fixture corpus as `(label, pixels, dimensions)`.
fn corpus() -> Vec<(&'static str, Vec<u8>, Dimensions)> {
    vec![
        ("ramp", ramp_rgba(64, 48), dims(64, 48)),
        ("palette", palette_rgba(48, 32), dims(48, 32)),
        ("noisy", noisy_rgba(32, 24), dims(32, 24)),
        ("flat", flat_rgba(40, 24), dims(40, 24)),
        ("single-pixel", flat_rgba(1, 1), dims(1, 1)),
        ("one-row", ramp_rgba(37, 1), dims(37, 1)),
        ("one-column", ramp_rgba(1, 29), dims(1, 29)),
    ]
}

fn encode_lossless(effort: Effort, px: &[u8], d: Dimensions) -> Vec<u8> {
    let mut out = Vec::new();
    WebpEncoder::lossless()
        .with_effort(effort)
        .encode_image(ImageRef::<Rgba8>::new(px, d).expect("fixture"), &mut out)
        .expect("lossless encode");
    out
}

/// Encodes RGBA lossily at `effort`. The colour under `alpha = 0` is preserved (`Exact::Preserve`)
/// so these fixtures isolate the effort ladder: the default transparent-colour cleanup (issue
/// #1207) is pinned in `tests/default_bytes.rs`, and the byte pins here predate it. Spatial noise
/// shaping (issue #1017) is off for the same reason: the default strength is pinned there, its
/// per-rung analysis against libwebp in the `vp8::analysis` tests.
fn encode_lossy(effort: Effort, quality: u8, px: &[u8], d: Dimensions) -> Vec<u8> {
    let mut out = Vec::new();
    WebpEncoder::lossy(quality)
        .with_effort(effort)
        .with_exact(Exact::Preserve)
        .with_sns_strength(0)
        .encode_image(ImageRef::<Rgba8>::new(px, d).expect("fixture"), &mut out)
        .expect("lossy encode");
    out
}

#[test]
fn every_effort_level_round_trips_losslessly() {
    // The guarantee that must never depend on effort: lossless is bit-exact at every rung, for
    // every shape, including the degenerate 1xN / Nx1 / single-pixel cases.
    for (label, px, d) in corpus() {
        for effort in all_efforts() {
            let file = encode_lossless(effort, &px, d);
            let decoded: ImageBuf<Rgba8> =
                WebpDecoder::new().decode_image(&file).unwrap_or_else(|e| {
                    panic!("{label} at effort {}: decode failed: {e}", effort.level())
                });
            assert_eq!(
                decoded.dimensions(),
                d,
                "{label} at effort {}",
                effort.level()
            );
            assert_eq!(
                decoded.as_samples(),
                px.as_slice(),
                "{label} at effort {} is not bit-exact",
                effort.level()
            );
        }
    }
}

#[test]
fn lossless_size_is_non_increasing_in_effort() {
    // The VP8L ladder's central invariant, guaranteed by construction: each rung's candidate plans
    // extend the rung below's, and ties resolve to the earlier plan. Asserted exactly — if anyone
    // turns the ladder into a "different set per rung" table, this fails.
    for (label, px, d) in corpus() {
        let sizes: Vec<usize> = all_efforts()
            .into_iter()
            .map(|e| encode_lossless(e, &px, d).len())
            .collect();
        for level in 1..sizes.len() {
            assert!(
                sizes[level] <= sizes[level - 1],
                "{label}: effort {level} grew to {} from {} at effort {}",
                sizes[level],
                sizes[level - 1],
                level - 1
            );
        }
    }
}

/// Encodes RGBA losslessly under `config`.
fn encode_lossless_config(config: WebpConfig, px: &[u8], d: Dimensions) -> Vec<u8> {
    let mut out = Vec::new();
    WebpEncoder::from_config(config)
        .encode_image(ImageRef::<Rgba8>::new(px, d).expect("fixture"), &mut out)
        .expect("lossless encode");
    out
}

#[test]
fn lossless_size_is_non_increasing_in_quality_and_across_presets() {
    // Issue #1240's guarantee on the second axis: within an effort level a higher quality only adds
    // candidates, so the shortest can only shrink — asserted exactly, like effort. The `cwebp -z`
    // presets raise neither dial, so their sizes fall too. Every encode stays bit-exact.
    let mut refined = false;
    for (label, px, d) in corpus() {
        let mut sizes = Vec::new();
        for quality in [0u8, 25, 50, 75, 90, 100] {
            let mut config = WebpConfig::default();
            config.quality = quality;
            sizes.push((quality, encode_lossless_config(config, &px, d).len()));
        }
        for pair in sizes.windows(2) {
            let [(lo_q, lo), (hi_q, hi)] = pair else {
                unreachable!()
            };
            assert!(
                hi <= lo,
                "{label}: quality {hi_q} grew to {hi} from {lo} at {lo_q}"
            );
        }
        refined |= sizes.last().map(|s| s.1) < sizes.first().map(|s| s.1);

        let mut previous = usize::MAX;
        for level in 0..=9u8 {
            let preset = LosslessPreset::from_level(level).expect("0..=9");
            let file =
                encode_lossless_config(WebpConfig::default().with_lossless_preset(preset), &px, d);
            let decoded: ImageBuf<Rgba8> = WebpDecoder::new().decode_image(&file).expect("decode");
            assert_eq!(
                decoded.as_samples(),
                px.as_slice(),
                "{label}: z{level} is not bit-exact"
            );
            assert!(
                file.len() <= previous,
                "{label}: z{level} grew to {} from {previous}",
                file.len()
            );
            previous = file.len();
        }
    }
    assert!(
        refined,
        "lossless quality reached no fixture's encode: quality 100 never beat quality 0"
    );
}

#[test]
fn encoding_is_deterministic_at_every_effort() {
    // Any floating point or hash-iteration order reaching an encoder decision would show up here
    // as a byte difference between two runs of the same configuration.
    for (label, px, d) in corpus() {
        for effort in all_efforts() {
            assert_eq!(
                encode_lossless(effort, &px, d),
                encode_lossless(effort, &px, d),
                "{label}: lossless effort {} is not deterministic",
                effort.level()
            );
            assert_eq!(
                encode_lossy(effort, 70, &px, d),
                encode_lossy(effort, 70, &px, d),
                "{label}: lossy effort {} is not deterministic",
                effort.level()
            );
        }
    }
}

#[test]
fn every_effort_level_produces_a_decodable_lossy_file() {
    // Lossy output is not bit-exact, so the contract is weaker: every rung must still produce a
    // file the decoder reads back at the right shape, with the alpha plane exact (alpha is stored
    // losslessly at every rung — effort never makes it lossy).
    for (label, px, d) in corpus() {
        for effort in all_efforts() {
            let file = encode_lossy(effort, 70, &px, d);
            let decoded: ImageBuf<Rgba8> =
                WebpDecoder::new().decode_image(&file).unwrap_or_else(|e| {
                    panic!("{label} at effort {}: decode failed: {e}", effort.level())
                });
            assert_eq!(
                decoded.dimensions(),
                d,
                "{label} at effort {}",
                effort.level()
            );
            let got: Vec<u8> = decoded
                .as_samples()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[3])
                .collect();
            let want: Vec<u8> = px.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
            assert_eq!(
                got,
                want,
                "{label} at effort {}: alpha must stay lossless",
                effort.level()
            );
        }
    }
}

#[test]
fn effort_does_not_disturb_the_rgb_surface() {
    // The `Rgb8` path shares the codestream encoders with `Rgba8` but not the container decisions,
    // so pin that it too round-trips at both extremes of the ladder.
    let rgb: Vec<u8> = (0..32u32 * 24)
        .flat_map(|i| [(i % 251) as u8, (i % 37) as u8, (i % 199) as u8])
        .collect();
    let d = dims(32, 24);
    for effort in [Effort::Fastest, Effort::Slowest] {
        let mut out = Vec::new();
        WebpEncoder::lossless()
            .with_effort(effort)
            .encode_image(ImageRef::<Rgb8>::new(&rgb, d).expect("fixture"), &mut out)
            .expect("encode");
        let decoded: ImageBuf<Rgb8> = WebpDecoder::new().decode_image(&out).expect("decode");
        assert_eq!(decoded.as_samples(), rgb.as_slice());
    }
}

/// Encodes losslessly with near-lossless preprocessing at `strength`.
fn encode_near_lossless(strength: u8, px: &[u8], d: Dimensions) -> Vec<u8> {
    let mut out = Vec::new();
    WebpEncoder::lossless()
        .with_near_lossless(Some(
            gamut_webp::NearLossless::new(strength).expect("0..=99"),
        ))
        .encode_image(ImageRef::<Rgba8>::new(px, d).expect("fixture"), &mut out)
        .expect("near-lossless encode");
    out
}

#[test]
fn near_lossless_off_is_byte_identical_to_plain_lossless() {
    // `None` must be a true no-op, not merely "close enough" — otherwise every existing caller
    // silently changes output the day the knob lands.
    for (label, px, d) in corpus() {
        let mut with_none = Vec::new();
        WebpEncoder::lossless()
            .with_near_lossless(None)
            .encode_image(
                ImageRef::<Rgba8>::new(&px, d).expect("fixture"),
                &mut with_none,
            )
            .expect("encode");
        assert_eq!(
            with_none,
            encode_lossless(Effort::default(), &px, d),
            "{label}: near-lossless None must be byte-identical"
        );
    }
}

#[test]
fn near_lossless_keeps_rgb_within_the_bound_and_alpha_exact() {
    // The contract callers rely on. The stream itself is still bit-exact lossless — it just codes
    // a quantized image — so what is checked is the distance from the *original*.
    for (label, px, d) in corpus() {
        for strength in [0u8, 40, 60, 99] {
            let bound = gamut_webp::NearLossless::new(strength)
                .expect("0..=99")
                .max_deviation();
            let file = encode_near_lossless(strength, &px, d);
            let decoded: ImageBuf<Rgba8> = WebpDecoder::new().decode_image(&file).expect("decode");
            assert_eq!(decoded.dimensions(), d, "{label} at strength {strength}");
            for (i, (before, after)) in px
                .as_chunks::<4>()
                .0
                .iter()
                .zip(decoded.as_samples().as_chunks::<4>().0)
                .enumerate()
            {
                assert_eq!(
                    before[3], after[3],
                    "{label} at strength {strength}: alpha moved at pixel {i}"
                );
                for c in 0..3 {
                    assert!(
                        u16::from(before[c].abs_diff(after[c])) <= bound,
                        "{label} at strength {strength}: channel {c} moved {} at pixel {i}, bound {bound}",
                        before[c].abs_diff(after[c])
                    );
                }
            }
        }
    }
}

#[test]
fn near_lossless_never_inflates_and_pays_at_strength() {
    // Two things a caller needs to be able to rely on.
    //
    // First, turning the knob on can never make a file *bigger*: quantization is not
    // unconditionally a win, so the encoder codes the image both ways and keeps the smaller. That
    // guard is what makes the knob safe to set without measuring.
    //
    // Second, it has to actually do something at strength, or it is plumbing rather than a feature.
    // The fixture is a gradient carrying low-amplitude noise — photographic content, and the case
    // the technique is for. A pure ramp would not do: the spatial predictor already drives it to
    // all-zero residuals, so there are no low bits left to discard.
    let (w, h) = (96u32, 72u32);
    let mut state = 0x9e37_79b9u32;
    let px: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let base = [(x * 2) as u8, (y * 2) as u8, (x + y) as u8];
            let mut out = [0u8; 4];
            for (c, slot) in base.iter().zip(out.iter_mut()) {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *slot = c.wrapping_add(((state >> 28) as u8) & 0x0f);
            }
            out[3] = 0xff;
            out
        })
        .collect();
    let d = dims(w, h);
    let exact = encode_lossless(Effort::default(), &px, d).len();
    for strength in [0u8, 20, 40, 60, 80, 99] {
        let size = encode_near_lossless(strength, &px, d).len();
        assert!(
            size <= exact,
            "strength {strength} inflated the file: {size} vs {exact} exact"
        );
    }
    let aggressive = encode_near_lossless(0, &px, d).len();
    assert!(
        aggressive < exact * 4 / 5,
        "the strongest setting saved only {} of {exact} bytes",
        exact - aggressive
    );
}

#[test]
fn near_lossless_is_ignored_by_the_lossy_path() {
    // Near-lossless is a VP8L preprocessing step. The lossy path documents that it ignores the
    // knob, so pin that rather than leaving it to the reader's assumption.
    let (w, h) = (32u32, 24u32);
    let px = ramp_rgba(w, h);
    let d = dims(w, h);
    let mut with_nl = Vec::new();
    WebpEncoder::lossy(70)
        .with_sns_strength(0)
        .with_near_lossless(Some(gamut_webp::NearLossless::new(0).expect("0..=99")))
        .encode_image(
            ImageRef::<Rgba8>::new(&px, d).expect("fixture"),
            &mut with_nl,
        )
        .expect("encode");
    assert_eq!(with_nl, encode_lossy(Effort::default(), 70, &px, d));
}

/// Peak signal-to-noise ratio, in dB, between two RGBA buffers over the colour channels.
fn psnr_rgb(a: &[u8], b: &[u8]) -> f64 {
    let mut sse = 0f64;
    let mut n = 0f64;
    for (x, y) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        for c in 0..3 {
            let d = f64::from(x[c]) - f64::from(y[c]);
            sse += d * d;
            n += 1.0;
        }
    }
    if sse == 0.0 {
        return f64::INFINITY;
    }
    10.0 * (255.0 * 255.0 * n / sse).log10()
}

fn decode_rgba(file: &[u8]) -> ImageBuf<Rgba8> {
    WebpDecoder::new().decode_image(file).expect("decode")
}

#[test]
fn lossy_rungs_above_the_anchor_never_cost_size_and_bound_the_quality_loss() {
    // Lossy size is not monotone across the *whole* ladder, and asserting that it were would be
    // wrong: the fastest rungs drop `B_PRED` entirely, which removes mode bits and can make output
    // *smaller* at lower quality. What must hold is the useful half — every rung above the
    // historical anchor (level 2) is no larger and at most 1.5 dB worse. Rung 3 only re-codes the
    // same pixels; rungs 4-6 trade the two off, minimising rate plus weighted distortion, so they
    // may lose some: the bound only catches a search that throws quality away. The dearest case
    // here is the ramp at quality 40, 1.09 dB for 18% fewer bytes.
    //
    // The PSNR half is skipped for images narrower or shorter than a macroblock. Those rungs weigh
    // the error of whole macroblocks, padding included, and PSNR sees only the few visible pixels.
    for (label, px, d) in corpus() {
        for quality in [40u8, 75] {
            let anchor = encode_lossy(Effort::Fast, quality, &px, d);
            let anchor_psnr = psnr_rgb(&px, decode_rgba(&anchor).as_samples());
            for level in 3..=6u8 {
                let effort = Effort::from_level(level).expect("in range");
                let file = encode_lossy(effort, quality, &px, d);
                assert!(
                    file.len() <= anchor.len(),
                    "{label} q{quality}: effort {level} grew to {} from {} at effort 2",
                    file.len(),
                    anchor.len()
                );
                if d.width().min(d.height()) < 16 {
                    continue;
                }
                let psnr = psnr_rgb(&px, decode_rgba(&file).as_samples());
                assert!(
                    psnr >= anchor_psnr - 1.5,
                    "{label} q{quality}: effort {level} lost {:.2} dB against effort 2",
                    anchor_psnr - psnr
                );
            }
        }
    }
}

#[test]
fn optimizing_coefficient_probabilities_costs_no_quality() {
    // The property that makes the two-pass entropy work provably safe: probabilities change how
    // many bits the tokens take, never what those tokens decode to. Effort 2 and 3 differ *only*
    // in the probability and skip-probability derivation, so their reconstructions must be
    // identical pixel for pixel while effort 3's file is no larger.
    for (label, px, d) in corpus() {
        for quality in [40u8, 75] {
            let default_probs = encode_lossy(Effort::Fast, quality, &px, d);
            let optimized = encode_lossy(Effort::Moderate, quality, &px, d);
            assert_eq!(
                decode_rgba(&optimized).as_samples(),
                decode_rgba(&default_probs).as_samples(),
                "{label} q{quality}: optimizing probabilities changed the decoded pixels"
            );
            assert!(
                optimized.len() <= default_probs.len(),
                "{label} q{quality}: optimizing probabilities grew the file, {} vs {}",
                optimized.len(),
                default_probs.len()
            );
        }
    }
}

/// FNV-1a (64-bit), the digest `tests/default_bytes.rs` pins its fixtures with.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// The gradient fixtures `tests/default_bytes.rs` pins the default rung with, so the numbers here
/// and there describe the same pixels.
fn gradient_rgb(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [(x * 7) as u8, (y * 11) as u8, (x ^ y) as u8]
        })
        .collect()
}

fn gradient_rgba(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [
                (x * 7) as u8,
                (y * 11) as u8,
                (x ^ y) as u8,
                ((x * 5 + y * 3) & 0xff) as u8,
            ]
        })
        .collect()
}

/// A gradient carrying deterministic high-frequency noise, at a size where the two-pass VP8
/// path has something to measure: the 32x24 gradients above produce too few coefficient tokens
/// for any context to pay for a probability-update record, so the whole derivation collapses to
/// the defaults and its inputs stop being observable. At 96x80 the updates are adopted, and the
/// rung-2 to rung-3 step drops the file by an eighth instead of two bytes.
fn busy(w: u32, h: u32, channels: usize) -> Vec<u8> {
    let mut state: u32 = 0x9E37_79B9;
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let n = (state >> 27) as u8;
            let px = [
                ((x * 3) as u8).wrapping_add(n),
                ((y * 5) as u8).wrapping_add(n >> 1),
                ((x ^ y) as u8).wrapping_add(n << 1),
                ((x + y * 2) & 0xff) as u8,
            ];
            px[..channels].to_vec()
        })
        .collect()
}

/// Alternating 16-pixel bands of flat colour and noise. Uniform detail hides two decisions: a
/// frame that is busy everywhere makes every macroblock take `B_PRED`, so the whole-block `Y2`
/// path is never coded and the effort-1 `B_PRED` gate never sees a macroblock its threshold
/// could exclude. Half the blocks here predict perfectly and half not at all.
fn patchwork(w: u32, h: u32, channels: usize) -> Vec<u8> {
    let mut state: u32 = 0x1234_5678;
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let flat = ((x / 16) + (y / 16)) % 2 == 0;
            let n = if flat { 0 } else { (state >> 26) as u8 };
            let px = [
                0x40_u8.wrapping_add(n),
                0x80_u8.wrapping_add(n << 1),
                0xC0_u8.wrapping_add(n >> 1),
                if flat { 0xff } else { 0x80_u8.wrapping_add(n) },
            ];
            px[..channels].to_vec()
        })
        .collect()
}

/// A smooth ramp, coded at high quality. The busy and patchwork fixtures are both extremes: their
/// macroblocks either take `B_PRED` or quantize away to a skip, and both of those bypass the
/// whole-block `Y2` residual entirely. A gentle gradient at a fine quantizer is the case in
/// between — whole-block prediction wins, and the residual still survives quantization — which is
/// also where the effort-1 `B_PRED` gate meets prediction errors near its threshold rather than
/// far on either side of it.
fn smooth_rgb(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [(40 + x) as u8, (60 + y) as u8, (80 + (x + y) / 2) as u8]
        })
        .collect()
}

/// A tiled motif with slow drift, in a few hundred colours. The other fixtures are all either
/// unique-per-pixel or a handful of flat colours, and neither shape lets the VP8L ladder's
/// *parse* plans win: long backward matches only exist when content repeats, lazy matching only
/// pays when the better match starts one pixel later than the greedy one would take, and the
/// colour cache's size only matters in the range between "everything fits" and "nothing repeats".
fn tiled_rgba(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let motif = (x % 13) * 7 + (y % 11) * 3;
            let drift = (x / 13 + y / 11) % 5;
            let v = (motif + drift * 17) as u8;
            [v, v.wrapping_mul(3), v.wrapping_add(90), 0xff]
        })
        .collect()
}

/// Every rung's output, pinned by length + digest — the density contract made concrete.
///
/// `tests/default_bytes.rs` pins the *default* rung. That leaves the other six describing
/// themselves only by inequalities (round-trips losslessly, is no larger than the rung below), and
/// inequalities are satisfied by a great deal of code that is nonetheless wrong: a mis-derived
/// coefficient probability, a token counter threading the wrong neighbour context, a dead zone
/// applied to the wrong coefficient, a VP8L plan racer keeping the wrong candidate, an `ALPH`
/// pre-filter written into the wrong header bits — each of those still round-trips and still
/// shrinks, and each moves a number in this table.
///
/// Re-pinning is expected whenever a rung's search genuinely changes, and the commit that does it
/// should say what moved and why (the same rule `default_bytes.rs` states). The lossy column is
/// deliberately **not** monotone at rung 0→1: rung 0 emits no `B_PRED` modes at all, so it spends
/// fewer header bits on a worse prediction. Only the VP8L ladder claims monotonicity.
///
/// The lossy RGBA columns also carry the `ALPH` chunk, which is coded at the same rung (#1203):
/// rungs 0-3 spend a cheaper VP8L search on the alpha plane than the default (rung 0's is far the
/// largest), and rungs 5-6 search all four `ALPH` pre-filters.
///
/// The lossy columns are pinned by base quantizer, not by the quality that reaches it: these
/// digests were captured at qualities 60 and 95, which the old linear mapping sent to base
/// quantizers 50 and 6. When quality moved onto libwebp's curve (#1204) the columns moved to 33 and
/// 93, the qualities that land on those same quantizers, and every digest held — which is what
/// shows that change moved nothing but the quality-to-quantizer mapping.
///
/// Every lossy digest moved with issue #1205, which derives the loop-filter level per segment
/// from libwebp's `SetupFilterStrength` instead of `quantizer / 2`: even with SNS off the segments
/// differ in filter level and stay apart, as libwebp keeps them, so each file gains its segment
/// header and map (6-16 bytes here).
///
/// Issue #1284 moved the lossy columns at rungs 4-6 only: rungs 4 and 5 now choose modes by rate and
/// distortion instead of prediction error, and rung 6 adds trellis quantization on top.
///
/// Issue #1367 moved the lossless columns, and the `ALPH` chunk of the lossy RGBA ones, from rung 1
/// up: each rung also races plans that cluster block histograms by estimated cost. Every digest that
/// moved is of a smaller file. Rung 0 did not move.
#[test]
fn every_effort_rung_pins_its_output_bytes() {
    let d = dims(32, 24);
    let rgb = gradient_rgb(32, 24);
    let rgba = gradient_rgba(32, 24);

    // Indexed by effort level 0..=6.
    const LOSSLESS_RGB: [(usize, u64); 7] = [
        (354, 0x73f6_5a70_5f83_090f),
        (280, 0xc2f3_d968_c66c_7cd4),
        (244, 0xffe4_2036_c125_47dc),
        (240, 0x84c5_1f6b_3460_7770),
        (240, 0x84c5_1f6b_3460_7770),
        (240, 0x84c5_1f6b_3460_7770),
        (200, 0x177e_cc28_6dbb_7a16),
    ];
    const LOSSLESS_RGBA: [(usize, u64); 7] = [
        (348, 0x8c73_bdb3_57b6_6710),
        (290, 0xbd27_2d2b_b09a_c778),
        (252, 0xaebd_b52e_45a9_f819),
        (246, 0x6f7c_d692_613c_775e),
        (246, 0x6f7c_d692_613c_775e),
        (246, 0x6f7c_d692_613c_775e),
        (208, 0xf17f_b12f_3046_8d3d),
    ];
    const LOSSY33_RGB: [(usize, u64); 7] = [
        (130, 0xe662_2e95_5b87_95b1),
        (144, 0xcaa6_b46a_29a3_42b0),
        (144, 0x21f3_6a65_4302_158c),
        (140, 0x934a_0e34_f4f0_8249),
        (110, 0x1702_138c_e6ec_7d41),
        (110, 0x1702_138c_e6ec_7d41),
        (110, 0x5b9e_0594_12cf_7bf5),
    ];
    const LOSSY33_RGBA: [(usize, u64); 7] = [
        (926, 0xc46d_840f_a3ee_95b1),
        (216, 0x4d8f_fc78_a079_ba93),
        (202, 0xf596_feba_0ac3_bbc3),
        (190, 0x1ad1_7a39_d43e_0dc3),
        (160, 0x27ff_9a87_7d3b_01f3),
        (160, 0x27ff_9a87_7d3b_01f3),
        (158, 0xa8a2_a1c9_b455_5368),
    ];

    // The busy fixture is the one the two-pass VP8 derivation is actually visible in (see `busy`).
    let bd = dims(96, 80);
    let brgb = busy(96, 80, 3);
    let brgba = busy(96, 80, 4);
    const BUSY_LOSSLESS_RGB: [(usize, u64); 7] = [
        (14372, 0x0699_b1a7_3d00_db45),
        (13008, 0xc11c_c832_24f0_c5d5),
        (13008, 0xc11c_c832_24f0_c5d5),
        (12998, 0xfae6_c618_1f70_6fcc),
        (10948, 0xb7b1_2c14_64aa_ecf0),
        (10948, 0xb7b1_2c14_64aa_ecf0),
        (10948, 0xb7b1_2c14_64aa_ecf0),
    ];
    const BUSY_LOSSLESS_RGBA: [(usize, u64); 7] = [
        (14690, 0x0c41_f16b_2ac5_700b),
        (12816, 0x52dd_0da6_da91_bae0),
        (12816, 0x52dd_0da6_da91_bae0),
        (12744, 0x36e6_5627_755c_7bf5),
        (10848, 0x14fc_2497_40c8_b830),
        (10848, 0x14fc_2497_40c8_b830),
        (10848, 0x14fc_2497_40c8_b830),
    ];
    const BUSY_LOSSY33_RGB: [(usize, u64); 7] = [
        (1912, 0x6442_b54d_8c9d_88d8),
        (1810, 0x84ba_9cf4_a316_b09d),
        (1810, 0x6c4f_4449_1356_93f1),
        (1584, 0x26fe_b750_56ea_5ea1),
        (1262, 0x05a0_a9de_5e05_5944),
        (1262, 0x05a0_a9de_5e05_5944),
        (1094, 0x57db_baaf_30b9_0dfb),
    ];
    const BUSY_LOSSY33_RGBA: [(usize, u64); 7] = [
        (8398, 0x4d19_c98b_fe3e_02c0),
        (1884, 0xacff_abf8_49f6_f4fd),
        (1884, 0x58fe_a174_2939_4111),
        (1658, 0xec44_a30b_02d2_ad39),
        (1336, 0x821c_f232_4447_7569),
        (1312, 0x5b64_b642_3fb5_339c),
        (1144, 0xf307_e1b1_3e63_ad7c),
    ];

    let prgb = patchwork(96, 80, 3);
    let prgba = patchwork(96, 80, 4);
    const PATCH_LOSSLESS_RGB: [(usize, u64); 7] = [
        (4860, 0x7bdb_f2c2_5cdb_1bfe),
        (4860, 0x7bdb_f2c2_5cdb_1bfe),
        (4548, 0x76aa_bae6_f922_51a6),
        (4454, 0x3d81_9a50_8c47_ff83),
        (3742, 0x35f0_63db_581e_8103),
        (3564, 0x5d56_8fa9_b31f_a5b0),
        (3564, 0x5d56_8fa9_b31f_a5b0),
    ];
    const PATCH_LOSSLESS_RGBA: [(usize, u64); 7] = [
        (4916, 0xafed_9682_0caa_2947),
        (4916, 0xafed_9682_0caa_2947),
        (4564, 0x743b_e192_421e_5da8),
        (4510, 0x9ff1_623d_9845_7fb3),
        (3806, 0x0e2e_4db8_4d3f_c7fd),
        (3586, 0x73ff_3012_b8f4_14ae),
        (3586, 0x73ff_3012_b8f4_14ae),
    ];
    const PATCH_LOSSY33_RGB: [(usize, u64); 7] = [
        (2342, 0xccbc_7451_4ba1_8a50),
        (1846, 0x2a16_7de8_0113_0bc4),
        (1844, 0xd049_c2cd_9475_b30a),
        (1542, 0x01f4_10a4_03e1_6c56),
        (1302, 0xf452_7daa_1279_11fb),
        (1302, 0xf452_7daa_1279_11fb),
        (1264, 0x31c3_7b6e_f1c0_fc15),
    ];
    const PATCH_LOSSY33_RGBA: [(usize, u64); 7] = [
        (7052, 0xc9a7_11ea_be90_7101),
        (6556, 0x8b6f_26d6_aa7e_4bc1),
        (6372, 0x2b47_2679_f7c3_2c79),
        (5588, 0xa1e7_6f2f_4967_6df8),
        (4904, 0xedac_dec7_5767_a355),
        (4850, 0xc50e_437e_a127_7491),
        (4812, 0x51aa_5938_011c_989c),
    ];

    let srgb = smooth_rgb(96, 80);
    const SMOOTH_LOSSY93_RGB: [(usize, u64); 7] = [
        (500, 0x5528_4326_0224_42a1),
        (478, 0x4889_e47f_bff9_85e7),
        (490, 0x49fb_59c9_1183_b7b6),
        (454, 0x67ae_b492_d963_3c01),
        (292, 0x2e40_4398_2df2_bc49),
        (292, 0x2e40_4398_2df2_bc49),
        (292, 0x2e40_4398_2df2_bc49),
    ];

    let trgba = tiled_rgba(96, 80);
    const TILED_LOSSLESS_RGBA: [(usize, u64); 7] = [
        (8074, 0x9e59_e894_c56f_1018),
        (1012, 0xc2d7_6884_bd63_6f43),
        (1012, 0xc2d7_6884_bd63_6f43),
        (1012, 0xc2d7_6884_bd63_6f43),
        (850, 0x1b5d_66cd_384d_d6ad),
        (762, 0x46f9_78cb_0a5b_f382),
        (762, 0x46f9_78cb_0a5b_f382),
    ];

    for (level, effort) in all_efforts().into_iter().enumerate() {
        for (label, want, got) in [
            (
                "lossless rgb",
                LOSSLESS_RGB[level],
                encode_lossless_rgb(effort, &rgb, d),
            ),
            (
                "lossless rgba",
                LOSSLESS_RGBA[level],
                encode_lossless(effort, &rgba, d),
            ),
            (
                "lossy33 rgb",
                LOSSY33_RGB[level],
                encode_lossy_rgb(effort, 33, &rgb, d),
            ),
            (
                "lossy33 rgba",
                LOSSY33_RGBA[level],
                encode_lossy(effort, 33, &rgba, d),
            ),
            (
                "busy lossless rgb",
                BUSY_LOSSLESS_RGB[level],
                encode_lossless_rgb(effort, &brgb, bd),
            ),
            (
                "busy lossless rgba",
                BUSY_LOSSLESS_RGBA[level],
                encode_lossless(effort, &brgba, bd),
            ),
            (
                "busy lossy33 rgb",
                BUSY_LOSSY33_RGB[level],
                encode_lossy_rgb(effort, 33, &brgb, bd),
            ),
            (
                "busy lossy33 rgba",
                BUSY_LOSSY33_RGBA[level],
                encode_lossy(effort, 33, &brgba, bd),
            ),
            (
                "patchwork lossless rgb",
                PATCH_LOSSLESS_RGB[level],
                encode_lossless_rgb(effort, &prgb, bd),
            ),
            (
                "patchwork lossless rgba",
                PATCH_LOSSLESS_RGBA[level],
                encode_lossless(effort, &prgba, bd),
            ),
            (
                "patchwork lossy33 rgb",
                PATCH_LOSSY33_RGB[level],
                encode_lossy_rgb(effort, 33, &prgb, bd),
            ),
            (
                "patchwork lossy33 rgba",
                PATCH_LOSSY33_RGBA[level],
                encode_lossy(effort, 33, &prgba, bd),
            ),
            (
                "smooth lossy93 rgb",
                SMOOTH_LOSSY93_RGB[level],
                encode_lossy_rgb(effort, 93, &srgb, bd),
            ),
            (
                "tiled lossless rgba",
                TILED_LOSSLESS_RGBA[level],
                encode_lossless(effort, &trgba, bd),
            ),
        ] {
            assert_eq!(
                (got.len(), fnv1a64(&got)),
                want,
                "{label} at effort {level}: got ({}, {:#018x})",
                got.len(),
                fnv1a64(&got)
            );
        }
    }
}

/// [`encode_lossless`] for an RGB (no-alpha) surface.
fn encode_lossless_rgb(effort: Effort, px: &[u8], d: Dimensions) -> Vec<u8> {
    let mut out = Vec::new();
    WebpEncoder::lossless()
        .with_effort(effort)
        .encode_image(ImageRef::<Rgb8>::new(px, d).expect("rgb fixture"), &mut out)
        .expect("encode");
    out
}

/// [`encode_lossy`] for an RGB (no-alpha) surface, likewise with spatial noise shaping off.
fn encode_lossy_rgb(effort: Effort, quality: u8, px: &[u8], d: Dimensions) -> Vec<u8> {
    let mut out = Vec::new();
    WebpEncoder::lossy(quality)
        .with_effort(effort)
        .with_sns_strength(0)
        .encode_image(ImageRef::<Rgb8>::new(px, d).expect("rgb fixture"), &mut out)
        .expect("encode");
    out
}

/// Near-lossless keeps the **smaller** of the quantized and exact encodings, and a tie is not
/// smaller — so a strength that buys nothing must leave the file bit-exact, not merely no larger.
///
/// The distinction is the whole reason the knob is safe to turn on: "no larger" would still let a
/// gentle setting silently discard low bits for nothing. Tiny fixtures are where ties actually
/// happen (the two candidates differ in content but not in length), which is what makes this
/// reachable at all.
#[test]
fn a_near_lossless_setting_that_buys_nothing_stays_bit_exact() {
    let mut ties = 0usize;
    for (w, h) in [(1u32, 1u32), (1, 3), (3, 1), (2, 2), (3, 3), (4, 4)] {
        let d = dims(w, h);
        let px = noisy_rgba(w, h);
        let exact = encode_lossless(Effort::default(), &px, d);
        for strength in [0u8, 20, 40, 60, 80, 99] {
            let got = encode_near_lossless(strength, &px, d);
            assert!(
                got.len() <= exact.len(),
                "{w}x{h} strength {strength}: near-lossless must never inflate"
            );
            if got.len() == exact.len() {
                ties += 1;
                assert_eq!(
                    got, exact,
                    "{w}x{h} strength {strength}: a tie must keep the exact encoding"
                );
            }
        }
    }
    assert!(ties > 0, "the fixtures must actually produce ties to pin");
}

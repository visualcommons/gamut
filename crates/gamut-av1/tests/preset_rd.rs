//! Rate–distortion harness for the [`Effort`] presets (issue #698).
//!
//! Each preset prunes the candidates the lossy mode decisions try; it must not buy that time back
//! as compression. The full search ranks every candidate it shares with a pruned preset by the
//! same reconstruction-distortion-plus-rate cost, so on a fixed corpus it must need no more bits
//! than any pruned preset for the same PSNR. This harness encodes a fixed synthetic corpus over a
//! quantizer ladder at every preset, reports size and PSNR, and asserts that the
//! Bjøntegaard-delta rate of [`Effort::Thorough`] against each pruned preset is not positive.
//!
//! The corpus is the one the issue measured on: 4:4:4 identity stills of natural-image-like
//! "photo" content (smooth shading, off-axis stripes, light noise) and of "screen" content (flat
//! tiles ruled by thin black lines). Run with `--nocapture` to see the table.

use gamut_av1::{Av1EncodeConfig, Effort, ReconImage, StillWithRecon, encode_still_with_recon};
use gamut_color::Planar8;
use rd_harness::{BdRate, NotComparable, RdCurve, RdPoint, psnr_planes};

/// Side of the square corpus images.
const SIDE: u32 = 128;

/// The quantizer ladder each curve is sampled at, up to the top of the range.
///
/// The rungs above 160 sample the coarsest steps (issue #755), where the full search once lost
/// to `Fast`; [`the_full_search_is_not_below_any_pruned_preset_at_the_coarsest_rung`] is what
/// holds that point, because the BD-rate assertion alone cannot.
const LADDER: [u8; 6] = [40, 80, 120, 160, 200, 240];

/// Builds identity planes (Y=G, U=B, V=R) from an RGB generator.
fn planes(f: impl Fn(u32, u32) -> [u8; 3]) -> Planar8 {
    let mut rgb = vec![0u8; (SIDE * SIDE * 3) as usize];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let i = ((y * SIDE + x) * 3) as usize;
            rgb[i..i + 3].copy_from_slice(&f(x, y));
        }
    }
    Planar8::from_rgb8_identity(&rgb, gamut_core::Dimensions::new(SIDE, SIDE).unwrap()).unwrap()
}

/// A deterministic hash of a position, for the photo's light noise.
fn hash(x: u32, y: u32) -> u32 {
    let mut h = x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca77);
    h ^= h >> 15;
    h = h.wrapping_mul(0xc2b2_ae3d);
    h ^ (h >> 13)
}

/// Smooth shading, off-axis stripes and light noise.
fn photo() -> Planar8 {
    planes(|x, y| {
        let (fx, fy) = (x as f64, y as f64);
        let shade = 70.0 + 0.6 * fx + 0.3 * fy;
        let stripes = 30.0 * ((fx * 0.9 + fy * 0.4) / 5.0).sin();
        let noise = f64::from(hash(x, y) % 9) - 4.0;
        let g = shade + stripes + noise;
        let channel = |off: f64, k: f64| (g * k + off).clamp(0.0, 255.0) as u8;
        [channel(10.0, 0.9), channel(0.0, 1.0), channel(-20.0, 0.8)]
    })
}

/// Flat tiles of a few colours, ruled by one-sample black lines.
fn screen() -> Planar8 {
    const TILES: [[u8; 3]; 4] = [
        [230, 230, 225],
        [60, 120, 200],
        [250, 200, 60],
        [40, 170, 90],
    ];
    planes(|x, y| {
        if x % 32 == 0 || y % 24 == 0 {
            [0, 0, 0]
        } else {
            TILES[((x / 32 + 3 * (y / 24)) % 4) as usize]
        }
    })
}

/// PSNR over all three planes of `recon` against `src`, pooled, in dB: measured at the AV1 level,
/// on the coded identity planes (Y=G, U=B, V=R) the encoder sees, not on a presented image.
fn psnr(src: &Planar8, recon: &ReconImage) -> f64 {
    psnr_planes(
        &src.planes(),
        &recon.planes.each_ref().map(Vec::as_slice),
        8,
    )
    .unwrap()
}

/// One preset's rate–distortion curve: `(PSNR, bytes)` per ladder rung.
fn curve(src: &Planar8, effort: Effort) -> Vec<(f64, f64)> {
    LADDER
        .iter()
        .map(|&q| {
            let StillWithRecon { still, recon, .. } =
                encode_still_with_recon(src, &Av1EncodeConfig::new(q).with_effort(effort)).unwrap();
            (psnr(src, &recon), still.obus.len() as f64)
        })
        .collect()
}

/// The Bjøntegaard-delta rate of `test` against `anchor` (`(PSNR, bytes)` curves), through
/// `rd_harness::bd_rate`, the one definition every codec experiment shares: the mean `log(rate)`
/// difference at equal PSNR over the PSNR range both curves cover. Negative means `test` needs
/// fewer bits.
fn bd_rate(anchor: &[(f64, f64)], test: &[(f64, f64)]) -> Result<BdRate, NotComparable> {
    let curve =
        |c: &[(f64, f64)]| RdCurve::new(c.iter().map(|&(psnr, bytes)| RdPoint::new(bytes, psnr)));
    rd_harness::bd_rate(&curve(anchor), &curve(test))
}

/// PSNR at `bytes` on the curve through `points`, piecewise-linear in `log(rate)` and extended
/// past either end along its outermost segment.
fn psnr_at(points: &[(f64, f64)], bytes: f64) -> f64 {
    let mut points = points.to_vec();
    points.sort_by(|a, b| a.1.total_cmp(&b.1));
    let seg = points
        .windows(2)
        .find(|w| bytes <= w[1].1)
        .unwrap_or(&points[points.len() - 2..]);
    let (r0, p0) = (seg[0].1.ln(), seg[0].0);
    let (r1, p1) = (seg[1].1.ln(), seg[1].0);
    p0 + (p1 - p0) * (bytes.ln() - r0) / (r1 - r0)
}

#[test]
fn the_full_search_is_not_below_any_pruned_preset_at_the_coarsest_rung() {
    // Issue #755: with partitions forced by a texture test, the photo was coded in 4×4
    // transforms throughout, and at `qindex` 240 the full search took `IDTX` on 296 of them,
    // leaving 447 B / 28.94 dB against `Fast`'s 470 B / 30.55 dB. The BD-rate assertion did not
    // see it (Thorough −9.46% against Fast): it averages only over the PSNR range both curves
    // share, and Thorough's sunken point lay below Fast's lowest PSNR. So the coarsest rung is
    // held on its own, as the issue's done criterion states it: at a pruned preset's byte count,
    // the full search's curve reaches at least that preset's PSNR.
    let src = photo();
    let rung = LADDER.len() - 1;
    let thorough = curve(&src, Effort::Thorough);
    let mut below = Vec::new();
    for &speed in Effort::ALL.iter().filter(|&&e| e != Effort::Thorough) {
        let (psnr, bytes) = curve(&src, speed)[rung];
        let reached = psnr_at(&thorough, bytes);
        eprintln!(
            "photo q{} {speed:?} {bytes} B {psnr:.2} dB; Thorough at {bytes} B: {reached:.2} dB",
            LADDER[rung]
        );
        if reached < psnr {
            below.push(format!(
                "{speed:?}: {reached:.2} dB < {psnr:.2} dB at {bytes} B"
            ));
        }
    }
    assert!(
        below.is_empty(),
        "the full search falls below a pruned preset at q{}: {below:?}",
        LADDER[rung]
    );
}

/// The `(image, preset)` pairs the full search is known to lose to, each with the largest BD-rate
/// loss tolerated, in percent. Issue #1036: once every block is coded at the frame quantizer
/// (#1011), the full search's greedy, pre-filter choices cost it bits against `Balanced` and `Fast`
/// at the coarsest rungs of the screen image. Each entry is a drift guard, not an allowance: a loss
/// that grows past its bound fails, and so does one that is gone, so the list cannot outlive the
/// defect it records. The loss against `Fast` (bound 0.75%) went once the default layout became
/// one tile (#1227): the 128-sample corpus had been coded in two tile columns, and at one tile the
/// full search beats `Fast` by 1.02%. Those figures, and the `Balanced` loss of +0.22% the bound
/// was last measured against (#1227), were computed by this harness's former BD-rate, which
/// averaged 257 samples including both ends of the overlap; since #1215 it reports the shared
/// `rd_harness` definition (200 midpoints), which can move a value near zero by a tenth of a
/// percent or so.
const KNOWN_LOSSES: [(&str, Effort, f64); 1] = [("screen", Effort::Balanced, 0.5)];

#[test]
fn the_full_search_needs_no_more_bits_than_any_pruned_preset() {
    // Every curve is measured and reported before anything is asserted, so one run shows the
    // whole table and every preset the full search loses to.
    let mut losses = Vec::new();
    for (name, src) in [("photo", photo()), ("screen", screen())] {
        let curves: Vec<(Effort, Vec<(f64, f64)>)> =
            Effort::ALL.iter().map(|&s| (s, curve(&src, s))).collect();
        for (speed, points) in &curves {
            let row: Vec<String> = LADDER
                .iter()
                .zip(points)
                .map(|(q, (p, b))| format!("q{q} {b:>6} B {p:5.2} dB"))
                .collect();
            eprintln!("{name:6} {speed:9?} {}", row.join(" | "));
        }
        let (_, thorough) = curves.iter().find(|(s, _)| *s == Effort::Thorough).unwrap();
        for (speed, points) in curves.iter().filter(|(s, _)| *s != Effort::Thorough) {
            let bd = match bd_rate(points, thorough) {
                Ok(bd) => bd,
                Err(not_comparable) => {
                    losses.push(format!("{name} vs {speed:?}: {not_comparable}"));
                    continue;
                }
            };
            eprintln!(
                "{name:6} BD-rate Thorough vs {speed:?}: {:+.2}% over {:.2}..{:.2} dB",
                bd.percent, bd.overlap_lo, bd.overlap_hi
            );
            let bd = bd.percent;
            let known = KNOWN_LOSSES
                .iter()
                .find(|&&(image, preset, _)| image == name && preset == *speed);
            match known {
                Some(_) if bd <= 0.0 => losses.push(format!(
                    "{name} vs {speed:?}: {bd:+.2}% no longer loses; remove it from KNOWN_LOSSES \
                     (#1036)"
                )),
                Some(&(_, _, bound)) if bd > bound => losses.push(format!(
                    "{name} vs {speed:?}: {bd:+.2}% > the known {bound}%"
                )),
                Some(_) => {}
                None if bd > 0.0 => losses.push(format!("{name} vs {speed:?}: {bd:+.2}%")),
                None => {}
            }
        }
    }
    assert!(
        losses.is_empty(),
        "the full search needs more bits than a pruned preset at equal PSNR: {losses:?}"
    );
}

#[test]
fn screen_quality_keeps_rising_as_the_quantizer_falls() {
    // Issue #754: with in-loop filters fixed by `qindex`, the screen image's thin lines were
    // smeared to about 31.5 dB at every rung, so bytes spent below `qindex` ~120 bought nothing.
    // Filters chosen against the source switch off where they hurt, so every halving of the
    // quantizer step must buy a clear gain at every preset — well past that ceiling.
    let src = screen();
    let mut flat = Vec::new();
    for &speed in Effort::ALL {
        let points = curve(&src, speed);
        for (rung, pair) in LADDER.windows(2).zip(points.windows(2)) {
            let gain = pair[0].0 - pair[1].0;
            if gain < 3.0 {
                flat.push(format!(
                    "{speed:?} q{}→q{}: {gain:+.2} dB",
                    rung[1], rung[0]
                ));
            }
        }
        if points[0].0 < 45.0 {
            flat.push(format!("{speed:?} q{}: {:.2} dB", LADDER[0], points[0].0));
        }
    }
    assert!(flat.is_empty(), "screen quality flattens: {flat:?}");
}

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

use std::sync::LazyLock;

use gamut_av1::{Av1EncodeConfig, Effort, ReconImage, StillWithRecon, encode_still_with_recon};
use gamut_color::Planar8;
use rd_harness::{BdRate, NotComparable, RdCurve, RdPoint, psnr_planes};

/// Side of the corpus images, which are square.
const SIDE: u32 = 128;

/// The quantizer ladder each curve is sampled at, up to the top of the range.
///
/// The rungs above 160 sample the coarsest steps (issue #755), where the full search once lost
/// to `Fast`; [`assert_the_coarsest_rung_is_not_below`] is what holds that point, because the
/// BD-rate assertion alone cannot.
const LADDER: [u8; 6] = [40, 80, 120, 160, 200, 240];

/// The side and the ladder of the small cases a pull request runs.
const SMALL_SIDE: u32 = 64;
const SMALL_LADDER: [u8; 3] = [40, 120, 240];

/// Builds the identity planes (Y=G, U=B, V=R) of a `side × side` image from an RGB generator.
fn planes(side: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Planar8 {
    let mut rgb = vec![0u8; (side * side * 3) as usize];
    for y in 0..side {
        for x in 0..side {
            let i = ((y * side + x) * 3) as usize;
            rgb[i..i + 3].copy_from_slice(&f(x, y));
        }
    }
    Planar8::from_rgb8_identity(&rgb, gamut_core::Dimensions::new(side, side).unwrap()).unwrap()
}

/// A deterministic hash of a position, for the photo's light noise.
fn hash(x: u32, y: u32) -> u32 {
    let mut h = x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca77);
    h ^= h >> 15;
    h = h.wrapping_mul(0xc2b2_ae3d);
    h ^ (h >> 13)
}

/// Smooth shading, off-axis stripes and light noise.
fn photo(side: u32) -> Planar8 {
    planes(side, |x, y| {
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
fn screen(side: u32) -> Planar8 {
    const TILES: [[u8; 3]; 4] = [
        [230, 230, 225],
        [60, 120, 200],
        [250, 200, 60],
        [40, 170, 90],
    ];
    planes(side, |x, y| {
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

/// Each preset with its [`curve`], in [`Effort::ALL`]'s order.
type Curves = Vec<(Effort, Vec<(f64, f64)>)>;

/// The curves of the whole [`LADDER`] over [`photo`], encoded once for every test that reads them.
static PHOTO: LazyLock<Curves> = LazyLock::new(|| curves(&photo(SIDE), &LADDER));

/// The curves of the whole [`LADDER`] over [`screen`], encoded once for every test that reads them.
static SCREEN: LazyLock<Curves> = LazyLock::new(|| curves(&screen(SIDE), &LADDER));

/// Every preset's curve over `src`.
fn curves(src: &Planar8, ladder: &[u8]) -> Curves {
    Effort::ALL
        .iter()
        .map(|&e| (e, curve(src, e, ladder)))
        .collect()
}

/// The small case's curves over [`photo`], encoded once for every test that reads them.
static SMALL_PHOTO: LazyLock<Curves> = LazyLock::new(|| curves(&photo(SMALL_SIDE), &SMALL_LADDER));

/// The small case's curves over [`screen`], encoded once for every test that reads them.
static SMALL_SCREEN: LazyLock<Curves> =
    LazyLock::new(|| curves(&screen(SMALL_SIDE), &SMALL_LADDER));

/// The full search's curve among `curves`, which the pruned presets are held to.
fn thorough(curves: &Curves) -> &[(f64, f64)] {
    let (_, points) = curves
        .iter()
        .find(|(effort, _)| *effort == Effort::Thorough)
        .unwrap();
    points
}

/// One preset's rate–distortion curve: `(PSNR, bytes)` per rung of `ladder`.
fn curve(src: &Planar8, effort: Effort, ladder: &[u8]) -> Vec<(f64, f64)> {
    ladder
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

/// Issue #755: with partitions forced by a texture test, the photo was coded in 4×4
/// transforms throughout, and at `qindex` 240 the full search took `IDTX` on 296 of them,
/// leaving 447 B / 28.94 dB against `Fast`'s 470 B / 30.55 dB. The BD-rate assertion did not
/// see it (Thorough −9.46% against Fast): it averages only over the PSNR range both curves
/// share, and Thorough's sunken point lay below Fast's lowest PSNR. So the coarsest rung is
/// held on its own, as the issue's done criterion states it: at a pruned preset's byte count,
/// the full search's curve reaches at least that preset's PSNR.
fn assert_the_coarsest_rung_is_not_below(ladder: &[u8], photo: &Curves) {
    let rung = ladder.len() - 1;
    let thorough = thorough(photo);
    let mut below = Vec::new();
    for (speed, points) in photo.iter().filter(|(e, _)| *e != Effort::Thorough) {
        let (psnr, bytes) = points[rung];
        let reached = psnr_at(thorough, bytes);
        eprintln!(
            "photo q{} {speed:?} {bytes} B {psnr:.2} dB; Thorough at {bytes} B: {reached:.2} dB",
            ladder[rung]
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
        ladder[rung]
    );
}

/// Every curve is measured and reported before anything is asserted, so one run shows the
/// whole table and every preset the full search loses to.
fn assert_the_full_search_needs_no_more_bits(ladder: &[u8], corpus: &[(&str, &Curves)]) {
    let mut losses = Vec::new();
    for &(name, curves) in corpus {
        for (speed, points) in curves {
            let row: Vec<String> = ladder
                .iter()
                .zip(points)
                .map(|(q, (p, b))| format!("q{q} {b:>6} B {p:5.2} dB"))
                .collect();
            eprintln!("{name:6} {speed:9?} {}", row.join(" | "));
        }
        let thorough = thorough(curves);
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
            if bd.percent > 0.0 {
                losses.push(format!("{name} vs {speed:?}: {:+.2}%", bd.percent));
            }
        }
    }
    assert!(
        losses.is_empty(),
        "the full search needs more bits than a pruned preset at equal PSNR: {losses:?}"
    );
}

/// Issue #754: with in-loop filters fixed by `qindex`, the screen image's thin lines were
/// smeared to about 31.5 dB at every rung, so bytes spent below `qindex` ~120 bought nothing.
/// Filters chosen against the source switch off where they hurt, so every halving of the
/// quantizer step must buy a clear gain at every preset — well past that ceiling.
fn assert_screen_quality_keeps_rising(ladder: &[u8], screen: &Curves) {
    let mut flat = Vec::new();
    for (speed, points) in screen {
        for (rung, pair) in ladder.windows(2).zip(points.windows(2)) {
            let gain = pair[0].0 - pair[1].0;
            if gain < 3.0 {
                flat.push(format!(
                    "{speed:?} q{}→q{}: {gain:+.2} dB",
                    rung[1], rung[0]
                ));
            }
        }
        if points[0].0 < 45.0 {
            flat.push(format!("{speed:?} q{}: {:.2} dB", ladder[0], points[0].0));
        }
    }
    assert!(flat.is_empty(), "screen quality flattens: {flat:?}");
}

#[test]
fn a_small_photo_is_not_below_any_pruned_preset_at_the_coarsest_rung() {
    assert_the_coarsest_rung_is_not_below(&SMALL_LADDER, &SMALL_PHOTO);
}

#[test]
fn the_full_search_needs_no_more_bits_on_a_small_photo() {
    assert_the_full_search_needs_no_more_bits(&SMALL_LADDER, &[("photo", &SMALL_PHOTO)]);
}

#[test]
fn the_full_search_needs_no_more_bits_on_a_small_screen() {
    assert_the_full_search_needs_no_more_bits(&SMALL_LADDER, &[("screen", &SMALL_SCREEN)]);
}

#[test]
fn small_screen_quality_keeps_rising_as_the_quantizer_falls() {
    assert_screen_quality_keeps_rising(&SMALL_LADDER, &SMALL_SCREEN);
}

/// The tests a pull request leaves to `coverage` (docs/testing.md, "Slow tests").
mod slow {
    use super::*;

    #[test]
    fn the_full_search_is_not_below_any_pruned_preset_at_the_coarsest_rung() {
        assert_the_coarsest_rung_is_not_below(&LADDER, &PHOTO);
    }

    #[test]
    fn the_full_search_needs_no_more_bits_than_any_pruned_preset() {
        assert_the_full_search_needs_no_more_bits(
            &LADDER,
            &[("photo", &PHOTO), ("screen", &SCREEN)],
        );
    }

    #[test]
    fn screen_quality_keeps_rising_as_the_quantizer_falls() {
        assert_screen_quality_keeps_rising(&LADDER, &SCREEN);
    }
}

//! Measurement arm for experiment #1216: the perceptual rate–distortion and encode-time baseline of
//! gamut-avif's lossy path on real photographs, and the instrument the tuning experiments of epic
//! #1213 are compared against it with.
//!
//! Not a test and not a benchmark: it asserts nothing about the encoder. `experiments/1216/run.sh`
//! (`mise run experiment 1216`) drives it, and `experiments/1216/RESULTS.md` holds the verdict and
//! the tables. Every score is for 8-bit SDR content: the metric takes 8-bit sRGB only.
//!
//! A *point* is one image coded at one chroma format, one [`Effort`] and one quality of [`LADDER`],
//! everything else at [`AvifEncoder::lossy`]'s defaults, in one tile on one thread. Every
//! subcommand prints CSV to stdout:
//!
//! - `measure --set NAME --dir DIR [--jobs N]` codes every `DIR/*.png` at every point and prints
//!   `set,image,width,height,chroma,effort,quality,bytes,bpp,ssimulacra2,psnr_rgb,cpu_ms`. `bytes`
//!   is the whole AVIF file. libavif (dav1d, its default chroma upsampling) decodes the file, so the
//!   scores are of what the reference reader shows. `cpu_ms` is the CPU time Linux charged the
//!   coding thread for `encode_image` alone. `N` (default 1) points are coded at once; rows come in
//!   the order they finish, and every column but the last is the same on every run. `--chroma`,
//!   `--effort` and `--quality` each take a comma-separated list and leave the other points out.
//! - `curves RD.csv` prints one row per set x chroma x effort x quality:
//!   `set,chroma,effort,quality,images,bpp,ssimulacra2,psnr_rgb,cpu_s_per_mp`. The first three
//!   measurements are arithmetic means over the images; the last is their total CPU time over their
//!   total size in megapixels.
//! - `efforts RD.csv` and `chroma RD.csv` print the BD-rate of every effort against `Balanced`, and
//!   of 4:4:4 against 4:2:0 at the same effort.
//! - `compare ANCHOR.csv TEST.csv` prints the BD-rate of one `measure` output against another at the
//!   same chroma and effort: how an experiment compares its encoder with the baseline.
//!
//! The last three print `set,image,anchor,test,metric,bd_rate_pct,overlap_lo,overlap_hi`, one row
//! per image and metric (`rd_harness::bd_rate`; negative means the test needs fewer bits), the last
//! three columns empty where the curves share no score range. Rows whose image is `mean`, `median`,
//! `min` or `max` summarise the comparable images of the set. They compare at equal score, never at
//! equal `quality`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use gamut_avif::{AvifEncoder, Effort};
use gamut_color::ChromaSubsampling;
use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
use rd_harness::{RdCurve, RdPoint, bd_rate, psnr_planes, ssimulacra2_srgb8};

/// The qualities each curve is sampled at.
const LADDER: [u8; 6] = [25, 35, 45, 55, 70, 88];

/// The two chroma formats measured: the AVIF default, and full resolution.
const CHROMA: [(&str, ChromaSubsampling); 2] = [
    ("420", ChromaSubsampling::Cs420),
    ("444", ChromaSubsampling::Cs444),
];

/// The effort every other one is compared against: the encoder's default.
const DEFAULT_EFFORT: Effort = Effort::Balanced;

/// One corpus image.
struct Source {
    name: String,
    rgb: Vec<u8>,
    dims: Dimensions,
}

/// One combination of encoder settings.
#[derive(Clone, Copy)]
struct Point {
    chroma: &'static str,
    subsampling: ChromaSubsampling,
    effort: Effort,
    quality: u8,
}

/// What `measure` codes: the images of one set, each at every one of `points`, `jobs` at once.
struct Plan {
    set: String,
    sources: Vec<Source>,
    points: Vec<Point>,
    jobs: usize,
}

fn encode(source: &Source, point: Point) -> Vec<u8> {
    let encoder = AvifEncoder::lossy(point.quality)
        .with_chroma(point.subsampling)
        .with_effort(point.effort);
    let image = ImageRef::<Rgb8>::new(&source.rgb, source.dims).expect("image geometry");
    let mut out = Vec::new();
    encoder.encode_image(image, &mut out).expect("encode");
    out
}

/// Every `*.png` of `dir`, in name order, as 8-bit sRGB samples. An embedded profile is ignored: the
/// ones the corpus carries are sRGB.
fn load(dir: &Path) -> Vec<Source> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("read the corpus directory")
        .map(|entry| entry.expect("directory entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "png"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no PNG in {}", dir.display());
    paths
        .iter()
        .map(|path| {
            let image::DynamicImage::ImageRgb8(image) = image::open(path).expect("read PNG") else {
                panic!("{} is not 8-bit RGB", path.display());
            };
            Source {
                name: path.file_stem().unwrap().to_string_lossy().into_owned(),
                dims: Dimensions::new(image.width(), image.height()).expect("dimensions"),
                rgb: image.into_raw(),
            }
        })
        .collect()
}

/// CPU time the calling thread has used, in milliseconds. An encode at one thread spawns none, so the
/// difference across `encode_image` is its whole cost. Time another process held the core is left
/// out; slowdown from a shared cache is not.
fn thread_cpu_ms() -> f64 {
    let stat =
        std::fs::read_to_string("/proc/thread-self/schedstat").expect("Linux scheduler statistics");
    let ns = stat.split_whitespace().next().expect("a run time");
    number(ns) / 1e6
}

/// The header of `measure`'s output.
const RD_HEADER: &str =
    "set,image,width,height,chroma,effort,quality,bytes,bpp,ssimulacra2,psnr_rgb,cpu_ms";

/// The `measure` row of one encode.
fn measure_one(set: &str, source: &Source, point: Point) -> String {
    let (w, h) = (source.dims.width(), source.dims.height());
    let start = thread_cpu_ms();
    let avif = encode(source, point);
    let cpu_ms = thread_cpu_ms() - start;
    let (dw, dh, rgba) =
        libavif_oracle::decode_rgba_default_upsampling(&avif).expect("libavif decodes it");
    assert_eq!((dw, dh), (w, h));
    let shown: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, _]| [r, g, b])
        .collect();
    let score = ssimulacra2_srgb8(&source.rgb, &shown, w, h).expect("SSIMULACRA 2");
    let psnr = psnr_planes(&[&source.rgb[..]], &[&shown[..]], 8).expect("PSNR");
    let bpp = avif.len() as f64 * 8.0 / (f64::from(w) * f64::from(h));
    format!(
        "{set},{},{w},{h},{},{:?},{},{},{bpp:.5},{score:.4},{psnr:.4},{cpu_ms:.1}",
        source.name,
        point.chroma,
        point.effort,
        point.quality,
        avif.len()
    )
}

fn measure(plan: &Plan) {
    println!("{RD_HEADER}");
    let work: Vec<(&Source, Point)> = plan
        .sources
        .iter()
        .flat_map(|source| plan.points.iter().map(move |&point| (source, point)))
        .collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..plan.jobs {
            scope.spawn(|| {
                while let Some(&(source, point)) = work.get(next.fetch_add(1, Ordering::Relaxed)) {
                    println!("{}", measure_one(&plan.set, source, point));
                }
            });
        }
    });
}

/// The rows of a `measure` output, after checking its header.
fn read_rd(path: &str) -> Vec<Vec<String>> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut lines = text.lines();
    assert_eq!(
        lines.next(),
        Some(RD_HEADER),
        "{path} is no `measure` output"
    );
    lines
        .map(|l| l.split(',').map(str::to_owned).collect())
        .collect()
}

fn number(field: &str) -> f64 {
    field.parse().expect("a number")
}

/// The position of the effort named `name` in [`Effort::ALL`], so rows sort from the
/// fastest to the slowest.
fn effort_level(name: &str) -> usize {
    Effort::ALL
        .iter()
        .position(|e| format!("{e:?}") == name)
        .unwrap_or_else(|| panic!("unknown effort {name}"))
}

/// Sums over the images of one curve point.
#[derive(Default)]
struct Totals {
    images: u32,
    bpp: f64,
    ssimulacra2: f64,
    psnr: f64,
    cpu_ms: f64,
    megapixels: f64,
}

fn curves(rd: &str) {
    let mut totals: BTreeMap<(String, String, usize, u8), Totals> = BTreeMap::new();
    for row in read_rd(rd) {
        let effort = effort_level(&row[5]);
        let quality = row[6].parse().expect("quality");
        let sum = totals
            .entry((row[0].clone(), row[4].clone(), effort, quality))
            .or_default();
        sum.images += 1;
        sum.bpp += number(&row[8]);
        sum.ssimulacra2 += number(&row[9]);
        sum.psnr += number(&row[10]);
        sum.cpu_ms += number(&row[11]);
        sum.megapixels += number(&row[2]) * number(&row[3]) / 1e6;
    }
    println!("set,chroma,effort,quality,images,bpp,ssimulacra2,psnr_rgb,cpu_s_per_mp");
    for ((set, chroma, effort, quality), sum) in &totals {
        let n = f64::from(sum.images);
        println!(
            "{set},{chroma},{:?},{quality},{},{:.4},{:.2},{:.2},{:.1}",
            Effort::ALL[*effort],
            sum.images,
            sum.bpp / n,
            sum.ssimulacra2 / n,
            sum.psnr / n,
            sum.cpu_ms / 1e3 / sum.megapixels
        );
    }
}

/// The metrics a BD-rate is taken over, in the order [`Curves`] holds them.
const METRICS: [&str; 2] = ["ssimulacra2", "psnr_rgb"];

/// `(set, chroma, effort level, image)` to its curve per metric.
type Curves = BTreeMap<(String, String, usize, String), [RdCurve; 2]>;

fn read_curves(path: &str) -> Curves {
    let mut points: BTreeMap<_, [Vec<RdPoint>; 2]> = BTreeMap::new();
    for row in read_rd(path) {
        let key = (
            row[0].clone(),
            row[4].clone(),
            effort_level(&row[5]),
            row[1].clone(),
        );
        let curves = points.entry(key).or_default();
        for (curve, score) in curves.iter_mut().zip([&row[9], &row[10]]) {
            curve.push(RdPoint::new(number(&row[7]), number(score)));
        }
    }
    points
        .into_iter()
        .map(|(key, curves)| (key, curves.map(RdCurve::new)))
        .collect()
}

/// Prints the BD-rate rows of `test`'s curves at `(chroma, effort)` against `anchor`'s, per set.
fn print_bd(
    (anchor, anchor_at): (&Curves, (&str, usize)),
    (test, test_at): (&Curves, (&str, usize)),
    labels: [&str; 2],
) {
    let sets: BTreeSet<&String> = test.keys().map(|k| &k.0).collect();
    for set in sets {
        let images: Vec<&String> = test
            .keys()
            .filter(|k| (&k.0, k.1.as_str(), k.2) == (set, test_at.0, test_at.1))
            .map(|k| &k.3)
            .collect();
        for (m, metric) in METRICS.iter().enumerate() {
            let row = |image: &str| format!("{set},{image},{},{},{metric}", labels[0], labels[1]);
            let mut percents = Vec::new();
            for image in &images {
                let curve = |curves: &Curves, at: (&str, usize)| {
                    let key = (set.clone(), at.0.to_owned(), at.1, (*image).clone());
                    let Some(curve) = curves.get(&key) else {
                        panic!("no curve for {key:?}");
                    };
                    curve[m].clone()
                };
                match bd_rate(&curve(anchor, anchor_at), &curve(test, test_at)) {
                    Ok(bd) => {
                        percents.push(bd.percent);
                        let (lo, hi) = (bd.overlap_lo, bd.overlap_hi);
                        println!("{},{:.2},{lo:.2},{hi:.2}", row(image), bd.percent);
                    }
                    // No shared score range: no number, never an extrapolated one.
                    Err(_) => println!("{},,,", row(image)),
                }
            }
            percents.sort_by(f64::total_cmp);
            let n = percents.len();
            if n == 0 {
                continue;
            }
            for (name, value) in [
                ("mean", percents.iter().sum::<f64>() / n as f64),
                ("median", (percents[(n - 1) / 2] + percents[n / 2]) / 2.0),
                ("min", percents[0]),
                ("max", percents[n - 1]),
            ] {
                println!("{},{value:.2},,", row(name));
            }
        }
    }
}

const BD_HEADER: &str = "set,image,anchor,test,metric,bd_rate_pct,overlap_lo,overlap_hi";

fn efforts(rd: &str) {
    let curves = read_curves(rd);
    let default = DEFAULT_EFFORT.level().into();
    println!("{BD_HEADER}");
    for (chroma, _) in CHROMA {
        for (level, effort) in Effort::ALL.iter().enumerate().filter(|e| e.0 != default) {
            print_bd(
                (&curves, (chroma, default)),
                (&curves, (chroma, level)),
                [
                    &format!("{chroma}/{DEFAULT_EFFORT:?}"),
                    &format!("{chroma}/{effort:?}"),
                ],
            );
        }
    }
}

fn chroma(rd: &str) {
    let curves = read_curves(rd);
    println!("{BD_HEADER}");
    for (level, effort) in Effort::ALL.iter().enumerate() {
        print_bd(
            (&curves, ("420", level)),
            (&curves, ("444", level)),
            [&format!("420/{effort:?}"), &format!("444/{effort:?}")],
        );
    }
}

fn compare(anchor: &str, test: &str) {
    let (anchor, test) = (read_curves(anchor), read_curves(test));
    let settings: BTreeSet<(&str, usize)> = test.keys().map(|k| (k.1.as_str(), k.2)).collect();
    println!("{BD_HEADER}");
    for (chroma, level) in settings {
        let at = format!("{chroma}/{:?}", Effort::ALL[level]);
        print_bd(
            (&anchor, (chroma, level)),
            (&test, (chroma, level)),
            [&format!("anchor:{at}"), &format!("test:{at}")],
        );
    }
}

/// Whether `value` is in the comma-separated list, or there is no list.
fn listed(list: &Option<String>, value: &str) -> bool {
    list.as_ref()
        .is_none_or(|l| l.split(',').any(|v| v == value))
}

/// The arguments of `measure`.
fn plan(args: &[&str]) -> Plan {
    let (mut set, mut dir, mut jobs) = (None, None, 1);
    let (mut chromas, mut efforts, mut qualities) = (None, None, None);
    for pair in args.chunks(2) {
        let &[flag, value] = pair else {
            panic!("{} needs a value", pair[0]);
        };
        match flag {
            "--set" => set = Some(value.to_owned()),
            "--dir" => dir = Some(PathBuf::from(value)),
            "--chroma" => chromas = Some(value.to_owned()),
            "--effort" => efforts = Some(value.to_owned()),
            "--quality" => qualities = Some(value.to_owned()),
            "--jobs" => jobs = value.parse().expect("a job count"),
            f => panic!("unknown flag {f}"),
        }
    }
    let mut points = Vec::new();
    for (chroma, subsampling) in CHROMA.into_iter().filter(|c| listed(&chromas, c.0)) {
        for &effort in Effort::ALL {
            if listed(&efforts, &format!("{effort:?}")) {
                points.extend(
                    LADDER
                        .into_iter()
                        .filter(|q| listed(&qualities, &q.to_string()))
                        .map(|quality| Point {
                            chroma,
                            subsampling,
                            effort,
                            quality,
                        }),
                );
            }
        }
    }
    assert!(!points.is_empty(), "the filters leave no point");
    Plan {
        set: set.expect("--set NAME"),
        sources: load(&dir.expect("--dir DIR")),
        points,
        jobs,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["measure", ref rest @ ..] => measure(&plan(rest)),
        ["curves", rd] => curves(rd),
        ["efforts", rd] => efforts(rd),
        ["chroma", rd] => chroma(rd),
        ["compare", anchor, test] => compare(anchor, test),
        _ => panic!("usage: measure | curves | efforts | chroma | compare (see the source)"),
    }
}

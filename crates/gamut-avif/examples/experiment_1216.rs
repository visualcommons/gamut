//! Measurement arm for experiment #1216: the encoder's own rate–distortion baseline on real
//! photographs, and the comparison every later AVIF tuning experiment is judged with.
//!
//! Not a test and not a benchmark: it asserts nothing. `experiments/1216/run.sh`
//! (`mise run experiment 1216`) drives it over the corpus `experiments/1216/corpus.tsv` lists; the
//! verdict and the tables live in `experiments/1216/RESULTS.md`.
//!
//! A configuration is `EFFORT-CHROMA`, e.g. `balanced-420`: every [`Effort`] preset at 4:2:0 (what
//! `AvifEncoder::lossy` codes by default) and at 4:4:4, every other setting at its default, so 8-bit
//! full-range BT.709 on one thread. Every CSV is keyed by `set,image,config,quality`.
//!
//! - `measure [--jobs N] SET=PATH...` prints
//!   `set,image,config,quality,bytes,bpp,ssimulacra2,psnr_rgb`. `bytes` is the whole file. Each file
//!   is decoded by libavif with its default (bilinear) chroma upsampling and scored in 8-bit sRGB
//!   against the source, so a score includes the RGB -> YCbCr conversion and the chroma
//!   subsampling, and no defect shared by gamut's encoder and decoder can flatter it.
//! - `time [--repeats N] SET=PATH...` prints `set,image,config,quality,min_ms,max_ms`: wall-clock
//!   time of `encode_image` alone, one encode at a time. A repeat is a whole pass over the corpus,
//!   so the spread between `min_ms` and `max_ms` shows drift as well as jitter. Needs a quiet
//!   machine to mean anything.
//! - `bdrate [--anchor-config CONFIG] ANCHOR.csv TEST.csv` prints
//!   `set,image,config,anchor,metric,bd_rate_pct,overlap_lo,overlap_hi` from two `measure` files.
//!   Each configuration of `TEST.csv` is compared with the same one in `ANCHOR.csv`, or with
//!   `--anchor-config` where given (both files may be one). Negative is a smaller file at equal
//!   score; an `image` of `mean` is the arithmetic mean over the set.
//! - `matched MEASURE.csv` prints `set,config,metric,score,images,bpp`: the geometric mean over the
//!   images of the rate that reaches `score`, interpolated as `rd_harness::bd_rate` does and never
//!   extrapolated. `images` counts those whose curve reaches the score; rows with different counts
//!   are over different images.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use gamut_avif::{AvifEncoder, ChromaSubsampling, Effort};
use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
use libavif_oracle::decode_rgba_default_upsampling;
use rd_harness::{RdCurve, RdPoint, bd_rate, psnr_planes, ssimulacra2_srgb8};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

/// The quality ladder each curve is sampled at.
const QUALITIES: [u8; 9] = [20, 35, 50, 60, 70, 80, 87, 93, 97];

/// The scored columns of a `measure` file, and the scores `matched` reports the rate at.
const METRICS: [(&str, [f64; 5]); 2] = [
    ("ssimulacra2", [50.0, 60.0, 70.0, 80.0, 90.0]),
    ("psnr_rgb", [30.0, 33.0, 36.0, 39.0, 42.0]),
];

/// One configuration under test.
#[derive(Clone, Copy)]
struct Config {
    effort: Effort,
    chroma: ChromaSubsampling,
}

impl Config {
    fn all() -> impl Iterator<Item = Self> {
        [ChromaSubsampling::Cs420, ChromaSubsampling::Cs444]
            .into_iter()
            .flat_map(|chroma| {
                Effort::ALL
                    .iter()
                    .map(move |&effort| Self { effort, chroma })
            })
    }

    fn name(self) -> String {
        let chroma = match self.chroma {
            ChromaSubsampling::Cs420 => "420",
            _ => "444",
        };
        format!("{:?}-{chroma}", self.effort).to_lowercase()
    }

    fn encode(self, source: &Source, quality: u8) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        AvifEncoder::lossy(quality)
            .with_effort(self.effort)
            .with_chroma(self.chroma)
            .encode_image(ImageRef::<Rgb8>::new(&source.rgb, source.dims)?, &mut out)?;
        Ok(out)
    }
}

/// A corpus image, and the `set,image` its rows open with.
struct Source {
    key: String,
    rgb: Vec<u8>,
    dims: Dimensions,
}

impl Source {
    /// Reads `SET=PATH`.
    fn open(arg: &str) -> Result<Self> {
        let (set, path) = arg.split_once('=').ok_or("expected SET=PATH")?;
        let name = Path::new(path).file_stem().ok_or("path has no file name")?;
        let image = image::open(path)?.to_rgb8();
        let dims = Dimensions::new(image.width(), image.height())?;
        Ok(Self {
            key: format!("{set},{}", name.to_string_lossy()),
            rgb: image.into_raw(),
            dims,
        })
    }
}

/// One image's `measure` rows, in configuration then quality order.
fn measure_image(arg: &str) -> Result<String> {
    let source = Source::open(arg)?;
    let (w, h) = (source.dims.width(), source.dims.height());
    let mut rows = String::new();
    for config in Config::all() {
        for quality in QUALITIES {
            let file = config.encode(&source, quality)?;
            let (dw, dh, rgba) = decode_rgba_default_upsampling(&file)?;
            if (dw, dh) != (w, h) {
                return Err(format!("{arg}: decoded to {dw}x{dh}, not {w}x{h}").into());
            }
            let decoded: Vec<u8> = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect();
            let score =
                ssimulacra2_srgb8(&source.rgb, &decoded, w, h).map_err(|e| format!("{e:?}"))?;
            let psnr = psnr_planes(&[&source.rgb[..]], &[&decoded[..]], 8)
                .map_err(|e| format!("{e:?}"))?;
            let bpp = file.len() as f64 * 8.0 / (f64::from(w) * f64::from(h));
            rows.push_str(&format!(
                "{},{},{quality},{},{bpp:.5},{score:.4},{psnr:.4}\n",
                source.key,
                config.name(),
                file.len()
            ));
        }
    }
    Ok(rows)
}

fn measure(mut args: Vec<String>) -> Result<()> {
    let jobs = take_option(&mut args, "--jobs")?.map_or(Ok(4), |v| v.parse())?;
    let next = AtomicUsize::new(0);
    let done: Mutex<BTreeMap<usize, Result<String>>> = Mutex::new(BTreeMap::new());
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| {
                while let Some((i, arg)) = {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    args.get(i).map(|a| (i, a))
                } {
                    let rows = measure_image(arg);
                    if let Ok(mut done) = done.lock() {
                        done.insert(i, rows);
                    }
                }
            });
        }
    });
    let done = done.into_inner().map_err(|_| "a worker panicked")?;
    println!("set,image,config,quality,bytes,bpp,ssimulacra2,psnr_rgb");
    for rows in done.into_values() {
        print!("{}", rows?);
    }
    Ok(())
}

fn time(mut args: Vec<String>) -> Result<()> {
    let repeats = take_option(&mut args, "--repeats")?.map_or(Ok(3u32), |v| v.parse())?;
    let sources = args
        .iter()
        .map(|a| Source::open(a))
        .collect::<Result<Vec<_>>>()?;
    // Per image x configuration x quality, in output order: the fastest and slowest encode.
    let mut spans: Vec<(String, f64, f64)> = Vec::new();
    for repeat in 0..repeats {
        let mut row = 0;
        for source in &sources {
            for config in Config::all() {
                for quality in QUALITIES {
                    let start = Instant::now();
                    std::hint::black_box(config.encode(source, quality)?);
                    let ms = start.elapsed().as_secs_f64() * 1e3;
                    if repeat == 0 {
                        let key = format!("{},{},{quality}", source.key, config.name());
                        spans.push((key, ms, ms));
                    } else {
                        let (_, min, max) = &mut spans[row];
                        (*min, *max) = (min.min(ms), max.max(ms));
                    }
                    row += 1;
                }
            }
        }
    }
    println!("set,image,config,quality,min_ms,max_ms");
    for (key, min, max) in spans {
        println!("{key},{min:.2},{max:.2}");
    }
    Ok(())
}

/// The curves of a `measure` file, one per [`METRICS`] entry, by `(set, image, config)`.
type Curves = BTreeMap<(String, String, String), [RdCurve; 2]>;

fn read_curves(path: &str) -> Result<Curves> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let mut points: BTreeMap<_, [Vec<RdPoint>; 2]> = BTreeMap::new();
    for line in text.lines().skip(1) {
        let f: Vec<&str> = line.split(',').collect();
        let [set, image, config, _, _, bpp, scores @ ..] = &f[..] else {
            return Err(format!("{path}: short row {line}").into());
        };
        let key = (set.to_string(), image.to_string(), config.to_string());
        for (curve, score) in points.entry(key).or_default().iter_mut().zip(scores) {
            curve.push(RdPoint::new(bpp.parse()?, score.parse()?));
        }
    }
    Ok(points
        .into_iter()
        .map(|(key, p)| (key, p.map(RdCurve::new)))
        .collect())
}

fn bdrate(mut args: Vec<String>) -> Result<()> {
    let fixed = take_option(&mut args, "--anchor-config")?;
    let [anchor_path, test_path] = &args[..] else {
        return Err("bdrate takes ANCHOR.csv TEST.csv".into());
    };
    let (anchors, tests) = (read_curves(anchor_path)?, read_curves(test_path)?);
    println!("set,image,config,anchor,metric,bd_rate_pct,overlap_lo,overlap_hi");
    let mut sums: BTreeMap<(String, String, usize), (f64, u32)> = BTreeMap::new();
    for ((set, image, config), curves) in &tests {
        let anchor = fixed.as_ref().unwrap_or(config);
        let anchor_curves = anchors
            .get(&(set.clone(), image.clone(), anchor.clone()))
            .ok_or_else(|| format!("{anchor_path} has no {set},{image},{anchor}"))?;
        for (m, (metric, _)) in METRICS.iter().enumerate() {
            let r = bd_rate(&anchor_curves[m], &curves[m])
                .map_err(|e| format!("{image} {config} {metric}: {e:?}"))?;
            println!(
                "{set},{image},{config},{anchor},{metric},{:.3},{:.2},{:.2}",
                r.percent, r.overlap_lo, r.overlap_hi
            );
            let sum = sums.entry((set.clone(), config.clone(), m)).or_default();
            *sum = (sum.0 + r.percent, sum.1 + 1);
        }
    }
    for ((set, config, m), (sum, n)) in sums {
        println!(
            "{set},mean,{config},{},{},{:.3},,",
            fixed.as_ref().unwrap_or(&config),
            METRICS[m].0,
            sum / f64::from(n)
        );
    }
    Ok(())
}

/// `ln(rate)` where `curve` reaches `score`, or `None` where it does not span it.
fn ln_rate_at(curve: &RdCurve, score: f64) -> Option<f64> {
    curve.log_points().windows(2).find_map(|w| {
        let [(s0, r0), (s1, r1)] = [w[0], w[1]];
        (s0 < s1 && (s0..=s1).contains(&score)).then(|| r0 + (r1 - r0) * (score - s0) / (s1 - s0))
    })
}

fn matched(args: &[String]) -> Result<()> {
    let [path] = args else {
        return Err("matched takes MEASURE.csv".into());
    };
    let mut groups: BTreeMap<(String, String), Vec<[RdCurve; 2]>> = BTreeMap::new();
    for ((set, _, config), curves) in read_curves(path)? {
        groups.entry((set, config)).or_default().push(curves);
    }
    println!("set,config,metric,score,images,bpp");
    for ((set, config), images) in &groups {
        for (m, (metric, scores)) in METRICS.iter().enumerate() {
            for score in scores {
                let rates: Vec<f64> = images
                    .iter()
                    .filter_map(|c| ln_rate_at(&c[m], *score))
                    .collect();
                let n = rates.len();
                if n > 0 {
                    let bpp = (rates.iter().sum::<f64>() / n as f64).exp();
                    println!("{set},{config},{metric},{score},{n},{bpp:.4}");
                }
            }
        }
    }
    Ok(())
}

/// Removes `name VALUE` from `args` and returns the value.
fn take_option(args: &mut Vec<String>, name: &str) -> Result<Option<String>> {
    let Some(i) = args.iter().position(|a| a == name) else {
        return Ok(None);
    };
    args.remove(i);
    if i == args.len() {
        return Err(format!("{name} needs a value").into());
    }
    Ok(Some(args.remove(i)))
}

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return Err("usage: experiment_1216 measure|time|bdrate|matched ...".into());
    }
    match args.remove(0).as_str() {
        "measure" => measure(args),
        "time" => time(args),
        "bdrate" => bdrate(args),
        "matched" => matched(&args),
        other => Err(format!("unknown subcommand {other}").into()),
    }
}

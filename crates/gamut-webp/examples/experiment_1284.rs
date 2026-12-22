//! Measurement arm for experiment #1284: what the VP8 encoder's rate–distortion mode decision buys
//! over the lowest-SAD decision, and how far the result is from `cwebp -m 4`.
//!
//! Not a test and not a benchmark: it asserts nothing. `experiments/1284/run.sh`
//! (`mise run experiment 1284`) compiles it twice -- with `crates/gamut-webp/src` as it stood
//! before the change (`before`) and as checked out (`after`) -- and compares the two. The verdict
//! lives in `experiments/1284/RESULTS.md`.
//!
//! `measure --build LABEL [--libwebp] IMAGE...` prints one CSV row per image x encoder x quality:
//! `image,encoder,quality,bytes,bpp,ssimulacra2,psnr_rgb,encode_ms`. The encoders are
//! `LABEL-m4` and `LABEL-m6` (gamut at `Effort` 4 and 6, every other setting at its default) and,
//! under `--libwebp`, `libwebp-m4` and `libwebp-m6` (`WebPConfigInit`'s settings, which are what
//! `cwebp -m N` encodes with). `bytes` is the whole file. Both encoders' files are decoded by
//! libwebp to sRGB and scored against the sRGB source, so the scores include the RGB -> YCbCr
//! conversion, the chroma subsampling and the loop filter. `encode_ms` is one wall-clock encode on
//! a loaded machine: an order of magnitude, not a benchmark.
//!
//! `bdrate --anchor ENC --test ENC [--metric ssimulacra2|psnr_rgb] CSV...` prints
//! `image,anchor,test,metric,bd_rate_pct,overlap_lo,overlap_hi` for every image, and the mean.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
use gamut_webp::{Effort, WebpEncoder};
use libwebp_oracle::{LibwebpLossyConfig, libwebp_decode_rgba, libwebp_encode_lossy_rgba_config};
use rd_harness::{RdCurve, RdPoint, bd_rate, psnr_planes, ssimulacra2_srgb8};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

/// The quality grid, spanning the range lossy WebP is used at.
const QUALITIES: [u8; 9] = [10, 20, 30, 40, 50, 60, 70, 80, 90];
/// The effort levels (libwebp methods) compared.
const LEVELS: [u8; 2] = [4, 6];
/// Worker threads for `measure`: each encode and score is single-threaded.
const THREADS: usize = 8;

/// Which encoder a row measures.
#[derive(Clone, Copy)]
enum Encoder {
    Gamut(u8),
    Libwebp(u8),
}

fn encode(encoder: Encoder, quality: u8, rgb: &[u8], w: u32, h: u32) -> Result<Vec<u8>> {
    match encoder {
        Encoder::Gamut(level) => {
            let effort = Effort::from_level(level).ok_or("effort out of range")?;
            let mut out = Vec::new();
            WebpEncoder::lossy(quality)
                .with_effort(effort)
                .encode_image(
                    ImageRef::<Rgb8>::new(rgb, Dimensions::new(w, h)?)?,
                    &mut out,
                )?;
            Ok(out)
        }
        Encoder::Libwebp(method) => {
            let rgba: Vec<u8> = rgb
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect();
            let config = LibwebpLossyConfig {
                quality: f32::from(quality),
                filter_type: 1,
                segments: 4,
                method: i32::from(method),
                filter_strength: 60,
                filter_sharpness: 0,
                sns_strength: 50,
            };
            Ok(libwebp_encode_lossy_rgba_config(&rgba, w, h, &config))
        }
    }
}

/// One image's rows, in encoder then quality order.
fn measure_image(path: &Path, build: &str, libwebp: bool) -> Result<String> {
    let name = path
        .file_stem()
        .ok_or("image path has no file name")?
        .to_string_lossy();
    let image = image::open(path)?.to_rgb8();
    let (w, h) = image.dimensions();
    let rgb = image.into_raw();
    let mut encoders: Vec<(String, Encoder)> = LEVELS
        .map(|l| (format!("{build}-m{l}"), Encoder::Gamut(l)))
        .into();
    if libwebp {
        encoders.extend(LEVELS.map(|l| (format!("libwebp-m{l}"), Encoder::Libwebp(l))));
    }
    let mut rows = String::new();
    for (label, encoder) in encoders {
        for quality in QUALITIES {
            let start = Instant::now();
            let file = encode(encoder, quality, &rgb, w, h)?;
            let ms = start.elapsed().as_secs_f64() * 1e3;
            let decoded: Vec<u8> = libwebp_decode_rgba(&file)
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect();
            let score = ssimulacra2_srgb8(&rgb, &decoded, w, h).map_err(|e| format!("{e:?}"))?;
            let psnr =
                psnr_planes(&[&rgb[..]], &[&decoded[..]], 8).map_err(|e| format!("{e:?}"))?;
            let bpp = file.len() as f64 * 8.0 / (f64::from(w) * f64::from(h));
            rows.push_str(&format!(
                "{name},{label},{quality},{},{bpp:.5},{score:.4},{psnr:.4},{ms:.0}\n",
                file.len()
            ));
        }
    }
    Ok(rows)
}

fn measure(mut args: Vec<String>) -> Result<()> {
    let libwebp = args.iter().position(|a| a == "--libwebp");
    if let Some(i) = libwebp {
        args.remove(i);
    }
    let build = take_option(&mut args, "--build")?.ok_or("--build LABEL is required")?;
    let next = AtomicUsize::new(0);
    let done: Mutex<BTreeMap<usize, Result<String>>> = Mutex::new(BTreeMap::new());
    std::thread::scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| {
                while let Some((i, path)) = {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    args.get(i).map(|p| (i, p))
                } {
                    let rows = measure_image(Path::new(path), &build, libwebp.is_some());
                    if let Ok(mut done) = done.lock() {
                        done.insert(i, rows);
                    }
                }
            });
        }
    });
    println!("image,encoder,quality,bytes,bpp,ssimulacra2,psnr_rgb,encode_ms");
    for rows in done
        .into_inner()
        .map_err(|_| "a worker panicked")?
        .into_values()
    {
        print!("{}", rows?);
    }
    Ok(())
}

fn bdrate(mut args: Vec<String>) -> Result<()> {
    let anchor = take_option(&mut args, "--anchor")?.ok_or("--anchor ENC is required")?;
    let test = take_option(&mut args, "--test")?.ok_or("--test ENC is required")?;
    let metric = take_option(&mut args, "--metric")?.unwrap_or_else(|| "ssimulacra2".into());
    let mut points: BTreeMap<String, [Vec<RdPoint>; 2]> = BTreeMap::new();
    for path in &args {
        let text = std::fs::read_to_string(path)?;
        let mut lines = text.lines();
        let header: Vec<&str> = lines.next().ok_or("empty CSV")?.split(',').collect();
        let column = header
            .iter()
            .position(|c| *c == metric)
            .ok_or("no such metric column")?;
        for line in lines {
            let f: Vec<&str> = line.split(',').collect();
            for (side, encoder) in [&anchor, &test].into_iter().enumerate() {
                if f[1] == encoder {
                    let point = RdPoint::new(f[4].parse()?, f[column].parse()?);
                    points.entry(f[0].to_owned()).or_default()[side].push(point);
                }
            }
        }
    }
    println!("image,anchor,test,metric,bd_rate_pct,overlap_lo,overlap_hi");
    let mut sum = 0.0;
    for (image, [a, t]) in &points {
        let r = bd_rate(
            &RdCurve::new(a.iter().copied()),
            &RdCurve::new(t.iter().copied()),
        )
        .map_err(|e| format!("{image}: {e:?}"))?;
        sum += r.percent;
        println!(
            "{image},{anchor},{test},{metric},{:.3},{:.2},{:.2}",
            r.percent, r.overlap_lo, r.overlap_hi
        );
    }
    println!(
        "mean,{anchor},{test},{metric},{:.3},,",
        sum / points.len() as f64
    );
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
        return Err("usage: experiment_1284 measure|bdrate ...".into());
    }
    match args.remove(0).as_str() {
        "measure" => measure(args),
        "bdrate" => bdrate(args),
        other => Err(format!("unknown subcommand {other}").into()),
    }
}

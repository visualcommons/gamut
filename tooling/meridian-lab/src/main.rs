//! Measures photographic JPEG XL encoders against libjxl (epic #1437). `docs/benchmarking.md` holds
//! the rules; `experiments/1440` holds the photographs.
//!
//! Every subcommand but `preview` prints CSV to stdout. `DIR` holds masters, `*.tif`; `--jobs N`
//! works on N images at once (default 1), and no output depends on it.
//!
//! - `digest FILE...` prints the SHA-256 of each master's samples, as `sha256sum` prints a file's.
//! - `describe --dir DIR [--jobs N]` prints, per image and size, its dimensions, the share of pixels
//!   each colour space does not hold, and the SHA-256 of the samples of every variant.
//! - `measure --dir DIR [--jobs N] [--size S] [--variant V] [--arm A]` codes every image in every
//!   size, variant and arm at every distance, and scores it. The filters take a comma-separated list
//!   of names. `bytes` is the bare codestream and `cpu_ms` what Linux charged the encoding thread.
//!   Take times from a run with `--jobs 1` on an idle machine.
//! - `compare --anchor ARM RD.csv` prints the BD-rate of every other arm against `ARM`.
//! - `preview --dir DIR --out OUT [--jobs N]` writes each image as an 8-bit sRGB PNG with a long
//!   edge of 1600 pixels, to look at.
//!
//! An image keeps about 12 bytes per pixel in memory, and scoring it several times that: measure
//! full-size images with few jobs.

mod analysis;
mod arms;
mod libjxl;
mod picture;
mod space;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use arms::{ARMS, Arm, DISTANCES, SIZES, VARIANTS, Variant};
use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
use gamut_png::{Effort, PngEncoder};
use picture::{Light, Master, Samples, little_endian};
use space::Space;

/// A running `score`.
struct Scorer {
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
}

impl Scorer {
    fn start() -> Self {
        let arm = std::env::current_exe().expect("the arm's own path");
        let mut child = Command::new(arm.with_file_name("score"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start `score`, built beside this arm");
        let input = child.stdin.take().expect("a pipe");
        let output = child.stdout.take().expect("a pipe");
        Self {
            child,
            input,
            output,
        }
    }

    /// SSIMULACRA 2, Butteraugli and CVVDP of `shown` against `reference`.
    fn score(
        &mut self,
        (width, height): (usize, usize),
        space: Space,
        reference: &[u8],
        shown: &[u16],
    ) -> [f64; 3] {
        for part in [
            &(width as u32).to_le_bytes()[..],
            &(height as u32).to_le_bytes(),
            &[space.code()],
            reference,
            &little_endian(shown),
        ] {
            self.input.write_all(part).expect("send the pair");
        }
        self.input.flush().expect("send the pair");
        [(); 3].map(|()| {
            let mut reply = [0; 8];
            self.output.read_exact(&mut reply).expect("a score");
            f64::from_le_bytes(reply)
        })
    }

    fn stop(mut self) {
        drop(self.input);
        let status = self.child.wait().expect("score");
        assert!(status.success(), "score: {status}");
    }
}

/// The CPU time Linux has charged this thread, in milliseconds.
fn thread_cpu_ms() -> f64 {
    let stat =
        std::fs::read_to_string("/proc/thread-self/schedstat").expect("Linux scheduler statistics");
    let nanoseconds: f64 = stat
        .split(' ')
        .next()
        .and_then(|field| field.parse().ok())
        .expect("a count of nanoseconds");
    nanoseconds / 1e6
}

fn name(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The masters in `dir`, by name.
fn masters(dir: &str) -> Result<Vec<PathBuf>, String> {
    let explain = |e: std::io::Error| format!("{dir}: {e}");
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(explain)? {
        let path = entry.map_err(explain)?.path();
        if path.extension().is_some_and(|e| e == "tif") {
            paths.push(path);
        }
    }
    paths.sort();
    if paths.is_empty() {
        return Err(format!("{dir}: no masters"));
    }
    Ok(paths)
}

/// Runs `work` on every image, `jobs` at once, and returns what each gave, in the images' order.
/// `work` is made once per thread.
fn each<W: FnMut(&Path) -> Result<String, String>>(
    paths: &[PathBuf],
    jobs: usize,
    worker: impl Fn() -> W + Sync,
) -> Result<String, String> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..jobs.clamp(1, paths.len()) {
            scope.spawn(|| {
                let mut work = worker();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = paths.get(i) else { break };
                    let rows = work(path);
                    done.lock().expect("no worker panicked").push((i, rows));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("no worker panicked");
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, rows)| rows).collect()
}

fn describe(path: &Path) -> Result<String, String> {
    let master = Master::load(path)?;
    let mut rows = String::new();
    for (size, edge) in SIZES {
        let light = master.light().shrink(edge);
        rows += &format!("{},{size},{},{}", name(path), light.width, light.height);
        for space in Space::ALL {
            let outside = light.outside(space);
            rows += &format!(",{:.3},{:.3}", outside.any, outside.visible);
        }
        for variant in VARIANTS {
            let samples = light.convert(variant.space, variant.sixteen);
            rows += &format!(",{}", samples.digest());
        }
        rows += "\n";
    }
    Ok(rows)
}

fn describe_header() -> String {
    let mut header = "image,size,width,height".to_owned();
    for space in Space::ALL {
        header += &format!(",outside_{0}_pct,visibly_outside_{0}_pct", space.name());
    }
    for variant in VARIANTS {
        header += &format!(",sha256_{}", variant.name);
    }
    header + "\n"
}

/// What `measure` was asked for.
struct Selection {
    sizes: Vec<(&'static str, usize)>,
    variants: Vec<Variant>,
    arms: Vec<Arm>,
}

fn measure(path: &Path, selection: &Selection, scorer: &mut Scorer) -> Result<String, String> {
    let master = Master::load(path)?;
    let mut rows = String::new();
    for (size, edge) in &selection.sizes {
        let light: Light = master.light().shrink(*edge);
        let dims = (light.width, light.height);
        for variant in &selection.variants {
            let source = light.convert(variant.space, variant.sixteen);
            let reference = little_endian(&source.to_sixteen());
            for arm in selection.arms.iter().filter(|a| a.codes(variant.space)) {
                for distance in DISTANCES {
                    let start = thread_cpu_ms();
                    let stream = arm.encode(&source, dims, variant.space, distance);
                    let cpu_ms = thread_cpu_ms() - start;
                    let shown = libjxl::decode(&stream, dims, variant.space);
                    let [ssimulacra2, butteraugli, cvvdp] =
                        scorer.score(dims, variant.space, &reference, &shown);
                    rows += &format!(
                        "{},{size},{},{},{distance},{},{cpu_ms:.0},{ssimulacra2:.4},\
                         {butteraugli:.5},{cvvdp:.5}\n",
                        name(path),
                        variant.name,
                        arm.name,
                        stream.len(),
                    );
                }
            }
        }
    }
    Ok(rows)
}

fn preview(path: &Path, out: &Path) -> Result<String, String> {
    let light = Master::load(path)?.light().shrink(1600);
    let Samples::Eight(samples) = light.convert(Space::Srgb, false) else {
        unreachable!("8 bits were asked for")
    };
    let explain = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let size = Dimensions::new(light.width as u32, light.height as u32).map_err(|e| explain(&e))?;
    let image = ImageRef::<Rgb8>::new(&samples, size).map_err(|e| explain(&e))?;
    let mut file = Vec::new();
    PngEncoder::new()
        .with_effort(Effort::Fast)
        .encode_image(image, &mut file)
        .map_err(|e| explain(&e))?;
    std::fs::write(out.join(name(path)).with_extension("png"), file).map_err(|e| explain(&e))?;
    Ok(String::new())
}

/// The value after `flag`.
fn option<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let at = args.iter().position(|a| a == flag)?;
    args.get(at + 1).map(String::as_str)
}

/// The members of `all` the option names, or all of them without it.
fn select<T: Copy>(
    args: &[String],
    flag: &str,
    all: &[T],
    name: impl Fn(&T) -> &'static str,
) -> Result<Vec<T>, String> {
    let Some(list) = option(args, flag) else {
        return Ok(all.to_vec());
    };
    list.split(',')
        .map(|wanted| {
            all.iter()
                .find(|t| name(t) == wanted)
                .copied()
                .ok_or_else(|| {
                    let known: Vec<_> = all.iter().map(&name).collect();
                    format!("{flag} {wanted}: not one of {}", known.join(", "))
                })
        })
        .collect()
}

fn run(args: &[String]) -> Result<String, String> {
    let (command, args) = args.split_first().ok_or("no command")?;
    let jobs = option(args, "--jobs").unwrap_or("1");
    let jobs: usize = jobs.parse().map_err(|_| "--jobs takes a count")?;
    let paths = || masters(option(args, "--dir").ok_or("--dir is missing")?);
    match command.as_str() {
        "digest" => args
            .iter()
            .map(|file| {
                Ok(format!(
                    "{}  {file}\n",
                    Master::load(Path::new(file))?.digest()
                ))
            })
            .collect(),
        "describe" => Ok(describe_header() + &each(&paths()?, jobs, || describe)?),
        "measure" => {
            let selection = Selection {
                sizes: select(args, "--size", &SIZES, |s| s.0)?,
                variants: select(args, "--variant", &VARIANTS, |v| v.name)?,
                arms: select(args, "--arm", &ARMS, |a| a.name)?,
            };
            let rows = each(&paths()?, jobs, || {
                |path: &Path| {
                    let mut scorer = Scorer::start();
                    let rows = measure(path, &selection, &mut scorer);
                    scorer.stop();
                    rows
                }
            })?;
            Ok(format!("{}\n{rows}", analysis::RD_HEADER))
        }
        "compare" => {
            let anchor = option(args, "--anchor").ok_or("--anchor is missing")?;
            let path = args.last().ok_or("no file")?;
            let csv = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
            analysis::compare(&csv, anchor)
        }
        "preview" => {
            let out = Path::new(option(args, "--out").ok_or("--out is missing")?);
            each(&paths()?, jobs, || |path: &Path| preview(path, out))
        }
        _ => Err(format!("{command}: no such command, see src/main.rs")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(csv) => {
            print!("{csv}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

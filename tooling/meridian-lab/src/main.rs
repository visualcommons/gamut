//! Measures photographic JPEG XL encoders against libjxl (epic #1437). `docs/benchmarking.md` holds
//! the rules; `experiments/1440` holds the photographs.
//!
//! Every subcommand but `preview` prints CSV to stdout. `DIR` holds masters, `*.tif`; `--jobs N`
//! works on N images at once (default 1), and no output depends on it. `measure` also takes `*.png`,
//! opaque 8-bit sRGB images such as those of experiment #1216: they are coded as they are, so only at
//! the size `full` and the variant `srgb-8`.
//!
//! - `digest FILE...` prints the SHA-256 of each master's samples, as `sha256sum` prints a file's.
//! - `describe --dir DIR [--jobs N]` prints, per image and size, its dimensions, the share of pixels
//!   each colour space does not hold, and the SHA-256 of the samples of every variant.
//! - `reach --dir DIR [--jobs N]` prints how far each image, at a long edge of 2048 pixels so that
//!   noise is averaged out, gets from the edge of sRGB to that of each wider gamut (`src/reach.rs`).
//! - `measure --dir DIR [--jobs N] [--images LIST] [--size S] [--variant V] [--arm A]
//!   [--distances D,D]` codes every image in every size, variant and arm at every distance, and scores it. `LIST` is a file that
//!   names the images to take, one per line; those of another directory are passed over. The other
//!   filters take a comma-separated list of names. `bytes` is the bare codestream and `cpu_ms` what Linux charged the encoding thread.
//!   Take times from a run with `--jobs 1` on an idle machine.
//! - `encode --dir DIR --out OUT [--jobs N] [--images LIST] [--size S] [--variant V] [--arm A]
//!   [--distances D,D]` writes the codestreams that `measure` would score.
//! - `serve --dir DIR [--jobs N] [--side PIXELS] [--distances D,D]` answers each arm's name on stdin with
//!   the sizes and scores of a square of every image, for searches over many arms.
//! - `time --dir DIR [--rounds N] [--images LIST] [--size S] [--variant V] [--arm A]` prints the least
//!   CPU time of N encodes (default 3) of each at distance 1 and of N decodes with libjxl, one after another and without scoring.
//!   Take it on an idle machine.
//! - `compare --anchor ARM RD.csv` prints the BD-rate of every other arm against `ARM`.
//! - `shift --anchor ARM --from VARIANT RD.csv` prints how many percentage points those BD-rates move
//!   when the same images are coded in another variant than `VARIANT`.
//! - `preview --dir DIR --out OUT [--jobs N]` writes each image as an 8-bit sRGB PNG with a long
//!   edge of 1600 pixels, to look at.
//!
//! `measure` and its `score` together peak at about a third of a GiB per megapixel: 3.2 GiB were
//! measured on a 10-megapixel image, so expect some 16 GiB for the largest of experiment #1440.

mod analysis;
mod arms;
mod libjxl;
mod picture;
mod reach;
mod space;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use arms::{ARMS, Arm, DISTANCES, SIZES, VARIANTS, Variant, arm};
use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8};
use gamut_png::{Effort, PngDecoder, PngEncoder};
use picture::{Light, Master, Samples, little_endian};
use reach::{HUES, Reach};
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

/// The files in `dir` with one of the `extensions`, by name.
fn images(dir: &str, extensions: &[&str]) -> Result<Vec<PathBuf>, String> {
    let explain = |e: std::io::Error| format!("{dir}: {e}");
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(explain)? {
        let path = entry.map_err(explain)?.path();
        if path
            .extension()
            .is_some_and(|e| extensions.iter().any(|x| e == *x))
        {
            paths.push(path);
        }
    }
    paths.sort();
    if paths.is_empty() {
        return Err(format!("{dir}: no {}", extensions.join(" or ")));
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

/// The wider gamuts `reach` looks at.
const WIDER: [Space; 2] = [Space::DisplayP3, Space::AdobeRgb];

fn reach(path: &Path) -> Result<String, String> {
    let light = Master::load(path)?.light().shrink(SIZES[1].1);
    let mut row = name(path);
    for space in WIDER {
        let reach = Reach::of(&light, space);
        row += &format!(",{:.3}", reach.halfway);
        for hue in reach.hues {
            row += &format!(",{hue:.3}");
        }
    }
    Ok(row + "\n")
}

fn reach_header() -> String {
    let mut header = "image".to_owned();
    for space in WIDER {
        header += &format!(",{}_halfway_pct", space.name());
        for hue in HUES {
            header += &format!(",{}_{hue}", space.name());
        }
    }
    header + "\n"
}

/// What `measure` was asked for.
struct Selection {
    sizes: Vec<(&'static str, usize)>,
    variants: Vec<Variant>,
    arms: Vec<Arm>,
    distances: Vec<f32>,
}

/// Calls `on` with the samples of every selected size and variant of the image, one at a time since a
/// full-size one is large.
fn sources(
    path: &Path,
    selection: &Selection,
    mut on: impl FnMut(&str, Variant, (usize, usize), Samples),
) -> Result<(), String> {
    if path.extension().is_some_and(|e| e == "png") {
        let explain = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        let file = std::fs::read(path).map_err(|e| explain(&e))?;
        let image: ImageBuf<Rgb8> = PngDecoder::new()
            .decode_image(&file)
            .map_err(|e| explain(&e))?;
        let size = image.dimensions();
        let dims = (size.width() as usize, size.height() as usize);
        let whole = selection.sizes.iter().any(|(_, edge)| *edge == usize::MAX);
        let srgb = selection.variants.iter().find(|v| **v == VARIANTS[0]);
        if let (true, Some(variant)) = (whole, srgb) {
            on("full", *variant, dims, Samples::Eight(image.into_samples()));
        }
        return Ok(());
    }
    let master = Master::load(path)?;
    for (size, edge) in &selection.sizes {
        let light: Light = master.light().shrink(*edge);
        for variant in &selection.variants {
            let samples = light.convert(variant.space, variant.sixteen);
            on(size, *variant, (light.width, light.height), samples);
        }
    }
    Ok(())
}

fn measure(path: &Path, selection: &Selection, scorer: &mut Scorer) -> Result<String, String> {
    let mut rows = String::new();
    sources(path, selection, |size, variant, dims, source| {
        let reference = little_endian(&source.to_sixteen());
        for arm in selection.arms.iter().filter(|a| a.codes(variant.space)) {
            for &distance in &selection.distances {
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
    })?;
    Ok(rows)
}

/// Writes the codestream of every arm at every distance to `out`, to be taken apart by other tools.
fn encode(path: &Path, selection: &Selection, out: &Path) -> Result<String, String> {
    let mut rows = String::new();
    let mut failed = None;
    sources(path, selection, |size, variant, dims, source| {
        for arm in selection.arms.iter().filter(|a| a.codes(variant.space)) {
            for &distance in &selection.distances {
                let stream = arm.encode(&source, dims, variant.space, distance);
                let (image, variant) = (name(path), variant.name);
                let arm = arm.name.replace('/', "-");
                let file = out.join(format!("{image},{size},{variant},{arm},{distance}.jxl"));
                rows += &format!("{} {}\n", stream.len(), file.display());
                if let Err(e) = std::fs::write(&file, stream) {
                    failed = Some(format!("{}: {e}", file.display()));
                }
            }
        }
    })?;
    failed.map_or(Ok(rows), Err)
}

/// A square of `side` pixels of an image, or all of an image that is smaller. Where it lies depends on
/// `number`, so that not all are taken from the middle.
fn cut(
    samples: Vec<u8>,
    (width, height): (usize, usize),
    side: usize,
    number: usize,
) -> ((usize, usize), Vec<u8>) {
    let (across, down) = (width.min(side), height.min(side));
    let left = (width - across) * (number * 3 % 8) / 7;
    let top = (height - down) * (number * 5 % 8) / 7;
    let rows = samples.chunks(width * 3).skip(top).take(down);
    let cut = rows.flat_map(|row| &row[left * 3..][..across * 3]);
    ((across, down), cut.copied().collect())
}

/// Answers each line of stdin, the name of an arm, with one line: for each image and distance the bytes
/// and the three scores, as `image,distance,bytes,ssimulacra2,butteraugli,cvvdp;`. Each image is a square
/// of `side` pixels in 8-bit sRGB, which is read once. A `!` before the name asks for one distance for each
/// image, in turn. This is what a search over many arms needs.
fn serve(paths: &[PathBuf], jobs: usize, side: usize, distances: &[f32]) -> Result<(), String> {
    let next = AtomicUsize::new(0);
    let loaded = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(8) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = paths.get(i) else { break };
                    let selection = Selection {
                        sizes: vec![
                            SIZES[usize::from(path.extension().is_some_and(|e| e == "tif"))],
                        ],
                        variants: vec![VARIANTS[0]],
                        arms: Vec::new(),
                        distances: Vec::new(),
                    };
                    let mut square = None;
                    let read = sources(path, &selection, |_, _, dims, samples| {
                        let Samples::Eight(all) = samples else {
                            unreachable!("8 bits were asked for")
                        };
                        square = Some(cut(all, dims, side, i));
                    });
                    let square = read.and(square.ok_or_else(|| "no samples".to_owned()));
                    loaded
                        .lock()
                        .expect("no worker panicked")
                        .push((i, name(path), square));
                }
            });
        }
    });
    let mut loaded = loaded.into_inner().expect("no worker panicked");
    loaded.sort_by_key(|(i, ..)| *i);
    let mut squares = Vec::new();
    for (_, name, square) in loaded {
        let (dims, samples) = square?;
        squares.push((name, dims, Samples::Eight(samples)));
    }
    let scorers: Vec<Mutex<Scorer>> = (0..jobs).map(|_| Mutex::new(Scorer::start())).collect();
    for line in std::io::stdin().lines() {
        let line = line.map_err(|e| e.to_string())?;
        // With a mark before it, each image is coded at one distance only, in turn.
        let sparse = line.strip_prefix('!');
        let Some(arm) = arm(sparse.unwrap_or(&line)) else {
            println!("no such arm");
            continue;
        };
        let cells: Vec<_> = squares
            .iter()
            .enumerate()
            .flat_map(|(i, square)| {
                let all = distances.iter().enumerate();
                all.filter(move |(at, _)| sparse.is_none() || i % distances.len() == *at)
                    .map(move |(_, d)| (square, *d))
            })
            .collect();
        let next = AtomicUsize::new(0);
        let answers = Mutex::new(vec![String::new(); cells.len()]);
        std::thread::scope(|scope| {
            for scorer in &scorers {
                let (arm, cells, next, answers) = (&arm, &cells, &next, &answers);
                scope.spawn(move || {
                    let mut scorer = scorer.lock().expect("one worker each");
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(((name, dims, source), distance)) = cells.get(i) else {
                            break;
                        };
                        let stream = arm.encode(source, *dims, Space::Srgb, *distance);
                        let shown = libjxl::decode(&stream, *dims, Space::Srgb);
                        let reference = little_endian(&source.to_sixteen());
                        let [s, b, c] = scorer.score(*dims, Space::Srgb, &reference, &shown);
                        answers.lock().expect("no worker panicked")[i] =
                            format!("{name},{distance},{},{s:.5},{b:.6},{c:.6};", stream.len());
                    }
                });
            }
        });
        println!(
            "{}",
            answers.into_inner().expect("no worker panicked").concat()
        );
    }
    for scorer in scorers {
        scorer.into_inner().expect("no worker panicked").stop();
    }
    Ok(())
}

/// Times every arm on one image, in each size and variant, at distance 1: the least CPU time of
/// `rounds` encodes, and of as many decodes with libjxl. A round goes through all arms, so that a slow moment does not fall on one alone.
fn time(path: &Path, selection: &Selection, rounds: usize) -> Result<String, String> {
    let mut rows = String::new();
    sources(path, selection, |size, variant, dims, source| {
        let mut arms = selection.arms.clone();
        arms.retain(|arm| arm.codes(variant.space));
        let mut least = vec![([f64::INFINITY; 2], 0); arms.len()];
        for _ in 0..rounds {
            for (arm, least) in arms.iter().zip(&mut least) {
                let start = thread_cpu_ms();
                let stream = arm.encode(&source, dims, variant.space, 1.0);
                let coded = thread_cpu_ms();
                std::hint::black_box(libjxl::decode(&stream, dims, variant.space));
                let took = [coded - start, thread_cpu_ms() - coded];
                *least = ([0, 1].map(|i| took[i].min(least.0[i])), stream.len());
            }
        }
        for (arm, ([cpu_ms, decode_ms], bytes)) in arms.iter().zip(least) {
            let (image, variant, arm) = (name(path), variant.name, arm.name);
            rows +=
                &format!("{image},{size},{variant},{arm},1,{bytes},{cpu_ms:.1},{decode_ms:.1}\n");
        }
    })?;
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

/// The distances the option names, or those of `usual`.
fn distances(args: &[String], usual: &[f32]) -> Result<Vec<f32>, String> {
    let Some(list) = option(args, "--distances") else {
        return Ok(usual.to_vec());
    };
    let distances: Option<_> = list.split(',').map(|d| d.parse().ok()).collect();
    distances.ok_or_else(|| "--distances takes numbers".to_owned())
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
    let paths =
        |extensions: &[&str]| images(option(args, "--dir").ok_or("--dir is missing")?, extensions);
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
        "describe" => Ok(describe_header() + &each(&paths(&["tif"])?, jobs, || describe)?),
        "reach" => Ok(reach_header() + &each(&paths(&["tif"])?, jobs, || reach)?),
        "serve" => {
            let side = option(args, "--side").unwrap_or("512");
            let side = side.parse().map_err(|_| "--side takes a count of pixels")?;
            let distances = distances(args, &[0.6, 1.0, 1.7])?;
            serve(&paths(&["png", "tif"])?, jobs, side, &distances)?;
            Ok(String::new())
        }
        "measure" | "time" | "encode" => {
            let selection = Selection {
                sizes: select(args, "--size", &SIZES, |s| s.0)?,
                variants: select(args, "--variant", &VARIANTS, |v| v.name)?,
                arms: match option(args, "--arm") {
                    Some(list) => list
                        .split(',')
                        .map(|name| arm(name).ok_or_else(|| format!("--arm {name}: no such arm")))
                        .collect::<Result<_, _>>()?,
                    None => ARMS.to_vec(),
                },
                distances: distances(args, &DISTANCES)?,
            };
            let mut images = paths(&["png", "tif"])?;
            if let Some(list) = option(args, "--images") {
                let text = std::fs::read_to_string(list).map_err(|e| format!("{list}: {e}"))?;
                images.retain(|path| text.lines().any(|line| line == name(path)));
                if images.is_empty() {
                    return Err(format!("{list}: names none of the images"));
                }
            }
            if command == "encode" {
                let out = Path::new(option(args, "--out").ok_or("--out is missing")?);
                return each(&images, jobs, || {
                    |path: &Path| encode(path, &selection, out)
                });
            }
            if command == "time" {
                // Never side by side: that would time the other encodes too.
                let rounds = option(args, "--rounds").unwrap_or("3");
                let rounds = rounds.parse().map_err(|_| "--rounds takes a count")?;
                let rows = each(&images, 1, || |path: &Path| time(path, &selection, rounds))?;
                return Ok(format!(
                    "image,size,variant,arm,distance,bytes,cpu_ms,decode_ms\n{rows}"
                ));
            }
            let rows = each(&images, jobs, || {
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
        "shift" => {
            let anchor = option(args, "--anchor").ok_or("--anchor is missing")?;
            let from = option(args, "--from").ok_or("--from is missing")?;
            let path = args.last().ok_or("no file")?;
            let csv = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
            analysis::shift(&csv, anchor, from)
        }
        "preview" => {
            let out = Path::new(option(args, "--out").ok_or("--out is missing")?);
            each(&paths(&["tif"])?, jobs, || |path: &Path| preview(path, out))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances_are_those_asked_for_or_the_usual() {
        let of = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(ToString::to_string).collect();
            distances(&args, &[1.0])
        };
        assert_eq!(of(&["--arm", "meridian"]), Ok(vec![1.0]));
        assert_eq!(of(&["--distances", "0.5,2"]), Ok(vec![0.5, 2.0]));
        assert!(of(&["--distances", "0.5,far"]).is_err());
    }

    /// An sRGB PNG is given to the encoders as it is, and only where that is what was asked for.
    #[test]
    fn a_png_is_one_source_with_its_own_samples() {
        let samples: Vec<u8> = (0..6 * 4 * 3).collect();
        let mut file = Vec::new();
        let size = Dimensions::new(6, 4).unwrap();
        PngEncoder::new()
            .encode_image(ImageRef::<Rgb8>::new(&samples, size).unwrap(), &mut file)
            .unwrap();
        let path = std::env::temp_dir().join(format!("meridian-lab-{}.png", std::process::id()));
        std::fs::write(&path, file).unwrap();
        let of = |sizes: &[(&'static str, usize)], variants: &[Variant]| {
            let selection = Selection {
                sizes: sizes.to_vec(),
                variants: variants.to_vec(),
                arms: Vec::new(),
                distances: Vec::new(),
            };
            let mut seen = Vec::new();
            sources(&path, &selection, |size, variant, dims, samples| {
                seen.push((size.to_owned(), variant.name, dims, samples));
            })
            .unwrap();
            seen
        };
        let whole = (
            "full".to_owned(),
            "srgb-8",
            (6, 4),
            Samples::Eight(samples.clone()),
        );
        assert_eq!(of(&SIZES, &VARIANTS), [whole]);
        assert_eq!(of(&SIZES[1..], &VARIANTS), []);
        assert_eq!(of(&SIZES, &VARIANTS[1..]), []);
        std::fs::remove_file(path).unwrap();
    }
}

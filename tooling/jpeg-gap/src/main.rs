//! Measurement arm of experiment #1414: gamut-jpeg against jpegli and mozjpeg on photographs, in
//! bytes at equal SSIMULACRA 2 and at equal Butteraugli. `experiments/1414/run.sh` drives it, and
//! `experiments/1414/RESULTS.md` holds the verdict. What is compared is in `settings.rs`.
//!
//! Every subcommand prints CSV to stdout:
//!
//! - `measure --set NAME --dir DIR [--jobs N] [--only PREFIXES]` codes every
//!   `DIR/*.png` in every layout, configuration and quality, and prints
//!   `set,image,layout,config,quality,bytes,ssimulacra2,butteraugli`, sorted. `bytes` is the whole
//!   file. `--only` keeps the configurations whose names start with one of its comma-separated
//!   prefixes. Images run `N` at once (default 1); the output does not depend on it. An image that is
//!   not opaque 8-bit sRGB is refused.
//! - `references TUNING.csv` chooses each encoder's best reference configuration, and the better
//!   encoder, per layout and metric.
//! - `gaps REFERENCES.csv RD.csv` prints the BD-rate of every gamut-jpeg configuration against them.
//!
//! One decoder shows every YCbCr stream, libjpeg's with fancy upsampling, and gamut-jpeg's own must
//! agree with it sample for sample. XYB streams, gamut's and jpegli's alike, are shown by
//! `JpegDecoder::decode_srgb`, which applies the profile they embed.

mod analysis;
mod jpegli;
mod settings;
mod source;

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use gamut_core::{DecodeImage, ImageBuf, Rgb8};
use gamut_jpeg::JpegDecoder;
use rd_harness::ssimulacra2_srgb8;
use settings::{CONFIGS, Config, LADDER, Layout};
use source::Source;

/// A running `butteraugli-score`.
struct Butteraugli {
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
}

impl Butteraugli {
    fn start() -> Self {
        let arm = std::env::current_exe().expect("the arm's own path");
        let mut child = Command::new(arm.with_file_name("butteraugli-score"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start butteraugli-score, built beside this arm");
        let input = child.stdin.take().expect("a pipe");
        let output = child.stdout.take().expect("a pipe");
        Self {
            child,
            input,
            output,
        }
    }

    fn distance(&mut self, source: &Source, shown: &[u8]) -> f64 {
        let (width, height) = (source.dims.width(), source.dims.height());
        for part in [
            &width.to_le_bytes()[..],
            &height.to_le_bytes(),
            &source.rgb,
            shown,
        ] {
            self.input.write_all(part).expect("send the pair");
        }
        self.input.flush().expect("send the pair");
        let mut reply = [0; 8];
        self.output.read_exact(&mut reply).expect("a distance");
        f64::from_le_bytes(reply)
    }

    fn stop(mut self) {
        drop(self.input);
        let status = self.child.wait().expect("butteraugli-score");
        assert!(status.success(), "butteraugli-score: {status}");
    }
}

/// The sRGB samples a reader of `jpeg` sees.
fn show(config: &Config, jpeg: &[u8]) -> Vec<u8> {
    let decoder = JpegDecoder::new();
    if config.is_xyb() {
        return decoder
            .decode_srgb(jpeg)
            .expect("an XYB stream")
            .into_samples();
    }
    let (_, _, shown) = mozjpeg_oracle::decode(jpeg).expect("libjpeg reads it");
    let ours: ImageBuf<Rgb8> = decoder.decode_image(jpeg).expect("gamut-jpeg reads it");
    assert!(ours.as_samples() == shown, "the decoders disagree");
    shown
}

/// The rows of one image. Configurations that differ only in entropy coding decode alike, so each
/// distinct picture is scored once.
fn measure_image(
    set: &str,
    source: &Source,
    configs: &[&Config],
    butteraugli: &mut Butteraugli,
) -> Vec<String> {
    let (width, height) = (source.dims.width(), source.dims.height());
    let mut scores: HashMap<u64, (f64, f64)> = HashMap::new();
    let mut rows = Vec::new();
    for layout in Layout::ALL {
        for config in configs.iter().filter(|c| c.codes(layout)) {
            for quality in LADDER {
                let jpeg = settings::encode(config, layout, &source.rgb, source.dims, quality);
                let shown = show(config, &jpeg);
                let mut hasher = DefaultHasher::new();
                shown.hash(&mut hasher);
                let (ssimulacra2, distance) = *scores.entry(hasher.finish()).or_insert_with(|| {
                    let ssimulacra2 = ssimulacra2_srgb8(&source.rgb, &shown, width, height);
                    (
                        ssimulacra2.expect("SSIMULACRA 2"),
                        butteraugli.distance(source, &shown),
                    )
                });
                rows.push(format!(
                    "{set},{},{},{},{quality},{},{ssimulacra2:.3},{distance:.4}",
                    source.name,
                    layout.name(),
                    config.name,
                    jpeg.len()
                ));
            }
        }
    }
    rows
}

fn measure(set: &str, sources: &[Source], configs: &[&Config], jobs: usize) -> String {
    let next = AtomicUsize::new(0);
    let rows = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(sources.len()) {
            scope.spawn(|| {
                let mut butteraugli = Butteraugli::start();
                while let Some(source) = sources.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let measured = measure_image(set, source, configs, &mut butteraugli);
                    rows.lock().expect("no worker panicked").extend(measured);
                }
                butteraugli.stop();
            });
        }
    });
    let mut rows = rows.into_inner().expect("no worker panicked");
    rows.sort();
    format!("{}\n{}\n", analysis::RD_HEADER, rows.join("\n"))
}

/// The value after `flag`.
fn option<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let at = args.iter().position(|a| a == flag)?;
    args.get(at + 1).map(String::as_str)
}

fn run(args: &[String]) -> Result<String, String> {
    let read = |path: &String| std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"));
    let sources = || source::load(Path::new(option(args, "--dir").ok_or("--dir is missing")?));
    match args {
        [command, ..] if command == "measure" => {
            let set = option(args, "--set").ok_or("--set is missing")?;
            let jobs = option(args, "--jobs").unwrap_or("1");
            let jobs: usize = jobs.parse().map_err(|_| "--jobs takes a count")?;
            let only: Vec<&str> = option(args, "--only").unwrap_or("").split(',').collect();
            let configs: Vec<&Config> = CONFIGS
                .iter()
                .filter(|c| only.iter().any(|prefix| c.name.starts_with(prefix)))
                .collect();
            Ok(measure(set, &sources()?, &configs, jobs.max(1)))
        }
        [command, tuning] if command == "references" => Ok(analysis::references(&read(tuning)?)),
        [command, references, rd] if command == "gaps" => {
            Ok(analysis::gaps(&read(references)?, &read(rd)?))
        }
        _ => Err("usage: see the module documentation of src/main.rs".to_owned()),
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

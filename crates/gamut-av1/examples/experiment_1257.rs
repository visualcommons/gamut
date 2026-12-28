//! Measurement arm for experiment #1257: which libaom `cpu-used` each [`Effort`] preset compares
//! with, by single-threaded encode time at a matched quantizer.
//!
//! Not a test and not a benchmark: it asserts nothing about the encoder. `experiments/1257/run.sh`
//! (`mise run experiment 1257`) drives it, and `experiments/1257/RESULTS.md` holds the verdict and
//! the tables. Every subcommand prints CSV to stdout:
//!
//! - `measure --dir DIR [--cq LIST] [--settings LIST]` codes every `DIR/*.ppm` (8-bit P6) at each
//!   `cq-level` with each setting: the four presets by name, and `aom0` to `aom9`, the vendored
//!   libaom at that `cpu-used`. One encode runs at a time. It prints [`HEADER`]'s columns.
//!   - Both encoders get the same 8-bit 4:2:0 BT.709 planes and code one tile on one thread. libaom
//!     runs all-intra at a constant quantizer with every other control at its default.
//!   - `base_q_idx` is read back from the coded frame header, and must equal the `cq-level`'s.
//!   - `bytes` is the AV1 temporal unit, with no AVIF container on either side.
//!   - libaom decodes both streams, and the scores compare RGB with the source, after libavif's
//!     default chroma upsampling.
//!   - `cpu_ms` is the CPU time Linux charged the thread for the encode call alone.
//! - `times RUN.csv...` prints `run,effort,cpu_used,encodes,time_ratio`: preset time over libaom
//!   time, the geometric mean over the images and quantizers. `run` is the file's position.
//! - `rates RUN.csv` prints `effort,cpu_used,metric,images,bd_rate_pct`: the mean BD-rate of the
//!   preset against libaom (`rd_harness::bd_rate`; negative means the preset needs fewer bits).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use aom_oracle::{Layout, ctrl, decode_av1, encode_still_with};
use gamut_av1::{Av1Color, Av1EncodeConfig, Effort, encode_still};
use gamut_color::cicp::{ColorPrimaries, ColorRange, MatrixCoefficients, TransferCharacteristics};
use gamut_color::{BitDepth, ChromaSubsampling, Planar8, RgbToYcbcr, YcbcrMatrix};
use gamut_core::{Dimensions, ImageRef, Rgb8};
use gamut_dsp::upsample::libavif::bilinear_row;
use gamut_dsp::upsample::taps;
use rd_harness::{RdCurve, RdPoint, bd_rate, psnr_planes, ssimulacra2_srgb8};

/// The columns `measure` prints.
const HEADER: &str =
    "image,width,height,cq_level,base_q_idx,setting,bytes,ssimulacra2,psnr_rgb,cpu_ms";

/// The slowest and fastest `cpu-used` libaom's all-intra mode tells apart.
const CPU_USED: std::ops::RangeInclusive<i32> = 0..=9;

/// The metrics a BD-rate is taken over, in the order of their columns.
const METRICS: [&str; 2] = ["ssimulacra2", "psnr_rgb"];

/// One encoder at one speed.
#[derive(Clone, Copy)]
enum Setting {
    Gamut(Effort),
    Aom(i32),
}

impl Setting {
    fn all() -> impl Iterator<Item = Self> {
        let presets = Effort::ALL.iter().map(|&effort| Self::Gamut(effort));
        presets.chain(CPU_USED.map(Self::Aom))
    }

    fn name(self) -> String {
        match self {
            Self::Gamut(effort) => format!("{effort:?}"),
            Self::Aom(cpu_used) => format!("aom{cpu_used}"),
        }
    }
}

/// One corpus image, as RGB and as the planes both encoders code.
struct Source {
    name: String,
    rgb: Vec<u8>,
    planes: Planar8,
}

/// The `base_q_idx` libaom codes `cq_level` at (`quantizer_to_qindex` in its `av1_quantize.c`).
fn q_index(cq_level: u8) -> u8 {
    match cq_level {
        0..=61 => cq_level * 4,
        62 => 249,
        _ => 255,
    }
}

/// An 8-bit P6 file whose header is three whitespace-separated numbers and holds no comment.
fn read_ppm(path: &Path) -> (Vec<u8>, Dimensions) {
    let data = std::fs::read(path).expect("read PPM");
    let mut at = 0;
    let mut field = || {
        let end = at
            + data[at..]
                .iter()
                .position(u8::is_ascii_whitespace)
                .expect("a header");
        let text = std::str::from_utf8(&data[at..end]).expect("a header");
        at = end + 1;
        text.to_owned()
    };
    assert_eq!(field(), "P6");
    let [width, height, max] = std::array::from_fn(|_| field().parse::<u32>().expect("a number"));
    assert_eq!(max, 255, "{} is not 8-bit", path.display());
    let dims = Dimensions::new(width, height).expect("dimensions");
    (data[at..].to_vec(), dims)
}

fn load(dir: &Path) -> Vec<Source> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("read the image directory")
        .map(|entry| entry.expect("directory entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "ppm"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no PPM in {}", dir.display());
    let matrix = RgbToYcbcr::new(MatrixCoefficients::Bt709, ColorRange::Full, BitDepth::Eight)
        .expect("BT.709");
    paths
        .iter()
        .map(|path| {
            let (rgb, dims) = read_ppm(path);
            let image = ImageRef::<Rgb8>::new(&rgb, dims).expect("image geometry");
            let planes =
                Planar8::from_rgb8_matrix_subsampled(image, matrix, ChromaSubsampling::Cs420)
                    .expect("4:2:0 planes");
            Source {
                name: path.file_stem().unwrap().to_string_lossy().into_owned(),
                rgb,
                planes,
            }
        })
        .collect()
}

fn encode(planes: &Planar8, cq_level: u8, setting: Setting) -> Vec<u8> {
    match setting {
        Setting::Gamut(effort) => {
            let color = Av1Color::new(
                ColorPrimaries::Bt709,
                TransferCharacteristics::Srgb,
                MatrixCoefficients::Bt709,
                ColorRange::Full,
            );
            let config = Av1EncodeConfig::new(q_index(cq_level))
                .with_color(color)
                .with_effort(effort);
            encode_still(planes, &config)
                .expect("gamut encodes it")
                .obus
        }
        Setting::Aom(cpu_used) => encode_still_with(
            planes.width(),
            planes.height(),
            Layout::Yuv420,
            [0, 1, 2].map(|i| planes.plane(i).expect("a plane")),
            cq_level,
            &[(ctrl::AOME_SET_CPUUSED, cpu_used)],
            None,
        )
        .expect("libaom encodes it"),
    }
}

/// The `base_q_idx` in the frame header of `stream`.
#[cfg(feature = "decode")]
fn coded_q_index(stream: &[u8]) -> u8 {
    let header = gamut_av1::Av1Decoder::new()
        .inspect(stream)
        .expect("a readable header");
    header.frame.quant.base_q_idx
}

/// Lets an encode-only build of the crate still build its examples.
#[cfg(not(feature = "decode"))]
fn coded_q_index(_: &[u8]) -> u8 {
    panic!("build gamut-av1 with its `decode` feature")
}

/// The RGB a libavif reader shows for the stream.
fn decode(stream: &[u8]) -> Vec<u8> {
    let picture = decode_av1(stream).expect("libaom decodes it");
    let (w, h) = (picture.width as usize, picture.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let [luma, cb, cr] = &picture.planes;
    let matrix = YcbcrMatrix::new(MatrixCoefficients::Bt709, ColorRange::Full, BitDepth::Eight)
        .expect("BT.709");
    let (mut cb_row, mut cr_row) = (vec![0u32; w], vec![0u32; w]);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        let (near, far) = taps(y, ch);
        let (near, far) = (near * cw..(near + 1) * cw, far * cw..(far + 1) * cw);
        bilinear_row(&cb[near.clone()], &cb[far.clone()], &mut cb_row);
        bilinear_row(&cr[near], &cr[far], &mut cr_row);
        for x in 0..w {
            let (r, g, b) = matrix.to_rgb_sixteenths(luma[y * w + x], cb_row[x], cr_row[x]);
            rgb.extend([r as u8, g as u8, b as u8]);
        }
    }
    rgb
}

/// CPU time the calling thread has used, in milliseconds. Neither encoder spawns a thread for one
/// tile at one thread, so the difference across an encode is its whole cost.
fn thread_cpu_ms() -> f64 {
    let stat =
        std::fs::read_to_string("/proc/thread-self/schedstat").expect("Linux scheduler statistics");
    number(stat.split_whitespace().next().expect("a run time")) / 1e6
}

fn number(field: &str) -> f64 {
    field.parse().expect("a number")
}

fn measure(args: &[&str]) {
    let (mut dir, mut levels, mut settings) = (None, vec![12, 24, 36, 48], None);
    for pair in args.chunks(2) {
        match *pair {
            ["--dir", v] => dir = Some(PathBuf::from(v)),
            ["--cq", v] => levels = v.split(',').map(|q| q.parse().expect("a level")).collect(),
            ["--settings", v] => settings = Some(v.split(',').collect::<Vec<_>>()),
            _ => panic!("unknown argument {pair:?}"),
        }
    }
    let settings: Vec<Setting> = Setting::all()
        .filter(|s| {
            settings
                .as_ref()
                .is_none_or(|l| l.contains(&s.name().as_str()))
        })
        .collect();
    println!("{HEADER}");
    for source in load(&dir.expect("--dir DIR")) {
        let (w, h) = (source.planes.width(), source.planes.height());
        for &level in &levels {
            for &setting in &settings {
                let start = thread_cpu_ms();
                let stream = encode(&source.planes, level, setting);
                let cpu_ms = thread_cpu_ms() - start;
                let q = coded_q_index(&stream);
                assert_eq!(q, q_index(level), "{} at {level}", setting.name());
                let shown = decode(&stream);
                let score = ssimulacra2_srgb8(&source.rgb, &shown, w, h).expect("SSIMULACRA 2");
                let psnr = psnr_planes(&[&source.rgb[..]], &[&shown[..]], 8).expect("PSNR");
                println!(
                    "{},{w},{h},{level},{q},{},{},{score:.4},{psnr:.4},{cpu_ms:.1}",
                    source.name,
                    setting.name(),
                    stream.len()
                );
            }
        }
    }
}

/// The rows of a `measure` output, after checking its header.
fn read_rows(path: &str) -> Vec<Vec<String>> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some(HEADER), "{path} is no `measure` output");
    lines
        .map(|l| l.split(',').map(str::to_owned).collect())
        .collect()
}

fn times(paths: &[&str]) {
    println!("run,effort,cpu_used,encodes,time_ratio");
    for (run, path) in paths.iter().enumerate() {
        // Setting to the log time of each image at each quantizer, in one order for every setting.
        let mut logs: BTreeMap<String, BTreeMap<(String, String), f64>> = BTreeMap::new();
        for row in read_rows(path) {
            let encode = (row[0].clone(), row[3].clone());
            let setting = logs.entry(row[5].clone()).or_default();
            setting.insert(encode, number(&row[9]).ln());
        }
        for effort in Effort::ALL {
            let preset = &logs[&format!("{effort:?}")];
            for cpu_used in CPU_USED {
                let aom = &logs[&format!("aom{cpu_used}")];
                let sum: f64 = preset.iter().map(|(encode, t)| t - aom[encode]).sum();
                let n = preset.len();
                let ratio = (sum / n as f64).exp();
                println!("{},{effort:?},{cpu_used},{n},{ratio:.3}", run + 1);
            }
        }
    }
}

fn rates(path: &str) {
    let mut points: BTreeMap<(String, String), [Vec<RdPoint>; 2]> = BTreeMap::new();
    for row in read_rows(path) {
        let curves = points.entry((row[5].clone(), row[0].clone())).or_default();
        for (curve, score) in curves.iter_mut().zip([&row[7], &row[8]]) {
            curve.push(RdPoint::new(number(&row[6]), number(score)));
        }
    }
    let images: BTreeSet<String> = points.keys().map(|k| k.1.clone()).collect();
    println!("effort,cpu_used,metric,images,bd_rate_pct");
    for effort in Effort::ALL {
        for cpu_used in CPU_USED {
            for (m, metric) in METRICS.iter().enumerate() {
                let curve = |setting: String, image: &String| {
                    RdCurve::new(points[&(setting, image.clone())][m].iter().copied())
                };
                let percents: Vec<f64> = images
                    .iter()
                    .map(|image| {
                        let anchor = curve(format!("aom{cpu_used}"), image);
                        let test = curve(format!("{effort:?}"), image);
                        bd_rate(&anchor, &test).expect("comparable curves").percent
                    })
                    .collect();
                let mean = percents.iter().sum::<f64>() / percents.len() as f64;
                println!(
                    "{effort:?},{cpu_used},{metric},{},{mean:.2}",
                    percents.len()
                );
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["measure", ref rest @ ..] => measure(rest),
        ["times", ref runs @ ..] if !runs.is_empty() => times(runs),
        ["rates", run] => rates(run),
        _ => panic!("usage: measure | times | rates (see the source)"),
    }
}

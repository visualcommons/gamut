//! `gamut convert` — decode an image and re-encode it with a gamut codec.

mod carry;
mod webp;

use std::io::Write;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use clap::{Args, ValueEnum};
use gamut::avif::{AlphaMode, AvifEncodeReport, AvifEncoder, Effort as AvifEffort};
use gamut::capability::Format as MetadataFormat;
use gamut::color::{BitDepth, ChromaSubsampling, MatrixCoefficients};
use gamut::core::{Dimensions, EncodeImage, ImageRef, Rgb8, Rgba8};
use gamut::jpeg::{ChromaSubsampling as JpegChroma, JpegEncoder, Process, ProgressiveScript};
use gamut::jxl::{
    Container as JxlContainer, Distance as JxlDistance, Effort as JxlEffort, JxlEncoder,
    ModularMode as JxlModularMode, Orientation as JxlOrientation, PureJxlEncoder,
};
use gamut::metadata::{EncodedMetadata, MetadataSink};
use gamut::png::{Effort as PngEffort, PngEncoder, PngMetadata};
use gamut::tiff::{Compression as TiffCompression, TiffEncoder};
use gamut::webp::{WebpEncoder, WebpMode};

use self::carry::{Samples, carry, report_tiff_notices, utf8_xmp};
use self::webp::WebpArgs;
use crate::error::CliError;
use crate::input::{
    Interleaved, NativeImage, STDIO, decode_bytes, decode_native, read_input, read_metadata,
};

/// Arguments for `gamut convert`.
#[derive(Args)]
pub(crate) struct ConvertArgs {
    /// Input images (PNG, JPEG, PPM/P6, WebP, or JPEG XL), or `-` for standard input. Without
    /// `-o`, the last of two or more paths is the output, as with `cp`: `gamut convert in.png
    /// out.avif` converts one file, `gamut convert a.png b.png outdir` converts two into a
    /// directory. A lone input with no output is written beside itself, named for the format.
    #[arg(required = true, value_name = "PATH")]
    paths: Vec<PathBuf>,
    /// Output file, directory, or `-` for standard output. With several inputs it is a directory
    /// (created if missing) receiving each input's file name with the format's extension; with one
    /// input it is a directory if one exists there, and otherwise the output file.
    #[arg(short, long, value_name = "PATH")]
    output: Option<PathBuf>,
    /// Output format. Defaults to the output file's extension when there is a single output file,
    /// and to AVIF otherwise (a directory, standard output, or beside the input).
    #[arg(long, value_enum)]
    format: Option<OutputFormat>,
    /// Replace output files that already exist. Without it, an existing output is left alone and
    /// counted as a failed conversion.
    #[arg(short = 'f', long)]
    overwrite: bool,
    /// Do not print the per-file summary lines. Errors are still reported on stderr.
    #[arg(short, long)]
    quiet: bool,
    /// Deprecated: use `--avif-lossy`. Any nonzero value selects lossy AVIF at `--quality`, exactly
    /// as `--avif-lossy` does, and prints a deprecation warning; `0` changes nothing.
    #[arg(long, default_value_t = 0)]
    qindex: u8,
    /// Encode lossy (WebP VP8 intra) instead of lossless. For AVIF, select lossy with
    /// `--avif-lossy`.
    #[arg(long)]
    lossy: bool,
    /// Encode lossy AVIF at `--quality` instead of the lossless default. Ignored for other output
    /// formats.
    #[arg(long)]
    avif_lossy: bool,
    /// AVIF encoder speed, 0 (the full search) to 3 (the fastest): `gamut-av1`'s effort presets
    /// thorough, balanced (1, the default), fast and fastest. A time control, not a size one — a
    /// faster preset can come out smaller or larger. Only lossy AVIF is searched; lossless codes
    /// the same bytes at every speed. Ignored for other output formats.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(0..=3))]
    avif_speed: u8,
    /// Most threads one AVIF encode may use; `0` means every available core. The output is the
    /// same at every count. Several inputs already convert in parallel, one per core, so each of
    /// them multiplies this. A still is coded one thread per tile, so without
    /// `--avif-auto-tiling` (one tile) only an image's colour and alpha run side by side. Ignored
    /// for other output formats.
    #[arg(long, default_value_t = 1)]
    avif_threads: usize,
    /// Split each AVIF still into tiles by its size, as libavif's `autoTiling` does: one tile per
    /// started 512×512 pixels, at most eight. Tiles let `--avif-threads` code a still in parallel,
    /// at some cost in size; the output does not depend on the thread count. Ignored for other
    /// output formats.
    #[arg(long)]
    avif_auto_tiling: bool,
    /// Lossy quality of the AVIF alpha channel, 0–100, independent of the colour's `--quality`
    /// (which it follows when omitted). Ignored by lossless AVIF, by input without alpha, and for
    /// other output formats.
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
    avif_alpha_quality: Option<u8>,
    /// Replace the colour hidden under transparent pixels with a bleed of the visible edge before
    /// a lossy AVIF encode, so no bits are spent on colour nobody sees. The displayed image does
    /// not change. Ignored by lossless AVIF, by input without alpha, and for other output formats.
    #[arg(long)]
    avif_clean_alpha: bool,
    /// AVIF colour matrix for lossy encoding: `identity` (RGB planes, forces 4:4:4), `bt601`,
    /// `bt709` (the default) or `bt2020`. Lossless AVIF always uses `identity`. Ignored for other
    /// output formats.
    #[arg(long = "avif-matrix", value_enum)]
    avif_matrix: Option<AvifMatrix>,
    /// AVIF coded bit depth: `8`, `10` or `12`. Defaults to the input's own — 8 for an 8-bit
    /// input, 12 for a 16-bit one; `8` is refused for a 16-bit input. An 8-bit input coded at 10
    /// or 12 bits stays exact under lossless and rounds less under lossy. Ignored for other output
    /// formats.
    #[arg(long = "avif-depth", value_enum)]
    avif_depth: Option<AvifDepth>,
    /// AVIF chroma subsampling for lossy colour: `444` (none), `422`, or `420` (the default).
    /// Lossless AVIF and the `identity` matrix always keep 4:4:4. Applies to input with alpha
    /// too, whose alpha plane keeps full resolution. Ignored for other output formats.
    #[arg(long = "avif-chroma", value_enum)]
    avif_chroma: Option<AvifChroma>,
    /// Lossy quality, 0–100 (higher is better but larger). Used with WebP `--lossy`, lossy AVIF,
    /// and JPEG (which is always lossy).
    #[arg(long, default_value_t = 75)]
    quality: u8,
    #[command(flatten)]
    webp: WebpArgs,
    /// JPEG chroma subsampling for colour input: `444` (none), `422` (halve horizontally), `420`
    /// (halve both, the default), or `440` (halve vertically). Ignored for other output formats and
    /// for grayscale.
    #[arg(long = "jpeg-subsampling", value_enum, default_value = "420")]
    jpeg_subsampling: JpegSubsampling,
    /// JPEG restart interval in MCUs: insert an RSTn marker every N MCUs so a decoder can resync
    /// (`0`, the default, disables restarts). Ignored for other output formats.
    #[arg(long = "jpeg-restart-interval", default_value_t = 0)]
    jpeg_restart_interval: u16,
    /// Encode JPEG output progressively (SOF2, spectral-band scans with successive approximation)
    /// instead of baseline sequential. Ignored for other output formats.
    #[arg(long = "jpeg-progressive")]
    jpeg_progressive: bool,
    /// Compress TIFF output with PackBits run-length encoding instead of storing it uncompressed.
    #[arg(long)]
    packbits: bool,
    /// PNG encoder effort, 0 (fastest) to 3 (smallest): one rung of `gamut-png`'s ladder, setting
    /// the five knobs that trade encoding time for output size (compression level, DEFLATE
    /// refinement passes, filter strategy, optimal-parse span, and lossless colour-type
    /// reduction). 0 is greedy matching on one fixed filter; 1 is the library default; 2, the
    /// default here, adds the optimal parse and lossless reduction; 3 adds the whole-image filter
    /// search, about six times slower than 2 for a few percent. Ignored for other output formats.
    #[arg(long, default_value_t = PNG_EFFORT_DEFAULT,
        value_parser = clap::value_parser!(u8).range(0..=i64::from(PNG_EFFORT_MAX)))]
    png_effort: u8,
    /// PNG DEFLATE optimal-parse refinement passes, overriding the one knob `--png-effort` chose
    /// for it (0 = lazy parse only; zopfli's default budget is 15). Only the best compression
    /// level consults it, so it does nothing under `--png-effort 0` or `1`. Omitting it keeps the
    /// rung's own budget. Ignored for other output formats.
    #[arg(long)]
    png_refinement_passes: Option<u8>,
    /// JPEG XL Butteraugli distance for lossy encoding (~1.0 = visually lossless, up to 25.0).
    /// Supplying it selects lossy JXL; omitting it keeps the lossless default. Ignored for other
    /// output formats.
    #[arg(long)]
    jxl_distance: Option<f32>,
    /// JPEG XL encoder effort, 1 (fastest) to 10 (densest); libjxl's default is 7. Ignored for
    /// other output formats.
    #[arg(long, default_value_t = 7, value_parser = clap::value_parser!(u8).range(1..=10))]
    jxl_effort: u8,
    /// JPEG XL coding tool: `auto` (the default) lets libjxl choose, `vardct` forces the DCT path,
    /// `modular` forces the modular path. `vardct` is rejected for lossless JPEG XL (which is always
    /// modular). Ignored for other output formats.
    #[arg(long = "jxl-modular", value_enum, default_value = "auto")]
    jxl_modular: JxlModular,
    /// JPEG XL encoder. `pure` is written in Rust and codes lossless images only, at one speed
    /// (`--jxl-effort` does nothing). With it, `--jxl-distance`, `--jxl-container` or an ICC
    /// profile carried from the input still goes to `libjxl`, with a warning. Ignored for other
    /// output formats.
    #[arg(long, value_enum, default_value = "libjxl")]
    jxl_encoder: JxlEncoderChoice,
    /// Always emit JPEG XL in the ISO BMFF (`.jxl` box) container, which also carries the input's
    /// Exif and XMP. By default only an image or ICC profile too large for a bare codestream gets
    /// the container. Ignored for other output formats.
    #[arg(long)]
    jxl_container: bool,
    /// Drop the input's metadata instead of carrying it into the output. By default the Exif,
    /// XMP packet and ICC profile of a PNG, JPEG, WebP or JPEG XL input are carried into every
    /// output that can hold them; a stripped file is smaller, an unstripped one is
    /// colour-accurate, so the default is the one that loses nothing. The Exif claims a
    /// conversion can make false are rewritten to match the output: `Orientation` (1 when the
    /// decoder already oriented the pixels, as JPEG XL's does), `PixelXDimension` /
    /// `PixelYDimension` (the output's size) and `ColorSpace` (sRGB when the pixels were decoded
    /// into sRGB, uncalibrated when their ICC profile is not carried). A PNG input re-encoded to
    /// PNG also keeps its text annotations and colour chunks. Anything that is not carried — a
    /// block the output cannot hold, an ICC profile that cannot describe the output's samples
    /// (a grey profile on colour output), the C2PA manifest store (signed over the bytes of the
    /// file it was made for, so never carried) — and anything carried in a shape the PNG
    /// specification does not endorse is reported on stderr rather than passed over in silence.
    #[arg(long)]
    strip_metadata: bool,
}

/// Output container/codec for `gamut convert`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum OutputFormat {
    /// AVIF — lossless or lossy intra via `--avif-lossy`; keeps the input's alpha and grey, and
    /// codes a 16-bit input at 12 bits.
    Avif,
    /// WebP — lossless (VP8L) or lossy (VP8, with `--lossy`); transparency is preserved.
    Webp,
    /// TIFF (8-bit RGB; uncompressed, or PackBits with `--packbits`).
    Tiff,
    /// PNG — lossless; transparency preserved, with automatic lossless colour-type reduction at
    /// the default `--png-effort`.
    Png,
    /// JPEG XL — lossless by default, or lossy at `--jxl-distance`; transparency preserved.
    Jxl,
    /// JPEG (JPEG-1 baseline) — always lossy at `--quality`, YCbCr with `--jpeg-subsampling`.
    Jpeg,
}

/// Chroma subsampling for JPEG YCbCr output.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum JpegSubsampling {
    /// 4:4:4 — no chroma subsampling (full-resolution Cb/Cr).
    #[value(name = "444")]
    S444,
    /// 4:2:2 — halve chroma horizontally.
    #[value(name = "422")]
    S422,
    /// 4:2:0 — halve chroma both horizontally and vertically.
    #[value(name = "420")]
    S420,
    /// 4:4:0 — halve chroma vertically.
    #[value(name = "440")]
    S440,
}

/// CICP matrix for lossy AVIF output — the four [`MatrixCoefficients`] the AVIF encoder codes.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum AvifMatrix {
    /// Identity: the R'G'B' samples as GBR planes, no luma–chroma decorrelation; forces 4:4:4.
    Identity,
    /// BT.601 YCbCr.
    Bt601,
    /// BT.709 YCbCr; the lossy default.
    Bt709,
    /// BT.2020 non-constant-luminance YCbCr.
    Bt2020,
}

impl AvifMatrix {
    /// Maps the CLI choice onto the codec's [`MatrixCoefficients`].
    fn to_codec(self) -> MatrixCoefficients {
        match self {
            AvifMatrix::Identity => MatrixCoefficients::Identity,
            AvifMatrix::Bt601 => MatrixCoefficients::Bt601,
            AvifMatrix::Bt709 => MatrixCoefficients::Bt709,
            AvifMatrix::Bt2020 => MatrixCoefficients::Bt2020Ncl,
        }
    }
}

/// Coded bit depth for AVIF output — the three depths AV1 codes (§6.4.1).
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum AvifDepth {
    /// 8 bits; 8-bit input only.
    #[value(name = "8")]
    D8,
    /// 10 bits.
    #[value(name = "10")]
    D10,
    /// 12 bits.
    #[value(name = "12")]
    D12,
}

impl AvifDepth {
    /// Maps the CLI choice onto the codec's [`BitDepth`].
    fn to_codec(self) -> BitDepth {
        match self {
            AvifDepth::D8 => BitDepth::Eight,
            AvifDepth::D10 => BitDepth::Ten,
            AvifDepth::D12 => BitDepth::Twelve,
        }
    }
}

/// Chroma subsampling for lossy AVIF output.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum AvifChroma {
    /// 4:4:4 — full-resolution chroma (AV1 Profile 1).
    #[value(name = "444")]
    S444,
    /// 4:2:2 — chroma halved horizontally (AV1 Profile 2).
    #[value(name = "422")]
    S422,
    /// 4:2:0 — chroma halved both ways (AV1 Main profile); the lossy default.
    #[value(name = "420")]
    S420,
}

impl AvifChroma {
    /// Maps the CLI choice onto the codec's [`ChromaSubsampling`].
    fn to_codec(self) -> ChromaSubsampling {
        match self {
            AvifChroma::S444 => ChromaSubsampling::Cs444,
            AvifChroma::S422 => ChromaSubsampling::Cs422,
            AvifChroma::S420 => ChromaSubsampling::Cs420,
        }
    }
}

/// Coding-tool selection for JPEG XL output.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum JxlModular {
    /// Let libjxl choose between VarDCT and modular; the default.
    Auto,
    /// Force the VarDCT path (photographic material); invalid for lossless output.
    Vardct,
    /// Force the modular path (what lossless output already uses).
    Modular,
}

/// The implementation that encodes JPEG XL output.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum JxlEncoderChoice {
    /// The reference encoder, libjxl; the default.
    Libjxl,
    /// The pure-Rust lossless encoder.
    Pure,
}

/// The highest `--png-effort`: the top level of `gamut_png::Effort`'s ladder.
///
/// The flag carries the codec's own ladder level, as `--webp-effort` and `--jxl-effort` carry
/// theirs, so this bound is the one fact the command line restates about the ladder;
/// `the_png_effort_range_is_exactly_the_codec_ladder` holds it to the codec.
const PNG_EFFORT_MAX: u8 = 3;

/// The default `--png-effort`: `gamut_png::Effort::Small`, which is what this command has always
/// encoded with.
const PNG_EFFORT_DEFAULT: u8 = 2;

/// Resolves a `--png-effort` level onto the codec's [`PngEffort`] rung through the codec's
/// own [`PngEffort::from_level`], rather than re-deciding the mapping here.
fn png_effort(level: u8) -> PngEffort {
    // clap admits only `0..=PNG_EFFORT_MAX`, and `the_png_effort_range_is_exactly_the_codec_ladder`
    // pins every one of those as a level the codec admits, so the fallback is unreachable; it
    // exists because this is a CLI and a panic is not an error report.
    PngEffort::from_level(level).unwrap_or_default()
}

impl JpegSubsampling {
    /// Maps the CLI choice onto the codec's [`JpegChroma`] enum.
    fn to_codec(self) -> JpegChroma {
        match self {
            JpegSubsampling::S444 => JpegChroma::Cs444,
            JpegSubsampling::S422 => JpegChroma::Cs422,
            JpegSubsampling::S420 => JpegChroma::Cs420,
            JpegSubsampling::S440 => JpegChroma::Cs440,
        }
    }
}

impl JxlModular {
    /// Maps the CLI choice onto the codec's [`JxlModularMode`] enum.
    fn to_codec(self) -> JxlModularMode {
        match self {
            JxlModular::Auto => JxlModularMode::Auto,
            JxlModular::Vardct => JxlModularMode::VarDct,
            JxlModular::Modular => JxlModularMode::Modular,
        }
    }
}

impl OutputFormat {
    /// The extensions `convert` reads as this format besides [`extension`](Self::extension).
    fn aliases(self) -> &'static [&'static str] {
        match self {
            OutputFormat::Tiff => &["tif"],
            OutputFormat::Jpeg => &["jpeg"],
            OutputFormat::Avif | OutputFormat::Webp | OutputFormat::Png | OutputFormat::Jxl => &[],
        }
    }

    /// Every output extension `convert` reads, for the message refusing any other:
    /// `'avif', …, 'jpg'/'jpeg'`, each format's own extension first and its aliases after a `/`.
    pub(crate) fn supported_extensions() -> String {
        Self::value_variants()
            .iter()
            .map(|format| {
                std::iter::once(format.extension())
                    .chain(format.aliases().iter().copied())
                    .map(|ext| format!("'{ext}'"))
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The file extension an output of this format is given when `convert` names it.
    fn extension(self) -> &'static str {
        match self {
            OutputFormat::Avif => "avif",
            OutputFormat::Webp => "webp",
            OutputFormat::Tiff => "tiff",
            OutputFormat::Png => "png",
            OutputFormat::Jxl => "jxl",
            OutputFormat::Jpeg => "jpg",
        }
    }

    /// The format's name, as the metadata warnings print it.
    fn name(self) -> &'static str {
        match self {
            OutputFormat::Avif => "AVIF",
            OutputFormat::Webp => "WebP",
            OutputFormat::Tiff => "TIFF",
            OutputFormat::Png => "PNG",
            OutputFormat::Jxl => "JPEG XL",
            OutputFormat::Jpeg => "JPEG",
        }
    }

    /// The format as `gamut::capability` table names it, which decides what metadata an
    /// output of this format can hold.
    fn container(self) -> MetadataFormat {
        match self {
            OutputFormat::Avif => MetadataFormat::Avif,
            OutputFormat::Webp => MetadataFormat::WebP,
            OutputFormat::Tiff => MetadataFormat::Tiff,
            OutputFormat::Png => MetadataFormat::Png,
            OutputFormat::Jxl => MetadataFormat::Jxl,
            OutputFormat::Jpeg => MetadataFormat::Jpeg,
        }
    }
}

/// One conversion: where its input comes from, where its output goes, and in what format.
#[derive(Debug, PartialEq, Eq)]
struct Job {
    /// The input file, or [`STDIO`] for standard input.
    input: PathBuf,
    /// The output file, or [`STDIO`] for standard output.
    output: PathBuf,
    /// The format the output is encoded in.
    format: OutputFormat,
}

/// Every conversion one `convert` invocation asks for, decided before any of them runs.
#[derive(Debug, PartialEq, Eq)]
struct Plan {
    /// The conversions, in the order the inputs were given.
    jobs: Vec<Job>,
    /// The output directory to create before the conversions run, when there is one.
    directory: Option<PathBuf>,
}

/// What one successful conversion produced, for its summary line.
struct Encoded {
    /// The encoded file.
    bytes: Vec<u8>,
    /// The size of the decoded samples the encoder was given.
    raw_len: usize,
    /// The image's dimensions.
    dims: Dimensions,
    /// How an AVIF output splits between its codestreams and its container; `None` for every
    /// other format.
    avif: Option<AvifEncodeReport>,
}

/// Runs the `convert` command: decode each input, encode it, and report the result.
///
/// A single conversion fails with its own error. Several run in parallel, one worker per
/// available core; each failure is reported on stderr as it happens, and the command then fails
/// with [`CliError::BatchFailed`] when any did.
pub(crate) fn run(args: &ConvertArgs) -> Result<(), CliError> {
    if args.qindex != 0 {
        tracing::warn!("--qindex is deprecated; use --avif-lossy");
    }
    let plan = plan(args)?;
    if let Some(directory) = &plan.directory {
        std::fs::create_dir_all(directory).map_err(|source| CliError::Io {
            path: directory.clone(),
            source,
        })?;
    }
    if let [job] = plan.jobs.as_slice() {
        let encoded = convert_one(args, job)?;
        report(args, job, &encoded);
        return Ok(());
    }

    let next = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism()
        .map_or(1, NonZeroUsize::get)
        .min(plan.jobs.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                while let Some(job) = plan.jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    match convert_one(args, job) {
                        Ok(encoded) => report(args, job, &encoded),
                        Err(err) => {
                            eprintln!("error: {}: {err}", job.input.display());
                            failed.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            });
        }
    });

    match failed.into_inner() {
        0 => Ok(()),
        failed => Err(CliError::BatchFailed {
            failed,
            total: plan.jobs.len(),
        }),
    }
}

/// Decides every conversion `args` asks for, refusing an invocation that cannot be carried out as
/// a whole — standard input or output shared between several files, two inputs that would write
/// the same output, or an output that is its own input — before anything is written.
fn plan(args: &ConvertArgs) -> Result<Plan, CliError> {
    let stdio = Path::new(STDIO);
    let (inputs, destination) = match (&args.output, args.paths.split_last()) {
        (Some(output), _) => (args.paths.as_slice(), Some(output.as_path())),
        (None, Some((last, rest))) if !rest.is_empty() => (rest, Some(last.as_path())),
        (None, _) => (args.paths.as_slice(), None),
    };
    if inputs.len() > 1 && inputs.iter().any(|input| input == stdio) {
        return Err(CliError::Usage(
            "`-` (standard input) must be the only input".to_string(),
        ));
    }
    let default_format = args.format.unwrap_or(OutputFormat::Avif);

    let mut plan = Plan {
        jobs: Vec::with_capacity(inputs.len()),
        directory: None,
    };
    match destination {
        None => {
            let input = &inputs[0];
            let output = if input == stdio {
                PathBuf::from(STDIO)
            } else {
                input.with_extension(default_format.extension())
            };
            plan.jobs.push(Job {
                input: input.clone(),
                output,
                format: default_format,
            });
        }
        Some(output) if output == stdio => {
            if inputs.len() > 1 {
                return Err(CliError::Usage(
                    "`-` (standard output) takes exactly one input".to_string(),
                ));
            }
            plan.jobs.push(Job {
                input: inputs[0].clone(),
                output: output.to_path_buf(),
                format: default_format,
            });
        }
        Some(directory) if inputs.len() > 1 || directory.is_dir() => {
            for input in inputs {
                plan.jobs.push(Job {
                    input: input.clone(),
                    output: output_in(directory, input, default_format)?,
                    format: default_format,
                });
            }
            plan.directory = Some(directory.to_path_buf());
        }
        Some(output) => plan.jobs.push(Job {
            input: inputs[0].clone(),
            output: output.to_path_buf(),
            format: match args.format {
                Some(format) => format,
                None => format_of(output)?,
            },
        }),
    }

    for (i, job) in plan.jobs.iter().enumerate() {
        if job.output == job.input && job.input != stdio {
            return Err(CliError::Usage(format!(
                "{} would be written over its own input",
                job.output.display()
            )));
        }
        if let Some(earlier) = plan.jobs[..i].iter().find(|e| e.output == job.output) {
            return Err(CliError::Usage(format!(
                "{} and {} would both be written to {}",
                earlier.input.display(),
                job.input.display(),
                job.output.display()
            )));
        }
    }
    Ok(plan)
}

/// The output `input` gets in `directory`: its file name with the extension replaced by
/// `format`'s (`photo.v2.png` becomes `photo.v2.avif`). Standard input has no name to give it, so
/// it is refused there.
fn output_in(directory: &Path, input: &Path, format: OutputFormat) -> Result<PathBuf, CliError> {
    let name = input
        .file_name()
        .filter(|_| input != Path::new(STDIO))
        .ok_or_else(|| {
            CliError::Usage(format!(
                "{} has no file name to give its output in {}; name the output file instead",
                input.display(),
                directory.display()
            ))
        })?;
    Ok(directory.join(name).with_extension(format.extension()))
}

/// Runs one conversion: read and decode the input, encode it, and write the output.
///
/// An existing output file is left alone unless `--overwrite` was given; it is checked before the
/// work starts, and again when the file is created, so a file that appears meanwhile is not
/// clobbered either.
fn convert_one(args: &ConvertArgs, job: &Job) -> Result<Encoded, CliError> {
    let to_stdout = job.output == Path::new(STDIO);
    if !to_stdout && !args.overwrite && job.output.exists() {
        return Err(CliError::OutputExists {
            path: job.output.clone(),
        });
    }
    let bytes = read_input(&job.input)?;
    let encoded = encode(args, job.format, &job.input, &bytes)?;
    tracing::info!(
        bytes = encoded.bytes.len(),
        lossy = args.lossy,
        "encoded output"
    );

    let io_error = |source| CliError::Io {
        path: job.output.clone(),
        source,
    };
    if to_stdout {
        let mut stdout = std::io::stdout().lock();
        stdout.write_all(&encoded.bytes).map_err(io_error)?;
        stdout.flush().map_err(io_error)?;
    } else {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .create_new(!args.overwrite)
            .open(&job.output)
            .map_err(|source| match source.kind() {
                std::io::ErrorKind::AlreadyExists => CliError::OutputExists {
                    path: job.output.clone(),
                },
                _ => io_error(source),
            })?;
        file.write_all(&encoded.bytes).map_err(io_error)?;
    }
    Ok(encoded)
}

/// Prints the summary line for one finished conversion, unless `--quiet`: to stdout, or to stderr
/// when stdout carries the image itself.
fn report(args: &ConvertArgs, job: &Job, encoded: &Encoded) {
    if args.quiet {
        return;
    }
    let len = encoded.bytes.len();
    let ratio = if len == 0 {
        0.0
    } else {
        encoded.raw_len as f64 / len as f64
    };
    let breakdown = encoded.avif.as_ref().map_or_else(String::new, |avif| {
        format!(
            "; colour {} + alpha {} + container {} bytes",
            avif.color_bytes,
            avif.alpha_bytes,
            len.saturating_sub(avif.color_bytes + avif.alpha_bytes)
        )
    });
    let line = format!(
        "wrote {} ({}x{}, {len} bytes, {ratio:.2}x vs raw RGB{breakdown})",
        if job.output == Path::new(STDIO) {
            "<stdout>".into()
        } else {
            job.output.display().to_string()
        },
        encoded.dims.width(),
        encoded.dims.height(),
    );
    if job.output == Path::new(STDIO) {
        eprintln!("{line}");
    } else {
        println!("{line}");
    }
}

/// Decodes `bytes` (read from `input`, which only labels errors) and encodes it as `format`.
fn encode(
    args: &ConvertArgs,
    format: OutputFormat,
    input: &Path,
    bytes: &[u8],
) -> Result<Encoded, CliError> {
    let mut out = Vec::new();
    let mut avif = None;
    // Read without touching the pixels, which decode separately below; every output maps it
    // through `carry` once its samples and size are known (issue #570).
    let metadata = (!args.strip_metadata).then(|| read_metadata(bytes));
    let carry_into = |samples, dims| {
        metadata
            .as_ref()
            .map(|metadata| carry(metadata, format, samples, dims))
            .unwrap_or_default()
    };
    let (raw_len, dims) = match format {
        OutputFormat::Avif => {
            // The input's own layout, so alpha and 16-bit precision reach the encoder (issue
            // #663); a 16-bit input codes at the encoder's default depth, 12 bits.
            let image = decode_native(input, bytes)?;
            let dims = image.dimensions();
            tracing::info!(
                width = dims.width(),
                height = dims.height(),
                bytes = image.byte_len(),
                "decoded input"
            );
            let samples = match image {
                NativeImage::Gray8(_) => Samples::Grey,
                _ => Samples::Colour,
            };
            let carried = carry_into(Some(samples), dims);
            if carried
                .orientation
                .is_some_and(|orientation| orientation != 1)
            {
                tracing::warn!(
                    "input metadata carried with a caveat — the Exif Orientation is kept, but the \
                     AVIF output signals no orientation of its own (no `irot`/`imir`), so a reader \
                     that orients by the container shows the stored pixels unrotated"
                );
            }
            let mut encoder = avif_encoder(args);
            if let Some(icc) = &carried.icc {
                encoder = encoder.with_icc_profile(icc);
            }
            if let Some(exif) = &carried.exif {
                encoder = encoder.with_exif(exif);
            }
            if let Some(xmp) = &carried.xmp {
                encoder = encoder.with_xmp(xmp);
            }
            // The report splits the file into its colour and alpha codestreams and the container
            // around them, for the summary line's size breakdown.
            let report = match &image {
                NativeImage::Gray8(img) => encoder.encode_with_report(img.as_ref(), &mut out)?,
                NativeImage::Rgb8(img) => encoder.encode_with_report(img.as_ref(), &mut out)?,
                NativeImage::Rgba8(img) => encoder.encode_with_report(img.as_ref(), &mut out)?,
                NativeImage::Rgb16(img) => encoder.encode_with_report(img.as_ref(), &mut out)?,
                NativeImage::Rgba16(img) => encoder.encode_with_report(img.as_ref(), &mut out)?,
            };
            avif = Some(report);
            (image.byte_len(), dims)
        }
        OutputFormat::Webp => {
            // RGBA so transparency survives; `encode_rgba8` emits a simple file when fully opaque.
            let (rgba, dims) = decode_bytes(input, bytes, Interleaved::Rgba8)?;
            tracing::info!(
                width = dims.width(),
                height = dims.height(),
                bytes = rgba.len(),
                "decoded input"
            );
            let config = args.webp.config(args.lossy, args.quality);
            let reads = if config.mode == WebpMode::Lossy {
                "lossless"
            } else {
                "lossy"
            };
            for flag in args.webp.ignored(config.mode) {
                tracing::warn!("{flag} applies to {reads} WebP only; ignoring");
            }
            let mut encoder = WebpEncoder::from_config(config);
            let carried = carry_into(Some(Samples::Colour), dims);
            if let Some(icc) = &carried.icc {
                encoder = encoder.with_icc_profile(icc);
            }
            if let Some(exif) = &carried.exif {
                encoder = encoder.with_exif(exif);
            }
            if let Some(xmp) = &carried.xmp {
                encoder = encoder.with_xmp(xmp);
            }
            encoder.encode_image(ImageRef::<Rgba8>::new(&rgba, dims)?, &mut out)?;
            (rgba.len(), dims)
        }
        OutputFormat::Tiff => {
            let (rgb, dims) = decode_bytes(input, bytes, Interleaved::Rgb8)?;
            tracing::info!(
                width = dims.width(),
                height = dims.height(),
                bytes = rgb.len(),
                "decoded input"
            );
            let compression = if args.packbits {
                TiffCompression::PackBits
            } else {
                TiffCompression::None
            };
            // The Exif `Orientation` is carried as a tag of the TIFF's own IFD 0, so a TIFF output
            // needs no orientation handling of its own.
            let carried = carry_into(Some(Samples::Colour), dims);
            let bare = TiffEncoder::new().with_compression(compression);
            let mut blocks = EncodedMetadata::default();
            blocks.exif = carried.exif;
            blocks.xmp = carried.xmp;
            blocks.icc = carried.icc;
            blocks.iptc_iim = carried.iptc_iim;
            let attached = blocks != EncodedMetadata::default();
            let image = ImageRef::<Rgb8>::new(&rgb, dims)?;
            // What a TIFF cannot hold of the Exif — a thumbnail, a 0th-IFD field its IFD 0 holds as
            // the encoder's own — the encoder leaves behind and names; what it still refuses (a
            // sub-IFD its own reader could not hand back) must not fail a conversion whose pixels
            // are fine, as on the JPEG path: say so, and encode without it.
            let encoded = bare
                .clone()
                .with_encoded_metadata(&blocks)
                .and_then(|encoder| {
                    report_tiff_notices(&encoder.metadata_notices());
                    encoder.encode_image(image, &mut out)
                });
            if let Err(err) = encoded {
                if !attached {
                    return Err(err.into());
                }
                tracing::warn!("input metadata not carried — the TIFF encoder refused it: {err}");
                out.clear();
                bare.encode_image(image, &mut out)?;
            }
            (rgb.len(), dims)
        }
        OutputFormat::Png => {
            // RGBA so transparency survives; auto-reduce drops it (and chooses grey/palette) when
            // that is lossless.
            let (rgba, dims) = decode_bytes(input, bytes, Interleaved::Rgba8)?;
            tracing::info!(
                width = dims.width(),
                height = dims.height(),
                bytes = rgba.len(),
                "decoded input"
            );
            // The rung sets every size/time knob; `--png-refinement-passes` still overrides the
            // one it names, so it must be applied after.
            let mut encoder = PngEncoder::new().with_effort(png_effort(args.png_effort));
            if let Some(passes) = args.png_refinement_passes {
                encoder = encoder.with_deflate_passes(passes);
            }
            // A PNG input keeps every chunk it carries (issue #483), with its Exif rewritten; its
            // ICC profile is the file's own, so it needs no check against the samples here.
            // Any other input carries only what has a `gamut-metadata` block (issue #570).
            let png_input = metadata.as_ref().and_then(|m| m.png.as_ref());
            let samples = if png_input.is_some() {
                None
            } else {
                Some(Samples::Colour)
            };
            let mut carried = carry_into(samples, dims);
            if let Some(png) = png_input {
                tracing::info!(
                    texts = png.texts.len(),
                    exif = carried.exif.is_some(),
                    icc = png.icc_profile.is_some(),
                    xmp = png.xmp().is_some(),
                    "carrying input metadata"
                );
                let mut png: PngMetadata = png.clone();
                png.exif = carried.exif.take();
                // `carry` has already reported the store, which is never carried.
                png.c2pa = None;
                encoder = encoder.with_png_metadata(&png);
            } else {
                if let Some(exif) = &carried.exif {
                    encoder = encoder.with_exif(exif);
                }
                if let Some(icc) = &carried.icc {
                    encoder = encoder.with_icc_profile(icc);
                }
                // `utf8_xmp` has already refused, with its warning, the one packet `with_xmp`
                // would: one that is not UTF-8.
                if let Some(xmp) = carried.xmp.as_deref().and_then(utf8_xmp) {
                    encoder = encoder.with_xmp(xmp.as_bytes())?;
                }
            }
            // Say what could not come along, and what came along with a caveat. Silent loss is
            // the defect this path exists to remove, and a payload the spec forbids carrying is
            // still a payload the caller had.
            for notice in encoder.metadata_notices() {
                if notice.carried() {
                    tracing::warn!("input metadata carried with a caveat — {notice}");
                } else {
                    tracing::warn!("input metadata not carried — {notice}");
                }
            }
            encoder.encode_image(ImageRef::<Rgba8>::new(&rgba, dims)?, &mut out)?;
            (rgba.len(), dims)
        }
        OutputFormat::Jxl => {
            // RGBA so transparency survives, matching the PNG/WebP paths.
            let (rgba, dims) = decode_bytes(input, bytes, Interleaved::Rgba8)?;
            tracing::info!(
                width = dims.width(),
                height = dims.height(),
                bytes = rgba.len(),
                "decoded input"
            );
            // A `--jxl-distance` selects lossy; `Distance::new` validates the range and surfaces an
            // out-of-range value as the codec's `InvalidInput` through `CliError::Codec`.
            let mut encoder = match args.jxl_distance {
                Some(distance) => JxlEncoder::lossy(JxlDistance::new(distance)?),
                None => JxlEncoder::lossless(),
            };
            let carried = carry_into(Some(Samples::Colour), dims);
            // Orientation and the ICC profile live in the codestream itself, so they are carried
            // in either framing.
            if let Some(orientation) = carried
                .orientation
                .and_then(|value| JxlOrientation::from_exif_value(u8::try_from(value).ok()?))
            {
                encoder = encoder.with_orientation(orientation);
            }
            // The clap `1..=10` range guarantees `from_level` returns `Some`; fall back to the
            // default effort (Squirrel/7) rather than unwrap so the path stays panic-free.
            let effort = JxlEffort::from_level(args.jxl_effort).unwrap_or_default();
            let container = if args.jxl_container {
                JxlContainer::IsoBmff
            } else {
                JxlContainer::Auto
            };
            // `Auto` leaves the coding tool to libjxl; forcing VarDCT on the lossless default is a
            // contradiction the codec reports as `InvalidInput` through `CliError::Codec`.
            encoder = encoder
                .with_effort(effort)
                .with_modular(args.jxl_modular.to_codec())
                .with_container(container);
            let pure = args.jxl_encoder == JxlEncoderChoice::Pure;
            if pure {
                encoder = encoder.with_backend(PureJxlEncoder::new());
            }
            let bare = encoder.clone();
            let mut attached = false;
            if let Some(icc) = carried.icc {
                encoder = encoder.with_icc_profile(&icc);
                attached = true;
            }
            if args.jxl_container {
                if let Some(exif) = &carried.exif {
                    encoder = encoder.with_exif(exif);
                    attached = true;
                }
                if let Some(xmp) = carried.xmp.as_deref().and_then(utf8_xmp) {
                    encoder = encoder.with_xmp(xmp.as_bytes());
                    attached = true;
                }
            } else if carried.exif.is_some() || carried.xmp.is_some() {
                // Exif and XMP are container boxes, so attaching them would select the container.
                // That is the caller's choice to make, so it is not made for them.
                tracing::warn!(
                    "input Exif and XMP not carried — they need the JPEG XL container; \
                     pass --jxl-container to carry them"
                );
            }
            // What the pure encoder does not code goes to libjxl: the flags' part of that stands
            // whatever happens to the metadata below.
            let flags_need_libjxl = args.jxl_distance.is_some() || args.jxl_container;
            let mut used_libjxl = flags_need_libjxl || attached;
            // libjxl refuses an ICC profile it cannot use even where its header parses here.
            // Metadata failing must not fail a conversion whose pixels are fine, as on the JPEG
            // path: say so, and encode without it (the orientation, a header field, stays).
            let image = ImageRef::<Rgba8>::new(&rgba, dims)?;
            if let Err(err) = encoder.encode_image(image, &mut out) {
                if !attached {
                    return Err(err.into());
                }
                tracing::warn!(
                    "input metadata not carried — the JPEG XL encoder refused it: {err}"
                );
                out.clear();
                bare.encode_image(image, &mut out)?;
                used_libjxl = flags_need_libjxl;
            }
            if pure && used_libjxl {
                tracing::warn!(
                    "encoded with libjxl — the pure encoder codes neither lossy images, nor \
                     the JPEG XL container, nor an ICC profile"
                );
            }
            (rgba.len(), dims)
        }
        OutputFormat::Jpeg => {
            // JPEG has no alpha channel, so decode to RGB like the AVIF/TIFF paths; the input
            // pipeline does not distinguish grayscale, so colour is always encoded as YCbCr.
            let (rgb, dims) = decode_bytes(input, bytes, Interleaved::Rgb8)?;
            tracing::info!(
                width = dims.width(),
                height = dims.height(),
                bytes = rgb.len(),
                "decoded input"
            );
            // JPEG-1 is inherently lossy; `--quality` (default 75) drives the quantization tables,
            // `--jpeg-subsampling` (default 4:2:0) the chroma resolution, and `--jpeg-progressive`
            // selects the SOF2 progressive process. A restart interval of 0 disables restarts, so
            // only apply a nonzero one.
            let mut encoder = JpegEncoder::new()
                .with_quality(args.quality)
                .with_subsampling(args.jpeg_subsampling.to_codec())
                .with_process(if args.jpeg_progressive {
                    Process::Progressive(ProgressiveScript::Libjpeg)
                } else {
                    Process::Baseline
                });
            if args.jpeg_restart_interval != 0 {
                encoder = encoder.with_restart_interval(args.jpeg_restart_interval);
            }
            let image = ImageRef::<Rgb8>::new(&rgb, dims)?;
            let carried = carry_into(Some(Samples::Colour), dims);
            let bare = encoder.clone();
            let attached = carried.icc.is_some() || carried.exif.is_some() || carried.xmp.is_some();
            if let Some(icc) = &carried.icc {
                encoder = encoder.with_icc_profile(icc);
            }
            if let Some(exif) = &carried.exif {
                encoder = encoder.with_exif(exif);
            }
            if let Some(xmp) = &carried.xmp {
                encoder = encoder.with_xmp(xmp);
            }
            // A JPEG segment is capped at 64 KiB, so an Exif or XMP payload over its segment's
            // limit is refused by the encode (the encoder owns those limits). Metadata failing
            // must not fail a conversion whose pixels are fine: say so, and encode without it.
            if let Err(err) = encoder.encode_image(image, &mut out) {
                if !attached {
                    return Err(err.into());
                }
                tracing::warn!("input metadata not carried — the JPEG encoder refused it: {err}");
                out.clear();
                bare.encode_image(image, &mut out)?;
            }
            (rgb.len(), dims)
        }
    };
    Ok(Encoded {
        bytes: out,
        raw_len,
        dims,
        avif,
    })
}

/// The thread budget a `--*-threads` flag names: `0` is "every core", the machine's parallelism.
fn thread_count(threads: usize) -> NonZeroUsize {
    NonZeroUsize::new(threads)
        .unwrap_or_else(|| std::thread::available_parallelism().unwrap_or(NonZeroUsize::MIN))
}

/// The AVIF encoder the `--avif-*` flags (and the deprecated `--qindex`) describe, before the
/// input's metadata is attached.
///
/// A flag left unset leaves the encoder's own default in place rather than restating it, so the
/// codec stays the one place a default is decided: the matrix and chroma defaults differ between
/// lossless and lossy, and the depth default between 8- and 16-bit input.
fn avif_encoder(args: &ConvertArgs) -> AvifEncoder {
    // `AvifEncoder` migrated from a raw `base_q_idx` to a lossless()/lossy(quality) model, so
    // `--qindex` survives only as a deprecated spelling of `--avif-lossy`.
    let mut encoder = if args.avif_lossy || args.qindex != 0 {
        AvifEncoder::lossy(args.quality)
    } else {
        AvifEncoder::lossless()
    };
    // `--avif-speed` counts down the search, slowest first, while `Effort::ALL` runs fastest first,
    // so the clap `0..=3` range is the index range of that list reversed —
    // `the_avif_speed_flag_offers_exactly_the_codec_presets` pins that they agree — and the
    // fallback is unreachable; it exists because this is a CLI and a panic is not an error report.
    let effort = AvifEffort::ALL
        .iter()
        .rev()
        .nth(usize::from(args.avif_speed))
        .copied()
        .unwrap_or_default();
    encoder = encoder
        .with_effort(effort)
        .with_threads(thread_count(args.avif_threads))
        .with_auto_tiling(args.avif_auto_tiling)
        // Unset follows the colour quality, as the encoder's own `None` does.
        .with_alpha_quality(args.avif_alpha_quality);
    if args.avif_clean_alpha {
        encoder = encoder.with_alpha_mode(AlphaMode::CleanOnEncode);
    }
    if let Some(matrix) = args.avif_matrix {
        encoder = encoder.with_matrix(matrix.to_codec());
    }
    if let Some(depth) = args.avif_depth {
        encoder = encoder.with_bit_depth(depth.to_codec());
    }
    if let Some(chroma) = args.avif_chroma {
        encoder = encoder.with_chroma(chroma.to_codec());
    }
    encoder
}

/// The output format an output file's extension names, for when `--format` is not given.
fn format_of(output: &Path) -> Result<OutputFormat, CliError> {
    let Some(ext) = output
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
    else {
        return Err(CliError::UnsupportedOutput("<none>".to_string()));
    };
    OutputFormat::value_variants()
        .iter()
        .copied()
        .find(|format| format.extension() == ext || format.aliases().contains(&ext.as_str()))
        .ok_or(CliError::UnsupportedOutput(ext))
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;
    use std::path::PathBuf;

    use clap::Parser;
    use gamut::avif::{AlphaMode, AvifMode};

    use super::{
        AvifEffort, AvifEncoder, BitDepth, ChromaSubsampling, ConvertArgs, Job, JpegChroma,
        MatrixCoefficients, OutputFormat, Plan, PngEffort, avif_encoder, format_of, plan,
        png_effort,
    };
    use crate::error::CliError;

    /// `convert`'s arguments as clap parses them from `argv` (without the subcommand name).
    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        args: ConvertArgs,
    }

    /// The plan for `gamut convert <argv>`.
    fn plan_of(argv: &[&str]) -> Result<Plan, CliError> {
        plan(
            &Cli::try_parse_from(std::iter::once("convert").chain(argv.iter().copied()))
                .unwrap()
                .args,
        )
    }

    /// `convert in.png out.avif <flags>` parsed, or clap's refusal.
    fn parse_avif(flags: &[&str]) -> Result<ConvertArgs, clap::Error> {
        Cli::try_parse_from(
            ["convert", "in.png", "out.avif"]
                .into_iter()
                .chain(flags.iter().copied()),
        )
        .map(|cli| cli.args)
    }

    /// `convert in.png out.png <flags>` parsed, or clap's refusal.
    fn parse_png(flags: &[&str]) -> Result<ConvertArgs, clap::Error> {
        Cli::try_parse_from(
            ["convert", "in.png", "out.png"]
                .into_iter()
                .chain(flags.iter().copied()),
        )
        .map(|cli| cli.args)
    }

    /// The AVIF encoder `convert in.png out.avif <flags>` builds.
    fn avif_with(flags: &[&str]) -> AvifEncoder {
        avif_encoder(&parse_avif(flags).unwrap())
    }

    /// A job converting `input` to `output` as `format`.
    fn job(input: &str, output: &str, format: OutputFormat) -> Job {
        Job {
            input: PathBuf::from(input),
            output: PathBuf::from(output),
            format,
        }
    }

    #[test]
    fn two_paths_are_an_input_and_its_output_file() {
        // The pre-batch form, kept: the output's extension still picks the format.
        let plan = plan_of(&["in.png", "out.webp"]).unwrap();
        assert_eq!(plan.jobs, [job("in.png", "out.webp", OutputFormat::Webp)]);
        assert_eq!(plan.directory, None);
    }

    #[test]
    fn several_inputs_go_into_the_output_directory_named_for_the_format() {
        // Only the last extension is replaced, so a dotted name keeps its inner dot.
        let plan = plan_of(&["a/x.png", "y.v2.jpg", "-o", "out", "--format", "png"]).unwrap();
        assert_eq!(
            plan.jobs,
            [
                job("a/x.png", "out/x.png", OutputFormat::Png),
                job("y.v2.jpg", "out/y.v2.png", OutputFormat::Png),
            ]
        );
        assert_eq!(plan.directory, Some(PathBuf::from("out")));
    }

    #[test]
    fn a_lone_input_is_written_beside_itself_as_avif() {
        let plan = plan_of(&["dir/in.png"]).unwrap();
        assert_eq!(
            plan.jobs,
            [job("dir/in.png", "dir/in.avif", OutputFormat::Avif)]
        );
    }

    #[test]
    fn standard_input_alone_goes_to_standard_output() {
        let plan = plan_of(&["-"]).unwrap();
        assert_eq!(plan.jobs, [job("-", "-", OutputFormat::Avif)]);
    }

    #[test]
    fn standard_input_cannot_share_a_batch() {
        assert!(matches!(
            plan_of(&["-", "b.png", "-o", "out"]),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn standard_output_takes_one_input() {
        assert!(matches!(
            plan_of(&["a.png", "b.png", "-o", "-"]),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn two_inputs_with_one_output_name_are_refused() {
        assert!(matches!(
            plan_of(&["a/x.png", "b/x.jpg", "-o", "out"]),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn a_lone_input_goes_into_an_existing_directory_named_for_the_format() {
        // The temporary directory always exists, so one input with it as the output is placed
        // inside it rather than written over it as a file.
        let dir = std::env::temp_dir();
        let dir_str = dir.to_str().unwrap();
        let plan = plan_of(&["a/in.png", "-o", dir_str]).unwrap();
        assert_eq!(
            plan.jobs,
            [Job {
                input: PathBuf::from("a/in.png"),
                output: dir.join("in.avif"),
                format: OutputFormat::Avif,
            }]
        );
        assert_eq!(plan.directory, Some(dir));
    }

    #[test]
    fn standard_input_cannot_be_written_into_a_directory() {
        // `-` has no file name to give its output there.
        let dir = std::env::temp_dir();
        assert!(matches!(
            plan_of(&["-", "-o", dir.to_str().unwrap()]),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn an_output_over_its_own_input_is_refused() {
        assert!(matches!(
            plan_of(&["in.png", "--format", "png"]),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn the_png_effort_range_is_exactly_the_codec_ladder() {
        // The levels clap admits and the codec's rungs are two lists that must stay the same
        // list. Walking `from_level` from zero is the codec's own enumeration of its ladder, so a
        // rung added to `gamut_png::Effort` fails here instead of being silently unreachable from
        // the command line, and each admitted level must resolve to the rung of that level.
        let from_flag: Vec<u8> = (0..=u8::MAX)
            .filter(|level| parse_png(&["--png-effort", &level.to_string()]).is_ok())
            .map(|level| png_effort(level).level())
            .collect();
        let from_codec: Vec<u8> = (0..=u8::MAX)
            .map_while(PngEffort::from_level)
            .map(PngEffort::level)
            .collect();
        assert!(
            from_flag == from_codec,
            "--png-effort admits levels {from_flag:?} against the codec ladder {from_codec:?}"
        );
    }

    #[test]
    fn png_effort_defaults_to_the_small_rung() {
        // `small` is what this command encoded with before the flag existed.
        let args = parse_png(&[]).unwrap();
        assert_eq!(png_effort(args.png_effort), PngEffort::Small);
        assert_eq!(args.png_refinement_passes, None);
    }

    #[test]
    fn png_refinement_passes_is_its_own_flag() {
        let args = parse_png(&["--png-effort", "3", "--png-refinement-passes", "0"]).unwrap();
        assert_eq!(png_effort(args.png_effort), PngEffort::Smallest);
        assert_eq!(args.png_refinement_passes, Some(0));
    }

    #[test]
    fn the_retired_png_preset_flag_is_refused() {
        // The rename is a breaking change taken on purpose (issue #630); the old spelling must
        // fail loudly rather than be silently accepted under another meaning.
        let error = parse_png(&["--png-preset", "small"]).err().unwrap();
        assert_eq!(error.kind(), clap::error::ErrorKind::UnknownArgument);
    }

    #[test]
    fn unset_avif_flags_leave_the_encoder_defaults() {
        // Each `--avif-*` flag only overrides; without them the encoder is the codec's own.
        let encoder = avif_with(&[]);
        let default = AvifEncoder::lossless();
        // The configuration is every plain-data knob, effort and threads included.
        assert_eq!(encoder.config(), default.config());
        let lossy = avif_with(&["--avif-lossy", "--quality", "40"]);
        assert_eq!(lossy.config(), AvifEncoder::lossy(40).config());
    }

    #[test]
    fn avif_lossy_selects_lossy_mode() {
        assert_eq!(avif_with(&["--avif-lossy"]).config().mode, AvifMode::Lossy);
    }

    #[test]
    fn deprecated_qindex_selects_lossy_mode() {
        assert_eq!(avif_with(&["--qindex", "1"]).config().mode, AvifMode::Lossy);
    }

    #[test]
    fn the_avif_speed_flag_offers_exactly_the_codec_presets() {
        // `0..=3` is written into the flag's parser and `Effort::ALL` is the codec's own list, so
        // a preset added to `gamut-av1` fails here instead of being unreachable from the CLI. The
        // flag counts slowest first and the list runs fastest first, so the list is read reversed.
        for (speed, preset) in AvifEffort::ALL.iter().rev().enumerate() {
            let speed = speed.to_string();
            assert_eq!(
                avif_with(&["--avif-speed", &speed]).config().effort,
                *preset
            );
        }
        // The flag's ends are the codec's: 0 is the full search and 3 the fastest preset.
        assert_eq!(
            avif_with(&["--avif-speed", "0"]).config().effort,
            AvifEffort::Thorough
        );
        assert_eq!(
            avif_with(&["--avif-speed", "3"]).config().effort,
            AvifEffort::Fastest
        );
        let past_the_end = AvifEffort::ALL.len().to_string();
        assert!(parse_avif(&["--avif-speed", &past_the_end]).is_err());
    }

    #[test]
    fn avif_threads_caps_the_encoder() {
        assert_eq!(
            avif_with(&["--avif-threads", "3"]).config().threads.get(),
            3
        );
    }

    #[test]
    fn avif_threads_zero_is_every_core() {
        assert_eq!(
            avif_with(&["--avif-threads", "0"]).config().threads,
            std::thread::available_parallelism().unwrap_or(NonZeroUsize::MIN)
        );
    }

    #[test]
    fn avif_auto_tiling_reaches_the_encoder() {
        assert!(!avif_with(&[]).config().auto_tiling);
        assert!(avif_with(&["--avif-auto-tiling"]).config().auto_tiling);
    }

    #[test]
    fn avif_alpha_quality_reaches_the_encoder() {
        let encoder = avif_with(&["--avif-lossy", "--avif-alpha-quality", "100"]);
        assert_eq!(encoder.config().alpha_quality, Some(100));
    }

    #[test]
    fn avif_alpha_quality_above_100_is_refused() {
        assert!(parse_avif(&["--avif-alpha-quality", "101"]).is_err());
    }

    #[test]
    fn avif_clean_alpha_reaches_the_encoder() {
        assert_eq!(
            avif_with(&["--avif-clean-alpha"]).config().alpha_mode,
            AlphaMode::CleanOnEncode
        );
        assert_eq!(avif_with(&[]).config().alpha_mode, AlphaMode::Unassociated);
    }

    #[test]
    fn avif_matrix_maps_each_value() {
        for (flag, matrix) in [
            ("identity", MatrixCoefficients::Identity),
            ("bt601", MatrixCoefficients::Bt601),
            ("bt709", MatrixCoefficients::Bt709),
            ("bt2020", MatrixCoefficients::Bt2020Ncl),
        ] {
            assert_eq!(
                avif_with(&["--avif-matrix", flag]).config().matrix,
                matrix,
                "--avif-matrix {flag}"
            );
        }
        assert!(parse_avif(&["--avif-matrix", "ycgco"]).is_err());
    }

    #[test]
    fn avif_depth_maps_each_value() {
        for (flag, depth) in [
            ("8", BitDepth::Eight),
            ("10", BitDepth::Ten),
            ("12", BitDepth::Twelve),
        ] {
            assert_eq!(
                avif_with(&["--avif-depth", flag]).config().bit_depth,
                Some(depth),
                "--avif-depth {flag}"
            );
        }
        assert!(parse_avif(&["--avif-depth", "16"]).is_err());
    }

    #[test]
    fn avif_chroma_maps_each_value() {
        for (flag, chroma) in [
            ("444", ChromaSubsampling::Cs444),
            ("422", ChromaSubsampling::Cs422),
            ("420", ChromaSubsampling::Cs420),
        ] {
            assert_eq!(
                avif_with(&["--avif-chroma", flag]).config().chroma,
                chroma,
                "--avif-chroma {flag}"
            );
        }
        assert!(parse_avif(&["--avif-chroma", "400"]).is_err());
    }

    #[test]
    fn jpeg_subsampling_maps_each_value() {
        let parse_jpeg = |flag: &str| {
            Cli::try_parse_from(["convert", "in.png", "out.jpg", "--jpeg-subsampling", flag])
                .map(|cli| cli.args.jpeg_subsampling.to_codec())
        };
        for (flag, chroma) in [
            ("444", JpegChroma::Cs444),
            ("422", JpegChroma::Cs422),
            ("420", JpegChroma::Cs420),
            ("440", JpegChroma::Cs440),
        ] {
            assert_eq!(
                parse_jpeg(flag).ok(),
                Some(chroma),
                "--jpeg-subsampling {flag}"
            );
        }
        assert!(parse_jpeg("411").is_err());
    }

    /// Each extension the refusal lists names its format, case-insensitively; any other is
    /// refused with that list.
    #[test]
    fn an_output_extension_names_the_format_the_refusal_lists_it_under() {
        let of = |name: &str| format_of(std::path::Path::new(name));
        for (ext, format) in [
            ("avif", OutputFormat::Avif),
            ("webp", OutputFormat::Webp),
            ("tiff", OutputFormat::Tiff),
            ("tif", OutputFormat::Tiff),
            ("png", OutputFormat::Png),
            ("jxl", OutputFormat::Jxl),
            ("jpg", OutputFormat::Jpeg),
            ("jpeg", OutputFormat::Jpeg),
        ] {
            assert_eq!(of(&format!("out.{ext}")).unwrap(), format, "{ext}");
            assert_eq!(
                of(&format!("out.{}", ext.to_ascii_uppercase())).unwrap(),
                format,
                "{ext}"
            );
        }
        assert_eq!(
            of("out.bmp").unwrap_err().to_string(),
            "unsupported output format: bmp (supported: 'avif', 'webp', 'tiff'/'tif', 'png', \
             'jxl', 'jpg'/'jpeg')"
        );
        assert!(matches!(
            of("out"),
            Err(CliError::UnsupportedOutput(ext)) if ext == "<none>"
        ));
    }
}

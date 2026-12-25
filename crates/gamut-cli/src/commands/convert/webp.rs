//! The `--webp-*` flags of `gamut convert`, and the `gamut-webp` configuration they describe.

use clap::{Args, ValueEnum};
use gamut::webp::{
    AlphaCompression, AlphaFilter, ChromaDownsampling, Effort, Exact, LosslessPreset, LossyPreset,
    NearLossless, Psnr, WebpConfig, WebpEncoder, WebpMode,
};

use super::thread_count;

// A plain comment, not a doc comment: clap would print the latter as `convert`'s own description.
//
// Every flag is ignored for other output formats. One that only the other WebP mode reads is
// ignored too, with a warning (`WebpArgs::ignored`). An omitted flag leaves the encoder's default
// in place rather than restating it, so the codec stays the one place a default is decided.
#[derive(Args)]
pub(super) struct WebpArgs {
    /// WebP encoder effort, 0 (fastest) to 6 (densest); libwebp's default method is 4. Applies to
    /// both lossless and lossy WebP. Ignored for other output formats.
    #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u8).range(0..=6))]
    webp_effort: u8,
    /// WebP near-lossless strength on libwebp's scale: 0 (most loss) to 99, or 100 / omitted for
    /// off. Moves colour samples by a bounded amount so that a *lossless* file is smaller, leaving
    /// alpha exact. Ignored with `--lossy` and for other output formats.
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
    webp_near_lossless: Option<u8>,
    /// Lossless WebP preset, 0 (fastest) to 9 (densest), as `cwebp -z`: sets the effort and the
    /// lossless quality together, so it cannot be combined with `--webp-effort` or
    /// `--webp-lossless-quality`. Ignored with `--lossy` and for other output formats.
    #[arg(long, value_name = "LEVEL", value_parser = clap::value_parser!(u8).range(0..=9),
        conflicts_with_all = ["webp_effort", "webp_lossless_quality"])]
    webp_lossless_preset: Option<u8>,
    /// Search budget of a lossless WebP encode, 0–100 (default 75), as `cwebp -lossless -q`:
    /// higher is smaller and slower, and the pixels stay exact. `--quality` is the lossy quality
    /// only. Ignored with `--lossy` and for other output formats.
    #[arg(long, value_name = "QUALITY", value_parser = clap::value_parser!(u8).range(0..=100))]
    webp_lossless_quality: Option<u8>,
    /// Lossy WebP preset for a kind of image, as `cwebp -preset`: sets the noise shaping, the
    /// filter strength and sharpness, and the segment count, each of which its own flag still
    /// overrides. Needs `--lossy`; ignored for other output formats.
    #[arg(long, value_enum)]
    webp_preset: Option<WebpPreset>,
    /// Most segments a lossy WebP frame is split into, 1–4 (default 4). Needs `--lossy`; ignored
    /// for other output formats.
    #[arg(long, value_name = "COUNT", value_parser = clap::value_parser!(u8).range(1..=4))]
    webp_segments: Option<u8>,
    /// Spatial-noise-shaping strength of lossy WebP, 0 (off) to 100 (default 50), as `cwebp -sns`:
    /// textured areas are quantized harder and flat ones more gently. Needs `--lossy`; ignored for
    /// other output formats.
    #[arg(long, value_name = "STRENGTH", value_parser = clap::value_parser!(u8).range(0..=100))]
    webp_sns_strength: Option<u8>,
    /// Loop-filter (deblocking) strength of lossy WebP, 0 (off) to 100 (default 60), as
    /// `cwebp -f`. Needs `--lossy`; ignored for other output formats.
    #[arg(long, value_name = "STRENGTH", value_parser = clap::value_parser!(u8).range(0..=100))]
    webp_filter_strength: Option<u8>,
    /// Loop-filter sharpness of lossy WebP, 0 (default) to 7 (filters fine detail least), as
    /// `cwebp -sharpness`. Needs `--lossy`; ignored for other output formats.
    #[arg(long, value_name = "SHARPNESS", value_parser = clap::value_parser!(u8).range(0..=7))]
    webp_filter_sharpness: Option<u8>,
    /// Search the loop-filter levels of a lossy WebP against the source, as `cwebp -af`, instead
    /// of deriving them from the filter strength; slower. Needs `--lossy`; ignored for other
    /// output formats.
    #[arg(long)]
    webp_autofilter: bool,
    /// Convert lossy WebP to 4:2:0 with libwebp's sharp YUV, as `cwebp -sharp_yuv`, which keeps
    /// sharp colour edges free of halos; slower. Needs `--lossy`; ignored for other output formats.
    #[arg(long)]
    webp_sharp_yuv: bool,
    /// Byte budget for the whole lossy WebP file, as `cwebp -size`: searches the quality, starting
    /// at `--quality`, for the largest file that fits. When none of the `--webp-passes` encodes
    /// fits, the smallest of them is written, over the budget and without a warning; more passes
    /// can help. Needs `--lossy`; ignored for other output formats.
    #[arg(long, value_name = "BYTES", value_parser = clap::value_parser!(u32).range(1..),
        conflicts_with = "webp_target_psnr")]
    webp_target_size: Option<u32>,
    /// PSNR target of lossy WebP in decibels, as `cwebp -psnr`: searches the quality, starting at
    /// `--quality`, for the smallest file that reaches it. When none of the `--webp-passes` encodes
    /// reaches it, the one with the highest PSNR is written, without a warning; more passes can
    /// help. Needs `--lossy`; ignored for other output formats.
    #[arg(long, value_name = "DB", value_parser = parse_psnr)]
    webp_target_psnr: Option<Psnr>,
    /// Most encodes a `--webp-target-size` or `--webp-target-psnr` search may run (default 3), as
    /// `cwebp -pass`; without a target it does nothing. Needs `--lossy`; ignored for other output
    /// formats.
    #[arg(long, value_name = "COUNT", value_parser = clap::value_parser!(u8).range(1..))]
    webp_passes: Option<u8>,
    /// Quality of the alpha channel of lossy WebP, 0–100 (default 100, exact), as `cwebp -alpha_q`.
    /// Needs `--lossy`; ignored for other output formats.
    #[arg(long, value_name = "QUALITY", value_parser = clap::value_parser!(u8).range(0..=100))]
    webp_alpha_quality: Option<u8>,
    /// Filters tried on the alpha channel of lossy WebP, as `cwebp -alpha_filter`; the effort
    /// decides when omitted. Changes the size, never the decoded alpha. Needs `--lossy`; ignored
    /// for other output formats.
    #[arg(long, value_enum)]
    webp_alpha_filter: Option<WebpAlphaFilter>,
    /// Storage of the alpha channel of lossy WebP, as `cwebp -alpha_method`: `lossless` (the
    /// default) compresses it, `raw` does not. Needs `--lossy`; ignored for other output formats.
    #[arg(long, value_enum)]
    webp_alpha_compression: Option<WebpAlphaCompression>,
    /// Colour hidden under fully transparent WebP pixels: `preserve` keeps it (`cwebp -exact`),
    /// `clean` rewrites it so it costs fewer bits. Visible pixels of a lossless file stay exact
    /// either way. When omitted, lossless preserves and lossy cleans. Ignored for other output
    /// formats.
    #[arg(long, value_enum)]
    webp_transparent_colour: Option<WebpTransparentColour>,
    /// Most threads one WebP encode may use; `0` means every available core. The output is the
    /// same at every count. Several inputs already convert in parallel, one per core, so each of
    /// them multiplies this. An opaque lossy encode always runs on one. Ignored for other output
    /// formats.
    #[arg(long, value_name = "COUNT", default_value_t = 1)]
    webp_threads: usize,
}

/// Kind of image a lossy WebP is tuned for — libwebp's `WebPPreset`.
#[derive(Clone, Copy, ValueEnum)]
enum WebpPreset {
    /// The encoder's own defaults.
    Default,
    /// A digital picture, such as a portrait or an indoor shot.
    Picture,
    /// An outdoor photograph with natural lighting.
    Photo,
    /// A hand or line drawing with high-contrast details.
    Drawing,
    /// A small, colourful image.
    Icon,
    /// An image of text.
    Text,
}

impl WebpPreset {
    /// Maps the CLI choice onto the codec's [`LossyPreset`].
    fn to_codec(self) -> LossyPreset {
        match self {
            WebpPreset::Default => LossyPreset::Default,
            WebpPreset::Picture => LossyPreset::Picture,
            WebpPreset::Photo => LossyPreset::Photo,
            WebpPreset::Drawing => LossyPreset::Drawing,
            WebpPreset::Icon => LossyPreset::Icon,
            WebpPreset::Text => LossyPreset::Text,
        }
    }
}

/// Filters tried on a lossy WebP's alpha plane. The codec's effort-driven default has no value
/// here: it is what omitting the flag selects.
#[derive(Clone, Copy, ValueEnum)]
enum WebpAlphaFilter {
    /// No filtering.
    None,
    /// The unfiltered plane and one estimated filter.
    Fast,
    /// Every filter, keeping the smallest.
    Best,
}

impl WebpAlphaFilter {
    /// Maps the CLI choice onto the codec's [`AlphaFilter`].
    fn to_codec(self) -> AlphaFilter {
        match self {
            WebpAlphaFilter::None => AlphaFilter::None,
            WebpAlphaFilter::Fast => AlphaFilter::Fast,
            WebpAlphaFilter::Best => AlphaFilter::Best,
        }
    }
}

/// Storage of a lossy WebP's alpha plane.
#[derive(Clone, Copy, ValueEnum)]
enum WebpAlphaCompression {
    /// Compressed losslessly; the default.
    Lossless,
    /// Stored uncompressed.
    Raw,
}

impl WebpAlphaCompression {
    /// Maps the CLI choice onto the codec's [`AlphaCompression`].
    fn to_codec(self) -> AlphaCompression {
        match self {
            WebpAlphaCompression::Lossless => AlphaCompression::Lossless,
            WebpAlphaCompression::Raw => AlphaCompression::Raw,
        }
    }
}

/// Treatment of the colour under fully transparent pixels. The codec's per-mode default has no
/// value here: it is what omitting the flag selects.
#[derive(Clone, Copy, ValueEnum)]
enum WebpTransparentColour {
    /// Code it as given.
    Preserve,
    /// Rewrite it so it codes cheaply.
    Clean,
}

impl WebpTransparentColour {
    /// Maps the CLI choice onto the codec's [`Exact`].
    fn to_codec(self) -> Exact {
        match self {
            WebpTransparentColour::Preserve => Exact::Preserve,
            WebpTransparentColour::Clean => Exact::Clean,
        }
    }
}

/// Parses a `--webp-target-psnr` value in decibels.
fn parse_psnr(value: &str) -> Result<Psnr, String> {
    value
        .parse()
        .ok()
        .and_then(Psnr::from_db)
        .ok_or_else(|| "expected decibels between 0 and 655.35".to_string())
}

impl WebpArgs {
    /// The encoder configuration the flags describe: lossy at `quality`, or lossless.
    ///
    /// A flag that only the other mode reads is left out of it; [`ignored`](Self::ignored) names
    /// those.
    pub(super) fn config(&self, lossy: bool, quality: u8) -> WebpConfig {
        let mut config = if lossy {
            self.lossy_config(quality)
        } else {
            self.lossless_config()
        };
        if let Some(colour) = self.webp_transparent_colour {
            config.exact = colour.to_codec();
        }
        config.threads = thread_count(self.webp_threads);
        config
    }

    /// The `--webp-effort` rung. The clap `0..=6` range guarantees `from_level` returns `Some`;
    /// this falls back to the default effort rather than unwrap so the path stays panic-free.
    fn effort(&self) -> Effort {
        Effort::from_level(self.webp_effort).unwrap_or_default()
    }

    /// The near-lossless strength. `100` is libwebp's "off" sentinel, so it maps to `None`
    /// alongside an absent flag — the strength type refuses to represent "off" as a magic value.
    fn near_lossless(&self) -> Option<NearLossless> {
        self.webp_near_lossless
            .and_then(NearLossless::from_libwebp_strength)
    }

    /// The lossless half of [`config`](Self::config).
    fn lossless_config(&self) -> WebpConfig {
        let mut config = WebpEncoder::lossless().config();
        config.effort = self.effort();
        config.near_lossless = self.near_lossless();
        if let Some(quality) = self.webp_lossless_quality {
            config.quality = quality;
        }
        // clap refuses the preset beside either knob it sets, so nothing explicit is overwritten.
        if let Some(preset) = self
            .webp_lossless_preset
            .and_then(LosslessPreset::from_level)
        {
            config = config.with_lossless_preset(preset);
        }
        config
    }

    /// The lossy half of [`config`](Self::config).
    fn lossy_config(&self, quality: u8) -> WebpConfig {
        let mut config = WebpEncoder::lossy(quality).config();
        config.effort = self.effort();
        // First, so that the flags for the knobs it sets override it.
        if let Some(preset) = self.webp_preset {
            config = config.with_lossy_preset(preset.to_codec());
        }
        if let Some(segments) = self.webp_segments {
            config.segments = segments;
        }
        if let Some(strength) = self.webp_sns_strength {
            config.sns_strength = strength;
        }
        if let Some(strength) = self.webp_filter_strength {
            config.filter_strength = strength;
        }
        if let Some(sharpness) = self.webp_filter_sharpness {
            config.filter_sharpness = sharpness;
        }
        config.autofilter = self.webp_autofilter;
        if self.webp_sharp_yuv {
            config.chroma_downsampling = ChromaDownsampling::Sharp;
        }
        config.target_size = self.webp_target_size;
        config.target_psnr = self.webp_target_psnr;
        if let Some(passes) = self.webp_passes {
            config.passes = passes;
        }
        if let Some(quality) = self.webp_alpha_quality {
            config.alpha_quality = quality;
        }
        if let Some(filter) = self.webp_alpha_filter {
            config.alpha_filter = filter.to_codec();
        }
        if let Some(compression) = self.webp_alpha_compression {
            config.alpha_compression = compression.to_codec();
        }
        config
    }

    /// The flags given that `mode` does not read, by name.
    pub(super) fn ignored(&self, mode: WebpMode) -> Vec<&'static str> {
        let given = if mode == WebpMode::Lossy {
            vec![
                ("--webp-near-lossless", self.near_lossless().is_some()),
                (
                    "--webp-lossless-preset",
                    self.webp_lossless_preset.is_some(),
                ),
                (
                    "--webp-lossless-quality",
                    self.webp_lossless_quality.is_some(),
                ),
            ]
        } else {
            vec![
                ("--webp-preset", self.webp_preset.is_some()),
                ("--webp-segments", self.webp_segments.is_some()),
                ("--webp-sns-strength", self.webp_sns_strength.is_some()),
                (
                    "--webp-filter-strength",
                    self.webp_filter_strength.is_some(),
                ),
                (
                    "--webp-filter-sharpness",
                    self.webp_filter_sharpness.is_some(),
                ),
                ("--webp-autofilter", self.webp_autofilter),
                ("--webp-sharp-yuv", self.webp_sharp_yuv),
                ("--webp-target-size", self.webp_target_size.is_some()),
                ("--webp-target-psnr", self.webp_target_psnr.is_some()),
                ("--webp-passes", self.webp_passes.is_some()),
                ("--webp-alpha-quality", self.webp_alpha_quality.is_some()),
                ("--webp-alpha-filter", self.webp_alpha_filter.is_some()),
                (
                    "--webp-alpha-compression",
                    self.webp_alpha_compression.is_some(),
                ),
            ]
        };
        given
            .into_iter()
            .filter_map(|(flag, given)| given.then_some(flag))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use clap::Parser;

    use super::*;

    /// The `--webp-*` flags as clap parses them.
    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        webp: WebpArgs,
    }

    /// `flags` parsed, or clap's refusal.
    fn parse(flags: &[&str]) -> Result<WebpArgs, clap::Error> {
        Cli::try_parse_from(std::iter::once("convert").chain(flags.iter().copied()))
            .map(|cli| cli.webp)
    }

    /// The configuration of a lossy encode at quality 40 under `flags`.
    fn lossy(flags: &[&str]) -> WebpConfig {
        parse(flags).unwrap().config(true, 40)
    }

    /// The configuration of a lossless encode under `flags`.
    fn lossless(flags: &[&str]) -> WebpConfig {
        parse(flags).unwrap().config(false, 40)
    }

    /// `base` with `change` applied — the expected configuration, every other field untouched.
    fn with(mut base: WebpConfig, change: impl FnOnce(&mut WebpConfig)) -> WebpConfig {
        change(&mut base);
        base
    }

    #[test]
    fn unset_flags_leave_the_encoder_defaults() {
        assert_eq!(lossless(&[]), WebpConfig::default());
        assert_eq!(lossy(&[]), WebpEncoder::lossy(40).config());
        assert!(parse(&[]).unwrap().ignored(WebpMode::Lossy).is_empty());
        assert!(parse(&[]).unwrap().ignored(WebpMode::Lossless).is_empty());
    }

    #[test]
    fn each_lossy_flag_sets_its_own_knob_only() {
        let expect = |flags: &[&str], change: fn(&mut WebpConfig)| {
            assert_eq!(lossy(flags), with(lossy(&[]), change), "{flags:?}");
        };
        expect(&["--webp-effort", "6"], |c| c.effort = Effort::Slowest);
        expect(&["--webp-segments", "2"], |c| c.segments = 2);
        expect(&["--webp-sns-strength", "7"], |c| c.sns_strength = 7);
        expect(&["--webp-filter-strength", "9"], |c| c.filter_strength = 9);
        expect(&["--webp-filter-sharpness", "3"], |c| {
            c.filter_sharpness = 3;
        });
        expect(&["--webp-autofilter"], |c| c.autofilter = true);
        expect(&["--webp-sharp-yuv"], |c| {
            c.chroma_downsampling = ChromaDownsampling::Sharp;
        });
        expect(&["--webp-target-size", "1234"], |c| {
            c.target_size = Some(1234);
        });
        expect(&["--webp-target-psnr", "38.5"], |c| {
            c.target_psnr = Psnr::from_db(38.5);
        });
        expect(&["--webp-passes", "8"], |c| c.passes = 8);
        expect(&["--webp-alpha-quality", "30"], |c| c.alpha_quality = 30);
    }

    #[test]
    fn webp_preset_maps_each_value() {
        for (flag, preset) in [
            ("default", LossyPreset::Default),
            ("picture", LossyPreset::Picture),
            ("photo", LossyPreset::Photo),
            ("drawing", LossyPreset::Drawing),
            ("icon", LossyPreset::Icon),
            ("text", LossyPreset::Text),
        ] {
            assert_eq!(
                lossy(&["--webp-preset", flag]),
                lossy(&[]).with_lossy_preset(preset),
                "{flag}"
            );
        }
        assert!(parse(&["--webp-preset", "film"]).is_err());
    }

    #[test]
    fn a_knob_flag_overrides_the_lossy_preset() {
        assert_eq!(
            lossy(&["--webp-filter-sharpness", "0", "--webp-preset", "photo"]),
            with(lossy(&[]).with_lossy_preset(LossyPreset::Photo), |c| {
                c.filter_sharpness = 0;
            })
        );
    }

    #[test]
    fn webp_alpha_filter_maps_each_value() {
        for (flag, filter) in [
            ("none", AlphaFilter::None),
            ("fast", AlphaFilter::Fast),
            ("best", AlphaFilter::Best),
        ] {
            assert_eq!(
                lossy(&["--webp-alpha-filter", flag]),
                with(lossy(&[]), |c| c.alpha_filter = filter),
                "{flag}"
            );
        }
    }

    #[test]
    fn webp_alpha_compression_maps_each_value() {
        for (flag, compression) in [
            ("lossless", AlphaCompression::Lossless),
            ("raw", AlphaCompression::Raw),
        ] {
            assert_eq!(
                lossy(&["--webp-alpha-compression", flag]),
                with(lossy(&[]), |c| c.alpha_compression = compression),
                "{flag}"
            );
        }
    }

    #[test]
    fn webp_transparent_colour_applies_to_both_modes() {
        for (flag, exact) in [("preserve", Exact::Preserve), ("clean", Exact::Clean)] {
            let flags = ["--webp-transparent-colour", flag];
            assert_eq!(lossy(&flags), with(lossy(&[]), |c| c.exact = exact));
            assert_eq!(lossless(&flags), with(lossless(&[]), |c| c.exact = exact));
        }
    }

    #[test]
    fn webp_threads_applies_to_both_modes_and_zero_is_every_core() {
        let three = NonZeroUsize::new(3).unwrap();
        assert_eq!(lossy(&["--webp-threads", "3"]).threads, three);
        assert_eq!(lossless(&["--webp-threads", "3"]).threads, three);
        assert_eq!(
            lossless(&["--webp-threads", "0"]).threads,
            std::thread::available_parallelism().unwrap_or(NonZeroUsize::MIN)
        );
    }

    #[test]
    fn webp_lossless_quality_is_the_search_budget() {
        assert_eq!(
            lossless(&["--webp-lossless-quality", "90"]),
            with(lossless(&[]), |c| c.quality = 90)
        );
    }

    #[test]
    fn webp_near_lossless_100_is_off() {
        assert_eq!(
            lossless(&["--webp-near-lossless", "60"]).near_lossless,
            NearLossless::new(60).ok()
        );
        assert_eq!(lossless(&["--webp-near-lossless", "100"]), lossless(&[]));
    }

    #[test]
    fn the_lossless_preset_flag_offers_exactly_the_codec_levels() {
        for level in 0..=u8::MAX {
            let level_flag = level.to_string();
            let from_flag = parse(&["--webp-lossless-preset", &level_flag])
                .ok()
                .map(|args| args.config(false, 40));
            let from_codec = LosslessPreset::from_level(level)
                .map(|preset| WebpConfig::default().with_lossless_preset(preset));
            assert_eq!(from_flag, from_codec, "{level}");
        }
    }

    #[test]
    fn contradictory_flags_are_refused() {
        for flags in [
            ["--webp-lossless-preset", "3", "--webp-effort", "4"],
            [
                "--webp-lossless-preset",
                "3",
                "--webp-lossless-quality",
                "4",
            ],
            ["--webp-target-size", "3", "--webp-target-psnr", "4"],
        ] {
            let error = parse(&flags).err().unwrap();
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::ArgumentConflict,
                "{flags:?}"
            );
        }
    }

    #[test]
    fn out_of_range_values_are_refused() {
        for flags in [
            ["--webp-lossless-quality", "101"],
            ["--webp-segments", "0"],
            ["--webp-segments", "5"],
            ["--webp-sns-strength", "101"],
            ["--webp-filter-strength", "101"],
            ["--webp-filter-sharpness", "8"],
            ["--webp-target-size", "0"],
            ["--webp-target-psnr", "656"],
            ["--webp-target-psnr", "high"],
            ["--webp-passes", "0"],
            ["--webp-alpha-quality", "101"],
        ] {
            assert!(parse(&flags).is_err(), "{flags:?}");
        }
    }

    #[test]
    fn a_flag_of_the_other_mode_is_named_and_changes_nothing() {
        // Each entry is one flag with its value; the flag alone is what `ignored` names.
        let lossless_only = [
            ["--webp-near-lossless", "60"].as_slice(),
            &["--webp-lossless-preset", "9"],
            &["--webp-lossless-quality", "9"],
        ];
        let lossy_only = [
            ["--webp-preset", "photo"].as_slice(),
            &["--webp-segments", "2"],
            &["--webp-sns-strength", "2"],
            &["--webp-filter-strength", "2"],
            &["--webp-filter-sharpness", "2"],
            &["--webp-autofilter"],
            &["--webp-sharp-yuv"],
            &["--webp-target-size", "2"],
            &["--webp-target-psnr", "2"],
            &["--webp-passes", "2"],
            &["--webp-alpha-quality", "2"],
            &["--webp-alpha-filter", "best"],
            &["--webp-alpha-compression", "raw"],
        ];
        for flags in lossless_only {
            assert_eq!(
                parse(flags).unwrap().ignored(WebpMode::Lossy),
                [flags[0]],
                "{flags:?}"
            );
            assert!(parse(flags).unwrap().ignored(WebpMode::Lossless).is_empty());
            assert_eq!(lossy(flags), lossy(&[]), "{flags:?}");
        }
        for flags in lossy_only {
            assert_eq!(
                parse(flags).unwrap().ignored(WebpMode::Lossless),
                [flags[0]],
                "{flags:?}"
            );
            assert!(parse(flags).unwrap().ignored(WebpMode::Lossy).is_empty());
            assert_eq!(lossless(flags), lossless(&[]), "{flags:?}");
        }
    }
}

//! Encoder configuration: lossless vs. lossy selection, the quality knob, the compression effort
//! ladder, and the `cwebp -z` lossless and `cwebp -preset` lossy presets.

use core::num::NonZeroUsize;

use gamut_color::ChromaDownsampling;

mod lossy_preset;

pub use lossy_preset::LossyPreset;

/// Compression effort: the encode-time/output-size trade-off, from fastest ([`Effort::Fastest`])
/// to densest ([`Effort::Slowest`]).
///
/// Maps one-to-one onto libwebp's `WebPConfig::method` levels `0..=6` (`cwebp -m N`): higher
/// effort spends more time searching for a smaller file.
///
/// * **Lossless** — the decoded pixels are bit-exact at every level, so effort only trades time
///   for size.
/// * **Lossy** — effort keeps the base quantizer [`quality`](WebpConfig::quality) selects, not
///   the decoded quality. Levels 4 to 6 trade distortion for rate, as libwebp does: at a given
///   `quality` they write a smaller file that usually also scores lower than level 3's, most
///   visibly at low qualities. What they improve is the size at an **equal score**, so raise
///   `quality` to get level 3's score back.
///
/// The default is [`Effort::Default`] (level 4), matching libwebp's `WebPConfigInit`.
///
/// Every level encodes every lossy frame up to the 16383x16383 canvas limit, but a very large,
/// highly detailed one may take longer. VP8 keeps all prediction modes in one control partition
/// whose size field is only 19 bits (RFC 6386 §9.1), and the 4x4 (`B_PRED`) modes of levels 1 and
/// up can outgrow it past roughly twelve megapixels of detail. The encoder then codes the frame
/// again, usually once, with 16x16 modes in place of the 4x4 modes that cost the most bits, so the
/// file comes out somewhat larger than the level would otherwise make it. Past roughly a hundred
/// megapixels of detail the 16x16 modes alone can outgrow the field, at every level; such a frame
/// is coded with one quantizer segment and the DC modes only.
/// Lossless encodes are unaffected: VP8L has no such field.
///
/// The discriminants **are** the libwebp method numbers and are a permanent, append-only part of
/// the contract: they are what [`level`](Self::level) and [`from_level`](Self::from_level) round
/// trip, and what a numeric CLI or FFI knob carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
#[non_exhaustive]
pub enum Effort {
    /// Level 0 — the fastest, least dense setting.
    Fastest = 0,
    /// Level 1.
    Faster = 1,
    /// Level 2.
    Fast = 2,
    /// Level 3 — one step quicker than the default.
    Moderate = 3,
    /// Level 4 — libwebp's default `method`, the balanced speed/density point.
    #[default]
    Default = 4,
    /// Level 5.
    Slower = 5,
    /// Level 6 — the slowest, densest setting.
    Slowest = 6,
}

impl Effort {
    /// The libwebp `method` level (`0..=6`) this variant selects.
    #[must_use]
    pub const fn level(self) -> u8 {
        self as u8
    }

    /// The [`Effort`] for a libwebp `method` level, or `None` if `level` is outside `0..=6`.
    ///
    /// The inverse of [`Effort::level`]; handy for wiring up a numeric CLI flag.
    #[must_use]
    pub const fn from_level(level: u8) -> Option<Self> {
        Some(match level {
            0 => Self::Fastest,
            1 => Self::Faster,
            2 => Self::Fast,
            3 => Self::Moderate,
            4 => Self::Default,
            5 => Self::Slower,
            6 => Self::Slowest,
            _ => return None,
        })
    }
}

/// The default [`WebpConfig::quality`], `75` — libwebp's `WebPConfigInit` default. In lossless mode
/// it is the search budget that reaches every candidate of an effort level but the refinements only
/// a higher quality adds, and it is the budget a lossy encode's `ALPH` plane is searched at.
pub(crate) const DEFAULT_QUALITY: u8 = 75;

/// A lossless compression preset — libwebp's `WebPConfigLosslessPreset` levels, `cwebp -z 0..=9`.
///
/// Each level sets the two dials libwebp ties to it, [`effort`](Self::effort) (its `method`) and
/// [`quality`](Self::quality), from fastest ([`Z0`](Self::Z0)) to densest ([`Z9`](Self::Z9)); apply
/// one with [`WebpConfig::with_lossless_preset`]. The pairs are libwebp's own table:
///
/// | Level | Effort | Quality |
/// | --- | --- | --- |
/// | `Z0` | 0 | 0 |
/// | `Z1` | 1 | 20 |
/// | `Z2` | 2 | 25 |
/// | `Z3` | 3 | 30 |
/// | `Z4` | 3 | 50 |
/// | `Z5` | 4 | 50 |
/// | `Z6` | 4 | 75 |
/// | `Z7` | 4 | 90 |
/// | `Z8` | 5 | 90 |
/// | `Z9` | 6 | 100 |
///
/// Neither dial decreases from one level to the next, and gamut's lossless search is monotone in
/// both (see [`WebpConfig::quality`]), so a higher level never codes an image larger than a lower
/// one. [`Z6`](Self::Z6) is the default configuration's search.
///
/// The discriminants **are** the `-z` levels and are a permanent, append-only part of the
/// contract: they are what [`level`](Self::level) and [`from_level`](Self::from_level) round trip,
/// and what a numeric CLI or FFI knob carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum LosslessPreset {
    /// `-z 0` — effort 0, quality 0: the fastest.
    Z0 = 0,
    /// `-z 1` — effort 1, quality 20.
    Z1 = 1,
    /// `-z 2` — effort 2, quality 25.
    Z2 = 2,
    /// `-z 3` — effort 3, quality 30.
    Z3 = 3,
    /// `-z 4` — effort 3, quality 50.
    Z4 = 4,
    /// `-z 5` — effort 4, quality 50.
    Z5 = 5,
    /// `-z 6` — effort 4, quality 75: the default configuration's search (`cwebp`'s default `-z`).
    Z6 = 6,
    /// `-z 7` — effort 4, quality 90.
    Z7 = 7,
    /// `-z 8` — effort 5, quality 90.
    Z8 = 8,
    /// `-z 9` — effort 6, quality 100: the densest.
    Z9 = 9,
}

impl LosslessPreset {
    /// The `(effort, quality)` pair each level selects, indexed by level — libwebp's
    /// `kLosslessPresets` (`src/enc/config_enc.c`).
    const TABLE: [(Effort, u8); 10] = [
        (Effort::Fastest, 0),
        (Effort::Faster, 20),
        (Effort::Fast, 25),
        (Effort::Moderate, 30),
        (Effort::Moderate, 50),
        (Effort::Default, 50),
        (Effort::Default, 75),
        (Effort::Default, 90),
        (Effort::Slower, 90),
        (Effort::Slowest, 100),
    ];

    /// The `-z` level (`0..=9`) this variant selects.
    #[must_use]
    pub const fn level(self) -> u8 {
        self as u8
    }

    /// The [`LosslessPreset`] for a `-z` level, or `None` if `level` is outside `0..=9`.
    ///
    /// The inverse of [`LosslessPreset::level`].
    #[must_use]
    pub const fn from_level(level: u8) -> Option<Self> {
        Some(match level {
            0 => Self::Z0,
            1 => Self::Z1,
            2 => Self::Z2,
            3 => Self::Z3,
            4 => Self::Z4,
            5 => Self::Z5,
            6 => Self::Z6,
            7 => Self::Z7,
            8 => Self::Z8,
            9 => Self::Z9,
            _ => return None,
        })
    }

    /// The compression [`Effort`] (libwebp's `method`) this level sets.
    #[must_use]
    pub const fn effort(self) -> Effort {
        Self::TABLE[self as usize].0
    }

    /// The lossless [`quality`](WebpConfig::quality) this level sets.
    #[must_use]
    pub const fn quality(self) -> u8 {
        Self::TABLE[self as usize].1
    }
}

/// The strength of near-lossless coding.
///
/// Near-lossless is **not a bitstream mode**: the encoder still emits a conformant VP8L stream.
/// What it changes is the *image* that stream codes, by a bounded amount: the spatial predictor's
/// residuals are rounded to multiples of a coarser step, or, where the encoder uses no predictor,
/// every colour channel is. Either way the entropy coder has a far smaller alphabet to carry.
///
/// The scale is libwebp's `near_lossless`, where `0` is maximum loss and larger values are gentler,
/// so a caller migrating from `cwebp -near_lossless N` gets what they expect. libwebp's `100` —
/// its "off" sentinel — is deliberately **rejected**: off is a distinct state
/// ([`WebpConfig::near_lossless`] is `None`), not a point on the strength scale, so a stray value
/// can never silently disable what the caller asked for, and an unset `0` can never
/// silently mean *maximum* loss. [`from_libwebp_strength`](Self::from_libwebp_strength) maps the
/// raw libwebp value, sentinel included.
///
/// # What it guarantees
///
/// Red, green and blue move by at most [`max_deviation`](Self::max_deviation); **alpha is never
/// modified**, so transparency still round-trips bit-exactly. This diverges from libwebp, which
/// quantizes all four channels.
///
/// Setting a strength can never make the file **larger**: the encoder codes the image both with and
/// without the change and keeps the smaller, so a gentle strength that would not have paid
/// simply falls back to the exact encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NearLossless(u8);

impl NearLossless {
    /// The highest strength value, one below libwebp's "off" sentinel.
    const MAX_STRENGTH: u8 = 99;

    /// Creates a strength on libwebp's scale, rejecting `100` (the "off" sentinel — use `None`)
    /// and anything above it.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `strength` exceeds `99`.
    pub fn new(strength: u8) -> gamut_core::Result<Self> {
        if strength <= Self::MAX_STRENGTH {
            Ok(Self(strength))
        } else {
            Err(gamut_core::Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "WebP: near-lossless strength must be 0..=99 (100 means off — use None)",
            ))
        }
    }

    /// The wrapped strength on libwebp's scale.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }

    /// Maps a raw libwebp `near_lossless` value: `100` and above is the "off" sentinel and yields
    /// `None`; `0..=99` yields the matching strength.
    #[must_use]
    pub const fn from_libwebp_strength(strength: u8) -> Option<Self> {
        if strength <= Self::MAX_STRENGTH {
            Some(Self(strength))
        } else {
            None
        }
    }

    /// The number of low bits this strength may discard per colour channel — libwebp's
    /// `5 - strength / 20`, so `0..=19` gives 5 bits and `80..=99` gives 1.
    #[must_use]
    pub const fn bits(self) -> u8 {
        5 - self.0 / 20
    }

    /// The maximum absolute deviation this strength may introduce in **red, green or blue**:
    /// half the quantization step, i.e. `1`, `2`, `4`, `8` or `16`. Alpha's deviation is always
    /// zero.
    #[must_use]
    pub const fn max_deviation(self) -> u16 {
        1u16 << (self.bits() - 1)
    }
}

/// A peak signal-to-noise ratio, in hundredths of a decibel — the unit of
/// [`WebpConfig::target_psnr`] (libwebp's `target_PSNR`, cwebp's `-psnr`).
///
/// Held as an integer so [`WebpConfig`] stays `Eq` and crosses a C or FFI boundary as a plain
/// `u16`; [`from_db`](Self::from_db) and [`db`](Self::db) convert to and from decibels. The
/// range is `0.00..=655.35` dB, far above the `99` dB libwebp reports for an exact
/// reconstruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Psnr(u16);

impl Psnr {
    /// The ratio `hundredths / 100` dB.
    #[must_use]
    pub const fn from_hundredths(hundredths: u16) -> Self {
        Self(hundredths)
    }

    /// The ratio nearest `db` decibels, or `None` if `db` is not a finite value in
    /// `0.0..=655.35`.
    #[must_use]
    pub fn from_db(db: f64) -> Option<Self> {
        let hundredths = (db * 100.0).round();
        (0.0..=f64::from(u16::MAX))
            .contains(&hundredths)
            // Kept only when in range, where the (saturating) cast is exact.
            .then_some(Self(hundredths as u16))
    }

    /// The ratio in hundredths of a decibel.
    #[must_use]
    pub const fn hundredths(self) -> u16 {
        self.0
    }

    /// The ratio in decibels.
    #[must_use]
    pub fn db(self) -> f64 {
        f64::from(self.0) / 100.0
    }
}

/// The default [`WebpConfig::passes`]: the number of encodes a rate target may spend, libvips'
/// default once a target is set.
pub(crate) const DEFAULT_PASSES: u8 = 3;

/// Which WebP bitstream the encoder produces.
///
/// `#[non_exhaustive]`: modes are an open set — variants for deferred coding strategies are added
/// as they ship, so match with a wildcard arm. The discriminants are permanent and append-only, so
/// the mode crosses a C or FFI boundary as its `u8`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
#[repr(u8)]
pub enum WebpMode {
    /// VP8L lossless coding — the input is reproduced bit-exactly (the default; gamut's M0 path).
    #[default]
    Lossless = 0,
    /// VP8 lossy coding — smaller output at a quality/size tradeoff set by [`WebpConfig::quality`].
    Lossy = 1,
}

/// What the encoder does with the colour under fully transparent (`alpha = 0`) pixels — libwebp's
/// `WebPConfig::exact` (cwebp's `-exact`, libvips' `exact`), named for what it preserves.
///
/// An `alpha = 0` pixel is invisible once composited, but its RGB still costs bits. **Cleaning**
/// rewrites it so it codes cheaply, as libwebp does when `exact` is off: a lossy encode runs a port
/// of libwebp's `WebPCleanupTransparentArea` on the YUV planes (each fully transparent 8×8 block is
/// flattened, and the transparent samples of a partly visible block take the mean luma of its
/// visible ones); a lossless encode sets every `alpha = 0` pixel to transparent black
/// (`WebPReplaceTransparentPixels(pic, 0x000000)`) and then, as libwebp's VP8L predictor does,
/// codes a zero colour residual for each such pixel wherever the spatial predictor runs, so it
/// decodes to its prediction's colour — not necessarily black — under `alpha = 0`. No pixel with
/// `alpha > 0` is ever rewritten.
/// **Preserving** codes the colour as given, so a lossless decode returns it bit-exactly.
///
/// The default, [`Exact::ByMode`], resolves per [`WebpMode`] (see [`preserves`](Self::preserves)):
/// **clean for [`WebpMode::Lossy`]**, where nothing exact is promised — libwebp's own default — and
/// **preserve for [`WebpMode::Lossless`]**, so a lossless encode still reproduces every input byte,
/// including the colour an `Rgba8` decode exposes under `alpha = 0`. That lossless default departs
/// from libwebp, whose `exact = 0` default cleans lossless input too.
///
/// One consequence worth knowing: cleaning changes only invisible samples, but VP8's transform and
/// loop filter mix neighbours, so a cleaned lossy file's visible pixels may decode marginally
/// differently from an uncleaned one, exactly as libwebp's do. A pushed lossless backend receives
/// the host-side clear only; the predictor's residual zeroing is the built-in coder's.
///
/// The discriminants are permanent and append-only, so the setting crosses a C or FFI boundary as
/// its `u8`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
#[non_exhaustive]
pub enum Exact {
    /// Clean for [`WebpMode::Lossy`], preserve for [`WebpMode::Lossless`] (the default).
    #[default]
    ByMode = 0,
    /// Preserve the colour under transparent pixels in either mode — libwebp's `exact = 1`.
    Preserve = 1,
    /// Clean the colour under transparent pixels in either mode — libwebp's `exact = 0`.
    Clean = 2,
}

impl Exact {
    /// Whether an encode in `mode` codes the colour under `alpha = 0` pixels as given (`true`) or
    /// cleans it first (`false`).
    #[must_use]
    pub const fn preserves(self, mode: WebpMode) -> bool {
        match self {
            Self::ByMode => matches!(mode, WebpMode::Lossless),
            Self::Preserve => true,
            Self::Clean => false,
        }
    }
}

/// Which `ALPH` pre-filters (RFC 9649 §2.7.1, field `F`) a transparent lossy encode tries —
/// libwebp's `alpha_filtering` (cwebp's `-alpha_filter`), plus the effort-driven default.
///
/// The filter predicts each alpha value from its neighbours (left, top, or the clipped gradient)
/// and stores the residual. It is lossless whatever is chosen, so **the decoded alpha never
/// depends on this setting** — only the `ALPH` payload's size and the time spent finding it do.
/// Where several filters are tried the smallest payload wins, ties going to the earlier filter in
/// the order *none, horizontal, vertical, gradient*.
///
/// A raw ([`AlphaCompression::Raw`]) plane is the same size under every filter, so there the
/// filter is chosen by estimate instead: the one whose residuals have the least total magnitude
/// (as signed bytes), which is what a later general-purpose compressor would see. Under
/// [`None`](Self::None) a raw plane is stored unfiltered.
///
/// | Setting | Raw candidate | Lossless (`VP8L`) candidates |
/// | --- | --- | --- |
/// | [`ByEffort`](Self::ByEffort) | estimated | none below [`Effort::Slower`]; all four at `Slower` and `Slowest` |
/// | [`None`](Self::None) | none | none |
/// | [`Fast`](Self::Fast) | estimated | none, then the estimated one |
/// | [`Best`](Self::Best) | estimated | all four |
///
/// So the payload is non-increasing from `None` through `Fast` to `Best`: each tries everything
/// the one before it does. libwebp's `fast` uses its own estimator and adds the unfiltered
/// candidate only above `method` 3 or for many-coloured planes; gamut's `Fast` always tries it.
///
/// The discriminants are permanent and append-only, so the setting crosses a C or FFI boundary as
/// its `u8`; they are **not** libwebp's `alpha_filtering` numbers, which have no slot for
/// [`ByEffort`](Self::ByEffort).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
#[non_exhaustive]
pub enum AlphaFilter {
    /// The pre-filters the [`Effort`] ladder picks (the default): the unfiltered `VP8L` candidate
    /// below [`Effort::Slower`], every filter at `Slower` and `Slowest`.
    #[default]
    ByEffort = 0,
    /// No filtering — libwebp's `alpha_filtering = 0`.
    None = 1,
    /// The unfiltered plane and one estimated filter — libwebp's `alpha_filtering = 1` (its
    /// default).
    Fast = 2,
    /// Every filter — libwebp's `alpha_filtering = 2`.
    Best = 3,
}

/// How a transparent lossy encode stores its `ALPH` plane (RFC 9649 §2.7.1, field `C`) —
/// libwebp's `alpha_compression` (cwebp's `-alpha_method 0` for raw).
///
/// Both storage methods are lossless, so the decoded alpha does not depend on this setting.
///
/// The discriminants are permanent and append-only, so the setting crosses a C or FFI boundary as
/// its `u8`; they are **not** libwebp's `alpha_compression` numbers (where `0` is raw).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
#[non_exhaustive]
pub enum AlphaCompression {
    /// Code the plane as a headerless `VP8L` image (`C = 1`) — or store it raw where that is no
    /// larger, which only a tiny or incompressible plane reaches (the default; libwebp's
    /// `alpha_compression = 1`).
    #[default]
    Lossless = 0,
    /// Store the filtered plane uncompressed (`C = 0`): one byte per pixel and no `VP8L` encode —
    /// libwebp's `alpha_compression = 0`. For a container that compresses the file again, or a
    /// caller trading size for encode time.
    Raw = 1,
}

/// Configuration for a [`WebpEncoder`](crate::WebpEncoder).
///
/// `quality` ranges `0..=100` and drives both modes: for [`WebpMode::Lossy`] it is the usual quality
/// factor (higher = larger output, closer to the source); for [`WebpMode::Lossless`], which
/// reproduces the input exactly either way, it is libwebp's lossless search budget alongside
/// [`effort`](Self::effort) (higher = smaller output, slower).
/// [`with_lossless_preset`](Self::with_lossless_preset) sets both the way `cwebp -z` does;
/// [`with_lossy_preset`](Self::with_lossy_preset) sets the lossy knobs for a kind of image.
///
/// `#[non_exhaustive]`: the configuration is an open set — fields for deferred encoder knobs are
/// added as they ship. Start from [`WebpConfig::default`] (or the snapshot
/// [`WebpEncoder::config`](crate::WebpEncoder::config) returns), set the fields you want, and build
/// an encoder from it with [`WebpEncoder::from_config`](crate::WebpEncoder::from_config):
///
/// ```
/// use gamut_webp::{Effort, WebpConfig, WebpEncoder, WebpMode};
///
/// let mut config = WebpConfig::default();
/// config.mode = WebpMode::Lossy;
/// config.quality = 60;
/// config.effort = Effort::Slowest;
/// assert_eq!(WebpEncoder::from_config(config).config(), config);
/// ```
///
/// `Copy`: every knob here is plain scalar data; the owned payloads (ICC profiles, Exif/XMP) live
/// on [`WebpEncoder`](crate::WebpEncoder) rather than in the config.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct WebpConfig {
    /// The bitstream mode to encode.
    pub mode: WebpMode,
    /// Quality, `0..=100`. Values above `100` behave as `100` (the encoder clamps silently) — a
    /// frozen contract.
    ///
    /// **Lossless.** The search budget, as libwebp's `quality` is for `lossless = 1` (`cwebp
    /// -lossless -q N`): within each [`effort`](Self::effort) level, a higher quality races more
    /// candidate encodings — deeper LZ77 hash chains and more colour-cache sizes — and keeps the
    /// smallest. Every candidate offered at a quality is offered at every higher one, so output
    /// size is **non-increasing in quality** as it is in effort, by construction; the decoded
    /// pixels never change. The default `75` races every candidate of the effort level but the
    /// refinements a higher quality adds; below it candidates drop out (at `0` an effort level keeps
    /// only the cheapest-searched ones), above it the refinements join (at `90` and at `100`).
    /// gamut's candidates are its own, so a quality buys the same *kind* of work it buys libwebp,
    /// not the same bytes.
    ///
    /// **Lossy.** The quality factor (higher = larger, closer to the source). It selects the VP8 base quantizer index along libwebp's `QualityToCompression` curve, so a
    /// given `quality` here means what the same `quality` means to libwebp, cwebp's `-q` and
    /// libvips' `Q`: with `c = quality / 100`, `linear_c = c·2/3` below `c = 0.75` and `2c − 1` from
    /// there up, and the index is `⌊127·(1 − linear_c^(1/3))⌋` — `127` at `0`, `26` at the default
    /// `75`, `0` at `100`. That is libwebp's base quantizer with spatial noise shaping off
    /// ([`sns_strength`](Self::sns_strength) `0`); at the default strength each segment's
    /// quantizer is modulated around it, as libwebp's are.
    pub quality: u8,
    /// Compression effort (libwebp's `method`, `0..=6`): how hard the encoder searches, and
    /// therefore how long it takes and how small the result is. Applies to **both** modes. It
    /// never changes the decoded pixels of a lossless encode; at a given [`quality`](Self::quality)
    /// a lossy one decodes differently, and levels 4 to 6 trade distortion for rate (see
    /// [`Effort`]).
    pub effort: Effort,
    /// Near-lossless strength, or `None` (the default) for off — bit-exact.
    ///
    /// Applies to [`WebpMode::Lossless`] only, and is ignored for [`WebpMode::Lossy`].
    pub near_lossless: Option<NearLossless>,
    /// Alpha quality, `0..=100` (libwebp's `alpha_quality`, cwebp's `-alpha_q`, libvips' `alpha_q`);
    /// the default `100` stores alpha losslessly. Values above `100` behave as `100`, as for
    /// [`quality`](Self::quality).
    ///
    /// Applies to [`WebpMode::Lossy`] only, where a transparent image carries its alpha in an
    /// `ALPH` chunk; a [`WebpMode::Lossless`] encode carries alpha inside the VP8L bitstream,
    /// bit-exactly, and ignores it. Below `100` the alpha plane is reduced to at most
    /// `2 + quality / 5` distinct values up to `70` (`2` at `0`, `16` at `70`) and
    /// `16 + (quality − 70) · 8` above it (`248` at `99`) — libwebp's own mapping and its own
    /// k-means level quantizer, which keeps the plane's minimum and maximum — and the `ALPH`
    /// header records the level reduction (RFC 9649 §2.7.1, `P = 1`). The reduced plane is then
    /// coded losslessly, so the decoded alpha is exactly the quantized plane — byte for byte the
    /// one libwebp produces at the same `alpha_quality`.
    ///
    /// Fewer levels usually, not always, mean fewer bytes. Grainy soft-edged masks shrink steadily
    /// as the quality falls; but at high settings (more levels than the mask has structure) the size
    /// can wander slightly either side of lossless, and a perfectly smooth ramp, which the alpha
    /// predictors already code almost for free, can grow when quantized into steps. libwebp shares
    /// both behaviours.
    pub alpha_quality: u8,
    /// Which pre-filters the `ALPH` plane tries (libwebp's `alpha_filtering`); default
    /// [`AlphaFilter::ByEffort`]. Applies to [`WebpMode::Lossy`] only, like
    /// [`alpha_quality`](Self::alpha_quality), and never changes the decoded alpha.
    pub alpha_filter: AlphaFilter,
    /// How the `ALPH` plane is stored (libwebp's `alpha_compression`); default
    /// [`AlphaCompression::Lossless`]. Applies to [`WebpMode::Lossy`] only, and never changes the
    /// decoded alpha.
    pub alpha_compression: AlphaCompression,
    /// Whether the colour under fully transparent pixels is preserved or cleaned before coding
    /// (libwebp's `exact`). The default [`Exact::ByMode`] cleans a [`WebpMode::Lossy`] encode and
    /// preserves a [`WebpMode::Lossless`] one; see [`Exact`].
    pub exact: Exact,
    /// How the lossy encoder derives 4:2:0 chroma from RGB. The default
    /// [`ChromaDownsampling::Box`] averages each 2×2 block; [`ChromaDownsampling::Sharp`] is
    /// libwebp's sharp-YUV (`use_sharp_yuv`, cwebp's `-sharp_yuv`, libvips' `smart_subsample`),
    /// byte for byte the planes libwebp converts to, which keeps sharp colour edges free of
    /// chroma halos at several times the conversion cost.
    ///
    /// Applies to [`WebpMode::Lossy`] only; lossless codes RGB directly and ignores it. Unlike
    /// libwebp, which skips sharp-YUV below 4 pixels a side, gamut applies it at every size.
    pub chroma_downsampling: ChromaDownsampling,
    /// Spatial-noise-shaping strength, `0..=100` (libwebp's `sns_strength`, cwebp's `-sns`,
    /// default `50` as in libwebp); values above `100` behave as `100`.
    ///
    /// A lossy encode analyses every macroblock's susceptibility to quantization noise (how far
    /// the spectrum of its source-predicted residual reaches), clusters the frame into up to four
    /// segments by it, and quantizes textured segments, where noise is masked, harder and flat
    /// ones more gently: segment `s` codes at `⌊127·(1 − c^(1 − 0.9·strength/100·alpha_s/128))⌋`,
    /// `c` being [`quality`](Self::quality)'s compressibility and `alpha_s` the segment's
    /// susceptibility in `-127..=127`. The chroma quantizers shift by frame-wide deltas derived the
    /// same way. These are libwebp's own analysis and formulas, so the same planes, quality,
    /// effort and strength code every macroblock at libwebp's quantizer. `0` leaves every segment
    /// at the base quantizer, which codes a single segment.
    ///
    /// Applies to [`WebpMode::Lossy`] only. Each segment also gets its own loop-filter level (see
    /// [`filter_strength`](Self::filter_strength)), and segments equal in quantizer but not in
    /// filter level stay apart, as in libwebp — so a strength of `0` codes a single segment only
    /// when the filter levels agree too (always, at a `filter_strength` of `0`).
    pub sns_strength: u8,
    /// Loop-filter (deblocking) strength, `0..=100` (libwebp's `filter_strength`, cwebp's `-f`,
    /// default `60` as in libwebp); values above `100` behave as `100`. `0` turns the loop filter
    /// off.
    ///
    /// Each segment's filter level is libwebp's `SetupFilterStrength`:
    /// `⌊min(ac_step(q_s) / 4, 63) · 5·strength / (256 + beta_s)⌋`, clipped to `63` and coded as
    /// `0` below `2`, where `q_s` is the segment's quantizer and `beta_s` (`0..=255`) its
    /// complexity among the frame's segments — flatter segments filter more gently. The frame
    /// header's level is the largest segment level. With SNS off and one segment the header
    /// carries libwebp's level for the same quality, strength and sharpness. From
    /// [`Effort::Moderate`] up libwebp can raise a level further by an edge statistic its
    /// rate-distortion mode search gathers, which gamut's encoder has no equivalent of.
    ///
    /// Applies to [`WebpMode::Lossy`] only.
    pub filter_strength: u8,
    /// Loop-filter sharpness, `0..=7` (libwebp's `filter_sharpness`, cwebp's `-sharpness`,
    /// default `0`); values above `7` behave as `7`. Written to the frame header's
    /// `sharpness_level`: a sharper setting lowers the decoder's interior-edge limits (RFC 6386
    /// §15.4), so fine detail is filtered less. It does not change the filter level — libwebp
    /// derives the level before it installs the configured sharpness, and gamut follows it.
    ///
    /// Applies to [`WebpMode::Lossy`] only.
    pub filter_sharpness: u8,
    /// The most segments a frame's macroblocks are split into, `1..=4` (libwebp's `segments`,
    /// cwebp's `-segments`, default `4`); `0` behaves as `1` and values above `4` as `4`.
    ///
    /// Segments are what [`sns_strength`](Self::sns_strength) and
    /// [`filter_strength`](Self::filter_strength) vary the quantizer and the filter level over.
    /// Those that come out equal in both are merged, so a frame may code fewer than this. With `1`
    /// the whole frame codes at one quantizer and one filter level.
    ///
    /// Applies to [`WebpMode::Lossy`] only.
    pub segments: u8,
    /// Search each segment's loop-filter level against the source rather than keep the one
    /// [`filter_strength`](Self::filter_strength) derives (libwebp's `autofilter`, cwebp's `-af`,
    /// libvips' `smart_deblock`); default `false`, as in libwebp.
    ///
    /// The search loop-filters trial copies of the finished, unfiltered reconstruction at a grid
    /// of levels and then around each segment's best, and keeps the levels whose decoded frame has
    /// the lowest squared error against the encoder's YUV source, which is what PSNR measures. It
    /// starts from the derived levels and replaces them only by measuring strictly lower, so the
    /// decoded frame's YUV PSNR is never below the one without the search, at the cost of sixteen
    /// extra loop-filter passes over the frame. Only the levels change: the coded
    /// macroblocks stay the same, so the file differs only in its loop-filter and segment
    /// headers, by a few bytes at most.
    ///
    /// libwebp scores candidates by SSIM over each macroblock's interior edges while it codes,
    /// and its result reaches the bitstream only through the segment header; gamut measures the
    /// whole filtered frame, and sets the frame level too when the frame has one segment.
    ///
    /// Applies to [`WebpMode::Lossy`] only.
    pub autofilter: bool,
    /// A byte budget for the whole file, or `None` (the default) to encode once at
    /// [`quality`](Self::quality) — libwebp's `target_size` (cwebp's `-size`, libvips'
    /// `target_size`).
    ///
    /// With a target set, a [`WebpMode::Lossy`] encode searches the quality over at most
    /// [`passes`](Self::passes) full encodes, starting at [`quality`](Self::quality), and keeps the
    /// **largest file that fits the budget**; when no pass fits, it keeps the smallest it reached.
    /// The search holds a bracket — the highest quality seen to fit and the lowest seen not to —
    /// and each pass encodes a quality strictly inside it: where the line through the two latest
    /// measured sizes meets the budget (the bracket's two ends, once both are measured), or its
    /// midpoint when no such line exists. Every pass narrows the bracket, and the search stops
    /// early once its ends are adjacent qualities. That is the tolerance: a search that runs to
    /// completion has measured a quality `q` that fits with `q + 1` measured not to (or
    /// `q = 100`), and keeps a file at least as large as `q`'s — larger only when an earlier pass
    /// fit with more bytes, which a file size that is not monotone in quality allows. The choice is
    /// by measured size, never by which pass came last. Fewer passes keep the best file found so
    /// far, which need not fit; on small synthetic images aimed at a budget some quality meets, the
    /// default three land anywhere from 2% over it to 47% under, and four land within 2% under.
    ///
    /// The budget counts every byte the encoder writes — the RIFF header, the `ALPH` chunk and
    /// any metadata included — not only the `VP8 ` bitstream libwebp's estimate counts. Applies to
    /// [`WebpMode::Lossy`] only; a lossless encode, whose size is not a quality dial, ignores it.
    /// It takes precedence over [`target_psnr`](Self::target_psnr), as in libwebp.
    pub target_size: Option<u32>,
    /// A fidelity target, or `None` (the default) to encode once at [`quality`](Self::quality) —
    /// libwebp's `target_PSNR` (cwebp's `-psnr`).
    ///
    /// The PSNR is measured as libwebp measures it, over the Y′CbCr 4:2:0 planes the encoder codes
    /// (every luma and chroma sample counted once, an exact reconstruction reporting `99` dB),
    /// against the reconstruction the coded stream decodes to. The search is
    /// [`target_size`](Self::target_size)'s, keeping the **smallest file that reaches the target**,
    /// or the highest-PSNR file it reached when none does, chosen by measured size and PSNR rather
    /// than pass order. Its tolerance is the same one quality step: run to completion, it has
    /// measured a quality `q` that reaches the target with `q − 1` measured not to (or `q = 0`),
    /// and keeps a file no larger than `q`'s. Applies to [`WebpMode::Lossy`] only, and is ignored when a `target_size` is set.
    pub target_psnr: Option<Psnr>,
    /// The most encodes a [`target_size`](Self::target_size) or
    /// [`target_psnr`](Self::target_psnr) search may run (libwebp's `pass`, libvips' `passes`);
    /// default `3`. `0` behaves as `1`, which encodes once at [`quality`](Self::quality). The
    /// search may stop sooner (see `target_size`). Without a target it is unused: the encoder
    /// runs exactly once.
    pub passes: u8,
    /// The most threads an encode may use (libwebp's `thread_level`, as a count) — the workspace's
    /// thread type, shared with `gamut-avif`, so [`std::thread::available_parallelism`] passes
    /// straight in. Defaults to one, which spawns no thread. **The output does not depend on it**;
    /// see [`WebpEncoder::with_threads`](crate::WebpEncoder::with_threads) for what runs in
    /// parallel.
    pub threads: NonZeroUsize,
}

impl Default for WebpConfig {
    fn default() -> Self {
        Self {
            mode: WebpMode::Lossless,
            quality: DEFAULT_QUALITY,
            effort: Effort::Default,
            near_lossless: None,
            alpha_quality: 100,
            alpha_filter: AlphaFilter::ByEffort,
            alpha_compression: AlphaCompression::Lossless,
            exact: Exact::ByMode,
            chroma_downsampling: ChromaDownsampling::Box,
            sns_strength: 50,
            filter_strength: 60,
            filter_sharpness: 0,
            segments: 4,
            autofilter: false,
            target_size: None,
            target_psnr: None,
            passes: DEFAULT_PASSES,
            threads: NonZeroUsize::MIN,
        }
    }
}

impl WebpConfig {
    /// Applies a lossless preset the way libwebp's `WebPConfigLosslessPreset` does (`cwebp -z N`):
    /// selects [`WebpMode::Lossless`] and sets [`effort`](Self::effort) and
    /// [`quality`](Self::quality) to the preset's pair, leaving every other field as it was.
    ///
    /// ```
    /// use gamut_webp::{Effort, LosslessPreset, WebpConfig, WebpMode};
    ///
    /// let config = WebpConfig::default().with_lossless_preset(LosslessPreset::Z9);
    /// assert_eq!(config.mode, WebpMode::Lossless);
    /// assert_eq!((config.effort, config.quality), (Effort::Slowest, 100));
    /// ```
    #[must_use]
    pub const fn with_lossless_preset(mut self, preset: LosslessPreset) -> Self {
        self.mode = WebpMode::Lossless;
        self.effort = preset.effort();
        self.quality = preset.quality();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_lossless_quality_75() {
        let c = WebpConfig::default();
        assert_eq!(c.mode, WebpMode::Lossless);
        assert_eq!(c.quality, 75);
        assert_eq!(c.effort, Effort::Default);
        assert_eq!(c.near_lossless, None);
        assert_eq!(c.alpha_quality, 100, "alpha is lossless by default");
        assert_eq!(c.alpha_filter, AlphaFilter::ByEffort);
        assert_eq!(c.alpha_compression, AlphaCompression::Lossless);
        assert_eq!(AlphaFilter::default(), AlphaFilter::ByEffort);
        assert_eq!(AlphaCompression::default(), AlphaCompression::Lossless);
        assert_eq!(c.exact, Exact::ByMode);
        assert_eq!(c.chroma_downsampling, ChromaDownsampling::Box);
        assert_eq!(c.sns_strength, 50, "libwebp's default");
        assert_eq!(c.filter_strength, 60, "libwebp's default");
        assert_eq!(c.filter_sharpness, 0, "libwebp's default");
        assert_eq!(c.segments, 4, "libwebp's default");
        assert!(!c.autofilter, "libwebp's default");
        assert_eq!(
            (c.target_size, c.target_psnr),
            (None, None),
            "no rate target"
        );
        assert_eq!(c.passes, 3, "libvips' default once a target is set");
        assert_eq!(c.threads, NonZeroUsize::MIN, "one thread: nothing spawned");
        assert_eq!(Exact::default(), Exact::ByMode);
        assert_eq!(WebpMode::default(), WebpMode::Lossless);
    }

    /// The per-mode default is libwebp's for lossy (clean) and bit-exact for lossless (preserve);
    /// the explicit settings apply in both modes alike.
    #[test]
    fn exact_resolves_per_mode() {
        for (exact, lossless, lossy) in [
            (Exact::ByMode, true, false),
            (Exact::Preserve, true, true),
            (Exact::Clean, false, false),
        ] {
            assert_eq!(exact.preserves(WebpMode::Lossless), lossless, "{exact:?}");
            assert_eq!(exact.preserves(WebpMode::Lossy), lossy, "{exact:?}");
        }
    }

    #[test]
    fn exact_discriminants_are_permanent() {
        assert_eq!(Exact::ByMode as u8, 0);
        assert_eq!(Exact::Preserve as u8, 1);
        assert_eq!(Exact::Clean as u8, 2);
    }

    #[test]
    fn alpha_filter_and_compression_discriminants_are_permanent() {
        assert_eq!(AlphaFilter::ByEffort as u8, 0);
        assert_eq!(AlphaFilter::None as u8, 1);
        assert_eq!(AlphaFilter::Fast as u8, 2);
        assert_eq!(AlphaFilter::Best as u8, 3);
        assert_eq!(AlphaCompression::Lossless as u8, 0);
        assert_eq!(AlphaCompression::Raw as u8, 1);
    }

    #[test]
    fn mode_discriminants_are_permanent() {
        assert_eq!(WebpMode::Lossless as u8, 0);
        assert_eq!(WebpMode::Lossy as u8, 1);
    }

    #[test]
    fn near_lossless_rejects_the_off_sentinel_and_maps_libwebp_values() {
        // `100` is libwebp's "off"; representing it as a strength would let a stray value silently
        // disable preprocessing, and an unset `0` silently mean *maximum* loss.
        assert!(NearLossless::new(0).is_ok());
        assert!(NearLossless::new(99).is_ok());
        assert!(NearLossless::new(100).is_err());
        assert!(NearLossless::new(u8::MAX).is_err());
        assert_eq!(NearLossless::from_libwebp_strength(100), None);
        assert_eq!(NearLossless::from_libwebp_strength(u8::MAX), None);
        assert_eq!(
            NearLossless::from_libwebp_strength(60).map(NearLossless::get),
            Some(60)
        );
    }

    #[test]
    fn near_lossless_bits_follow_libwebps_table() {
        // The bits are the frozen half of the contract: the deviation bound derives from them, so
        // pin every boundary of `5 - strength / 20`.
        for (strength, bits) in [
            (0u8, 5u8),
            (19, 5),
            (20, 4),
            (39, 4),
            (40, 3),
            (59, 3),
            (60, 2),
            (79, 2),
            (80, 1),
            (99, 1),
        ] {
            let nl = NearLossless::new(strength).expect("in range");
            assert_eq!(nl.bits(), bits, "strength {strength}");
            assert_eq!(
                nl.max_deviation(),
                1u16 << (bits - 1),
                "strength {strength}"
            );
        }
    }

    #[test]
    fn psnr_converts_between_hundredths_and_decibels() {
        assert_eq!(Psnr::from_db(42.5), Some(Psnr::from_hundredths(4250)));
        assert_eq!(Psnr::from_db(0.004), Some(Psnr::from_hundredths(0)));
        assert_eq!(Psnr::from_db(30.126), Some(Psnr::from_hundredths(3013)));
        assert_eq!(Psnr::from_db(655.35), Some(Psnr::from_hundredths(u16::MAX)));
        assert_eq!(Psnr::from_hundredths(4250).hundredths(), 4250);
        assert_eq!(Psnr::from_hundredths(4250).db(), 42.5);
        for refused in [-0.01, 655.36, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(Psnr::from_db(refused), None, "{refused}");
        }
    }

    #[test]
    fn lossless_preset_level_round_trips_over_the_full_range() {
        for level in 0..=9u8 {
            let preset = LosslessPreset::from_level(level).expect("0..=9 is in range");
            assert_eq!(preset.level(), level);
        }
        assert_eq!(LosslessPreset::Z0.level(), 0);
        assert_eq!(LosslessPreset::Z9.level(), 9);
        assert_eq!(LosslessPreset::from_level(10), None);
        assert_eq!(LosslessPreset::from_level(u8::MAX), None);
    }

    #[test]
    fn lossless_presets_follow_libwebps_table() {
        // libwebp's `kLosslessPresets`; `tests/oracle.rs` checks the same pairs against the linked
        // library's `WebPConfigLosslessPreset`.
        let table: Vec<(u8, u8)> = (0..=9u8)
            .map(|l| {
                let p = LosslessPreset::from_level(l).expect("0..=9");
                (p.effort().level(), p.quality())
            })
            .collect();
        assert_eq!(
            table,
            [
                (0, 0),
                (1, 20),
                (2, 25),
                (3, 30),
                (3, 50),
                (4, 50),
                (4, 75),
                (4, 90),
                (5, 90),
                (6, 100)
            ]
        );
    }

    #[test]
    fn with_lossless_preset_sets_mode_effort_and_quality_only() {
        let base = WebpConfig {
            mode: WebpMode::Lossy,
            near_lossless: NearLossless::from_libwebp_strength(40),
            alpha_quality: 41,
            exact: Exact::Clean,
            ..WebpConfig::default()
        };
        let got = base.with_lossless_preset(LosslessPreset::Z3);
        assert_eq!(
            got,
            WebpConfig {
                mode: WebpMode::Lossless,
                effort: Effort::Moderate,
                quality: 30,
                ..base
            }
        );
    }

    #[test]
    fn effort_level_round_trips_over_the_full_range() {
        // The discriminants are the libwebp `method` numbers and are a permanent part of the
        // contract, so pin both directions across the whole range plus the rejected values.
        for level in 0..=6u8 {
            let effort = Effort::from_level(level).expect("0..=6 is in range");
            assert_eq!(effort.level(), level);
        }
        assert_eq!(Effort::Fastest.level(), 0);
        assert_eq!(Effort::Default.level(), 4);
        assert_eq!(Effort::Slowest.level(), 6);
        assert_eq!(Effort::from_level(7), None);
        assert_eq!(Effort::from_level(u8::MAX), None);
        assert_eq!(Effort::default(), Effort::Default);
    }
}

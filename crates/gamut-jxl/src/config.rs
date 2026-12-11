//! Encoder configuration: the [`Effort`] speed/density dial, the [`ModularMode`] coding-tool
//! selector, the [`FrameSettings`] per-frame overrides (over [`Toggle`],
//! [`ProgressiveDc`] and [`DecodingSpeed`]), the validated lossy [`Distance`] newtype, the output
//! [`Container`] selector, the [`ColorSpec`] colour signalling, and the internal [`Mode`] that makes
//! a lossless-with-a-distance state unrepresentable.

use gamut_core::{Error, Result};

/// Encoder effort: the speed/density trade-off, from fastest ([`Effort::Lightning`]) to densest
/// ([`Effort::Glacier`]).
///
/// Maps directly onto libjxl's `JXL_ENC_FRAME_SETTING_EFFORT` levels `1..=10`; higher effort spends
/// more time searching for a smaller file at the same quality. The named variants are libjxl's own
/// codenames. The default is [`Effort::Squirrel`] (level 7), matching libjxl's default.
///
/// libjxl's level 11 ("tectonic plate") is expert-gated behind `JxlEncoderAllowExpertOptions` and is
/// deliberately out of scope, so this enum caps at level 10 today; it is `#[non_exhaustive]` so a
/// level libjxl adds can be appended.
///
/// The discriminant of each variant is its libjxl level, permanent and append-only.
#[repr(u8)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Effort {
    /// Level 1 — the fastest, lowest-density setting.
    Lightning = 1,
    /// Level 2.
    Thunder = 2,
    /// Level 3.
    Falcon = 3,
    /// Level 4.
    Cheetah = 4,
    /// Level 5.
    Hare = 5,
    /// Level 6.
    Wombat = 6,
    /// Level 7 — libjxl's default, a balanced speed/density point.
    #[default]
    Squirrel = 7,
    /// Level 8.
    Kitten = 8,
    /// Level 9.
    Tortoise = 9,
    /// Level 10 — the slowest, highest-density setting.
    Glacier = 10,
}

impl Effort {
    /// The libjxl effort level (`1..=10`) this variant selects: its discriminant.
    #[must_use]
    pub const fn level(self) -> u8 {
        self as u8
    }

    /// The [`Effort`] for a libjxl effort level, or `None` if `level` is outside `1..=10`.
    ///
    /// The inverse of [`Effort::level`]; handy for wiring up a numeric CLI flag.
    #[must_use]
    pub const fn from_level(level: u8) -> Option<Self> {
        Some(match level {
            1 => Self::Lightning,
            2 => Self::Thunder,
            3 => Self::Falcon,
            4 => Self::Cheetah,
            5 => Self::Hare,
            6 => Self::Wombat,
            7 => Self::Squirrel,
            8 => Self::Kitten,
            9 => Self::Tortoise,
            10 => Self::Glacier,
            _ => return None,
        })
    }
}

/// Which of JPEG XL's two coding tools the encoder is told to use.
///
/// JPEG XL codes an image either with **VarDCT** — the variable-block-size DCT path, XYB colour and
/// perceptual quantisation, aimed at photographic material — or with **Modular**, the
/// predictor/transform path that also underpins lossless coding. Maps directly onto libjxl's
/// `JXL_ENC_FRAME_SETTING_MODULAR`, whose three states are `-1` (encoder chooses), `0` (VarDCT) and
/// `1` (Modular).
///
/// The default is [`ModularMode::Auto`], which leaves the choice to libjxl and emits exactly the
/// bytes gamut produced before this knob existed — the option is not sent at all.
///
/// Two things worth knowing before reaching for a forced mode:
///
/// - **Lossless is already Modular.** [`JxlEncoder::lossless`](crate::JxlEncoder::lossless) makes
///   libjxl select Modular regardless of this setting, so [`ModularMode::Modular`] is redundant
///   there and [`ModularMode::VarDct`] is a contradiction the encoder **rejects** rather than
///   silently ignore.
/// - **Forcing Modular usually costs rate on lossy photos.** Above roughly
///   [`Distance`] `0.5` the VarDCT path is the denser choice for photographic input. This knob
///   exists so a stream can be produced under a *deliberately chosen* coding tool — for
///   comparison, or for synthetic/screenshot-like material Modular suits — not as a quality dial.
///
/// The discriminants are permanent and append-only, like [`Toggle`]'s; they are not libjxl's
/// option values — [`ModularMode::option_value`] is the mapping. JPEG XL has exactly these two
/// coding tools, so the enum is exhaustive.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ModularMode {
    /// Let libjxl choose the coding tool (libjxl option value `-1`); the default.
    #[default]
    Auto = 0,
    /// Force the VarDCT path (libjxl option value `0`).
    VarDct = 1,
    /// Force the Modular path (libjxl option value `1`).
    Modular = 2,
}

impl ModularMode {
    /// The libjxl `JXL_ENC_FRAME_SETTING_MODULAR` value (`-1`, `0` or `1`) this variant selects.
    #[must_use]
    pub const fn option_value(self) -> i32 {
        self as i32 - 1
    }

    /// The [`ModularMode`] for a libjxl option value, or `None` if `value` is outside `-1..=1`.
    ///
    /// The inverse of [`ModularMode::option_value`]; handy for wiring up a numeric CLI flag.
    #[must_use]
    pub const fn from_option_value(value: i32) -> Option<Self> {
        Some(match value {
            -1 => Self::Auto,
            0 => Self::VarDct,
            1 => Self::Modular,
            _ => return None,
        })
    }
}

/// A libjxl on/off frame setting that can also be left to the encoder.
///
/// Several libjxl frame settings are tri-state: `-1` lets the encoder decide, `0` turns the feature
/// off and `1` turns it on. [`Toggle::EncoderDefault`] — the default — leaves the setting
/// **unsent**, so libjxl's own choice applies and the stream is byte-identical to one encoded
/// without naming the knob at all. Used by [`FrameSettings`] for the AC progressions and
/// responsive mode.
///
/// The discriminants are permanent and append-only (a C caller may name them as constants); they
/// are not libjxl's option values — [`Toggle::option_value`] is the mapping.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Toggle {
    /// Leave the setting unsent so libjxl chooses; the default.
    #[default]
    EncoderDefault = 0,
    /// Turn the feature off (libjxl option value `0`).
    Off = 1,
    /// Turn the feature on (libjxl option value `1`).
    On = 2,
}

impl Toggle {
    /// The libjxl option value this variant sends, or `None` for [`Toggle::EncoderDefault`], which
    /// sends nothing.
    #[must_use]
    pub fn option_value(self) -> Option<i32> {
        match self {
            Self::EncoderDefault => None,
            Self::Off => Some(0),
            Self::On => Some(1),
        }
    }
}

/// libjxl's progressive-DC frame setting (`JXL_ENC_FRAME_SETTING_PROGRESSIVE_DC`): how many
/// lower-resolution DC passes a VarDCT frame carries ahead of the full-resolution data.
///
/// [`ProgressiveDc::EncoderDefault`] — the default — leaves the setting **unsent**, so libjxl's own
/// choice applies. The discriminants are permanent and append-only; [`ProgressiveDc::option_value`]
/// is the mapping onto libjxl's values.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ProgressiveDc {
    /// Leave the setting unsent so libjxl chooses; the default.
    #[default]
    EncoderDefault = 0,
    /// No lower-resolution DC pass (libjxl option value `0`).
    Off = 1,
    /// One extra 64×64-downscaled pass (libjxl option value `1`).
    OneLevel = 2,
    /// A 512×512- and a 64×64-downscaled pass (libjxl option value `2`).
    TwoLevels = 3,
}

impl ProgressiveDc {
    /// The libjxl option value this variant sends, or `None` for
    /// [`ProgressiveDc::EncoderDefault`], which sends nothing.
    #[must_use]
    pub fn option_value(self) -> Option<i32> {
        match self {
            Self::EncoderDefault => None,
            Self::Off => Some(0),
            Self::OneLevel => Some(1),
            Self::TwoLevels => Some(2),
        }
    }
}

/// libjxl's decoding-speed tier (`JXL_ENC_FRAME_SETTING_DECODING_SPEED`): trades density for a
/// faster decode, from [`DecodingSpeed::Tier0`] (slowest to decode, densest) to
/// [`DecodingSpeed::Tier4`] (fastest to decode).
///
/// [`DecodingSpeed::EncoderDefault`] — the default — leaves the setting **unsent**. libjxl's own
/// default is tier `0`, but that is libjxl's choice to make, so gamut does not restate it. The
/// discriminants are permanent and append-only; [`DecodingSpeed::option_value`] is the mapping
/// onto libjxl's tiers.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DecodingSpeed {
    /// Leave the setting unsent so libjxl chooses; the default.
    #[default]
    EncoderDefault = 0,
    /// Tier `0`: slowest to decode, best quality for the size.
    Tier0 = 1,
    /// Tier `1`.
    Tier1 = 2,
    /// Tier `2`.
    Tier2 = 3,
    /// Tier `3`.
    Tier3 = 4,
    /// Tier `4`: fastest to decode, at some cost in quality for the size.
    Tier4 = 5,
}

impl DecodingSpeed {
    /// The libjxl tier (`0..=4`) this variant sends, or `None` for
    /// [`DecodingSpeed::EncoderDefault`], which sends nothing.
    #[must_use]
    pub fn option_value(self) -> Option<i32> {
        match self {
            Self::EncoderDefault => None,
            Self::Tier0 => Some(0),
            Self::Tier1 => Some(1),
            Self::Tier2 => Some(2),
            Self::Tier3 => Some(3),
            Self::Tier4 => Some(4),
        }
    }
}

/// libjxl's per-frame encoder settings beyond the mode, effort and coding tool, each left to libjxl
/// unless set.
///
/// Plain `Copy` data, built from [`FrameSettings::default`] with the chainable `with_*` methods and
/// handed to [`JxlEncoder::with_frame_settings`](crate::JxlEncoder::with_frame_settings):
///
/// | Setting | libjxl frame setting | Mainly shapes |
/// | --- | --- | --- |
/// | [`progressive_ac`](Self::progressive_ac) | `PROGRESSIVE_AC` (spectral AC progression) | VarDCT |
/// | [`qprogressive_ac`](Self::qprogressive_ac) | `QPROGRESSIVE_AC` (quantized AC progression) | VarDCT |
/// | [`progressive_dc`](Self::progressive_dc) | `PROGRESSIVE_DC` (lower-resolution DC passes) | VarDCT |
/// | [`responsive`](Self::responsive) | `RESPONSIVE` (progressive Modular) | Modular parts |
/// | [`decoding_speed`](Self::decoding_speed) | `DECODING_SPEED` (tier `0..=4`) | both |
/// | [`keep_invisible`](Self::keep_invisible) | `KEEP_INVISIBLE` (colour under alpha `0`) | images with alpha |
/// | [`brotli_effort`](Self::brotli_effort) | `BROTLI_EFFORT` (`0..=11`) | JPEG recompression data |
/// | [`photon_noise_iso`](Self::photon_noise_iso) | `PHOTON_NOISE` (film-grain synthesis) | VarDCT |
///
/// Every field defaults to its encoder-default value, which leaves that setting **unsent**, so
/// the default value encodes exactly as an encoder that never named it. A set field is forwarded to
/// libjxl as-is, and how the settings combine is libjxl's behaviour, reproduced rather than
/// second-guessed: an AC progression also turns responsive mode on, and on a lossless (Modular)
/// frame additionally forces the quantized progression; responsive mode also governs the
/// Modular-coded parts of a lossy VarDCT frame; a lossless frame keeps invisible pixels unless
/// [`keep_invisible`](Self::keep_invisible) is `Off`, a lossy one drops them unless it is `On`.
///
/// [`Effort`] and [`ModularMode`] are libjxl frame settings too, but predate this struct and stay
/// separate builders on the encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct FrameSettings {
    /// Spectral progression of the VarDCT AC coefficients.
    progressive_ac: Toggle,
    /// Quantization (least-significant-bit) progression of the VarDCT AC coefficients.
    qprogressive_ac: Toggle,
    /// Lower-resolution DC passes.
    progressive_dc: ProgressiveDc,
    /// Progressive (responsive) Modular encoding.
    responsive: Toggle,
    /// The decoding-speed tier.
    decoding_speed: DecodingSpeed,
    /// Whether the colour of fully transparent pixels is preserved.
    keep_invisible: Toggle,
    /// The Brotli effort (`0..=11`), or `None` to leave it to libjxl.
    brotli_effort: Option<u8>,
    /// The photon-noise ISO, or `None` to leave it to libjxl (which adds none).
    photon_noise_iso: Option<u32>,
}

// Not `const fn`: cargo-mutants' `Default::default()` body replacement is unviable in a const fn,
// which would leave every builder and getter here outside the mutation gate.
impl FrameSettings {
    /// Sets the spectral AC progression (`PROGRESSIVE_AC`). Returns the updated settings.
    #[must_use]
    pub fn with_progressive_ac(mut self, progressive_ac: Toggle) -> Self {
        self.progressive_ac = progressive_ac;
        self
    }

    /// Sets the quantization AC progression (`QPROGRESSIVE_AC`). Returns the updated settings.
    #[must_use]
    pub fn with_qprogressive_ac(mut self, qprogressive_ac: Toggle) -> Self {
        self.qprogressive_ac = qprogressive_ac;
        self
    }

    /// Sets the lower-resolution DC passes (`PROGRESSIVE_DC`). Returns the updated settings.
    #[must_use]
    pub fn with_progressive_dc(mut self, progressive_dc: ProgressiveDc) -> Self {
        self.progressive_dc = progressive_dc;
        self
    }

    /// Sets progressive (responsive) Modular encoding (`RESPONSIVE`). Returns the updated settings.
    #[must_use]
    pub fn with_responsive(mut self, responsive: Toggle) -> Self {
        self.responsive = responsive;
        self
    }

    /// Sets the decoding-speed tier (`DECODING_SPEED`). Returns the updated settings.
    #[must_use]
    pub fn with_decoding_speed(mut self, decoding_speed: DecodingSpeed) -> Self {
        self.decoding_speed = decoding_speed;
        self
    }

    /// Sets whether the colour of fully transparent (alpha `0`) pixels is preserved
    /// (`KEEP_INVISIBLE`). Returns the updated settings.
    ///
    /// libjxl's own choice, [`Toggle::EncoderDefault`], keeps them in a lossless frame and lets a
    /// lossy one replace them with whatever codes cheapest; `On` keeps them in a lossy frame too
    /// (e.g. for an image whose alpha is later edited), and `Off` lets even a lossless frame
    /// discard them — the decoded image is then bit-exact only where alpha is non-zero. An image
    /// without alpha has no invisible pixels, so the setting changes nothing there.
    #[must_use]
    pub fn with_keep_invisible(mut self, keep_invisible: Toggle) -> Self {
        self.keep_invisible = keep_invisible;
        self
    }

    /// Sets the Brotli effort, `0` (fastest) to `11` (densest) (`BROTLI_EFFORT`). Returns the
    /// updated settings.
    ///
    /// libjxl uses Brotli for the JPEG reconstruction data of
    /// [`JxlEncoder::recompress_jpeg`](crate::JxlEncoder::recompress_jpeg) (the one path where this
    /// setting is forwarded and observable: unset, libjxl derives it from the [`Effort`]) and for
    /// compressed metadata boxes, which gamut does not write — so a pixel encode's bytes do not
    /// depend on it. An effort above `11` is refused with a typed error when encoding.
    #[must_use]
    pub fn with_brotli_effort(mut self, brotli_effort: u8) -> Self {
        self.brotli_effort = Some(brotli_effort);
        self
    }

    /// Sets photon-noise synthesis at the given ISO-like strength (`PHOTON_NOISE`, `cjxl
    /// --photon_noise_iso`). Returns the updated settings.
    ///
    /// The encoder signals film-grain noise for the decoder to add, the grainier the higher the ISO
    /// — `100` is subtle, `3200` heavy; `0` adds none, as unset does. It is a VarDCT (lossy) tool;
    /// libjxl leaves a lossless frame's samples exact. Forwarded to libjxl's float setting as an
    /// `f32`, exact for every ISO up to `2^24`.
    #[must_use]
    pub fn with_photon_noise_iso(mut self, iso: u32) -> Self {
        self.photon_noise_iso = Some(iso);
        self
    }

    /// Refuses a set value libjxl would reject, so neither the built-in encoder nor a pushed
    /// backend ever sees it: today only a [`brotli_effort`](Self::brotli_effort) above `11`.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for a
    /// Brotli effort above `11`.
    pub(crate) fn validate(&self) -> Result<()> {
        if self.brotli_effort.is_some_and(|effort| effort > 11) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: Brotli effort must be in 0..=11",
            ));
        }
        Ok(())
    }

    /// The spectral AC progression setting.
    #[must_use]
    pub fn progressive_ac(&self) -> Toggle {
        self.progressive_ac
    }

    /// The quantization AC progression setting.
    #[must_use]
    pub fn qprogressive_ac(&self) -> Toggle {
        self.qprogressive_ac
    }

    /// The lower-resolution DC pass setting.
    #[must_use]
    pub fn progressive_dc(&self) -> ProgressiveDc {
        self.progressive_dc
    }

    /// The responsive (progressive Modular) setting.
    #[must_use]
    pub fn responsive(&self) -> Toggle {
        self.responsive
    }

    /// The decoding-speed tier setting.
    #[must_use]
    pub fn decoding_speed(&self) -> DecodingSpeed {
        self.decoding_speed
    }

    /// The invisible-pixel preservation setting.
    #[must_use]
    pub fn keep_invisible(&self) -> Toggle {
        self.keep_invisible
    }

    /// The Brotli effort, or `None` when left to libjxl.
    #[must_use]
    pub fn brotli_effort(&self) -> Option<u8> {
        self.brotli_effort
    }

    /// The photon-noise ISO, or `None` when left to libjxl.
    #[must_use]
    pub fn photon_noise_iso(&self) -> Option<u32> {
        self.photon_noise_iso
    }
}

/// A validated Butteraugli target distance for lossy encoding.
///
/// The distance is libjxl's perceptual quality dial: `1.0` is "visually lossless" (the default) and
/// larger values trade visual quality for a smaller file, up to the maximum of `25.0`. A [`Distance`]
/// is guaranteed finite and in the half-open range `(0.0, 25.0]`.
///
/// `0.0` — libjxl's "mathematically lossless" sentinel — is deliberately **rejected**: lossless is a
/// distinct mode ([`crate::JxlEncoder::lossless`]), not a point on the lossy quality scale, and
/// keeping the two apart means a lossy configuration can never silently become lossless (or the
/// reverse) through a stray value.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Distance(f32);

impl Distance {
    /// Creates a [`Distance`], rejecting non-finite values and anything outside `(0.0, 25.0]`.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `distance` is NaN or infinite, is `0.0` or negative, or exceeds `25.0`.
    pub fn new(distance: f32) -> Result<Self> {
        if distance.is_finite() && distance > 0.0 && distance <= 25.0 {
            Ok(Self(distance))
        } else {
            Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: distance must be finite and in (0, 25]",
            ))
        }
    }

    /// The distance libjxl's `JxlEncoderDistanceFromQuality` — the mapping behind `cjxl -q` —
    /// assigns to a JPEG-style `quality`, for callers whose rate axis is a quality number.
    ///
    /// The result is bit-identical to libjxl 0.12.0's: from `quality = 30` up it is the line
    /// `0.1 + (100 − quality) · 0.09` (so `90` maps to `1.0` and qualities just below `100`
    /// approach `0.1`), and below `30` the parabola `53/3000 · quality² − 23/20 · quality + 25`,
    /// which meets the line at `30` and reaches `25.0` at `quality = 0`. libjxl evaluates it in
    /// double precision from an `f32` quality, and so does this.
    ///
    /// Quality is a second spelling of the distance, not a new dial: the encoder still runs at the
    /// returned [`Distance`].
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `quality` is `100` or more — libjxl maps those to distance `0`, its lossless sentinel, and
    /// lossless is the separate [`JxlEncoder::lossless`](crate::JxlEncoder::lossless) mode, as for
    /// [`Distance::new`] — or if `quality` is NaN or below `0`, where the mapping leaves
    /// `(0.0, 25.0]`.
    pub fn from_quality(quality: f32) -> Result<Self> {
        if quality >= 100.0 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: quality 100 and above is lossless; use JxlEncoder::lossless",
            ));
        }
        // Transcribed from libjxl's `encode.cc`, keeping its C promotions: `100 - quality` is an
        // `f32` subtraction, and the products with the `double` literals are `f64`.
        let distance = if quality >= 30.0 {
            0.1 + f64::from(100.0 - quality) * 0.09
        } else {
            let q = f64::from(quality);
            53.0 / 3000.0 * q * q - 23.0 / 20.0 * q + 25.0
        };
        // Narrowing to `f32` is libjxl's own return conversion; a NaN or negative quality lands
        // outside `(0, 25]` and is refused there.
        Self::new(distance as f32)
    }

    /// The wrapped distance value.
    #[must_use]
    pub fn get(self) -> f32 {
        self.0
    }
}

impl Default for Distance {
    /// The "visually lossless" default distance of `1.0`.
    fn default() -> Self {
        Self(1.0)
    }
}

/// A validated Butteraugli target distance for the **alpha** channel, coded apart from the colour
/// [`Distance`] (libjxl's `JxlEncoderSetExtraChannelDistance`, `cjxl -a`).
///
/// Unlike [`Distance`] this one includes `0.0`, which here means **lossless alpha** — the case it
/// exists for: a lossy colour image whose alpha must survive bit-exact
/// ([`AlphaDistance::LOSSLESS`]). An [`AlphaDistance`] is guaranteed finite and in the closed range
/// `[0.0, 25.0]`; libjxl raises a positive value below `0.01` to `0.01`. Set it with
/// [`JxlEncoder::with_alpha_distance`](crate::JxlEncoder::with_alpha_distance).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct AlphaDistance(f32);

impl AlphaDistance {
    /// Lossless alpha: distance `0.0`.
    pub const LOSSLESS: Self = Self(0.0);

    /// Creates an [`AlphaDistance`], rejecting non-finite values and anything outside
    /// `[0.0, 25.0]`.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `distance` is NaN or infinite, negative, or exceeds `25.0`.
    pub fn new(distance: f32) -> Result<Self> {
        // NaN and the infinities fall outside the range too.
        if (0.0..=25.0).contains(&distance) {
            Ok(Self(distance))
        } else {
            Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: alpha distance must be finite and in [0, 25]",
            ))
        }
    }

    /// The wrapped distance value.
    #[must_use]
    pub fn get(self) -> f32 {
        self.0
    }

    /// Whether the alpha channel is coded losslessly (distance `0.0`).
    #[must_use]
    pub fn is_lossless(self) -> bool {
        self.0 == 0.0
    }
}

impl From<Distance> for AlphaDistance {
    /// The same distance for alpha as a colour [`Distance`]: every [`Distance`] is a valid
    /// [`AlphaDistance`].
    fn from(distance: Distance) -> Self {
        Self(distance.get())
    }
}

/// Which JPEG XL byte stream the encoder emits.
///
/// The two share the same coded image but differ in framing:
///
/// - [`Container::Codestream`] — a bare JPEG XL codestream, starting with the 2-byte signature
///   `0xFF 0x0A`. The smallest option; carries no room for metadata boxes.
/// - [`Container::IsoBmff`] — the ISO BMFF container (`.jxl` file format), starting with the 12-byte
///   box signature `00 00 00 0C 4A 58 4C 20 0D 0A 87 0A`. The framing needed to attach Exif/XMP/JUMBF
///   metadata boxes.
///
/// The discriminants are permanent. JPEG XL (ISO/IEC 18181-2) defines exactly these two framings,
/// so the enum is exhaustive.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Container {
    /// A bare codestream (signature `0xFF 0x0A`); the default.
    #[default]
    Codestream = 0,
    /// The ISO BMFF `.jxl` container (12-byte box signature).
    IsoBmff = 1,
}

/// The colour interpretation the encoder signals for the pixel samples.
///
/// JPEG XL separates the coded samples from their colour meaning: the encoder never converts the
/// caller's pixels between colour spaces, it *signals* how they are to be interpreted. The default
/// is [`ColorSpec::Srgb`], matching how 8/16-bit integer buffers are conventionally produced.
///
/// - [`ColorSpec::Srgb`] — standard sRGB (IEC 61966-2-1): sRGB primaries, D65, the sRGB transfer
///   curve. Gray images signal the same transfer curve with luminance-only samples.
/// - [`ColorSpec::LinearSrgb`] — sRGB primaries and D65 with a **linear** transfer function, for
///   samples that are already linear light.
/// - [`ColorSpec::Pq`] — Rec. ITU-R BT.2100 with the SMPTE ST 2084 (PQ) transfer function, the
///   HDR10-style encoding for absolute-luminance HDR samples (typically 16-bit).
/// - [`ColorSpec::Hlg`] — Rec. ITU-R BT.2100 with the Hybrid Log-Gamma transfer function, the
///   scene-referred broadcast HDR encoding.
///
/// An embedded ICC profile is not a [`ColorSpec`]: it is set with
/// [`JxlEncoder::with_icc_profile`](crate::JxlEncoder::with_icc_profile), and while one is set it
/// *is* the stream's colour encoding.
///
/// The discriminants are permanent and append-only; the enum is `#[non_exhaustive]` so a further
/// structured encoding can be added.
#[repr(u8)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ColorSpec {
    /// Standard (gamma-encoded) sRGB; the default.
    #[default]
    Srgb = 0,
    /// sRGB primaries and white point with a linear transfer function.
    LinearSrgb = 1,
    /// Rec. BT.2100 primaries with the SMPTE ST 2084 (PQ) transfer function.
    Pq = 2,
    /// Rec. BT.2100 primaries with the Hybrid Log-Gamma (HLG) transfer function.
    Hlg = 3,
}

/// Validates that an ICC profile is plausibly attachable to an image with the given colour family:
/// long enough to carry a header, and with a data colour space signature (header bytes 16..20)
/// matching grayscale (`GRAY`) vs colour (`RGB `).
///
/// This is a cheap structural pre-check so an obvious mismatch is a clear typed error before the
/// bytes reach libjxl; full profile validation remains libjxl's job.
#[cfg(all(
    feature = "encode",
    any(not(target_arch = "wasm32"), target_os = "emscripten")
))]
pub(crate) fn validate_icc(icc: &[u8], is_gray: bool) -> Result<()> {
    // The fixed ICC header is 128 bytes; anything shorter cannot be a profile at all.
    if icc.len() < 128 {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "JXL: ICC profile is too short",
        ));
    }
    let space = &icc[16..20];
    let expected: &[u8; 4] = if is_gray { b"GRAY" } else { b"RGB " };
    if space != expected {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "JXL: ICC profile color space does not match the image layout",
        ));
    }
    Ok(())
}

/// The encoder's lossless-vs-lossy state.
///
/// Kept private so that the invalid combination — lossless *and* a distance — is unrepresentable:
/// [`Mode::Lossless`] carries no distance, and [`Mode::Lossy`] always carries a validated one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    /// Mathematically lossless: the decoded image is bit-exact to the input.
    Lossless,
    /// Lossy at the given Butteraugli [`Distance`].
    Lossy(Distance),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effort_level_round_trips_over_full_range() {
        // Every variant maps to a distinct 1..=10 level and back.
        let all = [
            Effort::Lightning,
            Effort::Thunder,
            Effort::Falcon,
            Effort::Cheetah,
            Effort::Hare,
            Effort::Wombat,
            Effort::Squirrel,
            Effort::Kitten,
            Effort::Tortoise,
            Effort::Glacier,
        ];
        for (i, e) in all.into_iter().enumerate() {
            let level = (i + 1) as u8;
            assert_eq!(e.level(), level, "{e:?} level");
            assert_eq!(Effort::from_level(level), Some(e), "from_level({level})");
        }
        // Exhaustive 1..=10 coverage: no gaps, no aliasing.
        for level in 1..=10u8 {
            assert_eq!(Effort::from_level(level).unwrap().level(), level);
        }
    }

    #[test]
    fn effort_from_level_rejects_out_of_range() {
        assert_eq!(Effort::from_level(0), None);
        assert_eq!(Effort::from_level(11), None);
        assert_eq!(Effort::from_level(255), None);
    }

    #[test]
    fn effort_default_is_squirrel() {
        assert_eq!(Effort::default(), Effort::Squirrel);
        assert_eq!(Effort::default().level(), 7);
    }

    #[test]
    fn modular_mode_option_value_round_trips_over_full_range() {
        // Every variant maps to a distinct -1..=1 libjxl value and back.
        let all = [ModularMode::Auto, ModularMode::VarDct, ModularMode::Modular];
        for (i, m) in all.into_iter().enumerate() {
            let value = i as i32 - 1;
            assert_eq!(m.option_value(), value, "{m:?} option value");
            assert_eq!(
                ModularMode::from_option_value(value),
                Some(m),
                "from_option_value({value})"
            );
        }
        // Exhaustive -1..=1 coverage: no gaps, no aliasing.
        for value in -1..=1i32 {
            assert_eq!(
                ModularMode::from_option_value(value)
                    .unwrap()
                    .option_value(),
                value
            );
        }
    }

    #[test]
    fn modular_mode_from_option_value_rejects_out_of_range() {
        assert_eq!(ModularMode::from_option_value(-2), None);
        assert_eq!(ModularMode::from_option_value(2), None);
        assert_eq!(ModularMode::from_option_value(i32::MIN), None);
        assert_eq!(ModularMode::from_option_value(i32::MAX), None);
    }

    #[test]
    fn modular_mode_default_is_auto() {
        assert_eq!(ModularMode::default(), ModularMode::Auto);
        assert_eq!(ModularMode::default().option_value(), -1);
    }

    #[test]
    fn toggle_option_values_are_libjxl_s_tri_state() {
        assert_eq!(Toggle::EncoderDefault.option_value(), None);
        assert_eq!(Toggle::Off.option_value(), Some(0));
        assert_eq!(Toggle::On.option_value(), Some(1));
        assert_eq!(Toggle::default(), Toggle::EncoderDefault);
    }

    #[test]
    fn toggle_discriminants_are_permanent() {
        assert_eq!(Toggle::EncoderDefault as u8, 0);
        assert_eq!(Toggle::Off as u8, 1);
        assert_eq!(Toggle::On as u8, 2);
    }

    #[test]
    fn progressive_dc_option_values_cover_libjxl_s_range() {
        assert_eq!(ProgressiveDc::EncoderDefault.option_value(), None);
        assert_eq!(ProgressiveDc::Off.option_value(), Some(0));
        assert_eq!(ProgressiveDc::OneLevel.option_value(), Some(1));
        assert_eq!(ProgressiveDc::TwoLevels.option_value(), Some(2));
        assert_eq!(ProgressiveDc::default(), ProgressiveDc::EncoderDefault);
    }

    #[test]
    fn progressive_dc_discriminants_are_permanent() {
        assert_eq!(ProgressiveDc::EncoderDefault as u8, 0);
        assert_eq!(ProgressiveDc::Off as u8, 1);
        assert_eq!(ProgressiveDc::OneLevel as u8, 2);
        assert_eq!(ProgressiveDc::TwoLevels as u8, 3);
    }

    #[test]
    fn decoding_speed_option_values_are_tiers_zero_to_four() {
        assert_eq!(DecodingSpeed::EncoderDefault.option_value(), None);
        let tiers = [
            DecodingSpeed::Tier0,
            DecodingSpeed::Tier1,
            DecodingSpeed::Tier2,
            DecodingSpeed::Tier3,
            DecodingSpeed::Tier4,
        ];
        for (tier, speed) in tiers.into_iter().enumerate() {
            assert_eq!(speed.option_value(), Some(tier as i32), "{speed:?}");
            // Discriminants are permanent: the encoder default is 0, tier N is N + 1.
            assert_eq!(speed as u8, tier as u8 + 1, "{speed:?} discriminant");
        }
        assert_eq!(DecodingSpeed::EncoderDefault as u8, 0);
        assert_eq!(DecodingSpeed::default(), DecodingSpeed::EncoderDefault);
    }

    #[test]
    fn frame_settings_default_leaves_every_setting_to_libjxl() {
        let fs = FrameSettings::default();
        assert_eq!(fs.progressive_ac(), Toggle::EncoderDefault);
        assert_eq!(fs.qprogressive_ac(), Toggle::EncoderDefault);
        assert_eq!(fs.progressive_dc(), ProgressiveDc::EncoderDefault);
        assert_eq!(fs.responsive(), Toggle::EncoderDefault);
        assert_eq!(fs.decoding_speed(), DecodingSpeed::EncoderDefault);
        assert_eq!(fs.keep_invisible(), Toggle::EncoderDefault);
        assert_eq!(fs.brotli_effort(), None);
        assert_eq!(fs.photon_noise_iso(), None);
    }

    #[test]
    fn frame_settings_builders_each_touch_only_their_own_field() {
        let base = FrameSettings::default();
        let fs = base.with_progressive_ac(Toggle::On);
        assert_eq!(fs.progressive_ac(), Toggle::On);
        assert_eq!(fs.with_progressive_ac(Toggle::EncoderDefault), base);

        let fs = base.with_qprogressive_ac(Toggle::Off);
        assert_eq!(fs.qprogressive_ac(), Toggle::Off);
        assert_eq!(fs.with_qprogressive_ac(Toggle::EncoderDefault), base);

        let fs = base.with_progressive_dc(ProgressiveDc::TwoLevels);
        assert_eq!(fs.progressive_dc(), ProgressiveDc::TwoLevels);
        assert_eq!(fs.with_progressive_dc(ProgressiveDc::EncoderDefault), base);

        let fs = base.with_responsive(Toggle::On);
        assert_eq!(fs.responsive(), Toggle::On);
        assert_eq!(fs.with_responsive(Toggle::EncoderDefault), base);

        let fs = base.with_decoding_speed(DecodingSpeed::Tier3);
        assert_eq!(fs.decoding_speed(), DecodingSpeed::Tier3);
        assert_eq!(fs.with_decoding_speed(DecodingSpeed::EncoderDefault), base);

        let fs = base.with_keep_invisible(Toggle::On);
        assert_eq!(fs.keep_invisible(), Toggle::On);
        assert_eq!(fs.with_keep_invisible(Toggle::EncoderDefault), base);

        // The numeric settings have no "unset" value to write back, so each is compared with
        // the default on every other field instead.
        let fs = base.with_brotli_effort(9);
        assert_eq!(fs.brotli_effort(), Some(9));
        assert_eq!(fs.photon_noise_iso(), None);
        assert_eq!(fs.keep_invisible(), Toggle::EncoderDefault);
        assert_ne!(fs, base);

        let fs = base.with_photon_noise_iso(3200);
        assert_eq!(fs.photon_noise_iso(), Some(3200));
        assert_eq!(fs.brotli_effort(), None);
        assert_eq!(fs.decoding_speed(), DecodingSpeed::EncoderDefault);
        assert_ne!(fs, base);
    }

    #[test]
    fn frame_settings_validate_refuses_only_a_brotli_effort_above_eleven() {
        let base = FrameSettings::default();
        assert!(base.validate().is_ok());
        assert!(base.with_brotli_effort(0).validate().is_ok());
        assert!(base.with_brotli_effort(11).validate().is_ok());
        assert!(base.with_brotli_effort(12).validate().is_err());
        assert!(base.with_brotli_effort(u8::MAX).validate().is_err());
        // Every other field takes only values libjxl accepts.
        assert!(base.with_photon_noise_iso(u32::MAX).validate().is_ok());
    }

    #[test]
    fn distance_accepts_the_valid_interval() {
        // Just above zero, the default, and the upper bound are all accepted.
        assert_eq!(
            Distance::new(f32::MIN_POSITIVE).unwrap().get(),
            f32::MIN_POSITIVE
        );
        assert_eq!(Distance::new(1.0).unwrap().get(), 1.0);
        assert_eq!(Distance::new(25.0).unwrap().get(), 25.0);
        assert_eq!(Distance::new(0.5).unwrap().get(), 0.5);
    }

    #[test]
    fn distance_rejects_out_of_range_and_non_finite() {
        // 0.0 is rejected on purpose: lossless is a mode, not a distance.
        assert!(Distance::new(0.0).is_err());
        assert!(Distance::new(-1.0).is_err());
        assert!(Distance::new(f32::NAN).is_err());
        assert!(Distance::new(f32::INFINITY).is_err());
        assert!(Distance::new(f32::NEG_INFINITY).is_err());
        // Just over the upper bound is rejected; the bound itself (tested above) is not.
        assert!(Distance::new(25.0001).is_err());
        assert!(Distance::new(f32::MAX).is_err());
    }

    #[test]
    fn distance_from_quality_follows_both_pieces_of_libjxl_s_curve() {
        let d = |q: f32| Distance::from_quality(q).unwrap().get();
        // The line from 30 up: 0.1 + (100 − q) · 0.09.
        assert_eq!(d(90.0), 1.0);
        assert_eq!(d(50.0), 4.6);
        assert_eq!(d(99.0), 0.19);
        // The parabola below 30, which meets the line there and reaches 25 at 0.
        assert_eq!(d(10.0), 15.266_666);
        assert_eq!(d(0.0), 25.0);
        assert_eq!(d(30.0), 6.4);
        // The exact libjxl values at every integer quality are pinned against libjxl itself by
        // `tests/frame_settings.rs`.
    }

    #[test]
    fn distance_from_quality_refuses_lossless_and_out_of_range_qualities() {
        // 100 and above are libjxl's lossless sentinel: a mode, not a distance.
        assert!(Distance::from_quality(100.0).is_err());
        assert!(Distance::from_quality(100.5).is_err());
        assert!(Distance::from_quality(f32::INFINITY).is_err());
        // Just under 100 is still lossy.
        assert!(Distance::from_quality(99.99).is_ok());
        // Below 0 the parabola climbs past 25.
        assert!(Distance::from_quality(-1.0).is_err());
        assert!(Distance::from_quality(f32::NEG_INFINITY).is_err());
        assert!(Distance::from_quality(f32::NAN).is_err());
    }

    #[test]
    fn alpha_distance_accepts_the_closed_interval_including_lossless() {
        assert_eq!(AlphaDistance::new(0.0).unwrap(), AlphaDistance::LOSSLESS);
        assert_eq!(AlphaDistance::new(0.0).unwrap().get(), 0.0);
        assert_eq!(AlphaDistance::new(2.5).unwrap().get(), 2.5);
        assert_eq!(AlphaDistance::new(25.0).unwrap().get(), 25.0);
        assert!(AlphaDistance::LOSSLESS.is_lossless());
        assert!(!AlphaDistance::new(f32::MIN_POSITIVE).unwrap().is_lossless());
    }

    #[test]
    fn alpha_distance_rejects_out_of_range_and_non_finite() {
        assert!(AlphaDistance::new(-0.001).is_err());
        assert!(AlphaDistance::new(25.0001).is_err());
        assert!(AlphaDistance::new(f32::NAN).is_err());
        assert!(AlphaDistance::new(f32::INFINITY).is_err());
        assert!(AlphaDistance::new(f32::NEG_INFINITY).is_err());
    }

    #[test]
    fn alpha_distance_from_distance_keeps_the_value() {
        let d = Distance::new(3.5).unwrap();
        assert_eq!(AlphaDistance::from(d).get(), 3.5);
    }

    #[test]
    fn distance_default_is_one() {
        assert_eq!(Distance::default().get(), 1.0);
    }

    #[test]
    fn container_default_is_codestream() {
        assert_eq!(Container::default(), Container::Codestream);
    }

    #[test]
    fn color_spec_default_is_srgb() {
        assert_eq!(ColorSpec::default(), ColorSpec::Srgb);
    }

    #[test]
    fn config_enum_discriminants_are_permanent() {
        // A C caller may name these as constants, so each is pinned.
        assert_eq!(Effort::Lightning as u8, 1);
        assert_eq!(Effort::Glacier as u8, 10);
        assert_eq!(ModularMode::Auto as u8, 0);
        assert_eq!(ModularMode::VarDct as u8, 1);
        assert_eq!(ModularMode::Modular as u8, 2);
        assert_eq!(Container::Codestream as u8, 0);
        assert_eq!(Container::IsoBmff as u8, 1);
        assert_eq!(ColorSpec::Srgb as u8, 0);
        assert_eq!(ColorSpec::LinearSrgb as u8, 1);
        assert_eq!(ColorSpec::Pq as u8, 2);
        assert_eq!(ColorSpec::Hlg as u8, 3);
    }

    /// A minimal 128-byte "profile": all zeros except the data colour space signature.
    #[cfg(all(
        feature = "encode",
        any(not(target_arch = "wasm32"), target_os = "emscripten")
    ))]
    fn fake_icc(space: &[u8; 4]) -> Vec<u8> {
        let mut icc = vec![0u8; 128];
        icc[16..20].copy_from_slice(space);
        icc
    }

    #[test]
    #[cfg(all(
        feature = "encode",
        any(not(target_arch = "wasm32"), target_os = "emscripten")
    ))]
    fn validate_icc_accepts_matching_color_spaces() {
        assert!(validate_icc(&fake_icc(b"RGB "), false).is_ok());
        assert!(validate_icc(&fake_icc(b"GRAY"), true).is_ok());
    }

    #[test]
    #[cfg(all(
        feature = "encode",
        any(not(target_arch = "wasm32"), target_os = "emscripten")
    ))]
    fn validate_icc_rejects_mismatched_color_spaces() {
        // An RGB profile on a grayscale image and vice versa are both structural mismatches.
        assert!(validate_icc(&fake_icc(b"RGB "), true).is_err());
        assert!(validate_icc(&fake_icc(b"GRAY"), false).is_err());
        // CMYK profiles are never attachable to gamut-jxl's layouts.
        assert!(validate_icc(&fake_icc(b"CMYK"), false).is_err());
    }

    #[test]
    #[cfg(all(
        feature = "encode",
        any(not(target_arch = "wasm32"), target_os = "emscripten")
    ))]
    fn validate_icc_rejects_short_profiles() {
        assert!(validate_icc(&[], false).is_err());
        assert!(validate_icc(&[0u8; 127], false).is_err());
        assert!(validate_icc(&[0u8; 20], true).is_err());
    }
}

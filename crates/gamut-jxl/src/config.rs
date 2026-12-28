//! Encoder configuration: the [`Effort`] speed/density dial, the [`ModularMode`] coding-tool
//! selector, the [`FrameSettings`] per-frame overrides (in the `frame_settings` submodule, over
//! [`Toggle`], [`ProgressiveDc`], [`DecodingSpeed`] and the enums of the `tuning` submodule), the
//! validated lossy [`Distance`] and the
//! alpha channel's [`AlphaDistance`] (both in the `distance` submodule), the output
//! [`Container`] selector, the [`ColorSpec`] colour signalling, and the internal [`Mode`] that makes
//! a lossless-with-a-distance state unrepresentable.

#[cfg(all(
    feature = "encode",
    any(not(target_arch = "wasm32"), target_os = "emscripten")
))]
use gamut_core::{Error, Result};

mod distance;
mod frame_settings;
mod tuning;

pub use distance::{AlphaDistance, Distance};
pub use frame_settings::FrameSettings;
pub use tuning::{
    EdgePreservingFilter, GroupOrder, ModularGroupSize, ModularPredictor, Resampling,
};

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
/// without naming the knob at all. Used by [`FrameSettings`] for the AC progressions, responsive
/// mode, invisible pixels and the coding-tool toggles.
///
/// The discriminants are permanent and append-only (a C caller may name them as constants); they
/// are not libjxl's option values — [`Toggle::option_value`] is the mapping.
#[repr(u8)]
#[non_exhaustive]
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
#[non_exhaustive]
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
#[non_exhaustive]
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

/// Which JPEG XL byte stream the encoder emits.
///
/// JPEG XL (ISO/IEC 18181-2) has two framings of the same coded image, and the default leaves the
/// choice between them to the image:
///
/// - [`Container::Codestream`] — a bare JPEG XL codestream, starting with the 2-byte signature
///   `0xFF 0x0A`. The smallest option; carries no room for metadata boxes, nor for the codestream
///   level below.
/// - [`Container::IsoBmff`] — the ISO BMFF container (`.jxl` file format), starting with the 12-byte
///   box signature `00 00 00 0C 4A 58 4C 20 0D 0A 87 0A`. The framing needed to attach Exif/XMP/JUMBF
///   metadata boxes.
/// - [`Container::Auto`] — a bare codestream unless the image or its metadata needs the container.
///
/// # Which images need the container
///
/// A bare codestream is read as **level 5**, the profile every decoder supports. An image past its
/// limits is level 10, which only a container box can say. Those are images with:
///
/// - more than 12 [coded bits](crate::JxlEncoder::with_bit_depth) per sample, when the encode is
///   lossless **or** the layout has alpha (lossy colour has no such limit);
/// - a width or height above 2<sup>18</sup>, or more than 2<sup>28</sup> pixels;
/// - an ICC profile above 2<sup>22</sup> bytes (4 MiB). libjxl drops the profile of a lossy image if a
///   structured encoding can state it; [`Container::Auto`] then stays bare, while
///   [`Container::Codestream`] counts the profile as given and refuses.
///
/// So a 16-bit lossless encode is a container under [`Container::Auto`] and a typed error under
/// [`Container::Codestream`].
///
/// The discriminants are permanent. The enum is exhaustive: JPEG XL defines only the two framings, and
/// the third variant is the choice between them.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Container {
    /// Always a bare codestream (signature `0xFF 0x0A`). An image that needs the container, or
    /// attached Exif/XMP, is a typed error when encoding.
    Codestream = 0,
    /// Always the ISO BMFF `.jxl` container (12-byte box signature).
    IsoBmff = 1,
    /// A bare codestream where the image allows one, and the container where the image needs it or
    /// Exif/XMP is attached; the default.
    #[default]
    Auto = 2,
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
/// - [`ColorSpec::DisplayP3`] — the DCI-P3 primaries with D65 and the sRGB transfer curve, as phones
///   and displays use it. It is not DCI-P3 cinema, whose white point and gamma differ.
/// - [`ColorSpec::AdobeRgb`] — Adobe RGB (1998): its own primaries, D65 and a pure gamma of
///   563/256 (about 2.2). JPEG XL has no name for it, so the stream states the values.
///
/// A gray image has no primaries: only the white point and the transfer curve are signalled.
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
    /// Display P3: the DCI-P3 primaries, D65 and the sRGB transfer function.
    DisplayP3 = 4,
    /// Adobe RGB (1998): custom primaries, D65 and a gamma of 563/256.
    AdobeRgb = 5,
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

/// The exponent that encodes light in [`ColorSpec::AdobeRgb`]: the inverse of the 563/256 that Adobe
/// RGB (1998), 4.3.1.2, decodes with.
#[cfg(any(
    feature = "encode-pure",
    all(
        feature = "encode",
        any(not(target_arch = "wasm32"), target_os = "emscripten")
    )
))]
pub(crate) const ADOBE_RGB_GAMMA: f64 = 256.0 / 563.0;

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
    fn container_default_is_auto() {
        assert_eq!(Container::default(), Container::Auto);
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
        assert_eq!(Container::Auto as u8, 2);
        assert_eq!(ColorSpec::Srgb as u8, 0);
        assert_eq!(ColorSpec::LinearSrgb as u8, 1);
        assert_eq!(ColorSpec::Pq as u8, 2);
        assert_eq!(ColorSpec::Hlg as u8, 3);
        assert_eq!(ColorSpec::DisplayP3 as u8, 4);
        assert_eq!(ColorSpec::AdobeRgb as u8, 5);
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

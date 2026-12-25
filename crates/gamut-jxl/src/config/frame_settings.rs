//! [`FrameSettings`]: libjxl's per-frame encoder settings, each unsent until the caller sets it.

use gamut_core::{Error, Result};

use super::{DecodingSpeed, ProgressiveDc, Toggle};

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
///
/// Compares with [`PartialEq`] alone, not `Eq` or `Hash`: libjxl also has float-valued settings, and
/// a later one joins as a field.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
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
    /// — `100` is subtle, `3200` heavy; `0` adds none, as unset does. Decoders add the noise to a
    /// lossless frame too, which would break its bit-exactness, so a non-zero ISO on a
    /// [lossless](crate::JxlEncoder::lossless) encoder is refused with a typed error when encoding.
    /// Forwarded to libjxl's float setting as an `f32`, exact for every ISO up to `2^24`.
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

#[cfg(test)]
mod tests {
    use super::*;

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
}

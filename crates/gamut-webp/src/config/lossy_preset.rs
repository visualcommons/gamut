//! The lossy content presets: libwebp's `WebPPreset` and the knobs `WebPConfigPreset` ties to it.

use super::{WebpConfig, WebpMode};

/// A lossy preset for a kind of image — libwebp's `WebPPreset` (cwebp's `-preset`, libvips'
/// `preset`).
///
/// Each one sets the four knobs `WebPConfigPreset` ties to it; apply one with
/// [`WebpConfig::with_lossy_preset`]. The values are libwebp's own table:
///
/// | Preset | [`sns_strength`] | [`filter_strength`] | [`filter_sharpness`] | [`segments`] |
/// | --- | --- | --- | --- | --- |
/// | [`Default`](Self::Default) | 50 | 60 | 0 | 4 |
/// | [`Picture`](Self::Picture) | 80 | 35 | 4 | 4 |
/// | [`Photo`](Self::Photo) | 80 | 30 | 3 | 4 |
/// | [`Drawing`](Self::Drawing) | 25 | 10 | 6 | 4 |
/// | [`Icon`](Self::Icon) | 0 | 0 | 0 | 4 |
/// | [`Text`](Self::Text) | 0 | 0 | 0 | 2 |
///
/// With no noise shaping and no loop filter every segment codes alike and merges into one, so
/// [`Icon`](Self::Icon) and [`Text`](Self::Text) produce the same file until one of those knobs is
/// raised.
///
/// libwebp's `Photo` also turns on chroma dithering in its RGB→YUV conversion (`preprocessing`
/// bit 1). gamut has no dithering setting, so its `Photo` sets the four knobs only.
///
/// The discriminants **are** libwebp's `WEBP_PRESET_*` numbers and are a permanent, append-only
/// part of the contract, so a preset crosses a C or FFI boundary as its `u8`.
///
/// [`sns_strength`]: WebpConfig::sns_strength
/// [`filter_strength`]: WebpConfig::filter_strength
/// [`filter_sharpness`]: WebpConfig::filter_sharpness
/// [`segments`]: WebpConfig::segments
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum LossyPreset {
    /// The values [`WebpConfig::default`] holds.
    #[default]
    Default = 0,
    /// A digital picture, such as a portrait or an indoor shot.
    Picture = 1,
    /// An outdoor photograph with natural lighting.
    Photo = 2,
    /// A hand or line drawing with high-contrast details.
    Drawing = 3,
    /// A small, colourful image.
    Icon = 4,
    /// An image of text.
    Text = 5,
}

impl WebpConfig {
    /// Applies a lossy preset the way libwebp's `WebPConfigPreset` does: selects
    /// [`WebpMode::Lossy`] and sets [`sns_strength`](Self::sns_strength),
    /// [`filter_strength`](Self::filter_strength), [`filter_sharpness`](Self::filter_sharpness) and
    /// [`segments`](Self::segments) to the preset's values. All four are always set, so the last
    /// preset applied wins whole.
    ///
    /// Every other field stays as it was, [`quality`](Self::quality) included; libwebp instead
    /// takes the quality as an argument and resets the rest of its configuration. Set a knob after
    /// the preset to override it:
    ///
    /// ```
    /// use gamut_webp::{LossyPreset, WebpConfig, WebpMode};
    ///
    /// let mut config = WebpConfig::default().with_lossy_preset(LossyPreset::Photo);
    /// config.filter_sharpness = 0;
    /// assert_eq!(config.mode, WebpMode::Lossy);
    /// assert_eq!((config.sns_strength, config.filter_strength), (80, 30));
    /// ```
    #[must_use]
    pub const fn with_lossy_preset(mut self, preset: LossyPreset) -> Self {
        let (sns_strength, filter_strength, filter_sharpness, segments) = match preset {
            LossyPreset::Default => (50, 60, 0, 4),
            LossyPreset::Picture => (80, 35, 4, 4),
            LossyPreset::Photo => (80, 30, 3, 4),
            LossyPreset::Drawing => (25, 10, 6, 4),
            LossyPreset::Icon => (0, 0, 0, 4),
            LossyPreset::Text => (0, 0, 0, 2),
        };
        self.mode = WebpMode::Lossy;
        self.sns_strength = sns_strength;
        self.filter_strength = filter_strength;
        self.filter_sharpness = filter_sharpness;
        self.segments = segments;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Effort, Exact};

    #[test]
    fn lossy_preset_discriminants_are_permanent() {
        assert_eq!(LossyPreset::Default as u8, 0);
        assert_eq!(LossyPreset::Picture as u8, 1);
        assert_eq!(LossyPreset::Photo as u8, 2);
        assert_eq!(LossyPreset::Drawing as u8, 3);
        assert_eq!(LossyPreset::Icon as u8, 4);
        assert_eq!(LossyPreset::Text as u8, 5);
        assert_eq!(LossyPreset::default(), LossyPreset::Default);
    }

    /// The values themselves are pinned against libwebp in `tests/oracle.rs`; this is the scope of
    /// the write: the mode and the four knobs, over whatever they held, and nothing else.
    #[test]
    fn with_lossy_preset_sets_mode_and_the_four_knobs_only() {
        let base = WebpConfig {
            mode: WebpMode::Lossless,
            quality: 33,
            effort: Effort::Fast,
            alpha_quality: 41,
            exact: Exact::Clean,
            autofilter: true,
            passes: 9,
            ..WebpConfig::default()
        };
        let photo = WebpConfig {
            mode: WebpMode::Lossy,
            sns_strength: 80,
            filter_strength: 30,
            filter_sharpness: 3,
            segments: 4,
            ..base
        };
        assert_eq!(base.with_lossy_preset(LossyPreset::Photo), photo);
        let text = WebpConfig {
            sns_strength: 0,
            filter_strength: 0,
            filter_sharpness: 0,
            segments: 2,
            ..photo
        };
        assert_eq!(photo.with_lossy_preset(LossyPreset::Text), text);
    }
}

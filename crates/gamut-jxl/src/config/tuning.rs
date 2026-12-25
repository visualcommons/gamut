//! The value types of the [`FrameSettings`](super::FrameSettings) fields that choose among named
//! alternatives: [`GroupOrder`], [`Resampling`], [`EdgePreservingFilter`], [`ModularGroupSize`] and
//! [`ModularPredictor`].

use super::Distance;

/// The order a frame's groups are stored in (`JXL_ENC_FRAME_SETTING_GROUP_ORDER`), which is the
/// order a progressive decoder can show them in.
///
/// [`GroupOrder::EncoderDefault`] — the default — leaves the setting **unsent**. The discriminants
/// are permanent and append-only; [`GroupOrder::option_value`] is the mapping onto libjxl's values.
#[repr(u8)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GroupOrder {
    /// Leave the setting unsent so libjxl chooses; the default.
    #[default]
    EncoderDefault = 0,
    /// Left to right, top to bottom (libjxl option value `0`).
    Scanline = 1,
    /// Outwards from the centre (libjxl option value `1`): the middle of the image unless
    /// [`FrameSettings::with_group_order_center_x`](super::FrameSettings::with_group_order_center_x)
    /// or [`_y`](super::FrameSettings::with_group_order_center_y) moves it.
    CenterFirst = 2,
}

impl GroupOrder {
    /// The libjxl option value this variant sends, or `None` for [`GroupOrder::EncoderDefault`],
    /// which sends nothing.
    #[must_use]
    pub fn option_value(self) -> Option<i32> {
        match self {
            Self::EncoderDefault => None,
            Self::Scanline => Some(0),
            Self::CenterFirst => Some(1),
        }
    }
}

/// How far the image is downsampled before compression (`JXL_ENC_FRAME_SETTING_RESAMPLING`). The
/// decoder upsamples it again, so the decoded dimensions do not change.
///
/// [`Resampling::EncoderDefault`] — the default — leaves the setting **unsent**; libjxl then
/// downsamples by 2 at a [`Distance`](super::Distance) of `10` or more and not at all below. The one
/// exception is an image with lossless alpha at such a distance, which is encoded with
/// [`Resampling::Off`] (see [`with_resampling`](super::FrameSettings::with_resampling)). The
/// discriminants are permanent and append-only; [`Resampling::option_value`] is the mapping onto
/// libjxl's factors.
#[repr(u8)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Resampling {
    /// Leave the choice to libjxl, except as described above; the default.
    #[default]
    EncoderDefault = 0,
    /// No downsampling at any distance (factor `1`).
    Off = 1,
    /// 2×2 downsampling (factor `2`).
    By2 = 2,
    /// 4×4 downsampling (factor `4`).
    By4 = 3,
    /// 8×8 downsampling (factor `8`).
    By8 = 4,
}

impl Resampling {
    /// The downsampling factor this variant stands for (`1`, `2`, `4` or `8`), or `None` for
    /// [`Resampling::EncoderDefault`], which has none of its own.
    #[must_use]
    pub fn option_value(self) -> Option<i32> {
        match self {
            Self::EncoderDefault => None,
            Self::Off => Some(1),
            Self::By2 => Some(2),
            Self::By4 => Some(4),
            Self::By8 => Some(8),
        }
    }

    /// The factor libjxl divides the frame's dimensions by at `distance` (`None` when lossless),
    /// its own choice for [`Resampling::EncoderDefault`] included.
    pub(super) fn factor_at(self, distance: Option<Distance>) -> u32 {
        match self {
            // libjxl's `ParamsPostInit`, whatever the effort and coding tool.
            Self::EncoderDefault if distance.is_some_and(|d| d.get() >= 10.0) => 2,
            Self::EncoderDefault | Self::Off => 1,
            Self::By2 => 2,
            Self::By4 => 4,
            Self::By8 => 8,
        }
    }
}

/// The strength of the decoder's edge-preserving filter (`JXL_ENC_FRAME_SETTING_EPF`).
///
/// [`EdgePreservingFilter::EncoderDefault`] — the default — leaves the setting **unsent**, so libjxl
/// picks a strength from the distance. The discriminants are permanent and append-only;
/// [`EdgePreservingFilter::option_value`] is the mapping onto libjxl's levels.
#[repr(u8)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EdgePreservingFilter {
    /// Leave the setting unsent so libjxl chooses; the default.
    #[default]
    EncoderDefault = 0,
    /// No filtering (libjxl level `0`).
    Off = 1,
    /// Level `1`, the lightest.
    Level1 = 2,
    /// Level `2`.
    Level2 = 3,
    /// Level `3`, the strongest.
    Level3 = 4,
}

impl EdgePreservingFilter {
    /// The libjxl level (`0..=3`) this variant sends, or `None` for
    /// [`EdgePreservingFilter::EncoderDefault`], which sends nothing.
    #[must_use]
    pub fn option_value(self) -> Option<i32> {
        match self {
            Self::EncoderDefault => None,
            Self::Off => Some(0),
            Self::Level1 => Some(1),
            Self::Level2 => Some(2),
            Self::Level3 => Some(3),
        }
    }
}

/// The side of a Modular frame's square groups (`JXL_ENC_FRAME_SETTING_MODULAR_GROUP_SIZE`).
///
/// [`ModularGroupSize::EncoderDefault`] — the default — leaves the setting **unsent**. The
/// discriminants are permanent and append-only; [`ModularGroupSize::option_value`] is the mapping
/// onto libjxl's values.
#[repr(u8)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ModularGroupSize {
    /// Leave the setting unsent so libjxl chooses; the default.
    #[default]
    EncoderDefault = 0,
    /// 128×128 pixels (libjxl option value `0`).
    Size128 = 1,
    /// 256×256 pixels (libjxl option value `1`).
    Size256 = 2,
    /// 512×512 pixels (libjxl option value `2`).
    Size512 = 3,
    /// 1024×1024 pixels (libjxl option value `3`).
    Size1024 = 4,
}

impl ModularGroupSize {
    /// The libjxl option value (`0..=3`) this variant sends, or `None` for
    /// [`ModularGroupSize::EncoderDefault`], which sends nothing.
    #[must_use]
    pub fn option_value(self) -> Option<i32> {
        match self {
            Self::EncoderDefault => None,
            Self::Size128 => Some(0),
            Self::Size256 => Some(1),
            Self::Size512 => Some(2),
            Self::Size1024 => Some(3),
        }
    }
}

/// The predictor Modular coding uses (`JXL_ENC_FRAME_SETTING_MODULAR_PREDICTOR`): one of JPEG XL's
/// fourteen, or one of the two mixes libjxl searches over.
///
/// [`ModularPredictor::EncoderDefault`] — the default — leaves the setting **unsent**. libjxl
/// replaces a predictor it cannot use where it applies: a lossy frame, for example, falls back from
/// the averages and [`Weighted`](Self::Weighted). The discriminants are permanent and append-only;
/// [`ModularPredictor::option_value`] is the mapping onto libjxl's values.
#[repr(u8)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ModularPredictor {
    /// Leave the setting unsent so libjxl chooses; the default.
    #[default]
    EncoderDefault = 0,
    /// Always zero (libjxl option value `0`).
    Zero = 1,
    /// The left neighbour (libjxl option value `1`).
    Left = 2,
    /// The top neighbour (libjxl option value `2`).
    Top = 3,
    /// The average of left and top (libjxl option value `3`).
    Average0 = 4,
    /// Left or top, whichever is nearer the gradient (libjxl option value `4`).
    Select = 5,
    /// The clamped gradient (libjxl option value `5`).
    Gradient = 6,
    /// The self-correcting weighted predictor (libjxl option value `6`).
    Weighted = 7,
    /// The top-right neighbour (libjxl option value `7`).
    TopRight = 8,
    /// The top-left neighbour (libjxl option value `8`).
    TopLeft = 9,
    /// The sample two to the left (libjxl option value `9`).
    LeftLeft = 10,
    /// The average of left and top-left (libjxl option value `10`).
    Average1 = 11,
    /// The average of top-left and top (libjxl option value `11`).
    Average2 = 12,
    /// The average of top and top-right (libjxl option value `12`).
    Average3 = 13,
    /// The weighted average of six neighbours, "toptop predictive average" in libjxl (option value
    /// `13`).
    Average4 = 14,
    /// The better of [`Gradient`](Self::Gradient) and [`Weighted`](Self::Weighted) per context
    /// (libjxl option value `14`).
    Best = 15,
    /// The best of all of them per context (libjxl option value `15`).
    Variable = 16,
}

impl ModularPredictor {
    /// The libjxl option value (`0..=15`) this variant sends, or `None` for
    /// [`ModularPredictor::EncoderDefault`], which sends nothing.
    #[must_use]
    pub fn option_value(self) -> Option<i32> {
        // Every variant after the encoder default is libjxl's value plus one.
        (self as u8).checked_sub(1).map(i32::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Asserts `(variant, discriminant, option value)` rows: a C caller may name the discriminants
    /// as constants, and the option values are what reaches libjxl.
    macro_rules! assert_mapping {
        ($($variant:expr => $discriminant:expr, $value:expr;)*) => {$(
            assert_eq!($variant as u8, $discriminant, "{:?} discriminant", $variant);
            assert_eq!($variant.option_value(), $value, "{:?} option value", $variant);
        )*};
    }

    #[test]
    fn group_order_maps_to_scanline_zero_and_centre_first_one() {
        assert_mapping! {
            GroupOrder::EncoderDefault => 0, None;
            GroupOrder::Scanline => 1, Some(0);
            GroupOrder::CenterFirst => 2, Some(1);
        }
        assert_eq!(GroupOrder::default(), GroupOrder::EncoderDefault);
    }

    #[test]
    fn resampling_maps_to_the_factor() {
        assert_mapping! {
            Resampling::EncoderDefault => 0, None;
            Resampling::Off => 1, Some(1);
            Resampling::By2 => 2, Some(2);
            Resampling::By4 => 3, Some(4);
            Resampling::By8 => 4, Some(8);
        }
        assert_eq!(Resampling::default(), Resampling::EncoderDefault);
    }

    #[test]
    fn only_the_default_resampling_factor_follows_the_distance() {
        let at = |distance| Some(Distance::new(distance).unwrap());
        for distance in [None, at(9.99), at(10.0), at(25.0)] {
            assert_eq!(Resampling::Off.factor_at(distance), 1);
            assert_eq!(Resampling::By2.factor_at(distance), 2);
            assert_eq!(Resampling::By4.factor_at(distance), 4);
            assert_eq!(Resampling::By8.factor_at(distance), 8);
        }
        let default = Resampling::EncoderDefault;
        assert_eq!(default.factor_at(None), 1);
        assert_eq!(default.factor_at(at(9.99)), 1);
        assert_eq!(default.factor_at(at(10.0)), 2);
        assert_eq!(default.factor_at(at(25.0)), 2);
    }

    #[test]
    fn edge_preserving_filter_maps_to_levels_zero_to_three() {
        assert_mapping! {
            EdgePreservingFilter::EncoderDefault => 0, None;
            EdgePreservingFilter::Off => 1, Some(0);
            EdgePreservingFilter::Level1 => 2, Some(1);
            EdgePreservingFilter::Level2 => 3, Some(2);
            EdgePreservingFilter::Level3 => 4, Some(3);
        }
        assert_eq!(
            EdgePreservingFilter::default(),
            EdgePreservingFilter::EncoderDefault
        );
    }

    #[test]
    fn modular_group_size_maps_to_zero_to_three() {
        assert_mapping! {
            ModularGroupSize::EncoderDefault => 0, None;
            ModularGroupSize::Size128 => 1, Some(0);
            ModularGroupSize::Size256 => 2, Some(1);
            ModularGroupSize::Size512 => 3, Some(2);
            ModularGroupSize::Size1024 => 4, Some(3);
        }
        assert_eq!(
            ModularGroupSize::default(),
            ModularGroupSize::EncoderDefault
        );
    }

    #[test]
    fn modular_predictor_maps_to_libjxl_s_numbering() {
        assert_mapping! {
            ModularPredictor::EncoderDefault => 0, None;
            ModularPredictor::Zero => 1, Some(0);
            ModularPredictor::Left => 2, Some(1);
            ModularPredictor::Top => 3, Some(2);
            ModularPredictor::Average0 => 4, Some(3);
            ModularPredictor::Select => 5, Some(4);
            ModularPredictor::Gradient => 6, Some(5);
            ModularPredictor::Weighted => 7, Some(6);
            ModularPredictor::TopRight => 8, Some(7);
            ModularPredictor::TopLeft => 9, Some(8);
            ModularPredictor::LeftLeft => 10, Some(9);
            ModularPredictor::Average1 => 11, Some(10);
            ModularPredictor::Average2 => 12, Some(11);
            ModularPredictor::Average3 => 13, Some(12);
            ModularPredictor::Average4 => 14, Some(13);
            ModularPredictor::Best => 15, Some(14);
            ModularPredictor::Variable => 16, Some(15);
        }
        assert_eq!(
            ModularPredictor::default(),
            ModularPredictor::EncoderDefault
        );
    }
}

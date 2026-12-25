//! The validated Butteraugli distances: the colour [`Distance`] of a lossy encode (with its
//! libjxl-exact [`Distance::from_quality`] conversion) and the alpha channel's own
//! [`AlphaDistance`].

use gamut_core::{Error, Result};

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
    /// The result is bit-identical to libjxl 0.13.0's: from `quality = 30` up it is the line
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
/// ([`AlphaDistance::LOSSLESS`]; from a [`Distance`] of `10` it needs
/// [`Resampling::Off`](super::Resampling::Off)). An [`AlphaDistance`] is guaranteed finite and in
/// the closed range `[0.0, 25.0]`; libjxl raises a positive value below `0.01` to `0.01`. Set it
/// with [`JxlEncoder::with_alpha_distance`](crate::JxlEncoder::with_alpha_distance).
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn distance_default_is_one() {
        assert_eq!(Distance::default().get(), 1.0);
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
}

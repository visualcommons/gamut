//! The colour spaces the photographs are coded in.

use gamut_color::RgbGamut;
use gamut_color::transfer::srgb_oetf;

/// The exponent of Adobe RGB (1998), section 4.3.1.2: 2.19921875.
pub const ADOBE_GAMMA: f64 = 563.0 / 256.0;

/// A colour space of the source samples, all with a D65 white.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Space {
    Srgb,
    DisplayP3,
    AdobeRgb,
}

impl Space {
    pub const ALL: [Self; 3] = [Self::Srgb, Self::DisplayP3, Self::AdobeRgb];

    pub fn name(self) -> &'static str {
        match self {
            Self::Srgb => "srgb",
            Self::DisplayP3 => "p3",
            Self::AdobeRgb => "adobe",
        }
    }

    /// The number `score` knows the space by.
    pub fn code(self) -> u8 {
        self as u8
    }

    pub fn gamut(self) -> RgbGamut {
        match self {
            Self::Srgb => RgbGamut::Srgb,
            Self::DisplayP3 => RgbGamut::DisplayP3,
            Self::AdobeRgb => RgbGamut::AdobeRgb,
        }
    }

    /// Light in 0..=1 to signal in 0..=1.
    pub fn encode(self, light: f64) -> f64 {
        match self {
            Self::Srgb | Self::DisplayP3 => srgb_oetf(light),
            Self::AdobeRgb => light.powf(1.0 / ADOBE_GAMMA),
        }
    }
}

#[cfg(test)]
mod tests {
    use gamut_color::transfer::{adobe_rgb_eotf_standard, srgb_eotf};

    use super::Space;

    #[test]
    fn every_transfer_function_is_the_inverse_of_its_eotf() {
        for (space, eotf) in [
            (Space::Srgb, srgb_eotf as fn(f64) -> f64),
            (Space::DisplayP3, srgb_eotf),
            (Space::AdobeRgb, adobe_rgb_eotf_standard),
        ] {
            for i in 0..=1000 {
                let light = f64::from(i) / 1000.0;
                let back = eotf(space.encode(light));
                assert!((back - light).abs() < 1e-6, "{space:?} {light} {back}");
            }
        }
    }
}

//! Meridian: an experimental lossy JPEG XL encoder for photographs from cameras, which plugs into
//! `gamut-jxl` as a codestream backend.
//!
//! ```
//! use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
//! use gamut_jxl::{Distance, JxlEncoder};
//! use gamut_meridian::MeridianEncoder;
//!
//! let pixels = [128u8; 16 * 16 * 3];
//! let image = ImageRef::<Rgb8>::new(&pixels, Dimensions::new(16, 16)?)?;
//! let stream = JxlEncoder::lossy(Distance::new(1.0)?)
//!     .with_backend(MeridianEncoder::new())
//!     .encode_to_vec(image)?;
//! assert!(stream.starts_with(&[0xFF, 0x0A]));
//! # Ok::<(), gamut_core::Error>(())
//! ```
//!
//! An image is divided into transforms of 8 to 64 pixels a side, chroma is coded as what is left of it after
//! luma, and coefficients in an order made for the image. A first pass gives the prices of the entropy
//! coder, at which a second chooses the transforms and coefficients again. The low-frequency image gets a
//! decision tree learned from it. The quantisation tables, prices and weights were fitted together on
//! photographs. `STATUS.md` says what that gains, and what is in and out of scope.
#![forbid(unsafe_code)]

// Compiles the README's examples as doctests, so they cannot drift.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme {}

mod choose;
mod chroma;
mod coded;
mod dct;
mod frame;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod invariants;
mod orders;
mod quant;
mod search;
mod shape;
mod sharpen;
mod tokens;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod tuning;
#[cfg(not(feature = "test-support"))]
mod tuning;
mod xyb;

use gamut_core::{PixelFormat, Result};
use gamut_jxl::codestream::ImageHeader;
use gamut_jxl::{FrameSettings, JxlCodestreamEncoder, JxlEncodeRequest, JxlImageRef, ModularMode};

use crate::tuning::Tuning;
use crate::xyb::Xyb;

/// The Butteraugli distances this encoder codes.
const DISTANCES: core::ops::RangeInclusive<f32> = 0.5..=2.0;

/// A lossy JPEG XL encoder for camera photographs. Add it to a
/// [`JxlEncoder`](gamut_jxl::JxlEncoder) with `with_backend`.
///
/// It codes RGB at 8 or 16 bits without alpha, in sRGB, Display P3 or Adobe RGB, at a distance from
/// 0.5 to 2. It declines everything else, and any [`FrameSettings`] that are set, so that the next
/// backend or libjxl takes it. The [`Effort`](gamut_jxl::Effort) makes no difference.
///
/// Time grows linearly with the image, on the calling thread. Memory holds the whole image, at about
/// 60 bytes for each pixel.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MeridianEncoder {
    tuning: Tuning,
}

impl MeridianEncoder {
    /// Creates the encoder.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The encoder with other choices, for the experiments of `DESIGN.md`.
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    #[must_use]
    pub const fn with_tuning(tuning: Tuning) -> Self {
        Self { tuning }
    }
}

impl JxlCodestreamEncoder for MeridianEncoder {
    fn supports(&mut self, req: &JxlEncodeRequest<'_>) -> bool {
        matches!(req.pixel_format(), PixelFormat::Rgb8 | PixelFormat::Rgb16)
            && req.distance().is_some_and(|d| DISTANCES.contains(&d.get()))
            && xyb::source(req.color()).is_some()
            && req.icc_profile().is_none()
            && req.modular() != ModularMode::Modular
            && req.frame_settings() == FrameSettings::default()
    }

    /// Encodes `image`.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if a side exceeds
    /// the 2^30 the format can state, or a sample the declared bit depth.
    fn encode(&mut self, req: &JxlEncodeRequest<'_>, image: &JxlImageRef<'_>) -> Result<Vec<u8>> {
        let mut stream = ImageHeader::new(req)?.with_xyb(true).to_bytes();
        let xyb = Xyb::new(image, req.color(), req.coded_bit_depth())?;
        // `supports` has seen the distance.
        let distance = req.distance().map_or(1.0, |d| d.get());
        stream.extend(frame::encode(xyb, distance, &self.tuning)?);
        Ok(stream)
    }
}

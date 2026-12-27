//! The colour encoding a stream signals: [`JxlColorEncoding`], and its mapping from the profile
//! jxl-rs parses out of the image header onto ITU-T H.273 code points.

use gamut_color::{ColorPrimaries, MatrixCoefficients, TransferCharacteristics};
use gamut_core::Cicp;
use jxl::api::{
    JxlColorEncoding as JxlRsColorEncoding, JxlColorProfile, JxlPrimaries, JxlTransferFunction,
    JxlWhitePoint,
};

/// How a JPEG XL stream signals its colour, reported as
/// [`JxlInfo::color_encoding`](crate::JxlInfo::color_encoding).
///
/// This is the encoding of the *original* image.
/// [`JxlDecoder`](crate::JxlDecoder#colour-of-the-decoded-samples) states when the decoded samples
/// are in it.
///
/// Not `Eq`: custom colour is stated in floats.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JxlColorEncoding {
    /// A structured encoding that ITU-T H.273 code points state.
    ///
    /// sRGB is primaries 1 and transfer 13, linear sRGB 1 and 8, Display P3 12 and 13, BT.2100 PQ
    /// 9 and 16, BT.2100 HLG 9 and 18. The matrix is always 0 (identity) and the range always
    /// full, as decoded samples are RGB or grayscale rather than YCbCr.
    ///
    /// A grayscale stream signals no primaries, so they are 2 (unspecified); its white point is
    /// D65.
    Cicp(Cicp),
    /// A structured encoding that code points cannot state: custom primaries, a white point its
    /// primaries have no code point with (for grayscale, any but D65), or a pure gamma transfer.
    Custom(JxlCustomColor),
    /// XYB as the encoding of the original image, which is not RGB or grayscale.
    Xyb,
    /// An ICC profile, which
    /// [`JxlDecoder::embedded_icc_profile`](crate::JxlDecoder::embedded_icc_profile) returns.
    ///
    /// libjxl replaces a profile that a structured encoding expresses, such as an sRGB one, when
    /// it encodes a lossy stream, so such a file reports the encoding instead.
    Icc,
}

/// A structured encoding that code points cannot state ([`JxlColorEncoding::Custom`]).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JxlCustomColor {
    /// The CIE 1931 *xy* chromaticity of the white point.
    pub white_point: [f32; 2],
    /// Those of the red, green and blue primaries, or `None` for a grayscale stream.
    pub primaries: Option<[[f32; 2]; 3]>,
    /// The transfer function.
    pub transfer: JxlTransfer,
}

/// The transfer function of a [`JxlCustomColor`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JxlTransfer {
    /// An H.273 `TransferCharacteristics` code point.
    Cicp(u16),
    /// A pure power law that encodes light as `light^gamma`, so `gamma` is at most 1: about 0.4545
    /// for what is commonly called a gamma of 2.2. The stream stores it in steps of 1e-7.
    Gamma(f32),
}

impl JxlColorEncoding {
    /// The code points, or `None` where the stream's colour is not stated by them.
    #[must_use]
    pub fn cicp(self) -> Option<Cicp> {
        match self {
            Self::Cicp(cicp) => Some(cicp),
            Self::Custom(_) | Self::Xyb | Self::Icc => None,
        }
    }

    /// Maps the colour profile jxl-rs parsed from the image header to H.273 code points, where they
    /// can state it.
    pub(crate) fn from_profile(profile: &JxlColorProfile) -> Self {
        let encoding = match profile {
            JxlColorProfile::Icc(_) => return Self::Icc,
            JxlColorProfile::Simple(encoding) => encoding,
        };
        // An H.273 `ColourPrimaries` value fixes the white point too, so the pair is looked up as
        // one.
        let (code, white_point, primaries, transfer) = match encoding {
            JxlRsColorEncoding::RgbColorSpace {
                white_point,
                primaries,
                transfer_function,
                ..
            } => {
                let code = match (white_point, primaries) {
                    (JxlWhitePoint::D65, JxlPrimaries::SRGB) => {
                        Some(ColorPrimaries::Bt709.code_point())
                    }
                    (JxlWhitePoint::D65, JxlPrimaries::BT2100) => {
                        Some(ColorPrimaries::Bt2020.code_point())
                    }
                    (JxlWhitePoint::D65, JxlPrimaries::P3) => {
                        Some(ColorPrimaries::DisplayP3.code_point())
                    }
                    // SMPTE RP 431-2 (DCI-P3), which gamut-color does not model.
                    (JxlWhitePoint::DCI, JxlPrimaries::P3) => Some(11),
                    _ => None,
                };
                let primaries = primaries.to_xy_coords().map(<[f32; 2]>::from);
                (code, white_point, Some(primaries), transfer_function)
            }
            JxlRsColorEncoding::GrayscaleColorSpace {
                white_point,
                transfer_function,
                ..
            } => {
                let code = (*white_point == JxlWhitePoint::D65)
                    .then(|| ColorPrimaries::Unspecified.code_point());
                (code, white_point, None, transfer_function)
            }
            JxlRsColorEncoding::XYB { .. } => return Self::Xyb,
        };
        let transfer = match transfer {
            JxlTransferFunction::BT709 => {
                JxlTransfer::Cicp(TransferCharacteristics::Bt709.code_point())
            }
            JxlTransferFunction::Linear => {
                JxlTransfer::Cicp(TransferCharacteristics::Linear.code_point())
            }
            JxlTransferFunction::SRGB => {
                JxlTransfer::Cicp(TransferCharacteristics::Srgb.code_point())
            }
            JxlTransferFunction::PQ => JxlTransfer::Cicp(TransferCharacteristics::Pq.code_point()),
            JxlTransferFunction::HLG => {
                JxlTransfer::Cicp(TransferCharacteristics::Hlg.code_point())
            }
            // SMPTE ST 428-1, which gamut-color does not model.
            JxlTransferFunction::DCI => JxlTransfer::Cicp(17),
            JxlTransferFunction::Gamma(gamma) => JxlTransfer::Gamma(*gamma),
        };
        match (code, transfer) {
            (Some(color_primaries), JxlTransfer::Cicp(transfer_characteristics)) => {
                Self::Cicp(Cicp {
                    color_primaries,
                    transfer_characteristics,
                    matrix_coefficients: MatrixCoefficients::Identity.code_point(),
                    full_range: true,
                })
            }
            _ => Self::Custom(JxlCustomColor {
                white_point: white_point.to_xy_coords().into(),
                primaries,
                transfer,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A structured RGB profile. The rendering intent does not reach the mapping, and jxl-rs does
    /// not export its type, so it is taken from a built-in encoding.
    fn rgb(
        white_point: JxlWhitePoint,
        primaries: JxlPrimaries,
        transfer_function: JxlTransferFunction,
    ) -> JxlColorProfile {
        let JxlRsColorEncoding::RgbColorSpace {
            rendering_intent, ..
        } = JxlRsColorEncoding::srgb(false)
        else {
            unreachable!("sRGB is an RGB encoding");
        };
        JxlColorProfile::Simple(JxlRsColorEncoding::RgbColorSpace {
            white_point,
            primaries,
            transfer_function,
            rendering_intent,
        })
    }

    /// The structured grayscale counterpart of [`rgb`].
    fn gray(white_point: JxlWhitePoint, transfer_function: JxlTransferFunction) -> JxlColorProfile {
        let JxlRsColorEncoding::GrayscaleColorSpace {
            rendering_intent, ..
        } = JxlRsColorEncoding::srgb(true)
        else {
            unreachable!("gray sRGB is a grayscale encoding");
        };
        JxlColorProfile::Simple(JxlRsColorEncoding::GrayscaleColorSpace {
            white_point,
            transfer_function,
            rendering_intent,
        })
    }

    /// The primaries and transfer code points of `profile`, once its matrix and range are checked.
    fn code_points(profile: &JxlColorProfile) -> Option<(u16, u16)> {
        let cicp = JxlColorEncoding::from_profile(profile).cicp()?;
        assert_eq!(cicp.matrix_coefficients, 0);
        assert!(cicp.full_range);
        Some((cicp.color_primaries, cicp.transfer_characteristics))
    }

    #[test]
    fn primaries_and_white_point_map_to_one_h273_code_point() {
        use JxlPrimaries as P;
        use JxlWhitePoint as W;
        let custom = P::Chromaticities {
            rx: 0.64,
            ry: 0.33,
            gx: 0.21,
            gy: 0.71,
            bx: 0.15,
            by: 0.06,
        };
        for (white, primaries, expected) in [
            (W::D65, P::SRGB, Some(1)),
            (W::D65, P::BT2100, Some(9)),
            (W::D65, P::P3, Some(12)),
            (W::DCI, P::P3, Some(11)),
            (W::DCI, P::SRGB, None),
            (W::E, P::SRGB, None),
            (W::E, P::P3, None),
            (W::D65, custom, None),
            (
                W::Chromaticity {
                    wx: 0.3457,
                    wy: 0.3585,
                },
                P::SRGB,
                None,
            ),
        ] {
            let profile = rgb(white, primaries, JxlTransferFunction::SRGB);
            assert_eq!(
                code_points(&profile),
                expected.map(|primaries| (primaries, 13)),
                "{profile:?}"
            );
        }
    }

    #[test]
    fn every_transfer_but_a_pure_gamma_maps_to_its_h273_code_point() {
        use JxlTransferFunction as T;
        for (transfer, expected) in [
            (T::BT709, Some(1)),
            (T::Linear, Some(8)),
            (T::SRGB, Some(13)),
            (T::PQ, Some(16)),
            (T::DCI, Some(17)),
            (T::HLG, Some(18)),
            (T::Gamma(1.0 / 2.2), None),
        ] {
            assert_eq!(
                code_points(&gray(JxlWhitePoint::D65, transfer.clone())),
                expected.map(|transfer| (2, transfer)),
                "gray {transfer:?}"
            );
            assert_eq!(
                code_points(&rgb(JxlWhitePoint::D65, JxlPrimaries::SRGB, transfer)),
                expected.map(|transfer| (1, transfer)),
            );
        }
    }

    #[test]
    fn color_that_code_points_cannot_state_is_told_apart_from_an_icc_profile() {
        assert_eq!(
            JxlColorEncoding::from_profile(&gray(JxlWhitePoint::DCI, JxlTransferFunction::SRGB)),
            JxlColorEncoding::Custom(JxlCustomColor {
                white_point: [0.314, 0.351],
                primaries: None,
                transfer: JxlTransfer::Cicp(13),
            })
        );
        assert_eq!(
            JxlColorEncoding::from_profile(&JxlColorProfile::Icc(vec![0; 128])),
            JxlColorEncoding::Icc
        );
    }
}

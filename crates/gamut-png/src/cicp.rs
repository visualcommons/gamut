//! Conversions between PNG's [`Cicp`] and [`gamut_core::Cicp`], the one every other format uses.

use crate::decoded::Cicp;

impl TryFrom<gamut_core::Cicp> for Cicp {
    type Error = gamut_core::Error;

    /// The code points another format gave, as PNG stores them.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) if the matrix coefficients
    /// are not 0, the only value §11.3.2.6 allows. They describe how a YCbCr file stored its
    /// samples; once decoded to RGB, set them to 0. Also if a code point does not fit the chunk's
    /// one byte. H.273 defines none that large.
    fn try_from(cicp: gamut_core::Cicp) -> gamut_core::Result<Self> {
        let invalid = |what| gamut_core::Error::invalid_input(env!("CARGO_PKG_NAME"), what);
        if cicp.matrix_coefficients != 0 {
            return Err(invalid("cICP: matrix coefficients must be 0 (RGB) in PNG"));
        }
        let byte = |code: u16| {
            u8::try_from(code).map_err(|_| invalid("cICP: a code point does not fit one byte"))
        };
        Ok(Self::new(
            byte(cicp.color_primaries)?,
            byte(cicp.transfer_characteristics)?,
            cicp.full_range,
        ))
    }
}

impl From<Cicp> for gamut_core::Cicp {
    /// Exact: every code point the chunk holds fits.
    fn from(cicp: Cicp) -> Self {
        Self {
            color_primaries: cicp.color_primaries.into(),
            transfer_characteristics: cicp.transfer_function.into(),
            matrix_coefficients: cicp.matrix_coefficients.into(),
            full_range: cicp.full_range,
        }
    }
}

#[cfg(test)]
mod tests {
    use gamut_core::ErrorKind;

    use super::*;

    const HDR10: gamut_core::Cicp = gamut_core::Cicp {
        color_primaries: 9,
        transfer_characteristics: 16,
        matrix_coefficients: 0,
        full_range: true,
    };

    #[test]
    fn code_points_survive_both_ways() {
        for full_range in [true, false] {
            let shared = gamut_core::Cicp {
                full_range,
                ..HDR10
            };
            let png = Cicp::try_from(shared).unwrap();
            assert_eq!(png, Cicp::new(9, 16, full_range));
            assert_eq!(gamut_core::Cicp::from(png), shared);
        }
    }

    #[test]
    fn a_matrix_read_from_a_file_is_kept() {
        let mut png = Cicp::new(1, 13, true);
        png.matrix_coefficients = 6;
        assert_eq!(gamut_core::Cicp::from(png).matrix_coefficients, 6);
    }

    #[test]
    fn what_the_chunk_cannot_hold_is_refused() {
        let refused = [
            gamut_core::Cicp {
                matrix_coefficients: 9,
                ..HDR10
            },
            gamut_core::Cicp {
                color_primaries: 256,
                ..HDR10
            },
            gamut_core::Cicp {
                transfer_characteristics: 256,
                ..HDR10
            },
        ];
        for cicp in refused {
            let error = Cicp::try_from(cicp).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput, "{cicp:?}");
        }
        let largest = gamut_core::Cicp {
            color_primaries: 255,
            ..HDR10
        };
        assert!(Cicp::try_from(largest).is_ok());
    }
}

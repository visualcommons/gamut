//! [`JpegliConfig`], the one value [`JpegEncoder::with_jpegli`] takes: jpegli's distance and the
//! three settings that only mean something beside it.

use gamut_color::TransferCharacteristics;
use gamut_core::{Error, Result};

#[cfg(doc)]
use super::{JpegColorMode, JpegEncoder};

/// jpegli's quality control for [`JpegEncoder::with_jpegli`]: a butteraugli distance, plus the
/// jpegli settings that refine what the encoder does with it.
///
/// [`new`](Self::new) holds only the distance, which selects jpegli's quantization tables; every
/// setting starts at the value that leaves the rest of the encoder alone. The distance is checked
/// there, so a value of this type is always usable.
///
/// ```
/// use gamut_jpeg::{JpegEncoder, JpegliConfig, jpegli_quality_to_distance};
///
/// // What `cjpegli -q 90` asks for, adaptive quantization included.
/// let jpegli = JpegliConfig::new(jpegli_quality_to_distance(90))?.with_adaptive_quantization(true);
/// let encoder = JpegEncoder::new().with_jpegli(jpegli);
/// # let _ = encoder;
/// # Ok::<(), gamut_core::Error>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JpegliConfig {
    distance: f32,
    standard_tables: bool,
    input_transfer: TransferCharacteristics,
    adaptive_quantization: bool,
}

impl JpegliConfig {
    /// A configuration at a butteraugli `distance` (lower is better/larger; `1.0` is about
    /// visually lossless, `0.0` the finest), with jpegli's own tables, no transfer function named
    /// and no adaptive quantization.
    ///
    /// [`jpegli_quality_to_distance`](crate::jpegli_quality_to_distance) maps a `cjpegli -q`
    /// quality to its distance.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) unless `distance` is
    /// finite and non-negative.
    pub fn new(distance: f32) -> Result<Self> {
        if !(distance.is_finite() && distance >= 0.0) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: distance must be finite and non-negative",
            ));
        }
        Ok(Self {
            distance,
            standard_tables: false,
            input_transfer: TransferCharacteristics::Unspecified,
            adaptive_quantization: false,
        })
    }

    /// Selects jpegli's standard-table mode (`jpegli_use_standard_quant_tables`, what
    /// `cjpegli --std_quant` sets): a YCbCr frame takes the T.81 Annex K luminance and chrominance
    /// tables ([`LUMINANCE`](crate::LUMINANCE), [`CHROMINANCE`](crate::CHROMINANCE)) scaled
    /// linearly with distance — the scaling grayscale always uses — in place of jpegli's own YCbCr
    /// tables. Cb and Cr then share the chrominance table (destination 1), and neither the 4:2:0
    /// rescale nor [`Self::with_input_transfer`] applies, exactly as in jpegli.
    ///
    /// Off by default. It changes nothing for grayscale (already on the standard tables) or
    /// [`JpegColorMode::Xyb`] (jpegli's XYB tables win, as `cjpegli` ignores `--std_quant` under
    /// `--xyb`).
    #[must_use]
    pub fn with_standard_tables(mut self, standard: bool) -> Self {
        self.standard_tables = standard;
        self
    }

    /// Names the transfer function of the input samples (`jpegli_set_cicp_transfer_function`;
    /// `cjpegli` derives it from the input's colour encoding). jpegli codes HDR signals more
    /// finely: [`TransferCharacteristics::Pq`] multiplies the YCbCr tables' global scale by 0.4
    /// and [`TransferCharacteristics::Hlg`] by 0.5; every other value, including the default
    /// [`TransferCharacteristics::Unspecified`], leaves the tables as they are.
    ///
    /// This only tunes the quantization tables. Nothing about the transfer function is written to
    /// the stream (signal it through [`JpegEncoder::with_icc_profile`]), and it changes nothing
    /// for grayscale or [`JpegColorMode::Xyb`], or under [`Self::with_standard_tables`], matching
    /// where jpegli applies it.
    #[must_use]
    pub fn with_input_transfer(mut self, transfer: TransferCharacteristics) -> Self {
        self.input_transfer = transfer;
        self
    }

    /// Selects jpegli's adaptive quantization (`jpegli_enable_adaptive_quantization`, on by
    /// default in `cjpegli`): the coefficients come from jpegli's own pipeline — `float` colour
    /// conversion and box downsampling, its `float` DCT, and a per-coefficient zero-bias threshold
    /// raised per block by a quantization field computed from the luma plane — instead of gamut's
    /// integer transform and nearest rounding. Blocks the field rates as masked (busy texture)
    /// drop more small coefficients, so a file is smaller at the same distance; the quantization
    /// tables are unchanged.
    ///
    /// The coefficients are checked against jpegli's own (`tooling/jpegli-oracle`); `STATUS.md`
    /// records how closely they agree. It costs a float pass over every plane and the field's
    /// per-sample kernels, several times the integer pipeline's work.
    ///
    /// Off by default. It applies to grayscale and YCbCr; the encode fails with `Unsupported` in
    /// [`JpegColorMode::Xyb`] (its float input path is not reproduced) and with `InvalidInput`
    /// beside [`JpegEncoder::with_rd_optimization`], which would choose the same coefficients
    /// another way.
    #[must_use]
    pub fn with_adaptive_quantization(mut self, adaptive: bool) -> Self {
        self.adaptive_quantization = adaptive;
        self
    }

    /// The butteraugli distance: finite and non-negative.
    #[must_use]
    pub fn distance(&self) -> f32 {
        self.distance
    }

    /// Whether the standard-table mode is selected ([`Self::with_standard_tables`]).
    #[must_use]
    pub fn standard_tables(&self) -> bool {
        self.standard_tables
    }

    /// The input's transfer function ([`Self::with_input_transfer`]).
    #[must_use]
    pub fn input_transfer(&self) -> TransferCharacteristics {
        self.input_transfer
    }

    /// Whether adaptive quantization is selected ([`Self::with_adaptive_quantization`]).
    #[must_use]
    pub fn adaptive_quantization(&self) -> bool {
        self.adaptive_quantization
    }
}

#[cfg(test)]
mod tests {
    use gamut_core::ErrorKind;

    use super::*;

    #[test]
    fn new_rejects_a_distance_that_is_not_finite_and_non_negative() {
        for bad in [-0.01, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(
                JpegliConfig::new(bad).map_err(|e| e.kind()),
                Err(ErrorKind::InvalidInput),
                "{bad}"
            );
        }
        assert_eq!(JpegliConfig::new(0.0).unwrap().distance(), 0.0);
    }

    #[test]
    fn each_setting_starts_neutral_and_reads_back() {
        let plain = JpegliConfig::new(1.5).unwrap();
        let read = |c: JpegliConfig| {
            (
                c.distance(),
                c.standard_tables(),
                c.input_transfer(),
                c.adaptive_quantization(),
            )
        };
        let unspecified = TransferCharacteristics::Unspecified;
        assert_eq!(read(plain), (1.5, false, unspecified, false));
        assert_eq!(
            read(plain.with_standard_tables(true)),
            (1.5, true, unspecified, false)
        );
        let pq = TransferCharacteristics::Pq;
        assert_eq!(read(plain.with_input_transfer(pq)), (1.5, false, pq, false));
        assert_eq!(
            read(plain.with_adaptive_quantization(true)),
            (1.5, false, unspecified, true)
        );
    }
}

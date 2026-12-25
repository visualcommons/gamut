//! The assembled HDR-to-SDR conversion: [`HdrToSdr`] linearizes an encoded HDR pixel with
//! `gamut-color`'s transfer functions, runs a [`ToneMapper`] over it, and re-encodes the result.
//!
//! No transfer function is restated here: the module only fixes the units that join the two
//! crates, which is the part a hand-assembled pipeline gets wrong.

use gamut_color::cicp::TransferCharacteristics;
use gamut_color::transfer::{hlg_inverse_oetf, pq_eotf, standard_oetf_for};
use gamut_core::luminance::{PQ_PEAK_NITS, SDR_REFERENCE_WHITE_NITS};
use gamut_core::{Error, Result};

use crate::{SDR_WHITE_NORMALIZED, ToneMapper};

/// The luminance a full-scale HLG signal stands for unless [`HdrToSdr::with_hlg_peak`] says
/// otherwise: the 1000 cd/m² nominal display peak Rec. ITU-R BT.2100-2 Table 5 states HLG's
/// reference system gamma at.
const DEFAULT_HLG_PEAK_NITS: f32 = 1000.0;

/// A complete HDR-to-SDR conversion of an encoded RGB pixel: linearize, tone map, re-encode.
///
/// For each channel, with `signal` in `[0, 1]`:
///
/// 1. **Linearize.** `nits = pq_eotf(signal)` for a PQ source, or
///    `nits = hlg_inverse_oetf(signal) · hlg_peak` for an HLG one, both from
///    [`gamut_color::transfer`]. The mapper is given `nits / reference_white`.
/// 2. **Map** the pixel with the [`ToneMapper`]. A scalar [`ToneCurve`](crate::ToneCurve) is
///    applied through [`CurveToneMapper`](crate::CurveToneMapper).
/// 3. **Re-encode.** The mapper's output is divided by `output_white`, clamped to `[0, 1]`, and
///    encoded with [`standard_oetf_for`] the target.
///
/// # Units: reference white and peaks
///
/// - **[`reference_white`](Self::reference_white)** is the luminance, in cd/m², that the mapper's
///   *input* value `1.0` stands for. The default is `100`, the SDR reference white
///   ([`SDR_REFERENCE_WHITE_NITS`]) and the unit
///   [`CurveToneMapper`](crate::CurveToneMapper) and ffmpeg's `tonemap` document. Pass `203` to
///   place BT.2408's HDR reference white at `1.0` instead.
/// - **[`output_white`](Self::output_white)** is the mapper's *output* value that becomes SDR
///   signal `1.0`. The default is [`SDR_WHITE_NORMALIZED`], `1.0`, which is
///   [`CurveToneMapper`](crate::CurveToneMapper)'s default target peak. It is not a luminance
///   unless the mapper's output is.
/// - **The content's peak belongs to the mapper**, in the mapper's unit: a 1000 cd/m² master at the
///   default reference white is `CurveToneMapper::new(curve, 10.0)`. Highlights the mapper sends
///   above `output_white` clip.
///
/// [`Bt2390`](crate::Bt2390) and [`Bt2446a`](crate::Bt2446a) work in cd/m² on both sides, so they
/// need `with_reference_white(1.0)` and `with_output_white(target peak in cd/m²)`.
///
/// # What it does not do
///
/// - **No colour-space conversion.** The pixel keeps its primaries: a BT.2020 source gives BT.2020
///   SDR. To change primaries, take linear output with
///   [`with_target`](Self::with_target)`(`[`TransferCharacteristics::Linear`]`)`, convert, and
///   encode afterwards.
/// - **No HLG OOTF.** `gamut-color`'s HLG function is the inverse OETF, so an HLG pixel reaches the
///   mapper as *scene* light scaled to `hlg_peak`, not as the display light BT.2100's system gamma
///   would produce. A mapper that needs display light applies the OOTF itself.
/// - **No alpha.** Convert the three colour channels and carry alpha beside them.
///
/// # Example
///
/// ```
/// use gamut_core::luminance::BT2020_LUMA_WEIGHTS;
/// use gamut_tonemap::{CurveToneMapper, Hable, HdrToSdr, TransferCharacteristics};
///
/// // A 1000 cd/m² BT.2020 PQ master: its peak is 10 × the 100 cd/m² reference white.
/// let mapper =
///     CurveToneMapper::new(Hable::default(), 10.0)?.with_luma_weights(BT2020_LUMA_WEIGHTS)?;
/// let convert = HdrToSdr::new(TransferCharacteristics::Pq, mapper)?;
///
/// let sdr = convert.convert_rgb([0.6, 0.5, 0.4]); // sRGB-encoded
/// assert!(sdr.iter().all(|c| (0.0..=1.0).contains(c)));
/// # Ok::<(), gamut_core::Error>(())
/// ```
#[derive(Debug, Clone, Copy)]
pub struct HdrToSdr<M> {
    mapper: M,
    source: TransferCharacteristics,
    target: TransferCharacteristics,
    /// `source`'s signal → light function; one unit of its output is `nits_per_unit` cd/m².
    eotf: fn(f64) -> f64,
    nits_per_unit: f32,
    /// Luminance of a full-scale source signal, in cd/m².
    signal_peak: f32,
    /// `target`'s light → signal function, over `[0, 1]`.
    oetf: fn(f64) -> f64,
    reference_white: f32,
    output_white: f32,
}

/// An invalid-input error of this crate.
fn invalid(what: &'static str) -> Error {
    Error::invalid_input(env!("CARGO_PKG_NAME"), what)
}

/// Whether `value` is finite, strictly positive and not subnormal.
fn is_positive_normal(value: f32) -> bool {
    value.is_normal() && value.is_sign_positive()
}

/// The re-encoding function of an SDR target, or an error for a target that is not one.
fn sdr_oetf(target: TransferCharacteristics) -> Result<fn(f64) -> f64> {
    match target {
        TransferCharacteristics::Pq | TransferCharacteristics::Hlg => None,
        sdr => standard_oetf_for(sdr),
    }
    .ok_or_else(|| invalid("HDR-to-SDR target transfer must be an SDR transfer function"))
}

impl<M: ToneMapper> HdrToSdr<M> {
    /// Create a conversion from `source` through `mapper`, with an sRGB target, a reference white of
    /// `100` cd/m², an output white of `1.0`, and for HLG a peak of `1000` cd/m².
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `source` is not [`TransferCharacteristics::Pq`] or [`TransferCharacteristics::Hlg`], the
    /// code points that carry an HDR signal on `[0, 1]`.
    pub fn new(source: TransferCharacteristics, mapper: M) -> Result<Self> {
        let (eotf, nits_per_unit, signal_peak): (fn(f64) -> f64, f32, f32) = match source {
            TransferCharacteristics::Pq => (pq_eotf, 1.0, PQ_PEAK_NITS as f32),
            TransferCharacteristics::Hlg => (
                hlg_inverse_oetf,
                DEFAULT_HLG_PEAK_NITS,
                DEFAULT_HLG_PEAK_NITS,
            ),
            _ => {
                return Err(invalid("HDR-to-SDR source transfer must be PQ or HLG"));
            }
        };
        let target = TransferCharacteristics::Srgb;
        Ok(Self {
            mapper,
            source,
            target,
            eotf,
            nits_per_unit,
            signal_peak,
            oetf: sdr_oetf(target)?,
            reference_white: SDR_REFERENCE_WHITE_NITS as f32,
            output_white: SDR_WHITE_NORMALIZED,
        })
    }

    /// Set the SDR transfer function the result is encoded with, as
    /// [`standard_oetf_for`] gives it. For the BT.709 family that is the camera OETF, not the
    /// inverse of the BT.1886 display EOTF. [`TransferCharacteristics::Linear`] leaves the
    /// result as linear light on `[0, 1]`.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `target` is an HDR transfer (PQ, HLG) or [`TransferCharacteristics::Unspecified`].
    pub fn with_target(mut self, target: TransferCharacteristics) -> Result<Self> {
        self.oetf = sdr_oetf(target)?;
        self.target = target;
        Ok(self)
    }

    /// Set the luminance, in cd/m², that the mapper's input value `1.0` stands for.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `nits` is not finite and strictly positive, or is so extreme that a full-scale signal,
    /// `signal_peak / nits`, is not a normal `f32`.
    pub fn with_reference_white(mut self, nits: f32) -> Result<Self> {
        self.reference_white = nits;
        self.scaled()
    }

    /// Set the mapper output value that encodes to SDR signal `1.0`: the target peak, for a mapper
    /// that states one.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `value` is not a normal, strictly positive `f32`.
    pub fn with_output_white(mut self, value: f32) -> Result<Self> {
        if !is_positive_normal(value) {
            return Err(invalid(
                "HDR-to-SDR output white must be finite and greater than zero",
            ));
        }
        self.output_white = value;
        Ok(self)
    }

    /// Set the luminance, in cd/m², a full-scale HLG signal stands for. HLG is a relative signal, so
    /// the peak is the caller's choice; PQ's is fixed at 10 000 cd/m² by its definition.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the
    /// source is not HLG, if `nits` is not finite and strictly positive, or if it is so extreme
    /// that `nits / reference_white` is not a normal `f32`.
    pub fn with_hlg_peak(mut self, nits: f32) -> Result<Self> {
        if self.source != TransferCharacteristics::Hlg {
            return Err(invalid("HDR-to-SDR HLG peak needs an HLG source"));
        }
        self.nits_per_unit = nits;
        self.signal_peak = nits;
        self.scaled()
    }

    /// Refuses a pair of luminances whose ratio, the mapper's input for a full-scale signal, is not
    /// a normal positive `f32`. The setters change one luminance at a time and the other is already
    /// valid, so this also refuses a zero, negative or non-finite one.
    fn scaled(self) -> Result<Self> {
        if !is_positive_normal(self.signal_peak / self.reference_white) {
            return Err(invalid(
                "HDR-to-SDR reference white and HLG peak must be finite and greater than zero, \
                 with a ratio in the normal f32 range",
            ));
        }
        Ok(self)
    }

    /// Convert one encoded HDR `[r, g, b]` pixel to its encoded SDR value.
    ///
    /// Input channels are full-range signal values; one outside `[0, 1]` is clamped to it. The
    /// output is in `[0, 1]`.
    ///
    /// The linearize and encode steps keep a NaN: one in the input reaches the mapper, and one the
    /// mapper returns reaches the output. What the mapper makes of a NaN is up to the mapper
    /// ([`ToneMapper`] leaves it operator-defined), and this crate's own can turn one into an
    /// ordinary value, so do not rely on the output to reveal a NaN in the input.
    #[must_use]
    pub fn convert_rgb(&self, rgb: [f32; 3]) -> [f32; 3] {
        let (unit, white) = (
            f64::from(self.nits_per_unit),
            f64::from(self.reference_white),
        );
        let linear = rgb.map(|v| ((self.eotf)(f64::from(v).clamp(0.0, 1.0)) * unit / white) as f32);
        let output_white = f64::from(self.output_white);
        self.mapper
            .map_rgb(linear)
            .map(|v| (self.oetf)((f64::from(v) / output_white).clamp(0.0, 1.0)) as f32)
    }

    /// Apply [`convert_rgb`](Self::convert_rgb) to every pixel of `buf` in place.
    ///
    /// An interleaved `&mut [f32]` buffer is viewed this way with `as_chunks_mut::<3>()`.
    pub fn convert_rgb_slice(&self, buf: &mut [[f32; 3]]) {
        for pixel in buf {
            *pixel = self.convert_rgb(*pixel);
        }
    }

    /// The tone mapper.
    #[must_use]
    pub fn mapper(&self) -> &M {
        &self.mapper
    }

    /// The transfer function the input is encoded with.
    #[must_use]
    pub fn source(&self) -> TransferCharacteristics {
        self.source
    }

    /// The transfer function the output is encoded with.
    #[must_use]
    pub fn target(&self) -> TransferCharacteristics {
        self.target
    }

    /// The luminance of a full-scale input signal, in cd/m²: `10000` for PQ, the HLG peak for HLG.
    #[must_use]
    pub fn signal_peak(&self) -> f32 {
        self.signal_peak
    }

    /// The luminance, in cd/m², of the mapper's input value `1.0`.
    #[must_use]
    pub fn reference_white(&self) -> f32 {
        self.reference_white
    }

    /// The mapper output value that encodes to SDR signal `1.0`.
    #[must_use]
    pub fn output_white(&self) -> f32 {
        self.output_white
    }
}

#[cfg(test)]
mod tests {
    use gamut_core::ErrorKind;

    use super::*;

    /// Returns the pixel it is given.
    #[derive(Debug, Clone, Copy)]
    struct Identity;

    impl ToneMapper for Identity {
        fn map_rgb(&self, rgb: [f32; 3]) -> [f32; 3] {
            rgb
        }
    }

    /// Returns a fixed pixel, whatever it is given.
    struct Fixed([f32; 3]);

    impl ToneMapper for Fixed {
        fn map_rgb(&self, _rgb: [f32; 3]) -> [f32; 3] {
            self.0
        }
    }

    fn from(source: TransferCharacteristics) -> HdrToSdr<Identity> {
        HdrToSdr::new(source, Identity).expect("HDR source")
    }

    fn assert_rejected<T>(result: Result<T>) {
        match result {
            Ok(_) => panic!("parameter must be rejected"),
            Err(error) => assert_eq!(error.kind(), ErrorKind::InvalidInput),
        }
    }

    #[test]
    fn defaults_are_the_documented_conventions() {
        let pq = from(TransferCharacteristics::Pq);
        assert_eq!(pq.source(), TransferCharacteristics::Pq);
        assert_eq!(pq.target(), TransferCharacteristics::Srgb);
        assert_eq!(pq.signal_peak(), 10_000.0);
        assert_eq!(pq.reference_white(), 100.0);
        assert_eq!(pq.output_white(), 1.0);
        assert_eq!(from(TransferCharacteristics::Hlg).signal_peak(), 1000.0);
    }

    #[test]
    fn setters_set_what_the_accessors_report() {
        let hlg = from(TransferCharacteristics::Hlg)
            .with_target(TransferCharacteristics::Bt709)
            .and_then(|c| c.with_reference_white(203.0))
            .and_then(|c| c.with_output_white(2.0))
            .and_then(|c| c.with_hlg_peak(400.0))
            .expect("valid");
        assert_eq!(hlg.source(), TransferCharacteristics::Hlg);
        assert_eq!(hlg.target(), TransferCharacteristics::Bt709);
        assert_eq!(hlg.reference_white(), 203.0);
        assert_eq!(hlg.output_white(), 2.0);
        assert_eq!(hlg.signal_peak(), 400.0);
        assert_eq!(hlg.mapper().map_rgb([0.25; 3]), [0.25; 3]);
    }

    #[test]
    fn a_source_that_is_not_hdr_is_rejected() {
        for source in [
            TransferCharacteristics::Bt709,
            TransferCharacteristics::Srgb,
            TransferCharacteristics::Linear,
            TransferCharacteristics::Unspecified,
        ] {
            assert_rejected(HdrToSdr::new(source, Identity));
        }
    }

    #[test]
    fn a_target_that_is_not_sdr_is_rejected() {
        for target in [
            TransferCharacteristics::Pq,
            TransferCharacteristics::Hlg,
            TransferCharacteristics::Unspecified,
        ] {
            assert_rejected(from(TransferCharacteristics::Pq).with_target(target));
        }
    }

    #[test]
    fn luminances_must_be_finite_and_positive() {
        let hlg = from(TransferCharacteristics::Hlg);
        for bad in [0.0, -1.0, f32::INFINITY, f32::NAN] {
            assert_rejected(hlg.with_reference_white(bad));
            assert_rejected(hlg.with_output_white(bad));
            assert_rejected(hlg.with_hlg_peak(bad));
        }
    }

    #[test]
    fn a_reference_white_that_overflows_the_mapper_input_is_rejected() {
        // Positive and normal itself, but 10 000 / 1e-37 exceeds f32.
        assert_rejected(from(TransferCharacteristics::Pq).with_reference_white(1e-37));
    }

    #[test]
    fn pq_refuses_an_hlg_peak() {
        assert_rejected(from(TransferCharacteristics::Pq).with_hlg_peak(1000.0));
    }

    #[test]
    fn signals_outside_the_unit_range_are_clamped() {
        let convert = from(TransferCharacteristics::Pq)
            .with_output_white(100.0)
            .expect("valid");
        assert_eq!(
            convert.convert_rgb([-0.5, 1.5, f32::INFINITY]),
            convert.convert_rgb([0.0, 1.0, 1.0])
        );
    }

    #[test]
    fn mapped_values_outside_the_output_range_are_clamped() {
        let mapper = Fixed([-0.5, 3.0, 1.0]);
        let convert = HdrToSdr::new(TransferCharacteristics::Pq, mapper)
            .and_then(|c| c.with_target(TransferCharacteristics::Linear))
            .expect("valid");
        assert_eq!(convert.convert_rgb([0.5; 3]), [0.0, 1.0, 1.0]);
    }

    /// Which channels are NaN.
    fn nans(rgb: [f32; 3]) -> [bool; 3] {
        rgb.map(f32::is_nan)
    }

    #[test]
    fn linearizing_keeps_a_nan_in_its_channel() {
        for source in [TransferCharacteristics::Pq, TransferCharacteristics::Hlg] {
            let sdr = from(source).convert_rgb([f32::NAN, 0.5, 0.5]);
            assert_eq!(nans(sdr), [true, false, false], "{source:?}");
        }
    }

    #[test]
    fn encoding_keeps_a_nan_the_mapper_returns() {
        for target in [
            TransferCharacteristics::Srgb,
            TransferCharacteristics::Bt709,
            TransferCharacteristics::Linear,
        ] {
            let convert = HdrToSdr::new(TransferCharacteristics::Pq, Fixed([0.5, f32::NAN, 0.5]))
                .and_then(|c| c.with_target(target))
                .expect("valid");
            let sdr = convert.convert_rgb([0.5; 3]);
            assert_eq!(nans(sdr), [false, true, false], "{target:?}");
        }
    }

    #[test]
    fn convert_rgb_slice_converts_every_pixel() {
        let convert = from(TransferCharacteristics::Hlg);
        let mut buf = [[0.1_f32, 0.2, 0.3], [0.4, 0.0, 0.25], [0.0; 3]];
        let expected = buf.map(|px| convert.convert_rgb(px));
        convert.convert_rgb_slice(&mut buf);
        assert_eq!(buf, expected);
        assert_ne!(buf[0], [0.1, 0.2, 0.3]);
    }
}

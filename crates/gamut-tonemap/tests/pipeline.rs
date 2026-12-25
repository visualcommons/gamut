//! `HdrToSdr` against the same pipeline composed by hand from the public `gamut-color` and
//! `gamut-tonemap` items, bit for bit, plus literal anchors for the units that join them.
//!
//! The hand composition is written with literal luminances (100, 203, 1000 cd/m²) rather than the
//! helper's accessors, so a wrong default or a swapped unit cannot cancel on both sides.

use gamut_color::cicp::TransferCharacteristics;
use gamut_color::transfer::{bt709_oetf, hlg_inverse_oetf, pq_eotf, pq_oetf, srgb_oetf};
use gamut_core::luminance::BT2020_LUMA_WEIGHTS;
use gamut_tonemap::{
    ApplyMode, Bt2390, Bt2446a, CurveToneMapper, Hable, HdrToSdr, Reinhard, ToneMapper,
};

/// Every combination of eleven signal levels per channel.
fn signals() -> impl Iterator<Item = [f32; 3]> {
    let level = |i: u16| f32::from(i) / 10.0;
    (0..11).flat_map(move |r| {
        (0..11).flat_map(move |g| (0..11).map(move |b| [level(r), level(g), level(b)]))
    })
}

/// Holds `convert` to `linearize → mapper → / output_white → clamp → encode` on every signal.
fn assert_composes<M: ToneMapper>(
    convert: &HdrToSdr<M>,
    linearize: fn(f64) -> f64,
    mapper: &dyn ToneMapper,
    output_white: f64,
    encode: fn(f64) -> f64,
) {
    for signal in signals() {
        let linear = signal.map(|v| linearize(f64::from(v)) as f32);
        let want = mapper
            .map_rgb(linear)
            .map(|v| encode((f64::from(v) / output_white).clamp(0.0, 1.0)) as f32);
        assert_eq!(convert.convert_rgb(signal), want, "signal {signal:?}");
    }
}

#[test]
fn pq_through_a_curve_with_the_defaults() {
    let mapper = CurveToneMapper::new(Hable::default(), 10.0)
        .and_then(|m| m.with_luma_weights(BT2020_LUMA_WEIGHTS))
        .expect("valid");
    let convert = HdrToSdr::new(TransferCharacteristics::Pq, mapper).expect("valid");
    assert_composes(&convert, |v| pq_eotf(v) / 100.0, &mapper, 1.0, srgb_oetf);
}

#[test]
fn hlg_through_a_curve_with_every_setting_off_its_default() {
    let mapper = CurveToneMapper::new(Reinhard, 2.0)
        .and_then(|m| m.with_target_peak(0.5))
        .expect("valid")
        .with_mode(ApplyMode::PerChannel);
    let convert = HdrToSdr::new(TransferCharacteristics::Hlg, mapper)
        .and_then(|c| c.with_hlg_peak(400.0))
        .and_then(|c| c.with_reference_white(203.0))
        .and_then(|c| c.with_output_white(0.5))
        .and_then(|c| c.with_target(TransferCharacteristics::Bt709))
        .expect("valid");
    assert_composes(
        &convert,
        |v| hlg_inverse_oetf(v) * 400.0 / 203.0,
        &mapper,
        0.5,
        bt709_oetf,
    );
}

#[test]
fn hlg_with_its_default_peak() {
    let mapper = CurveToneMapper::new(Reinhard, 10.0).expect("valid");
    let convert = HdrToSdr::new(TransferCharacteristics::Hlg, mapper).expect("valid");
    assert_composes(
        &convert,
        |v| hlg_inverse_oetf(v) * 1000.0 / 100.0,
        &mapper,
        1.0,
        srgb_oetf,
    );
}

#[test]
fn mappers_over_absolute_luminance() {
    let eetf = Bt2390::new(1000.0, 100.0)
        .and_then(|e| e.mapper(ApplyMode::MaxRgb))
        .expect("valid");
    let convert = HdrToSdr::new(TransferCharacteristics::Pq, eetf)
        .and_then(|c| c.with_reference_white(1.0))
        .and_then(|c| c.with_output_white(100.0))
        .expect("valid");
    assert_composes(&convert, pq_eotf, &eetf, 100.0, srgb_oetf);

    let method_a = Bt2446a::new(1000.0, 100.0).expect("valid");
    let convert = HdrToSdr::new(TransferCharacteristics::Pq, method_a)
        .and_then(|c| c.with_reference_white(1.0))
        .and_then(|c| c.with_output_white(100.0))
        .expect("valid");
    assert_composes(&convert, pq_eotf, &method_a, 100.0, srgb_oetf);
}

#[test]
fn the_masters_peak_grey_becomes_sdr_white() {
    // 1000 cd/m² is 10 × the 100 cd/m² reference white, the mapper's source peak; Reinhard then
    // puts 100 cd/m², linear 1.0, at (1/2) / (10/11) = 0.55 of SDR white.
    let mapper = CurveToneMapper::new(Reinhard, 10.0)
        .and_then(|m| m.with_desat(0.0))
        .expect("valid");
    let convert = HdrToSdr::new(TransferCharacteristics::Pq, mapper)
        .and_then(|c| c.with_target(TransferCharacteristics::Linear))
        .expect("valid");
    for (nits, want) in [(1000.0, 1.0), (100.0, 0.55), (0.0, 0.0)] {
        for got in convert.convert_rgb([pq_oetf(nits) as f32; 3]) {
            assert!((got - want).abs() < 1e-5, "{nits} cd/m²: {got} vs {want}");
        }
    }
}

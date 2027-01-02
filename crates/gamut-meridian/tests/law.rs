//! The law of `gamut_meridian::invariants` on images made by a pinned generator. The fuzz target
//! `jxl_meridian_encode` searches for a counterexample to the same function.
#![cfg(all(
    feature = "test-support",
    any(not(target_arch = "wasm32"), target_os = "emscripten")
))]

#[path = "../../gamut-jxl/tests/common/mod.rs"]
mod common;

use std::array;

use common::DecodedSamples;
use gamut_jxl::ColorSpec;
use gamut_meridian::MeridianEncoder;
use gamut_meridian::invariants::{Raster, a_stream_decodes_near_its_image};
use gamut_meridian::tuning::{Balance, Thresholds, Tuning};
use proptest::prelude::{Just, ProptestConfig, Strategy, prop_assert_eq, prop_oneof, proptest};
use proptest::test_runner::RngSeed;

/// The workspace property-test configuration (`docs/testing.md`): a pinned seed, bounded shrinking,
/// and no failure persistence.
fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        max_shrink_iters: 2048,
        max_shrink_time: 10_000,
        rng_seed: RngSeed::Fixed(0x6761_6D75_745F_6D65),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

/// Decodes `stream` with libjxl.
fn libjxl(stream: &[u8]) -> Raster {
    let decoded = common::decode(stream);
    let (sixteen_bit, samples) = match decoded.samples {
        DecodedSamples::U8(samples) => (false, samples.into_iter().map(u16::from).collect()),
        DecodedSamples::U16(samples) => (true, samples),
    };
    Raster {
        width: decoded.width,
        height: decoded.height,
        channels: decoded.num_channels as usize,
        sixteen_bit,
        samples,
    }
}

/// Noise of any strength between any two levels, with white mixed in: nothing like a photograph.
fn image() -> impl Strategy<Value = Raster> {
    // Few of them hold a transform of 64 pixels: they take the longest.
    let size = prop_oneof![9 => (1u32..40, 1u32..40), 1 => (57u32..80, 57u32..80)];
    (size, proptest::bool::ANY, 0u16..=255).prop_flat_map(|((width, height), sixteen_bit, top)| {
        let scale = if sixteen_bit { 257 } else { 1 };
        let sample = prop_oneof![8 => 0..=top, 1 => Just(255)];
        proptest::collection::vec(sample, width as usize * height as usize * 3).prop_map(
            move |samples| Raster {
                width,
                height,
                channels: 3,
                sixteen_bit,
                samples: samples.into_iter().map(|s| s * scale).collect(),
            },
        )
    })
}

/// Any balance: the format's own tables, or up to twice as fine or as coarse at each band.
fn balance() -> impl Strategy<Value = Balance> {
    let gains = |count: usize| {
        prop_oneof![
            Just(vec![0.0f32; count]),
            proptest::collection::vec(-1.0f32..1.0, count),
        ]
    };
    (
        (0.5f32..2.0, 0u32..=7, 0u32..=7),
        gains(9 * 3 * 8),
        gains(3),
        gains(3 * 8),
        gains(9),
    )
        .prop_map(|((lf, x, b), steps, lf_steps, weights, sizes)| Balance {
            steps: array::from_fn(|size| {
                array::from_fn(|c| array::from_fn(|band| steps[(size * 3 + c) * 8 + band]))
            }),
            lf_steps: array::from_fn(|c| lf_steps[c]),
            weights: array::from_fn(|c| array::from_fn(|band| weights[c * 8 + band])),
            sizes: array::from_fn(|size| sizes[size]),
            all: 1.0,
            lf,
            x,
            b,
        })
}

/// The search, or thresholds around rounding to the nearest step.
fn thresholds() -> impl Strategy<Value = Option<Thresholds>> {
    let any = (0.4f32..0.8, 0.4f32..0.8, 0.0f32..0.1, 0.4f32..0.6);
    proptest::option::of(any.prop_map(|(low, high, chroma, larger)| Thresholds {
        low,
        high,
        chroma,
        larger,
    }))
}

/// The encoder as it ships, or any set of choices, among them those that lost their experiment, on top of all
/// that ships or of none of it.
fn tuning() -> impl Strategy<Value = Tuning> {
    prop_oneof![
        1 => Just(Tuning::default()),
        2 => choices(Tuning::default()),
        2 => choices(Tuning::PLAIN),
    ]
}

/// Any choices, with the rest from `base`.
fn choices(base: Tuning) -> impl Strategy<Value = Tuning> {
    (
        proptest::bool::ANY,
        0u32..=3,
        0i32..=7,
        proptest::bool::ANY,
        proptest::bool::ANY,
        prop_oneof![Just(1usize), Just(2), Just(4), Just(8)],
        proptest::bool::ANY,
        0usize..=1,
        proptest::bool::ANY,
        balance(),
        (
            proptest::bool::ANY,
            proptest::bool::ANY,
            0.5f32..3.0,
            thresholds(),
        ),
    )
        .prop_map(
            move |(
                smoothing,
                edge_passes,
                edge_strength,
                uneven,
                chroma,
                longest,
                orders,
                searches,
                divide_again,
                balance,
                (weighted, small, edge_reach, thresholds),
            )| {
                Tuning {
                    smoothing,
                    edge_passes,
                    edge_strength,
                    uneven,
                    chroma,
                    longest,
                    orders,
                    searches,
                    divide_again,
                    balance,
                    weighted,
                    small,
                    edge_reach,
                    thresholds,
                    ..base
                }
            },
        )
}

/// An image, its colour space, its distance and the encoder's choices.
fn case() -> impl Strategy<Value = (Raster, ColorSpec, f32, Tuning)> {
    let color = prop_oneof![
        Just(ColorSpec::Srgb),
        Just(ColorSpec::DisplayP3),
        Just(ColorSpec::AdobeRgb)
    ];
    (image(), color, 0.5f32..=2.0, tuning())
}

proptest! {
    // The smallest case of the property in `slow`, for a pull request to run.
    #![proptest_config(config(8))]

    #[test]
    fn a_few_streams_of_noise_decode_near_it((image, color, distance, tuning) in case()) {
        let meridian = MeridianEncoder::with_tuning(tuning);
        prop_assert_eq!(a_stream_decodes_near_its_image(meridian, &image, color, distance, libjxl), Ok(()));
    }
}

/// Each kind of halves covers the picture by itself, so that decoders read nothing else.
#[test]
fn a_picture_of_halved_blocks_decodes_near_it() {
    let (width, height) = (70, 45);
    let samples = (0..height * width)
        .flat_map(|i| {
            let (x, y) = (i % width, i / width);
            [x * 3, y * 4, 40 + (x * y) % 90].map(|v| v as u16)
        })
        .collect();
    let image = Raster {
        width,
        height,
        channels: 3,
        sixteen_bit: false,
        samples,
    };
    for kind in [12, 13] {
        let tuning = Tuning {
            small: true,
            only: Some(kind),
            ..Tuning::default()
        };
        let meridian = MeridianEncoder::with_tuning(tuning);
        let near = a_stream_decodes_near_its_image(meridian, &image, ColorSpec::Srgb, 1.0, libjxl);
        assert_eq!(near, Ok(()), "{kind}");
    }
}

/// The tests a pull request leaves to `coverage` (docs/testing.md, "Slow tests").
mod slow {
    use super::*;

    proptest! {
        #![proptest_config(config(256))]

        #[test]
        fn a_stream_of_noise_decodes_near_it((image, color, distance, tuning) in case()) {
            let meridian = MeridianEncoder::with_tuning(tuning);
            prop_assert_eq!(a_stream_decodes_near_its_image(meridian, &image, color, distance, libjxl), Ok(()));
        }
    }
}

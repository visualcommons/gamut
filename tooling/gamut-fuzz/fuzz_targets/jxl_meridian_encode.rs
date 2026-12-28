//! fuzz · law — Meridian, the experimental lossy JPEG XL encoder, searched rather than sampled (#1448).
//!
//! The law is the *same* function `gamut_meridian::invariants` exposes to the pinned-seed `proptest`
//! property in `crates/gamut-meridian/tests/law.rs`: whatever the image, its stream decodes in libjxl
//! and in jxl-rs, which agree with each other and give something close to the image.
//!
//! Images go up to 265 pixels a side, just past the 256 of one group, in every colour space, both
//! sample sizes and all distances Meridian accepts.
//!
//! A crash found here is **minimised and promoted into a named deterministic test** in
//! `gamut-meridian`'s own suite. The corpus is a search aid, not the regression record.

#![no_main]

#[path = "../../../crates/gamut-jxl/tests/common/mod.rs"]
mod common;

use common::DecodedSamples;
use gamut_jxl::ColorSpec;
use gamut_meridian::MeridianEncoder;
use gamut_meridian::invariants::{Raster, a_stream_decodes_near_its_image};
use libfuzzer_sys::fuzz_target;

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

/// A side from one byte: mostly 1 to 60, which keeps runs fast, else 250 to 265, around the edge of
/// a group.
fn side(byte: u8) -> u32 {
    match u32::from(byte) {
        byte @ 0..240 => byte % 60 + 1,
        byte => byte + 10,
    }
}

fuzz_target!(|data: &[u8]| {
    // The colour space and the sample size, the distance, the two sides, then the samples, repeated
    // to fill the image.
    let [layout, distance, width, height, rest @ ..] = data else {
        return;
    };
    if rest.is_empty() {
        return;
    }
    let color =
        [ColorSpec::Srgb, ColorSpec::DisplayP3, ColorSpec::AdobeRgb][usize::from(layout % 3)];
    let sixteen_bit = layout & 128 != 0;
    let (width, height) = (side(*width), side(*height));
    let mut bytes = rest.iter().copied().cycle();
    let mut byte = || u16::from(bytes.next().unwrap_or(0));
    let samples = (0..width as usize * height as usize * 3)
        .map(|_| {
            if sixteen_bit {
                byte() << 8 | byte()
            } else {
                byte()
            }
        })
        .collect();
    let image = Raster {
        width,
        height,
        channels: 3,
        sixteen_bit,
        samples,
    };
    let distance = 0.5 + f32::from(*distance) / 255.0 * 1.5;
    if let Err(violation) =
        a_stream_decodes_near_its_image(MeridianEncoder::new(), &image, color, distance, libjxl)
    {
        panic!("{violation}");
    }
});

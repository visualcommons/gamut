//! fuzz · law — gamut-jxl's two lossless encoders, searched rather than sampled (#1397).
//!
//! The law is the *same* function `gamut_jxl::invariants` exposes to the pinned-seed `proptest`
//! property in `crates/gamut-jxl/tests/pure.rs`: a lossless stream decodes to exactly the image it
//! was made from, in jxl-rs and in libjxl. The pure-Rust encoder is held to it, and so is libjxl's,
//! so that an image the reference itself could not keep would show as that and not as our defect.
//!
//! Images go up to 265 pixels a side, just past the 256 of one Modular group, in all eight layouts.
//!
//! A crash found here is **minimised and promoted into a named deterministic test** in
//! `gamut-jxl`'s own suite. The corpus is a search aid, not the regression record.

#![no_main]

#[path = "../../../crates/gamut-jxl/tests/common/mod.rs"]
mod common;

use common::DecodedSamples;
use gamut_jxl::invariants::{Raster, a_lossless_stream_decodes_to_its_image};
use gamut_jxl::{Effort, JxlEncoder, PureJxlEncoder};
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
    // The layout, the two sides, then the samples, repeated to fill the image.
    let [layout, width, height, rest @ ..] = data else {
        return;
    };
    if rest.is_empty() {
        return;
    }
    let (width, height) = (side(*width), side(*height));
    let channels = usize::from(layout % 4) + 1;
    let sixteen_bit = layout & 4 != 0;
    let mut bytes = rest.iter().copied().cycle();
    let mut byte = || u16::from(bytes.next().unwrap_or(0));
    let samples = (0..width as usize * height as usize * channels)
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
        channels,
        sixteen_bit,
        samples,
    };

    let reference = JxlEncoder::lossless().with_effort(Effort::Lightning);
    let pure = JxlEncoder::lossless().with_backend(PureJxlEncoder::new());
    for (name, encoder) in [("libjxl", reference), ("pure", pure)] {
        if let Err(violation) = a_lossless_stream_decodes_to_its_image(&encoder, &image, libjxl) {
            panic!("{name} encoder: {violation}");
        }
    }
});

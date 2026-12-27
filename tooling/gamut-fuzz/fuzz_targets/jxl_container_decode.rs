//! fuzz · law — a JPEG XL stream decodes the same bare and in gamut-jxl's container (#1405).
//!
//! The law is `gamut_jxl::invariants::a_wrapped_stream_decodes_as_its_codestream`, in jxl-rs and in
//! libjxl. It speaks only of a stream that decodes, which the engine seldom writes by itself, so the
//! first byte chooses between two readings of the rest: a codestream as it is, or an image that is
//! encoded first, losslessly by the pure encoder or lossily by libjxl. It also chooses the level and
//! the metadata.
//!
//! A crash found here is **minimised and promoted into a named deterministic test** in `gamut-jxl`'s
//! own suite. The corpus is a search aid, not the regression record.

#![no_main]

#[path = "../../../crates/gamut-jxl/tests/common/mod.rs"]
mod common;

use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8, Rgba8};
use gamut_jxl::invariants::a_wrapped_stream_decodes_as_its_codestream;
use gamut_jxl::{CodestreamLevel, Distance, Effort, JxlContainer, JxlEncoder, PureJxlEncoder};
use libfuzzer_sys::fuzz_target;

/// The largest image either decoder is given, well above what the target encodes.
const MAX_PIXELS: u64 = 1 << 20;

/// What libjxl decodes `data` to: the size, the channels and the samples.
fn libjxl(data: &[u8]) -> Option<(u32, u32, u32, common::DecodedSamples)> {
    let decoded = common::try_decode(data, MAX_PIXELS).ok()?;
    Some((
        decoded.width,
        decoded.height,
        decoded.num_channels,
        decoded.samples,
    ))
}

/// Encodes an image read from `data`, up to 64 pixels a side.
fn encode(data: &[u8], lossy: bool) -> Option<Vec<u8>> {
    let [width, height, samples @ ..] = data else {
        return None;
    };
    let (width, height) = (width % 64 + 1, height % 64 + 1);
    let dimensions = Dimensions::new(width.into(), height.into()).ok()?;
    let count = usize::from(width) * usize::from(height);
    let samples = |channels: usize| -> Vec<u8> {
        samples
            .iter()
            .copied()
            .cycle()
            .take(count * channels)
            .collect()
    };
    if lossy {
        let samples = samples(3);
        let image = ImageRef::<Rgb8>::new(&samples, dimensions).ok()?;
        JxlEncoder::lossy(Distance::new(1.0).ok()?)
            .with_effort(Effort::Lightning)
            .encode_to_vec(image)
            .ok()
    } else {
        let samples = samples(4);
        let image = ImageRef::<Rgba8>::new(&samples, dimensions).ok()?;
        JxlEncoder::lossless()
            .with_backend(PureJxlEncoder::new())
            .encode_to_vec(image)
            .ok()
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((choices, rest)) = data.split_first() else {
        return;
    };
    let encoded = if choices & 1 != 0 {
        encode(rest, choices & 2 != 0)
    } else {
        Some(rest.to_vec())
    };
    let Some(codestream) = encoded else {
        return;
    };
    let mut container = JxlContainer::new();
    if choices & 4 != 0 {
        container = container.with_level(CodestreamLevel::Ten);
    }
    if choices & 8 != 0 {
        container = container.with_exif(b"II*\0\x08\0\0\0\0\0");
    }
    if choices & 16 != 0 {
        container = container.with_xmp(b"<x:xmpmeta xmlns:x='adobe:ns:meta/'/>");
    }
    if let Err(violation) =
        a_wrapped_stream_decodes_as_its_codestream(&container, &codestream, libjxl)
    {
        panic!("{violation}");
    }
});

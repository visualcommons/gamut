//! fuzz · robustness — `gamut_jpeg::JpegDecoder`, the entry point a JPEG from the network hits.
//!
//! `docs/testing.md`'s per-crate table names `JpegDecoder` as this crate's untrusted-input
//! surface. The crate is `#![deny(unsafe_code)]` with no `unsafe` site in its decode path.
//!
//! **The target's limits are explicit**: each side up to the format's own 65 535-sample ceiling
//! and the native raster at 64 MiB — the decoder's default from #1024 until #1226 replaced it with
//! the workspace's 32768 per side and 16384² pixels with no byte budget. They are kept so that a
//! change to the crate's default cannot silently change what this target searches. Without a budget, every `SOF` the engine
//! writes with a large frame would be a 12 GB allocation that libFuzzer reports at once, which is a
//! report about a default rather than a search of the decoder.
//!
//! The policy is `permissive`, so a CMYK/YCCK stream is converted rather than refused at the
//! layout check, and its colour conversion is searched too. [`JpegDecoder::metadata`] is driven
//! as well: it walks the `APPn` segments (Exif, XMP, ICC chunk reassembly, Adobe) without decoding a
//! scan, which `decode_image` does not surface.
//!
//! The crate's other untrusted-input entry points are driven on the same bytes (#1263):
//! [`JpegDecoder::info`], the walk to the frame header that the decode itself does not take;
//! [`JpegDecoder::decode_srgb`], whenever the stream carries an `ICC_PROFILE`, so the profile's
//! parse and the colour transform over the decoded raster are searched together; and
//! [`gamut_jpeg::lossless::decode`], the T.81 lossless (SOF3) reader gamut-dng's `Compression = 7`
//! strips go through. That reader takes no limits: it reserves its output only once the scan's
//! length shows it can carry it (at most eight samples per scan byte), so its output stays within
//! a fixed multiple of the input the engine writes.
//!
//! This target lists **no check beyond the crash oracle**, like `dng_decode`. A crash is minimised
//! and promoted into a named deterministic case in `gamut-jpeg`'s own suite.

#![no_main]

use gamut_core::convert::ConvertPolicy;
use gamut_core::{DecodeImage, DecodeLimits, Rgb8};
use gamut_jpeg::JpegDecoder;
use libfuzzer_sys::fuzz_target;

/// The decoded raster budget, matching the other decode targets' `max_image_bytes`.
const MAX_IMAGE_BYTES: usize = 64 << 20;

fuzz_target!(|data: &[u8]| {
    let decoder = JpegDecoder::new()
        .with_limits(
            DecodeLimits::new()
                .with_max_width(u32::from(u16::MAX))
                .with_max_height(u32::from(u16::MAX))
                .with_max_image_bytes(MAX_IMAGE_BYTES),
        )
        .with_convert_policy(ConvertPolicy::permissive());
    let _ = decoder.info(data);
    let icc = decoder.metadata(data).ok().and_then(|meta| meta.icc);
    let _ = DecodeImage::<Rgb8>::decode_image(&decoder, data);
    if icc.is_some() {
        let _ = decoder.decode_srgb(data);
    }
    let _ = gamut_jpeg::lossless::decode(data);
});

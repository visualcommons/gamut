//! fuzz · robustness — `gamut_jxl::JxlDecoder`, the entry point a JPEG XL file from the network hits.
//!
//! `docs/testing.md`'s per-crate table names `decode` as this crate's untrusted-input surface. The
//! decoder is gamut's wrapper over the pure-Rust `jxl` crate (jxl-rs): gamut-jxl's own `unsafe` is
//! confined to its `ffi` module, which wraps the libjxl **encoder** and is not built here — the
//! dependency is taken with `default-features = false, features = ["decode"]`, so this target needs
//! no cmake and no C++ toolchain. Its hostile-input bound is a `DecodeLimits` byte budget of
//! 64 MiB of decoded samples, which the target sets because the default (32768 per side, 16384²
//! pixels, no byte budget, #1226) admits rasters past libFuzzer's malloc limit — checked against
//! the parsed header before any buffer is sized — beneath the wrapper's fixed `PIXEL_LIMIT`
//! (`1 << 28` samples), both applied to every decode it starts.
//!
//! What it searches is therefore the wrapper *and* the decoder underneath, together: a panic, a
//! hang or an allocation past libFuzzer's malloc limit in either is a defect, and one inside jxl-rs
//! is reported upstream and pinned by a named case in `gamut-jxl`'s own suite that reaches it
//! through gamut's API.
//!
//! Five calls, each its own path through the wrapper:
//!
//! - [`JxlDecoder::info`] — the header parse alone;
//! - [`JxlDecoder::embedded_icc_profile`] — the header parse through the colour encoding, which
//!   decompresses an embedded ICC profile;
//! - [`JxlDecoder::metadata_boxes`] — gamut-jxl's own walk of the ISOBMFF container's top-level
//!   boxes (`Exif`, `xml `, and the `brob` boxes wrapping either, which it decompresses with
//!   `brotli-decompressor` up to the smaller of the byte budget and a fixed 16 MiB), which never
//!   touches the codestream;
//! - `decode_image` to `Rgba8`, with the `permissive` policy so every coded layout converts rather
//!   than being refused at the layout check, through a decoder carrying one [`Decline`] backend, so
//!   every decode also runs the backend dispatch: the header probe and the caller's limits checked
//!   against it before any backend is asked (#1266) — and, only where that full decode **fails**,
//!   [`JxlDecoder::decode_partial`], the truncation-tolerant path, which is reached by exactly the
//!   inputs the full decode refuses;
//! - where it **succeeds**, `decode_image` to `Rgba16`, the 16-bit output path with its own
//!   aligned buffer and two-byte sample reassembly, reached only by inputs the 8-bit decode already
//!   accepted so a refused input pays for one entropy decode, not two.
//!
//! This target lists **no check beyond the crash oracle**, like `dng_decode`.

#![no_main]

use gamut_core::convert::ConvertPolicy;
use gamut_core::{DecodeImage, Error, Result, Rgba8, Rgba16};
use gamut_jxl::{DecodeLimits, JxlCodestreamDecoder, JxlDecoded, JxlDecoder, JxlStreamInfo};
use libfuzzer_sys::fuzz_target;

/// The decoded sample budget the target sets: 64 MiB, the decoder's default before #1226.
const MAX_IMAGE_BYTES: usize = 64 << 20;

/// A backend that declines every stream, so the decode falls through to the built-in tail after
/// the dispatch has probed the header and checked it against the limits.
struct Decline;

impl JxlCodestreamDecoder for Decline {
    fn supports(&mut self, _info: &JxlStreamInfo) -> bool {
        false
    }

    fn decode(&mut self, _info: &JxlStreamInfo, _codestream: &[u8]) -> Result<JxlDecoded> {
        Err(Error::unsupported(
            "gamut-fuzz",
            "the declining backend never decodes",
        ))
    }
}

fuzz_target!(|data: &[u8]| {
    let decoder = JxlDecoder::new()
        .with_limits(DecodeLimits::new().with_max_image_bytes(MAX_IMAGE_BYTES))
        .with_convert_policy(ConvertPolicy::permissive())
        .with_backend(Decline);
    let _ = decoder.info(data);
    let _ = decoder.embedded_icc_profile(data);
    let _ = decoder.metadata_boxes(data);
    if DecodeImage::<Rgba8>::decode_image(&decoder, data).is_err() {
        let _ = decoder.decode_partial::<Rgba8>(data);
    } else {
        let _ = DecodeImage::<Rgba16>::decode_image(&decoder, data);
    }
});

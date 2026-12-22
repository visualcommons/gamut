//! fuzz · robustness — `gamut_av1::Av1Decoder::{inspect,decode,decode16}`, the AV1 still
//! decoder's untrusted-input surface.
//!
//! `inspect` reads the **framing and header layer** — the OBU walk (§5.3), the sequence header
//! (§5.5), the uncompressed frame header (§5.9) and tile-group framing (§5.11.1). `decode` reads
//! the same layer and then the tile bodies: partition, mode info, coefficients, intra prediction
//! and reconstruction (§5.11, §7.11.2, §7.12.3) into a frame buffer the header sized. Every field
//! either reads is a number the bitstream chose, and the crate is `#![forbid(unsafe_code)]` with a
//! `DecodeLimits` cap checked against the header before any allocation the header sizes, so a
//! hostile stream must end in a typed error, never a panic, a hang, or an allocation past
//! libFuzzer's malloc limit.
//!
//! `inspect` runs at the decoder's default limits, because it allocates nothing frame-sized.
//! `decode` runs under a 16 MiB decoded-size budget set by the target: the default admits a
//! 16384 × 16384 frame, whose 16-bit `CurrFrame` plus 8-bit output peak near 2.3 GiB at 4:4:4,
//! past libFuzzer's 2048 MB RSS limit, and a few bytes of entropy-coded skip blocks code a frame
//! that size. Under the budget an out-of-memory report is a mis-sized allocation in this crate,
//! never a conformant file.
//!
//! `decode` refuses any stream deeper than 8 bits, so the same input also runs through
//! `decode16` under the same budget: that is the only door to the 10- and 12-bit sample paths
//! (and the `u16` output of an 8-bit stream). `decode16` counts two bytes per returned sample
//! against the budget, so its frame is at most half `decode`'s in samples.
//!
//! `gamut-avif`'s `avif_parse_decode` does not reach this code: it decodes through a stub AV1
//! decoder so that it searches the container, not the codestream. This target is the codestream
//! half.
//!
//! This target lists **no check beyond the crash oracle**, like `dng_decode`. A crash is minimised
//! and promoted into a named deterministic case in `gamut-av1`'s own suite.

#![no_main]

use gamut_av1::Av1Decoder;
use gamut_core::DecodeLimits;
use libfuzzer_sys::fuzz_target;

/// The decoded-size budget `decode` and `decode16` run under: 16 MiB, a 3344 × 3344 8-bit 4:2:0
/// frame through `decode`.
const MAX_IMAGE_BYTES: usize = 16 << 20;

fuzz_target!(|data: &[u8]| {
    let _ = Av1Decoder::new().inspect(data);
    let decoder =
        Av1Decoder::new().with_limits(DecodeLimits::new().with_max_image_bytes(MAX_IMAGE_BYTES));
    let _ = decoder.decode(data);
    let _ = decoder.decode16(data);
});

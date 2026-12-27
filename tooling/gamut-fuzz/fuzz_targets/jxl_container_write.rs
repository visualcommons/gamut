//! fuzz · law — gamut-jxl's container writer, searched rather than sampled (#1405).
//!
//! The law is the *same* function `gamut_jxl::invariants` gives the pinned-seed `proptest` property
//! beside it: for any codestream bytes, metadata and level, the box walk, the codestream reader and
//! `JxlDecoder::metadata_boxes` return exactly what went in, and what cannot be written is refused
//! with nothing written. The codestream is never decoded, so it need not be one.
//!
//! The input is one byte of choices, one that places the split between Exif and XMP, one that places
//! the split between the metadata and the codestream, then those bytes.
//!
//! A crash found here is **minimised and promoted into a named deterministic test** in `gamut-jxl`'s
//! own suite. The corpus is a search aid, not the regression record.

#![no_main]

use gamut_jxl::invariants::a_container_returns_what_went_in;
use gamut_jxl::{CodestreamLevel, JxlContainer};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let [choices, exif_len, xmp_len, rest @ ..] = data else {
        return;
    };
    let (exif, rest) = rest.split_at(usize::from(*exif_len).min(rest.len()));
    let (xmp, codestream) = rest.split_at(usize::from(*xmp_len).min(rest.len()));
    let mut container = JxlContainer::new();
    if choices & 1 != 0 {
        container = container.with_level(CodestreamLevel::Ten);
    }
    if choices & 2 != 0 {
        container = container.with_exif(exif);
    }
    if choices & 4 != 0 {
        container = container.with_xmp(xmp);
    }
    if let Err(violation) = a_container_returns_what_went_in(&container, codestream) {
        panic!("{violation}");
    }
});

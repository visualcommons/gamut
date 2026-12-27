//! fuzz · robustness — `gamut_tiff::TiffDecoder`, the entry point a TIFF from the network hits.
//!
//! `docs/testing.md`'s per-crate table names `TiffDecoder` as this crate's untrusted-input
//! surface. The decoder is `#![forbid(unsafe_code)]` and refuses any page or tile past its
//! `DecodeLimits` before allocating for it. The default (32768 per side, 16384² pixels, no byte
//! budget, #1226) admits a header-sized reservation past libFuzzer's malloc limit, so the target
//! sets the 64 MiB byte budget a malloc-limited caller sets, and a hostile file must end in a
//! typed error rather than a panic, a hang or a runaway allocation — the three things libFuzzer
//! itself detects.
//!
//! ## The check beyond the crash oracle
//!
//! **The geometry that arrives equals the geometry the tags declare.** Its reach is narrow, and is
//! stated exactly so that nobody reads more into it. Both sides come from one tag reader:
//! `decode_page_samples` calls the same `info::page_info` that `info_page` returns, so a defect *in
//! that reader* moves both sides together and this check sees nothing of it. What it does see is
//! the path the reader's dimensions travel after that, to the buffer a caller receives:
//!
//! - the copy where `decode_page_samples` builds its `DecodedImage`, whose `dims` are
//!   `Dimensions::new(info.width, info.height)?`;
//! - `convert_from_vec`, which every image `decode_page` returns comes from. It gives its output the
//!   `dims` it is passed: through `ImageBuf::new` where the samples it is passed are 8-bit RGB, as an
//!   expanded palette page's are, and through `ImageBuf::zeroed` where it converts them.
//!
//! No crop, orientation or tile-rounding stage exists between those points today. Such a stage is
//! the defect class this check would also report if one were added — accepted by every constructor
//! on the way, no crash, contradicted only by the tags — but it is a class the code does not hold,
//! not one the check is currently searching.
//!
//! Injection that proved it fires (re-runnable): at the point `decode_page_samples` builds its
//! `DecodedImage`, swap `width` and `height` — an orientation stage, volume-preserving, so nothing
//! downstream refuses it. The committed seeds alone report it, with no search:
//! `run.sh tiff_decode <seeds> -- -runs=0` gives
//! *"page 0: decoded 4 × 6 for the 6 × 4 the tags declare"*.
//!
//! ## The sample count beside it is a structure pin, not a second check
//!
//! An earlier revision anchored this target on the number of samples the decode physically yielded
//! and claimed that count "is not read from the geometry reader at all". **That is false.**
//! `ImageBuf::zeroed` sizes a converted image by its `dims`, and `ImageBuf::new` refuses samples of
//! any other length — so the returned `as_samples().len()` is `width × height × CHANNELS` of the
//! *dimensions*, by construction, for every input. Asserting it against `info.width × info.height ×
//! CHANNELS` is therefore the geometry comparison above multiplied by a constant on both sides: it
//! can separate the two sides only if `ImageBuf`'s own length-versus-dimensions invariant breaks,
//! never if the decode pipeline miscounts.
//!
//! Measured, not reasoned: the transposition above gives **exit 0 and no report** under the sample
//! count alone, because `w·h·3 == w·h·3` after a transposition for every input, while the geometry
//! comparison fires on the committed seeds immediately.
//!
//! The sample count is kept — one comparison on values already in hand — and **named a pin at the
//! site**: it pins `ImageBuf`'s constructor continuing to derive its length from its dimensions.
//! (The samples `convert_from_vec` is passed go through one gate: `ImageBuf::new` where it moves
//! them, `RawImage::new` where it converts them. Either refuses a length its `dims` do not give.)
//!
//! A second assertion is a pin for the same reason and labelled as one at the site: **"a page that
//! decodes must also describe"**. `decode_page_samples` calls `info::page_info` before it reads a
//! pixel, so a page `info_page` refuses cannot decode, for any input, while that body stands. It is
//! the shape that would report if `decode` ever grew its own tag reader.
//!
//! ## What is deliberately not asserted
//!
//! **`info_page` at `page_count` is refused.** `page_count` is `read(data)?.ifds.len()` and
//! `info_page` is `read(data)?.ifds.get(page)`, so the claim reduces to indexing a vector one past
//! its own length. Injecting the defect it advertised — a count that over-reports the chain —
//! produces no report, because the over-report moves both sides together.
//!
//! **The wrong *volume* under the right dimensions** is not this target's to assert. Where strip,
//! tile or plane assembly returns the wrong number of bytes, `decode_page_samples`' own
//! `debug_assert_eq!` against the stored size panics, and the crash oracle reports it: `cargo fuzz`
//! builds with debug assertions by default. Where the unpacking after that assertion returns the
//! wrong number of samples, the length check in `ImageBuf::new` or `RawImage::new` refuses them with
//! a typed error, which is no report. Nor is a page refused before the assertion: decoding
//! `info.height + 1` rows was measured to produce none, because the strip assembly runs out of
//! bytes. The sibling `dng_decode` target has no live check of this kind at all: its decoder records
//! linearisation, active area and crop without applying them, so its sample count is a structure
//! pin.
//!
//! The policy is [`ConvertPolicy::permissive`] so the decode reaches the pixel and conversion
//! paths for pages the default lossless policy would refuse at the layout gate.
//!
//! A crash found here is **minimised and promoted into a named deterministic case** in
//! `gamut-tiff`'s `tests/robustness.rs`. The corpus is a search aid, not the regression record.

#![no_main]

use gamut_core::convert::ConvertPolicy;
use gamut_core::{Pixel, Rgb8};
use gamut_tiff::{DecodeLimits, TiffDecoder};
use libfuzzer_sys::fuzz_target;

/// The stored-sample budget the target sets: 64 MiB, the decoder's default before #1226.
const MAX_IMAGE_BYTES: usize = 64 << 20;

/// How many pages of a multi-page file one execution decodes.
///
/// A chained TIFF may declare up to `gamut-ifd`'s 65 536 directories, and decoding all of them
/// would make a single execution slow enough to look like a hang; the interesting per-page
/// behaviour is reached in the first few.
const MAX_PAGES: usize = 4;

fuzz_target!(|data: &[u8]| {
    let decoder = TiffDecoder::new()
        .with_limits(DecodeLimits::new().with_max_image_bytes(MAX_IMAGE_BYTES))
        .with_convert_policy(ConvertPolicy::permissive());

    // A file whose chain does not parse is simply refused. The other entry points are not driven
    // for it: `page_count` is `read(data)?.ifds.len()`, and `info`/`decode_page` both begin with
    // that same `read`, so they fail at the byte it already failed at and reach nothing new.
    let Ok(pages) = decoder.page_count(data) else {
        return;
    };

    // The fourth entry point #1272's audit names: it follows IFD 0's `ExifIFD` and `GPSInfo`
    // pointers and walks the chain to its last IFD for the C2PA store, offset-driven reads no
    // pixel decode takes. Its result is the crash oracle's alone; `tests/robustness.rs` pins its
    // shapes.
    let _ = decoder.metadata(data);

    for page in 0..pages.min(MAX_PAGES) {
        let info = decoder.info_page(data, page);
        let image = decoder.decode_page(data, page);
        match (&info, &image) {
            (Ok(info), Ok(image)) => {
                // The live check: the geometry that arrives, against the geometry the tags
                // declare. Both come from one tag reader, so it reaches only the copies between
                // that reader and this buffer, and `convert_from_vec`'s dims (module docs).
                let decoded = image.dimensions();
                assert_eq!(
                    (decoded.width(), decoded.height()),
                    (info.width, info.height),
                    "page {page}: decoded {} × {} for the {} × {} the tags declare",
                    decoded.width(),
                    decoded.height(),
                    info.width,
                    info.height
                );
                // Structure pin, not a check: `ImageBuf` sizes its storage from its own
                // dimensions, so for every input this is the assertion above times
                // `Rgb8::CHANNELS` on both sides (see the module docs).
                let declared = (info.width as usize)
                    .checked_mul(info.height as usize)
                    .and_then(|n| n.checked_mul(<Rgb8 as Pixel>::CHANNELS));
                assert_eq!(
                    Some(image.as_samples().len()),
                    declared,
                    "page {page}: decoded {} samples for the {} × {} × {} the tags declare",
                    image.as_samples().len(),
                    info.width,
                    info.height,
                    <Rgb8 as Pixel>::CHANNELS
                );
            }
            // Structure pin, not a check: decoding calls the tag reader first, so this cannot
            // fail by input while it does (see the module docs).
            (Err(error), Ok(_)) => {
                panic!("page {page} decoded although it could not be described: {error}")
            }
            _ => {}
        }
    }
});

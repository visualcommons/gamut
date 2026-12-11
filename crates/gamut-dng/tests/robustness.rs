//! Robustness: the raw decoder sizes its buffers from the bytes a file holds, never from the
//! geometry its tags declare (issue #564), a lossless-JPEG chunk's SOF3 header declares
//! (issue #758), or a `BlackLevelRepeatDim` declares (issue #950).
//!
//! `ImageWidth`/`ImageLength` are two tag values. Patched to `60000` each over a tiny encoded raw,
//! they used to make the decoder reserve `60000 × 60000` samples (7.2 GB) before noticing the data
//! was not there; on an overcommitting kernel that reservation is untouched virtual memory, so the
//! decode still returned a clean `Err` and only a malloc-limited caller (libFuzzer, a wasm heap, a
//! cgroup) saw the abort.
//!
//! This binary therefore installs a global allocator that **refuses** any single request above
//! [`CAP`], the way libFuzzer's `-malloc_limit_mb` does: a regression aborts the test binary on
//! every host, instead of passing wherever the kernel happens to overcommit. The allocator needs
//! `unsafe`, which `gamut-dng`'s `#![forbid(unsafe_code)]` keeps out of the lib target — the
//! linkage reason these cases live here rather than inline (`docs/testing.md`).

mod common;

use std::alloc::{GlobalAlloc, Layout, System};

use gamut_core::ErrorKind;
use gamut_dng::{DecodeLimits, DngCompression, DngDecoder, DngEncoder, DngRewrite, Value, tags};

/// The largest single allocation this binary grants: far above anything decoding an 8×6 raw
/// needs, and far below what the patched geometry would request.
const CAP: usize = 64 << 20;

/// Forwards to [`System`], refusing (null, so the caller aborts) any request past [`CAP`].
struct CappedAllocator;

// SAFETY: every method forwards to `System` with the caller's own arguments, or returns null,
// which `GlobalAlloc` permits as the allocation-failure signal.
unsafe impl GlobalAlloc for CappedAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() > CAP {
            return std::ptr::null_mut();
        }
        // SAFETY: the caller's `alloc` contract is passed through unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if layout.size() > CAP {
            return std::ptr::null_mut();
        }
        // SAFETY: the caller's `alloc_zeroed` contract is passed through unchanged.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from this allocator, i.e. from `System`, with this `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size > CAP {
            return std::ptr::null_mut();
        }
        // SAFETY: `ptr`/`layout` came from `System` via this allocator; the contract is unchanged.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: CappedAllocator = CappedAllocator;

/// Encodes a small 12-bit CFA raw (the issue's 8×6 reproducer) with `encoder`, then applies `edit`
/// to the raw sub-IFD through the preserving rewrite — the image data itself is untouched.
fn patched_raw_ifd(encoder: DngEncoder, edit: impl FnOnce(&mut gamut_ifd::Ifd)) -> Vec<u8> {
    patched_raw_ifd_at(encoder, 12, edit)
}

/// [`patched_raw_ifd`] over an 8×6 raw of `bits`-bit samples (Deflate encodes only 8 or 16).
fn patched_raw_ifd_at(
    encoder: DngEncoder,
    bits: u16,
    edit: impl FnOnce(&mut gamut_ifd::Ifd),
) -> Vec<u8> {
    let raw = common::sample_raw(8, 6, bits);
    let mut dng = Vec::new();
    encoder
        .encode(&raw, &common::sample_profile(), &mut dng)
        .expect("encode");
    let mut rewrite = DngRewrite::open(&dng).expect("open");
    edit(&mut rewrite.file_mut().ifds[0].sub_ifds_mut()[0].ifds[0]);
    rewrite.write().expect("write").bytes
}

/// A decoder with every dimensional cap lifted, so a hostile geometry reaches the data-bounded
/// paths these cases pin: the default [`DecodeLimits`] would refuse `60000 × 60000` up front
/// (see [`the_default_limits_refuse_a_huge_declared_geometry_up_front`]), but a caller that widens
/// them must still be safe.
fn uncapped() -> DngDecoder {
    DngDecoder::new().with_limits(
        DecodeLimits::new()
            .with_max_width(u32::MAX)
            .with_max_height(u32::MAX)
            .with_max_pixels(u64::MAX),
    )
}

fn assert_truncated(dng: &[u8]) {
    let error = uncapped()
        .decode(dng)
        .expect_err("declared geometry exceeds the data");
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    assert_eq!(
        error.static_message(),
        Some("DNG: raw image data is truncated")
    );
}

/// The issue's reproducer: one strip declared `60000 × 60000` over the original few dozen bytes
/// of samples. Pins the strip path — the output buffer and the per-strip unpack — to the data.
#[test]
fn a_strip_declaring_huge_geometry_is_rejected_without_a_geometry_sized_allocation() {
    let encoder = DngEncoder::new().with_compression(DngCompression::Uncompressed);
    let dng = patched_raw_ifd(encoder, |raw| {
        raw.set(tags::IMAGE_WIDTH, Value::Short(vec![60000]));
        raw.set(tags::IMAGE_LENGTH, Value::Short(vec![60000]));
        raw.set(tags::ROWS_PER_STRIP, Value::Short(vec![60000]));
    });
    assert_truncated(&dng);
}

/// A Deflate chunk that inflates short of its geometry: one 16-bit `16 × 16` tile (512 bytes once
/// inflated) re-declared `60000 × 60000`. `compression::decompress` bounds inflation only from
/// above and leaves the short-output check to its caller, so this pins that check in
/// `decode_chunk_samples` to the Deflate path (the uncompressed tile test above reaches the same
/// site through the other arm). A tile, not a strip, because only tile assembly has no backstop:
/// it slices each tile by the declared geometry, so without the check the decode panics, whereas
/// the strip path's after-assembly count check would reject the same short data. The declared
/// size also keeps inflation itself output-bounded: a buffer sized from `max_out` (7.2 GB here)
/// is a request this binary's allocator refuses.
#[test]
fn a_deflate_tile_inflating_short_of_its_geometry_is_rejected_as_truncated() {
    let dng = patched_raw_ifd_at(
        DngEncoder::new()
            .with_compression(DngCompression::Deflate)
            .with_tiling(16, 16),
        16,
        |raw| {
            raw.set(tags::IMAGE_WIDTH, Value::Short(vec![60000]));
            raw.set(tags::IMAGE_LENGTH, Value::Short(vec![60000]));
            raw.set(tags::TILE_WIDTH, Value::Short(vec![60000]));
            raw.set(tags::TILE_LENGTH, Value::Short(vec![60000]));
        },
    );
    assert_truncated(&dng);
}

/// A zero-width tiled raw: `ImageWidth = 0` over empty tile arrays, with `ImageLength = u32::MAX`
/// in one-row tiles. The tile grid is zero tiles across by ~4.29e9 down, so assembly must walk the
/// (absent) chunks rather than count the declared bands, and the empty image then fails
/// `Dimensions` as a typed error — neither a panic on the zero-wide band nor billions of passes.
#[test]
fn a_zero_width_tiled_raw_is_rejected_as_invalid_input() {
    let dng = patched_raw_ifd(DngEncoder::new().with_tiling(16, 16), |raw| {
        raw.set(tags::IMAGE_WIDTH, Value::Long(vec![0]));
        raw.set(tags::IMAGE_LENGTH, Value::Long(vec![u32::MAX]));
        raw.set(tags::TILE_LENGTH, Value::Long(vec![1]));
        raw.set(tags::TILE_OFFSETS, Value::Long(vec![]));
        raw.set(tags::TILE_BYTE_COUNTS, Value::Long(vec![]));
    });
    let error = uncapped()
        .decode(&dng)
        .expect_err("a zero-width raw has no pixels");
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
}

/// Under the default [`DecodeLimits`] the same `60000 × 60000` strip never reaches the data
/// check: each side is past the 32768 cap, so it is a policy refusal before any chunk is read.
#[test]
fn the_default_limits_refuse_a_huge_declared_geometry_up_front() {
    let encoder = DngEncoder::new().with_compression(DngCompression::Uncompressed);
    let dng = patched_raw_ifd(encoder, |raw| {
        raw.set(tags::IMAGE_WIDTH, Value::Short(vec![60000]));
        raw.set(tags::IMAGE_LENGTH, Value::Short(vec![60000]));
        raw.set(tags::ROWS_PER_STRIP, Value::Short(vec![60000]));
    });
    let error = DngDecoder::new()
        .decode(&dng)
        .expect_err("each side is past the default cap");
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert_eq!(
        error.static_message(),
        Some("DNG: image dimensions exceed the decode limits")
    );
}

/// The tiled twin: one `60000 × 60000` tile over a 16×16 tile's bytes. Pins the tile path — the
/// assembled image and the per-tile unpack — to the data.
#[test]
fn a_tile_declaring_huge_geometry_is_rejected_without_a_geometry_sized_allocation() {
    let encoder = DngEncoder::new()
        .with_compression(DngCompression::Uncompressed)
        .with_tiling(16, 16);
    let dng = patched_raw_ifd(encoder, |raw| {
        raw.set(tags::IMAGE_WIDTH, Value::Short(vec![60000]));
        raw.set(tags::IMAGE_LENGTH, Value::Short(vec![60000]));
        raw.set(tags::TILE_WIDTH, Value::Short(vec![60000]));
        raw.set(tags::TILE_LENGTH, Value::Short(vec![60000]));
    });
    assert_truncated(&dng);
}

/// Issue #950's fuzz find, minimised: `BlackLevelRepeatDim = 14335 × 65534` over the encoder's
/// single broadcast `BlackLevel`. The pattern is two `SHORT`s backed by nothing else, and sizing
/// its cells from them requested 7.5 GB of `f64`; the decoder must refuse the repeat first.
#[test]
fn a_black_level_repeat_past_the_sdk_limit_is_rejected_without_a_pattern_sized_allocation() {
    let dng = patched_raw_ifd(DngEncoder::new(), |raw| {
        raw.set(
            tags::BLACK_LEVEL_REPEAT_DIM,
            Value::Short(vec![14335, 65534]),
        );
    });
    let error = DngDecoder::new()
        .decode(&dng)
        .expect_err("the repeat exceeds kMaxBlackPattern");
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    assert_eq!(
        error.static_message(),
        Some("DNG: BlackLevelRepeatDim dimensions must be non-zero and at most 8")
    );
}

/// Issue #758: a lossless-JPEG chunk's own SOF3 header declaring `65535 × 65535 × 4` samples
/// (34 GB of `u16`) over a two-byte scan. The decoder must refuse it from the scan length before
/// reserving the frame — the reservation this binary's allocator would refuse.
#[test]
fn a_lossless_jpeg_frame_larger_than_its_scan_is_rejected_without_a_header_sized_allocation() {
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xC3, 0, 20, 16, 0xFF, 0xFF, 0xFF, 0xFF, 4];
    for id in 1..=4 {
        jpeg.extend_from_slice(&[id, 0x11, 0]);
    }
    // One DC table: a single 1-bit code for category 0.
    jpeg.extend_from_slice(&[0xFF, 0xC4, 0, 20, 0x00, 1]);
    jpeg.extend_from_slice(&[0; 15]);
    jpeg.push(0);
    jpeg.extend_from_slice(&[0xFF, 0xDA, 0, 14, 4, 1, 0, 2, 0, 3, 0, 4, 0, 1, 0, 0]);
    jpeg.extend_from_slice(&[0xFF, 0xD9]);
    let error = gamut_jpeg::lossless::decode(&jpeg).expect_err("the scan holds 16 bits");
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
}

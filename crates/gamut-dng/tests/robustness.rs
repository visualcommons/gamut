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
//!
//! The #311 audit (#1273) added the cases a per-request cap cannot see, where many allocations
//! each within it add up: tiles held a band at a time, sub-images each held to the limits alone,
//! and chunks copied once per offset naming them. The allocator therefore also counts the bytes
//! each thread holds, so [`peak_live_during`] can bound their sum, as `gamut-tiff`'s does.

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use gamut_core::ErrorKind;
use gamut_dng::{
    DecodeLimits, DngCompression, DngDecoder, DngEncoder, DngRewrite, SubImageData, Value, tags,
};
use gamut_ifd::{ByteOrder, Ifd, TiffFile, Variant};

/// The largest single allocation this binary grants: far above anything decoding an 8×6 raw
/// needs, and far below what the patched geometry would request.
const CAP: usize = 64 << 20;

/// Forwards to [`System`], refusing (null, so the caller aborts) any request past [`CAP`], and
/// counting the bytes each thread holds so [`peak_live_during`] can bound their sum.
struct CappedAllocator;

thread_local! {
    /// The bytes this thread holds from the allocator. A block freed on another thread than the
    /// one that allocated it moves neither count right, so tests measure single-threaded work.
    static LIVE: Cell<usize> = const { Cell::new(0) };
    /// The most [`LIVE`] has reached since [`peak_live_during`] last reset it.
    static PEAK: Cell<usize> = const { Cell::new(0) };
}

/// Counts `bytes` more held by this thread. `try_with`, because the allocator also serves a
/// thread whose locals are being torn down; the `const` cells need no allocation of their own.
fn held(bytes: usize) {
    let _ = LIVE.try_with(|live| {
        let now = live.get().saturating_add(bytes);
        live.set(now);
        let _ = PEAK.try_with(|peak| peak.set(peak.get().max(now)));
    });
}

/// Counts `bytes` released by this thread.
fn released(bytes: usize) {
    let _ = LIVE.try_with(|live| live.set(live.get().saturating_sub(bytes)));
}

/// Runs `run` and returns its result with the most bytes this thread held at once while it ran,
/// above what it held before.
fn peak_live_during<T>(run: impl FnOnce() -> T) -> (T, usize) {
    let base = LIVE.with(Cell::get);
    PEAK.with(|peak| peak.set(base));
    let out = run();
    (out, PEAK.with(Cell::get) - base)
}

// SAFETY: every method forwards to `System` with the caller's own arguments, or returns null,
// which `GlobalAlloc` permits as the allocation-failure signal. The counting touches only
// `const`-initialised thread-local cells, which neither allocate nor unwind.
unsafe impl GlobalAlloc for CappedAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() > CAP {
            return std::ptr::null_mut();
        }
        // SAFETY: the caller's `alloc` contract is passed through unchanged.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            held(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if layout.size() > CAP {
            return std::ptr::null_mut();
        }
        // SAFETY: the caller's `alloc_zeroed` contract is passed through unchanged.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            held(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        released(layout.size());
        // SAFETY: `ptr` came from this allocator, i.e. from `System`, with this `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size > CAP {
            return std::ptr::null_mut();
        }
        // SAFETY: `ptr`/`layout` came from `System` via this allocator; the contract is unchanged.
        let moved = unsafe { System.realloc(ptr, layout, new_size) };
        if !moved.is_null() {
            // Counted as both blocks held at once, which a moving `realloc` briefly does.
            held(new_size);
            released(layout.size());
        }
        moved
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

/// A hand-laid little-endian classic DNG: `pages` (built for a payload at the offset they are
/// given) as the main chain, then `payload`. The directories are laid out once to learn where the
/// payload lands, which their offsets do not change, then again pointing at it.
fn handmade(pages: impl Fn(u32) -> Vec<Ifd>, payload: &[u8]) -> Vec<u8> {
    let lay_out = |at| {
        gamut_ifd::write(&TiffFile::new(
            ByteOrder::LittleEndian,
            Variant::Classic,
            pages(at),
        ))
        .expect("write")
    };
    let at = u32::try_from(lay_out(0).len()).expect("a small file");
    let mut bytes = lay_out(at);
    assert_eq!(bytes.len(), at as usize, "offsets do not move the layout");
    bytes.extend_from_slice(payload);
    bytes
}

/// A 2 × 2 8-bit CFA raw whose four samples are the bytes at `strip`, as IFD 0.
fn tiny_raw_ifd0(strip: u32) -> Ifd {
    let mut ifd = Ifd::new();
    ifd.set(tags::NEW_SUBFILE_TYPE, Value::Long(vec![0]));
    ifd.set(tags::IMAGE_WIDTH, Value::Long(vec![2]));
    ifd.set(tags::IMAGE_LENGTH, Value::Long(vec![2]));
    ifd.set(tags::BITS_PER_SAMPLE, Value::Short(vec![8]));
    ifd.set(tags::COMPRESSION, Value::Short(vec![1]));
    ifd.set(tags::PHOTOMETRIC_INTERPRETATION, Value::Short(vec![32803]));
    ifd.set(tags::STRIP_OFFSETS, Value::Long(vec![strip]));
    ifd.set(tags::STRIP_BYTE_COUNTS, Value::Long(vec![4]));
    ifd.set(tags::CFA_REPEAT_PATTERN_DIM, Value::Short(vec![2, 2]));
    ifd.set(tags::CFA_PATTERN, Value::Byte(vec![0, 1, 1, 2]));
    ifd.set(tags::DNG_VERSION, Value::Byte(vec![1, 4, 0, 0]));
    ifd
}

/// How many preview pages [`previews_naming_one_strip`] repeats.
const PREVIEWS: usize = 16;

/// A tiny raw followed by [`PREVIEWS`] 1024 × 1024 8-bit grey preview pages, every one naming the
/// same Deflate strip of zeros: about a kilobyte that inflates to a mebibyte per page.
fn previews_naming_one_strip() -> Vec<u8> {
    let strip = miniz_oxide::deflate::compress_to_vec_zlib(&vec![0; 1 << 20], 9);
    let strip_len = u32::try_from(strip.len()).expect("small");
    let mut payload = vec![0; 4];
    payload.extend_from_slice(&strip);
    handmade(
        |at| {
            let mut pages = vec![tiny_raw_ifd0(at)];
            for _ in 0..PREVIEWS {
                let mut preview = Ifd::new();
                preview.set(tags::NEW_SUBFILE_TYPE, Value::Long(vec![1]));
                preview.set(tags::IMAGE_WIDTH, Value::Long(vec![1024]));
                preview.set(tags::IMAGE_LENGTH, Value::Long(vec![1024]));
                preview.set(tags::BITS_PER_SAMPLE, Value::Short(vec![8]));
                preview.set(tags::COMPRESSION, Value::Short(vec![8]));
                preview.set(tags::PHOTOMETRIC_INTERPRETATION, Value::Short(vec![1]));
                preview.set(tags::STRIP_OFFSETS, Value::Long(vec![at + 4]));
                preview.set(tags::STRIP_BYTE_COUNTS, Value::Long(vec![strip_len]));
                pages.push(preview);
            }
            pages
        },
        &payload,
    )
}

/// Sub-images share one set of limits: limits admitting four 1024² previews decode four of the
/// sixteen that name one strip, where each held to the limits alone decoded all sixteen — 32 MiB
/// of samples from a file of a few kilobytes, and any count of them for a few dozen bytes each.
#[test]
fn sub_images_naming_one_strip_share_the_decode_limits() {
    let dng = previews_naming_one_strip();
    let decoder = DngDecoder::new().with_limits(DecodeLimits::new().with_max_pixels(4 << 20));
    let (decoded, peak) = peak_live_during(|| decoder.decode(&dng).expect("decode"));
    let rasters = decoded
        .sub_images
        .iter()
        .filter(|sub| matches!(sub.data, SubImageData::Decoded(_)))
        .count();
    assert_eq!(rasters, 4);
    // Four 2 MiB rasters kept, plus one preview's inflation and unpacking in flight.
    assert!(peak < 24 << 20, "held {peak} bytes at once");
}

/// Sub-images carried as their chunks share the bytes they name: sixteen previews naming one
/// strip, none admitted by the limits, are all carried over one buffer holding the strip once,
/// where each copied it out on its own before.
#[test]
fn undecoded_sub_images_naming_one_strip_share_its_bytes_once() {
    let dng = previews_naming_one_strip();
    let decoder = DngDecoder::new().with_limits(DecodeLimits::new().with_max_width(512));
    let decoded = decoder.decode(&dng).expect("decode");
    let buffers: Vec<_> = decoded
        .sub_images
        .iter()
        .filter_map(|sub| match &sub.data {
            SubImageData::Undecoded { chunks, .. } => Some(chunks.bytes()),
            _ => None,
        })
        .collect();
    assert_eq!(buffers.len(), PREVIEWS);
    assert!(buffers.iter().all(|b| Arc::ptr_eq(b, buffers[0])));
    // The strip, after the raw's four samples, runs to the end of the file.
    assert_eq!(buffers[0][..], dng[dng.len() - buffers[0].len()..]);
    assert!(buffers[0].len() < dng.len());
}

/// The lossy `NewRawImageDigest` hashes each chunk where it lies: 512 strips each naming the whole
/// 64 KiB file used to be copied out first, 32 MiB held at once.
#[test]
fn a_lossy_digest_hashes_overlapping_chunks_without_copying_them() {
    const STRIPS: usize = 512;
    let payload = vec![0; 64 << 10];
    let pages = |len: u32| {
        let mut raw = tiny_raw_ifd0(0);
        raw.set(tags::COMPRESSION, Value::Short(vec![52546]));
        raw.set(tags::ROWS_PER_STRIP, Value::Long(vec![1]));
        raw.set(tags::STRIP_OFFSETS, Value::Long(vec![0; STRIPS]));
        raw.set(tags::STRIP_BYTE_COUNTS, Value::Long(vec![len; STRIPS]));
        raw.set(tags::NEW_RAW_IMAGE_DIGEST, Value::Byte(vec![0; 16]));
        vec![raw]
    };
    // Every strip spans the whole file: the directories' length plus the payload's.
    let layout = handmade(|_| pages(0), &[]).len();
    let whole = u32::try_from(layout + payload.len()).expect("small");
    let dng = handmade(|_| pages(whole), &payload);
    assert_eq!(dng.len(), whole as usize);
    let (verdict, peak) = peak_live_during(|| {
        DngDecoder::new()
            .verify_new_raw_image_digest(&dng)
            .expect("verify")
    });
    assert!(matches!(verdict, gamut_dng::DigestCheck::Mismatch { .. }));
    assert!(peak < 1 << 20, "held {peak} bytes at once");
}

/// A band of tiles is cropped to the image as each tile decodes: a 4096 × 2 raw in 16 × 1024
/// tiles is one band of 256 tiles, 32 KiB each once decoded, which used to be held whole at once
/// (8 MiB) to assemble 16 KiB of image.
#[test]
fn a_band_of_tiles_is_cropped_to_the_image_as_each_tile_decodes() {
    let raw = common::sample_raw(4096, 2, 16);
    let mut dng = Vec::new();
    DngEncoder::new()
        .with_compression(DngCompression::Uncompressed)
        .with_tiling(16, 1024)
        .encode(&raw, &common::sample_profile(), &mut dng)
        .expect("encode");
    let (decoded, peak) = peak_live_during(|| DngDecoder::new().decode(&dng).expect("decode"));
    assert_eq!(decoded.raw.samples(), raw.samples());
    assert!(peak < 2 << 20, "held {peak} bytes at once");
}

/// A zero `BitsPerSample` packs no bits, so every chunk satisfied its zero-byte geometry and the
/// unpacker reserved the declared raster from nothing: 16384² samples, 512 MiB, past this binary's
/// cap. It is refused before any chunk is read.
#[test]
fn a_zero_bits_per_sample_is_refused_before_sizing_a_raster() {
    let encoder = DngEncoder::new().with_compression(DngCompression::Uncompressed);
    let dng = patched_raw_ifd(encoder, |raw| {
        raw.set(tags::BITS_PER_SAMPLE, Value::Short(vec![0]));
        raw.set(tags::IMAGE_WIDTH, Value::Short(vec![16384]));
        raw.set(tags::IMAGE_LENGTH, Value::Short(vec![16384]));
        raw.set(tags::ROWS_PER_STRIP, Value::Short(vec![16384]));
    });
    let error = DngDecoder::new()
        .decode(&dng)
        .expect_err("no sample is zero bits wide");
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert_eq!(
        error.static_message(),
        Some("DNG: only 1- to 16-bit integer samples are decodable")
    );
}

/// Samples per pixel past the DNG SDK's `kMaxSamplesPerPixel` (5) are refused before any chunk is
/// decoded; up to 65535 multiplied the raster the limits admit.
#[test]
fn samples_per_pixel_past_the_sdk_limit_are_refused_before_decoding() {
    let dng = patched_raw_ifd(DngEncoder::new(), |raw| {
        raw.set(tags::SAMPLES_PER_PIXEL, Value::Short(vec![6]));
    });
    let error = DngDecoder::new()
        .decode(&dng)
        .expect_err("six samples per pixel");
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    assert_eq!(
        error.static_message(),
        Some("DNG: SamplesPerPixel must be 1..=5 (the DNG SDK's kMaxSamplesPerPixel)")
    );
}

/// `SamplesPerPixel`, `BitsPerSample` and `CFARepeatPatternDim` are `SHORT`s: a `LONG` past
/// `u16` is refused rather than narrowed to its low 16 bits. `CFARepeatPatternDim = 65538 × 2`
/// over the 2 × 2 pattern decoded as a 2 × 2 repeat before.
#[test]
fn a_long_past_a_short_is_refused_rather_than_narrowed() {
    for (tag, value, message) in [
        (
            tags::SAMPLES_PER_PIXEL,
            vec![65537],
            "DNG: SamplesPerPixel must be a SHORT",
        ),
        (
            tags::BITS_PER_SAMPLE,
            vec![65548],
            "DNG: BitsPerSample must be a SHORT",
        ),
        (
            tags::CFA_REPEAT_PATTERN_DIM,
            vec![65538, 2],
            "DNG: CFARepeatPatternDim must be SHORTs",
        ),
    ] {
        let dng = patched_raw_ifd(DngEncoder::new(), |raw| {
            raw.set(tag, Value::Long(value));
        });
        let error = DngDecoder::new().decode(&dng).expect_err("a LONG past u16");
        assert_eq!(error.kind(), ErrorKind::InvalidInput, "tag {tag}");
        assert_eq!(error.static_message(), Some(message), "tag {tag}");
    }
}

/// A `ProfileGainTableMap` header declaring `2³¹ × 2³¹ × 1` gains: four bytes each wrapped the
/// expected length to the 64-byte header's own, and the parser then reserved 2⁶² gains, a
/// capacity-overflow panic. It is a length mismatch.
#[test]
fn a_gain_table_map_whose_length_overflows_is_refused_without_a_panic() {
    let mut header = Vec::new();
    for field in [1u32 << 31, 1 << 31] {
        header.extend_from_slice(&field.to_le_bytes());
    }
    header.extend_from_slice(&[0; 32]);
    header.extend_from_slice(&1u32.to_le_bytes());
    header.extend_from_slice(&[0; 20]);
    let dng = patched_raw_ifd(DngEncoder::new(), |raw| {
        raw.set(tags::PROFILE_GAIN_TABLE_MAP, Value::Undefined(header));
    });
    let error = DngDecoder::new()
        .decode(&dng)
        .expect_err("no gains follow the header");
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
}

/// `SubIFDs` offsets one byte apart into a run of zeros each parse as an empty directory of their
/// own. The walk follows them only while the directories walked could each have bytes of their
/// own, so 2000 of them in a file of about 10 KB reach at most one per six bytes.
#[test]
fn overlapping_sub_ifds_are_walked_only_while_the_file_could_hold_them() {
    const OFFSETS: u32 = 2000;
    let dng = handmade(
        |at| {
            let mut raw = tiny_raw_ifd0(at);
            raw.set(
                tags::SUB_IFDS,
                Value::Long((0..OFFSETS).map(|i| at + 4 + i).collect()),
            );
            vec![raw]
        },
        &vec![0; OFFSETS as usize + 9],
    );
    let decoded = DngDecoder::new().decode(&dng).expect("decode");
    let walked = decoded.sub_ifd_extra.len();
    assert!(walked > 0);
    assert!(walked < OFFSETS as usize, "walked {walked}");
    assert!(
        walked * 6 <= dng.len(),
        "walked {walked} of {} bytes",
        dng.len()
    );
}

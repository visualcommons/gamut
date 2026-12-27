//! Robustness: the `#![forbid(unsafe_code)]` decoder must reject malformed input cleanly — never
//! panic, never allocate unboundedly — on hostile data (P19).
//!
//! "Never allocate unboundedly" is enforced, not hoped for: on an overcommitting kernel an
//! oversized request can succeed as untouched (or even touched) virtual memory, so the decode
//! still returns and only a malloc-limited caller (libFuzzer, a wasm heap, a cgroup) sees the
//! abort. Issue #949's 16 GiB request passed this suite that way. This binary therefore installs
//! a global allocator that **refuses** any single request above [`CAP`], the way libFuzzer's
//! `-malloc_limit_mb` does, so a regression aborts the test binary on every host. The allocator
//! needs `unsafe`, which `gamut-tiff`'s `#![forbid(unsafe_code)]` keeps out of the lib target —
//! the linkage reason these cases live here rather than inline (`docs/testing.md`), as in
//! `gamut-dng`'s `tests/robustness.rs`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use gamut_core::{
    Bilevel, DecodeImage, Dimensions, EncodeImage, ErrorKind, Gray8, ImageBuf, ImageRef, Rgb8,
    Rgb16,
};
use gamut_tiff::{
    Compression, DecodeLimits, Ifd, Predictor, TiffDecoder, TiffEncoder, TiffMetadata, Value,
};

mod common;

/// The byte budget every decoder in this binary carries: 64 MiB of stored samples. The default
/// `DecodeLimits` bound a page by its dimensions and pixel count alone (32768 per side, 16384²
/// pixels), which still admits a page of gibibytes once its blocks decompress to it; a
/// malloc-limited caller — this binary, libFuzzer — sets the byte budget it can afford, as here.
const BUDGET: usize = 64 << 20;

/// The largest single allocation this binary grants: four times [`BUDGET`], so no decode that
/// budget admits (nor its widening to RGB output) is refused, and far below the gibibyte-scale
/// requests a declared count or geometry produces.
const CAP: usize = 4 * BUDGET;

/// A decoder with [`BUDGET`] as its byte budget.
fn budgeted() -> TiffDecoder {
    TiffDecoder::new().with_limits(DecodeLimits::new().with_max_image_bytes(BUDGET))
}

/// Forwards to [`System`], refusing (null, so the caller aborts) any request past [`CAP`], and
/// counting the bytes each thread holds so [`peak_live_during`] can bound their sum, which a
/// per-request cap cannot see: many small allocations held at once.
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

fn valid_lzw_tiff() -> Vec<u8> {
    let dims = Dimensions::new(12, 9).unwrap();
    let rgb: Vec<u8> = (0..12 * 9 * 3).map(|i| (i * 7) as u8).collect();
    let mut out = Vec::new();
    TiffEncoder::new()
        .with_compression(Compression::Lzw)
        .encode_image(ImageRef::<Rgb8>::new(&rgb, dims).unwrap(), &mut out)
        .expect("encode");
    out
}

/// A 16-bit LZW+predictor file: the deepest of the new sample paths, since a mutated header can
/// send the byte-order deserialisation and the `u16` predictor over a buffer whose length no longer
/// matches the declared depth.
fn valid_rgb16_tiff() -> Vec<u8> {
    let dims = Dimensions::new(12, 9).unwrap();
    let rgb: Vec<u16> = (0..12 * 9 * 3).map(|i| (i * 2711 % 65536) as u16).collect();
    TiffEncoder::new()
        .with_compression(Compression::Lzw)
        .with_predictor(Predictor::HorizontalDifferencing)
        .encode_to_vec(ImageRef::<Rgb16>::new(&rgb, dims).unwrap())
        .expect("encode")
}

/// A file carrying every metadata block, an `ExifIFD` sub-IFD and a C2PA manifest store: the
/// structures `TiffDecoder::metadata` and `c2pa_exclusions` walk, and the only ones in this crate
/// reached by following a pointer tag out of IFD 0 or an offset/count pair out of the last IFD.
fn valid_metadata_tiff() -> Vec<u8> {
    let dims = Dimensions::new(12, 9).unwrap();
    let rgb: Vec<u8> = (0..12 * 9 * 3).map(|i| (i * 7) as u8).collect();
    let mut exif = Ifd::new();
    exif.set(33434, Value::Rational(vec![(1, 250)]));
    TiffEncoder::new()
        .with_tiff_metadata(
            TiffMetadata::new()
                .with_exif(common::exif_model(None, Some(exif), None))
                .with_xmp(b"<x:xmpmeta><rdf:RDF/></x:xmpmeta>".to_vec())
                .with_iptc(vec![0x1c, 0x02, 0x05, 0x00, 0x04, b't', b'e', b's', b't'])
                .with_icc(vec![0, 0, 0, 12, b'a', b'c', b's', b'p', 1, 2, 3, 4]),
        )
        .with_c2pa(b"\0\0\0\x16jumb\x01\x02\x03\x04\x05\x06")
        .encode_to_vec(ImageRef::<Rgb8>::new(&rgb, dims).unwrap())
        .expect("encode")
}

#[test]
fn hostile_input_to_the_metadata_entry_points_does_not_panic() {
    // `metadata` follows the `ExifIFD` pointer into a second directory and `c2pa_exclusions`
    // walks the chain to its end to read an offset/count pair — offset-driven reads of untrusted
    // bytes on paths `decode_page` never takes, so the fuzz corpus above cannot reach them.
    let dec = budgeted();
    let valid = valid_metadata_tiff();
    for len in 0..=valid.len() {
        let _ = dec.metadata(&valid[..len]);
        let _ = gamut_tiff::c2pa_exclusions(&valid[..len]);
    }
    byte_flip_fuzz(&valid, |data| {
        let _ = dec.metadata(data);
        let _ = gamut_tiff::c2pa_exclusions(data);
    });
}

/// Issue #949's reproducer, verbatim from the `tiff_decode` fuzz run that found it: a 6×4 RGB page
/// whose duplicate `SamplesPerPixel` (a directory keeps a tag's last occurrence) declares
/// 4 294 967 209 samples, with `BitsPerSample` absent.
const ISSUE_949_OOM: &[u8] = b"\
    \x49\x49\x2a\x00\x08\x00\x00\x00\x0c\x00\x00\x01\x03\x00\x01\x00\x00\x00\x06\x00\x00\x00\
    \x01\x01\x03\x00\x01\x00\x00\x00\x04\x00\x00\x00\x42\x01\x02\xff\xfd\x00\x00\x00\x9e\x00\
    \x00\x00\x03\x01\x03\x00\x01\x00\x00\x00\x05\x00\x00\x00\x06\x01\x01\x00\x01\x00\x00\x00\
    \x02\x00\x00\x00\x11\x01\x04\x00\x01\x00\x00\x00\xb4\x00\x00\x00\x15\x01\x03\x00\x01\x00\
    \x00\x00\x03\x00\x00\x00\x16\x01\x0b\x00\x01\x00\x00\x00\x04\x00\x00\x00\x15\x01\x04\x00\
    \x01\x00\x00\x00\xa9\xff\xff\xff\xe5\xfe\xfa\xff\x01\x00\x00\x00\xa4\x00\x00\x00\x16\x01\
    \x1b\x01\x05\x00\x01\x00\x00\x00\xac\x00\x00\x00\x03\x00\x01\x00\x00\x00\x02\x00\x00\x00\
    \x00\x00\x00\x00\x08\x00\x08\x00\x08\x03\x01\x03\x00\x01\x00\x00\x00\x48\x00";

/// #949: the absent `BitsPerSample`'s default depth is not sized by the declared sample count.
/// It used to be materialised as a `SamplesPerPixel`-long list, a 16 GiB request [`CAP`] refuses;
/// the page is now described as declared — one bit per sample — and refused by the decoder.
#[test]
fn absent_bits_per_sample_is_not_sized_by_samples_per_pixel() {
    let dec = budgeted();
    let info = dec.info(ISSUE_949_OOM).expect("the page is describable");
    assert_eq!(
        (info.bits_per_sample, info.samples_per_pixel),
        (1, 4_294_967_209)
    );
    assert!(dec.decode_page(ISSUE_949_OOM, 0).is_err());
}

/// A 16384 × 16384 RGBA16 page — 2 GiB of stored samples, inside the default limits' pixel cap —
/// whose single uncompressed strip or tile holds only eight bytes: a few-hundred-byte file.
fn oversized_page_with_one_short_block(tiled: bool) -> Vec<u8> {
    use gamut_tiff::tags;
    const SIDE: u32 = 16384;
    let mut ifd = Ifd::new();
    ifd.set(tags::IMAGE_WIDTH, Value::Long(vec![SIDE]));
    ifd.set(tags::IMAGE_LENGTH, Value::Long(vec![SIDE]));
    ifd.set(tags::BITS_PER_SAMPLE, Value::Short(vec![16; 4]));
    ifd.set(tags::COMPRESSION, Value::Short(vec![1]));
    ifd.set(tags::PHOTOMETRIC_INTERPRETATION, Value::Short(vec![2]));
    ifd.set(tags::SAMPLES_PER_PIXEL, Value::Short(vec![4]));
    ifd.set(tags::EXTRA_SAMPLES, Value::Short(vec![2]));
    let blocks = [vec![0u8; 8]];
    let run = if tiled {
        ifd.set(tags::TILE_WIDTH, Value::Long(vec![SIDE]));
        ifd.set(tags::TILE_LENGTH, Value::Long(vec![SIDE]));
        gamut_ifd::BlockRun::tiles(&blocks)
    } else {
        ifd.set(tags::ROWS_PER_STRIP, Value::Long(vec![SIDE]));
        gamut_ifd::BlockRun::strips(&blocks)
    };
    gamut_ifd::write_with_blocks(
        gamut_ifd::ByteOrder::LittleEndian,
        gamut_ifd::Variant::Classic,
        &[run],
        |placed| {
            let mut ifd = ifd.clone();
            placed[0].install(&mut ifd);
            vec![ifd]
        },
    )
    .expect("write")
}

/// With no byte budget the default limits admit a 2 GiB page, so neither the strip nor the tile
/// reader may reserve it from the header: the page grows only as blocks decompress. A reservation
/// of the declared page is past [`CAP`] and aborts this binary (and panics on a 32-bit target);
/// the short block is instead refused as invalid input.
#[test]
fn a_page_is_not_reserved_from_its_header_alone() {
    let dec = TiffDecoder::new();
    for tiled in [false, true] {
        let file = oversized_page_with_one_short_block(tiled);
        assert!(file.len() < 512, "{} bytes", file.len());
        assert_eq!(dec.info(&file).expect("describable").tiled, tiled);
        let err = dec
            .decode_page(&file, 0)
            .expect_err("an eight-byte block cannot hold a 2 GiB page");
        assert_eq!(
            err.kind(),
            ErrorKind::InvalidInput,
            "tiled {tiled}: {err:?}"
        );
    }
}

/// A decode into the layout the file stores holds the page once: its strips decompress onto the end
/// of it, and it is handed to the caller rather than copied. Before #1401 a 16-bit page was held
/// three times over. A Deflate page's size is only a claim until it has inflated, so it grows by
/// doubling, and `realloc` counts both blocks: under one page of the old and two of the new.
#[test]
fn decoding_into_the_stored_layout_holds_the_page_once() {
    let dims = Dimensions::new(512, 512).unwrap();
    let bytes: Vec<u8> = (0..512 * 512 * 3u32)
        .map(|i| (i.wrapping_mul(i) >> 7) as u8)
        .collect();
    let words: Vec<u16> = bytes
        .iter()
        .map(|&v| u16::from(v).wrapping_mul(259))
        .collect();
    // The strip arrays, the parsed directory and, for Deflate, the inflater's own state.
    const REST: usize = 128 << 10;
    for (compression, buffers) in [(Compression::None, 1), (Compression::Deflate, 3)] {
        let encoder = TiffEncoder::new().with_compression(compression);
        let file = encoder
            .encode_to_vec(ImageRef::<Rgb8>::new(&bytes, dims).unwrap())
            .expect("encode");
        let (image, peak) = peak_live_during(|| budgeted().decode_image(&file));
        let image: ImageBuf<Rgb8> = image.expect("decode");
        assert_eq!(image.as_samples(), bytes, "{compression:?}");
        let limit = buffers * bytes.len() + REST;
        assert!(peak < limit, "{compression:?} 8-bit: {peak} >= {limit}");

        let file = encoder
            .encode_to_vec(ImageRef::<Rgb16>::new(&words, dims).unwrap())
            .expect("encode");
        let (image, peak) = peak_live_during(|| budgeted().decode_image(&file));
        let image: ImageBuf<Rgb16> = image.expect("decode");
        assert_eq!(image.as_samples(), words, "{compression:?}");
        let limit = buffers * 2 * words.len() + REST;
        assert!(peak < limit, "{compression:?} 16-bit: {peak} >= {limit}");
    }
}

/// The tile reader crops each tile to the page as soon as it decompresses, so a decode holds the
/// page and one tile rather than a band of whole tiles. A 4096 × 1 page (4 KiB) in 16 × 4096 tiles
/// is one band of 256 tiles of 64 KiB, each a Deflate stream of about a hundred bytes. Before
/// #1272 the band's tiles were all decompressed before any was cropped: 16 MiB of tiles, and
/// 26 456 682 bytes measured held at once, for the 4 KiB page. Every tile passes the limits on
/// its own, so only their sum showed it, and at the format's limits (a 32768 × 1 RGBA16 page in
/// 1 × 32768 tiles) the sum was 8 GiB.
#[test]
fn a_band_of_tiles_is_cropped_to_the_page_as_each_tile_decodes() {
    let pixels: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8).collect();
    let file = TiffEncoder::new()
        .with_compression(Compression::Deflate)
        .with_tiling(16, 4096)
        .encode_to_vec(ImageRef::<Gray8>::new(&pixels, Dimensions::new(4096, 1).unwrap()).unwrap())
        .expect("encode");
    assert!(file.len() < 64 << 10, "{} bytes", file.len());
    let (image, peak) = peak_live_during(|| budgeted().decode_image(&file));
    let image: ImageBuf<Gray8> = image.expect("decode");
    assert_eq!(image.as_samples(), pixels.as_slice());
    assert!(peak < 1 << 20, "{peak} bytes held at once for a 4 KiB page");
}

#[test]
fn specific_malformed_inputs_are_refused_as_invalid_input() {
    let dec = budgeted();
    let cases: &[&[u8]] = &[
        b"",
        b"II",
        b"II\x2a\x00",
        b"XX\x2a\x00\x08\x00\x00\x00",     // bad byte-order mark
        b"II\x00\x00\x08\x00\x00\x00",     // bad magic
        b"II\x2a\x00\xff\xff\xff\x7f",     // first-IFD offset past EOF
        b"II\x2a\x00\x08\x00\x00\x00\xff", // truncated IFD
        // A 1-entry IFD whose ImageWidth claims a huge value, then truncated.
        b"II\x2a\x00\x08\x00\x00\x00\x01\x00\x00\x01\x04\x00\x01\x00\x00\x00\xff\xff\xff\x7f\x00\x00\x00\x00",
        // #563: a 1x1 page with SamplesPerPixel = 0 and no BitsPerSample — the per-sample depth
        // list defaulted to empty and was then indexed.
        b"II\x2a\x00\x08\x00\x00\x00\x04\x00\x00\x01\x03\x00\x01\x00\x00\x00\x01\x00\x00\x00\x01\x01\x03\x00\x01\x00\x00\x00\x01\x00\x00\x00\x06\x01\x03\x00\x01\x00\x00\x00\x01\x00\x00\x00\x15\x01\x03\x00\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00",
    ];
    for (i, &c) in cases.iter().enumerate() {
        // Every case is malformed, so both entry points refuse it as invalid input: returning
        // without a panic is necessary but not sufficient.
        let info = dec.info(c).expect_err("info accepted a malformed file");
        assert_eq!(info.kind(), ErrorKind::InvalidInput, "case {i}: {info:?}");
        let page = dec
            .decode_page(c, 0)
            .expect_err("decode_page accepted a malformed file");
        assert_eq!(page.kind(), ErrorKind::InvalidInput, "case {i}: {page:?}");
    }
}

/// One file per decode path whose blocks are more than packed bytes: LZW, the 16-bit predictor,
/// JPEG streams sharing `JPEGTables` (chunky YCbCr in strips, and planes in tiles) and Group 3.
fn valid_pages() -> Vec<Vec<u8>> {
    let dims = Dimensions::new(12, 9).unwrap();
    let rgb: Vec<u8> = (0..12 * 9 * 3).map(|i| (i * 7) as u8).collect();
    let bits: Vec<u8> = (0..12 * 9)
        .map(|i| if i % 5 < 2 { 0 } else { 255 })
        .collect();
    let rgb = ImageRef::<Rgb8>::new(&rgb, dims).unwrap();
    let jpeg = TiffEncoder::new().with_compression(Compression::Jpeg);
    vec![
        valid_lzw_tiff(),
        valid_rgb16_tiff(),
        jpeg.encode_to_vec(rgb).expect("encode"),
        jpeg.with_separate_planes(true)
            .with_tiling(16, 16)
            .encode_to_vec(rgb)
            .expect("encode"),
        TiffEncoder::new()
            .with_compression(Compression::CcittGroup3Fax)
            .encode_to_vec(ImageRef::<Bilevel>::new(&bits, dims).unwrap())
            .expect("encode"),
    ]
}

#[test]
fn truncations_do_not_panic() {
    let dec = budgeted();
    for valid in valid_pages() {
        for len in 0..=valid.len() {
            let _ = dec.decode_page(&valid[..len], 0);
        }
    }
}

#[test]
fn byte_flip_fuzz_does_not_panic() {
    let dec = budgeted();
    for valid in valid_pages() {
        byte_flip_fuzz(&valid, |data| {
            let _ = dec.decode_page(data, 0);
        });
    }
}

/// Feeds `consume` 5000 deterministically mutated copies of `valid`; the caller names which entry
/// point is under test.
fn byte_flip_fuzz(valid: &[u8], mut consume: impl FnMut(&[u8])) {
    // Deterministic LCG (no RNG dependency) drives the mutations.
    let mut state: u64 = 0x1234_5678_9abc_def0;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as u32
    };
    for _ in 0..5000 {
        let mut data = valid.to_vec();
        let flips = 1 + next() % 4;
        for _ in 0..flips {
            let pos = next() as usize % data.len();
            data[pos] ^= (next() & 0xff) as u8;
        }
        consume(&data);
    }
}

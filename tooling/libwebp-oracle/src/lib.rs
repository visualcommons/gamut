//! Dev-only differential oracle around a statically-linked **libwebp** (via `libwebp-sys2`).
//!
//! libwebp is gamut-webp's reference implementation: lossless coding must round-trip bit-exactly
//! through it, a gamut-encoded VP8 stream must decode in libwebp to the same YUV planes gamut's own
//! decoder produces, and a libwebp-encoded file must decode identically in gamut. This crate wraps
//! the libwebp entry points those checks need — decode to YUV/RGBA, lossless and lossy encode
//! (including the advanced `WebPEncode` path, [`libwebp_encode_lossy_rgba_config`]), the scaled
//! decode through libwebp's in-decoder rescaler ([`libwebp_decode_rgba_scaled`]), the
//! RGBA→YUV conversion, the `cwebp -z` lossless preset table ([`libwebp_lossless_preset`]), the
//! VP8L spatial predictor itself ([`libwebp_predictor_residuals`], an internal libwebp entry point),
//! and libwebpmux's metadata read/write — behind a safe API.
//!
//! All `unsafe` FFI is confined to this crate. That is the point of it being a crate: gamut-webp is
//! `#![forbid(unsafe_code)]`, which also covers its `#[cfg(test)]` modules, so its differential
//! tests that drive crate-private items (the VP8 frame coder) can call libwebp only through a
//! dependency that owns the `unsafe` (issue #1163). Every wrapper panics on a libwebp error: these
//! are test assertions, not a fallible API.
//!
//! [`fixtures`] holds the deterministic RGBA inputs the differential suite feeds both coders.

use std::ffi::{c_int, c_void};
use std::slice;

/// libwebp's `VP8X` feature-flag bits, as [`LibwebpMetadata::feature_flags`] reports them.
pub use libwebp_sys::{ALPHA_FLAG, EXIF_FLAG, ICCP_FLAG, XMP_FLAG};

/// A YUV 4:2:0 image decoded by libwebp: a full-resolution luma plane and half-resolution chroma.
pub struct DecodedYuv {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Luma plane, `width * height` bytes, row-major.
    pub y: Vec<u8>,
    /// Cb (U) plane, `ceil(width/2) * ceil(height/2)` bytes.
    pub u: Vec<u8>,
    /// Cr (V) plane.
    pub v: Vec<u8>,
}

/// Decodes a WebP file with libwebp into YUV 4:2:0 planes (cropped to the visible dimensions, with the
/// libwebp row strides removed). This is the bit-exact comparison surface for the lossy codec: a VP8
/// bitstream decodes to the same integer YUV in any conformant decoder.
#[must_use]
pub fn libwebp_decode_yuv(webp: &[u8]) -> DecodedYuv {
    try_libwebp_decode_yuv(webp).expect("libwebp YUV decode failed")
}

/// [`libwebp_decode_yuv`], returning `None` where libwebp refuses the file instead of panicking:
/// the accept/reject verdict a differential robustness test compares.
#[must_use]
pub fn try_libwebp_decode_yuv(webp: &[u8]) -> Option<DecodedYuv> {
    let mut width: c_int = 0;
    let mut height: c_int = 0;
    let mut u_ptr: *mut u8 = std::ptr::null_mut();
    let mut v_ptr: *mut u8 = std::ptr::null_mut();
    let mut stride: c_int = 0;
    let mut uv_stride: c_int = 0;
    // SAFETY: `webp` is a valid slice; the out-params receive the dimensions, the U/V plane pointers
    // (into the single returned allocation), and the row strides. The Y pointer owns the allocation.
    let y_ptr = unsafe {
        libwebp_sys::WebPDecodeYUV(
            webp.as_ptr(),
            webp.len(),
            &mut width,
            &mut height,
            &mut u_ptr,
            &mut v_ptr,
            &mut stride,
            &mut uv_stride,
        )
    };
    if y_ptr.is_null() {
        return None;
    }
    let (w, h) = (width as usize, height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    // SAFETY: each plane is valid for `rows * stride` bytes; we copy out `pw` per row, discarding pad.
    let copy_plane = |ptr: *const u8, row_stride: usize, pw: usize, ph: usize| {
        let mut out = vec![0u8; pw * ph];
        for row in 0..ph {
            let src = unsafe { slice::from_raw_parts(ptr.add(row * row_stride), pw) };
            out[row * pw..row * pw + pw].copy_from_slice(src);
        }
        out
    };
    let y = copy_plane(y_ptr, stride as usize, w, h);
    let u = copy_plane(u_ptr, uv_stride as usize, cw, ch);
    let v = copy_plane(v_ptr, uv_stride as usize, cw, ch);
    // SAFETY: `y_ptr` is the head of the single libwebp allocation backing all three planes.
    unsafe { libwebp_sys::WebPFree(y_ptr.cast::<c_void>()) };
    Some(DecodedYuv {
        width: width as u32,
        height: height as u32,
        y,
        u,
        v,
    })
}

/// Runs libwebp's BT.601 RGB→YUV 4:2:0 conversion — the same one `WebPEncode` applies to lossy input
/// — on interleaved RGBA, returning the YUV planes. Used to pin gamut-color's own conversion against
/// the reference *within a tolerance*: the exact rounding and chroma downsampling are
/// implementation-defined, so this is not a bit-exact surface. Panics (these are tests) on a bad
/// buffer size or a libwebp error.
#[must_use]
pub fn libwebp_rgba_to_yuv(rgba: &[u8], width: u32, height: u32) -> DecodedYuv {
    rgba_to_yuv(rgba, width, height, false)
}

/// Runs libwebp's **sharp-YUV** RGB→YUV 4:2:0 conversion (`WebPPictureSharpARGBToYUVA`, what
/// `cwebp -sharp_yuv` applies) on interleaved RGBA, returning the YUV planes. Unlike
/// [`libwebp_rgba_to_yuv`] this is a bit-exact surface: gamut-color ports the algorithm exactly.
/// libwebp falls back to its plain conversion below 4 pixels in either dimension
/// (`kMinDimensionIterativeConversion`), so compare only at or above that. Panics (these are
/// tests) on a bad buffer size or a libwebp error.
#[must_use]
pub fn libwebp_rgba_to_yuv_sharp(rgba: &[u8], width: u32, height: u32) -> DecodedYuv {
    rgba_to_yuv(rgba, width, height, true)
}

/// The shared body of [`libwebp_rgba_to_yuv`] (`sharp = false`) and
/// [`libwebp_rgba_to_yuv_sharp`] (`sharp = true`).
fn rgba_to_yuv(rgba: &[u8], width: u32, height: u32, sharp: bool) -> DecodedYuv {
    let expected = width as usize * height as usize * 4;
    assert_eq!(
        rgba.len(),
        expected,
        "RGBA buffer is not width*height*4 bytes"
    );
    // SAFETY: the picture is zero-initialised then Init-filled. With the default `use_argb = 0`,
    // `WebPPictureImportRGBA` runs libwebp's RGBA→YUV conversion in-line (see `Import` →
    // `ImportYUVAFromRGBA` in picture_csp_enc.c), filling the y/u/v planes (valid for `rows * stride`
    // bytes), which we copy out per row before freeing the picture. With `use_argb = 1` it fills
    // the ARGB buffer instead, which `WebPPictureSharpARGBToYUVA` then converts into y/u/v.
    unsafe {
        let mut pic: libwebp_sys::WebPPicture = std::mem::zeroed();
        assert!(
            libwebp_sys::WebPPictureInit(&mut pic) != 0,
            "WebPPictureInit failed"
        );
        pic.width = width as c_int;
        pic.height = height as c_int;
        pic.use_argb = c_int::from(sharp);
        assert!(
            libwebp_sys::WebPPictureImportRGBA(&mut pic, rgba.as_ptr(), width as c_int * 4) != 0,
            "WebPPictureImportRGBA failed"
        );
        if sharp {
            assert!(
                libwebp_sys::WebPPictureSharpARGBToYUVA(&mut pic) != 0,
                "WebPPictureSharpARGBToYUVA failed"
            );
        }
        let (w, h) = (width as usize, height as usize);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let copy_plane = |ptr: *const u8, row_stride: usize, pw: usize, ph: usize| {
            let mut out = vec![0u8; pw * ph];
            for row in 0..ph {
                let src = slice::from_raw_parts(ptr.add(row * row_stride), pw);
                out[row * pw..row * pw + pw].copy_from_slice(src);
            }
            out
        };
        let y = copy_plane(pic.y, pic.y_stride as usize, w, h);
        let u = copy_plane(pic.u, pic.uv_stride as usize, cw, ch);
        let v = copy_plane(pic.v, pic.uv_stride as usize, cw, ch);
        libwebp_sys::WebPPictureFree(&mut pic);
        DecodedYuv {
            width,
            height,
            y,
            u,
            v,
        }
    }
}

/// Runs libwebp's `WebPCleanupTransparentArea` — what `WebPEncode` applies to a lossy picture when
/// `config.exact` is off — on YUV 4:2:0 planes plus a full-resolution alpha plane (the picture's
/// `use_argb = 0` branch), returning the cleaned `y`/`u`/`v` planes. Plane sizes are `width *
/// height` for `y` and `alpha` and the ceiling-halved 4:2:0 size for `u` and `v`. Panics (these are
/// tests) on a bad plane size or a libwebp allocation failure.
#[must_use]
pub fn libwebp_cleanup_transparent_area_yuva(
    planes: [&[u8]; 3],
    alpha: &[u8],
    width: u32,
    height: u32,
) -> DecodedYuv {
    let (w, h) = (width as usize, height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let [y, u, v] = planes;
    assert_eq!(y.len(), w * h, "luma plane is not width*height bytes");
    assert_eq!(alpha.len(), w * h, "alpha plane is not width*height bytes");
    assert_eq!(u.len(), cw * ch, "u plane is not the 4:2:0 chroma size");
    assert_eq!(v.len(), cw * ch, "v plane is not the 4:2:0 chroma size");
    // SAFETY: the picture is zero-initialised then Init-filled; `WebPPictureAlloc` with
    // `use_argb = 0` and `WEBP_YUV420A` allocates y/u/v/a planes of at least `rows * stride` bytes,
    // every row copy below stays inside both the source slice (asserted above) and that plane, and
    // the picture is freed after its planes are copied out.
    unsafe {
        let mut pic: libwebp_sys::WebPPicture = std::mem::zeroed();
        assert!(
            libwebp_sys::WebPPictureInit(&mut pic) != 0,
            "WebPPictureInit failed"
        );
        pic.width = width as c_int;
        pic.height = height as c_int;
        pic.use_argb = 0;
        pic.colorspace = libwebp_sys::WEBP_YUV420A;
        assert!(
            libwebp_sys::WebPPictureAlloc(&mut pic) != 0,
            "WebPPictureAlloc failed"
        );
        let fill = |dst: *mut u8, stride: usize, src: &[u8], pw: usize, ph: usize| {
            for row in 0..ph {
                slice::from_raw_parts_mut(dst.add(row * stride), pw)
                    .copy_from_slice(&src[row * pw..row * pw + pw]);
            }
        };
        fill(pic.y, pic.y_stride as usize, y, w, h);
        fill(pic.u, pic.uv_stride as usize, u, cw, ch);
        fill(pic.v, pic.uv_stride as usize, v, cw, ch);
        fill(pic.a, pic.a_stride as usize, alpha, w, h);
        libwebp_sys::WebPCleanupTransparentArea(&mut pic);
        let copy_plane = |ptr: *const u8, stride: usize, pw: usize, ph: usize| {
            let mut out = vec![0u8; pw * ph];
            for row in 0..ph {
                out[row * pw..row * pw + pw]
                    .copy_from_slice(slice::from_raw_parts(ptr.add(row * stride), pw));
            }
            out
        };
        let out = DecodedYuv {
            width,
            height,
            y: copy_plane(pic.y, pic.y_stride as usize, w, h),
            u: copy_plane(pic.u, pic.uv_stride as usize, cw, ch),
            v: copy_plane(pic.v, pic.uv_stride as usize, cw, ch),
        };
        libwebp_sys::WebPPictureFree(&mut pic);
        out
    }
}

/// What libwebp's VP8L spatial predictor (`VP8LResidualImage`) made of an ARGB image: the mode image
/// it chose and the residual image it coded under it.
pub struct PredictorResiduals {
    /// The block-size exponent libwebp settled on (it may coarsen the one asked for when the mode
    /// image subsamples losslessly, `VP8LOptimizeSampling`).
    pub bits: u8,
    /// The mode image, one `0xff00_mm00` pixel per `2^bits` square block (mode `mm` in green).
    pub modes: Vec<u32>,
    /// The residual image, `width * height` ARGB pixels in scan order.
    pub residuals: Vec<u32>,
}

// libwebp's internal encoder entry points (`src/enc/vp8li_enc.h`, `src/dsp/lossless.h`). They are
// not public API, but `libwebp-sys2` links the whole static library, so they resolve.
unsafe extern "C" {
    fn VP8LEncDspInit();
    #[allow(clippy::too_many_arguments)]
    fn VP8LResidualImage(
        width: c_int,
        height: c_int,
        min_bits: c_int,
        max_bits: c_int,
        low_effort: c_int,
        argb: *mut u32,
        argb_scratch: *mut u32,
        image: *mut u32,
        near_lossless_quality: c_int,
        exact: c_int,
        used_subtract_green: c_int,
        pic: *const libwebp_sys::WebPPicture,
        percent_range: c_int,
        percent: *mut c_int,
        best_bits: *mut c_int,
    ) -> c_int;
}

/// Runs libwebp's VP8L spatial predictor on `argb` (`width * height` pixels, scan order) at block
/// size exponent `bits` (`2..=9`) with its full mode search (not `low_effort`), no near-lossless,
/// and the given `exact` — the predictor the lossless encoder runs, with `exact = 0` zeroing the
/// colour residual of every `alpha = 0` pixel. Panics (these are tests) on a bad buffer size, a
/// `bits` out of range, or a libwebp failure.
#[must_use]
pub fn libwebp_predictor_residuals(
    argb: &[u32],
    width: u32,
    height: u32,
    bits: u8,
    exact: bool,
) -> PredictorResiduals {
    let (w, h) = (width as usize, height as usize);
    assert_eq!(argb.len(), w * h, "argb is not width*height pixels");
    assert!((2..=9).contains(&bits), "bits outside 2..=9");
    let tiles = |side: usize| side.div_ceil(1 << bits);
    let mut residuals = argb.to_vec();
    // Two scanlines with one extra pixel each plus a scanline of bytes, as libwebp's
    // `AllocateTransformBuffer` sizes it; one more word of slack for the byte row's rounding.
    let mut scratch = vec![0u32; 2 * (w + 1) + w.div_ceil(4) + 1];
    let mut modes = vec![0u32; tiles(w) * tiles(h)];
    let (mut percent, mut best_bits): (c_int, c_int) = (0, 0);
    // SAFETY: `VP8LEncDspInit` fills libwebp's function tables once (it is guarded internally).
    // `residuals` holds `width * height` pixels (asserted), `scratch` is at least the size libwebp's
    // own encoder allocates for this call, and `modes` holds one entry per block at `bits`, the
    // finest sampling libwebp can return. `pic` is an initialised picture with no progress hook,
    // read only for progress reporting; `percent` and `best_bits` are live locals.
    let ok = unsafe {
        let mut pic: libwebp_sys::WebPPicture = std::mem::zeroed();
        assert!(
            libwebp_sys::WebPPictureInit(&mut pic) != 0,
            "WebPPictureInit failed"
        );
        VP8LEncDspInit();
        VP8LResidualImage(
            width as c_int,
            height as c_int,
            c_int::from(bits),
            c_int::from(bits),
            0,
            residuals.as_mut_ptr(),
            scratch.as_mut_ptr(),
            modes.as_mut_ptr(),
            100,
            c_int::from(exact),
            0,
            &pic,
            0,
            &mut percent,
            &mut best_bits,
        )
    };
    assert!(ok != 0, "VP8LResidualImage failed");
    let best_bits = u8::try_from(best_bits).expect("libwebp returned a block size exponent");
    // A coarsened sampling fills only the front of the buffer.
    let best_tiles = |side: usize| side.div_ceil(1 << best_bits);
    modes.truncate(best_tiles(w) * best_tiles(h));
    PredictorResiduals {
        bits: best_bits,
        modes,
        residuals,
    }
}

/// An RGBA image decoded by libwebp: interleaved 8-bit `R,G,B,A` pixels plus dimensions.
pub struct DecodedRgba {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Interleaved 8-bit RGBA pixels, `width * height * 4` bytes in scan order.
    pub rgba: Vec<u8>,
}

/// Encodes interleaved 8-bit RGBA with libwebp's **lossless** coder, returning the WebP file bytes.
///
/// `rgba` must be exactly `width * height * 4` bytes. Panics (these are tests) if the buffer size is
/// wrong or libwebp reports an error.
#[must_use]
pub fn libwebp_encode_lossless_rgba(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let expected = width as usize * height as usize * 4;
    assert_eq!(
        rgba.len(),
        expected,
        "RGBA buffer is not width*height*4 bytes"
    );

    let mut out_ptr: *mut u8 = std::ptr::null_mut();
    let stride = width as c_int * 4;
    // SAFETY: `rgba` is valid for `expected` bytes; `out_ptr` receives a libwebp-allocated buffer
    // that we copy out and free below. The dimensions/stride describe `rgba` exactly.
    let size = unsafe {
        libwebp_sys::WebPEncodeLosslessRGBA(
            rgba.as_ptr(),
            width as c_int,
            height as c_int,
            stride,
            &mut out_ptr,
        )
    };
    assert!(
        size != 0 && !out_ptr.is_null(),
        "libwebp lossless encode failed"
    );
    // SAFETY: libwebp guarantees `out_ptr` points to `size` valid bytes.
    let bytes = unsafe { slice::from_raw_parts(out_ptr, size) }.to_vec();
    // SAFETY: `out_ptr` was allocated by libwebp and must be released with WebPFree.
    unsafe { libwebp_sys::WebPFree(out_ptr.cast::<c_void>()) };
    bytes
}

/// The configuration libwebp's `WebPConfigLosslessPreset` builds for `cwebp -z level`, as
/// `(lossless, method, quality)`, starting from `WebPConfigInit`'s defaults — or `None` when libwebp
/// rejects `level` (anything outside `0..=9`).
#[must_use]
pub fn libwebp_lossless_preset(level: i32) -> Option<(bool, i32, f32)> {
    // SAFETY: `config` is zero-initialised then filled by `WebPConfigInit`; both calls only write
    // through the pointer to it, which stays valid for the whole block.
    unsafe {
        let mut config: libwebp_sys::WebPConfig = std::mem::zeroed();
        assert!(
            libwebp_sys::WebPConfigInit(&mut config) != 0,
            "WebPConfigInit failed (version mismatch?)"
        );
        (libwebp_sys::WebPConfigLosslessPreset(&mut config, level) != 0).then_some((
            config.lossless != 0,
            config.method,
            config.quality,
        ))
    }
}

/// The lossy knobs libwebp's `WebPConfigPreset` sets for the `WEBP_PRESET_*` number `preset` at
/// `quality` — or `None` when libwebp rejects the result (a `quality` outside `0..=100`). An
/// unknown `preset` gets the default's knobs, as in libwebp. Panics if the preset is not a
/// lossy configuration.
#[must_use]
pub fn libwebp_lossy_preset(preset: u32, quality: f32) -> Option<LibwebpLossyConfig> {
    // SAFETY: `config` is zero-initialised and `WebPConfigPreset` fills every field; it only
    // writes through the pointer, which stays valid for the call.
    let config = unsafe {
        let mut config: libwebp_sys::WebPConfig = std::mem::zeroed();
        if libwebp_sys::WebPConfigPreset(&mut config, preset, quality) == 0 {
            return None;
        }
        config
    };
    assert_eq!(config.lossless, 0, "preset {preset} is not lossy");
    Some(LibwebpLossyConfig {
        quality: config.quality,
        filter_type: config.filter_type,
        segments: config.segments,
        method: config.method,
        filter_strength: config.filter_strength,
        filter_sharpness: config.filter_sharpness,
        sns_strength: config.sns_strength,
    })
}

/// Encodes an interleaved RGBA image to a lossy (VP8) WebP file with libwebp at `quality` (`0..=100`),
/// returning the file bytes. This drives the reverse-direction oracle: a real libwebp encoder's VP8
/// stream (with its own filter, segmentation, and probability choices) that gamut must decode.
///
/// `rgba` must be exactly `width * height * 4` bytes. Panics (these are tests) on a bad buffer size or
/// a libwebp error.
#[must_use]
pub fn libwebp_encode_lossy_rgba(rgba: &[u8], width: u32, height: u32, quality: f32) -> Vec<u8> {
    let expected = width as usize * height as usize * 4;
    assert_eq!(
        rgba.len(),
        expected,
        "RGBA buffer is not width*height*4 bytes"
    );

    let mut out_ptr: *mut u8 = std::ptr::null_mut();
    let stride = width as c_int * 4;
    // SAFETY: `rgba` is valid for `expected` bytes; `out_ptr` receives a libwebp-allocated buffer we
    // copy out and free below. The dimensions/stride describe `rgba` exactly.
    let size = unsafe {
        libwebp_sys::WebPEncodeRGBA(
            rgba.as_ptr(),
            width as c_int,
            height as c_int,
            stride,
            quality,
            &mut out_ptr,
        )
    };
    assert!(
        size != 0 && !out_ptr.is_null(),
        "libwebp lossy encode failed"
    );
    // SAFETY: libwebp guarantees `out_ptr` points to `size` valid bytes.
    let bytes = unsafe { slice::from_raw_parts(out_ptr, size) }.to_vec();
    // SAFETY: `out_ptr` was allocated by libwebp and must be released with WebPFree.
    unsafe { libwebp_sys::WebPFree(out_ptr.cast::<c_void>()) };
    bytes
}

/// libwebp lossy-encoder knobs the one-shot [`libwebp_encode_lossy_rgba`] (`WebPEncodeRGBA`) cannot
/// reach. Driving these through the advanced `WebPEncode` path lets the reverse-direction oracle
/// *force* decode features a real encoder can emit but cwebp's defaults rarely do — the simple loop
/// filter, a chosen segment count, low/high encoder effort — so gamut's decoder is pinned against the
/// full VP8 surface rather than whatever libwebp happens to pick.
///
/// Note: `WebPConfig.partitions` (token-partition count) is deliberately absent — libwebp's encoder
/// only range-checks it and always writes a single partition (`config_enc.c`), so it cannot source a
/// multi-partition stream. gamut's multi-partition *decode* is instead pinned in the forward
/// direction (gamut encodes 2/4/8 partitions → libwebp decodes them) in
/// `gamut_lossy_options_match_libwebp_bit_exact`.
#[derive(Clone, Copy, Debug)]
pub struct LibwebpLossyConfig {
    /// Quality factor, `0.0..=100.0`.
    pub quality: f32,
    /// Loop-filter type: `0` = simple, `1` = complex (normal).
    pub filter_type: i32,
    /// Number of segments, `1..=4`.
    pub segments: i32,
    /// Encoder method / effort, `0..=6` (deeper analysis ⇒ more probability updates, segmentation).
    pub method: i32,
    /// Deblocking filter strength, `0..=100` (`0` disables the loop filter).
    pub filter_strength: i32,
    /// Deblocking filter sharpness, `0..=7` (libwebp's `filter_sharpness`, default `0`): written
    /// to the frame header's `sharpness_level`.
    pub filter_sharpness: i32,
    /// Spatial noise shaping strength, `0..=100` (libwebp's default is `50`). SNS modulates the
    /// quality curve per segment; `0` turns it off, so every segment — and, at `segments = 1`, the
    /// frame header's base quantizer — takes the bare `QualityToCompression` value.
    pub sns_strength: i32,
}

/// Appends libwebp's emitted output chunks into the `Vec<u8>` behind `picture.custom_ptr`. Matches the
/// `WebPWriterFunction` ABI so it can be installed as `picture.writer`.
extern "C" fn collect_writer(
    data: *const u8,
    data_size: usize,
    picture: *const libwebp_sys::WebPPicture,
) -> c_int {
    // SAFETY: `picture.custom_ptr` is the `&mut Vec<u8>` installed in `libwebp_encode_lossy_rgba_config`
    // below; `data` is valid for `data_size` bytes for the duration of this callback.
    unsafe {
        let out = &mut *((*picture).custom_ptr.cast::<Vec<u8>>());
        out.extend_from_slice(slice::from_raw_parts(data, data_size));
    }
    1
}

/// Encodes interleaved RGBA to a lossy WebP via libwebp's **advanced** `WebPEncode` API under an
/// explicit [`LibwebpLossyConfig`], returning the file bytes. Unlike [`libwebp_encode_lossy_rgba`],
/// this forces specific VP8 encoder features so the reverse-direction oracle can pin gamut's decoder
/// against the full surface a production encoder *can* emit. Panics (these are tests) on a bad buffer
/// size or a libwebp error.
#[must_use]
pub fn libwebp_encode_lossy_rgba_config(
    rgba: &[u8],
    width: u32,
    height: u32,
    cfg: &LibwebpLossyConfig,
) -> Vec<u8> {
    let expected = width as usize * height as usize * 4;
    assert_eq!(
        rgba.len(),
        expected,
        "RGBA buffer is not width*height*4 bytes"
    );

    let mut out: Vec<u8> = Vec::new();
    // SAFETY: each libwebp struct is zero-initialised then filled by its `*Init` function before use;
    // the picture borrows `rgba` (via the import copy) and writes through `collect_writer` into `out`
    // for the duration of `WebPEncode` only; every raw pointer below stays valid across the calls.
    unsafe {
        let mut config: libwebp_sys::WebPConfig = std::mem::zeroed();
        assert!(
            libwebp_sys::WebPConfigInit(&mut config) != 0,
            "WebPConfigInit failed (version mismatch?)"
        );
        config.quality = cfg.quality;
        config.filter_type = cfg.filter_type;
        config.segments = cfg.segments;
        config.method = cfg.method;
        config.filter_strength = cfg.filter_strength;
        config.filter_sharpness = cfg.filter_sharpness;
        config.sns_strength = cfg.sns_strength;
        assert!(
            libwebp_sys::WebPValidateConfig(&config) != 0,
            "WebPValidateConfig rejected {cfg:?}"
        );

        let mut pic: libwebp_sys::WebPPicture = std::mem::zeroed();
        assert!(
            libwebp_sys::WebPPictureInit(&mut pic) != 0,
            "WebPPictureInit failed (version mismatch?)"
        );
        pic.width = width as c_int;
        pic.height = height as c_int;
        // Imports into the ARGB buffer (sets use_argb=1); WebPEncode converts ARGB→YUV for lossy.
        assert!(
            libwebp_sys::WebPPictureImportRGBA(&mut pic, rgba.as_ptr(), width as c_int * 4) != 0,
            "WebPPictureImportRGBA failed"
        );
        pic.writer = Some(collect_writer);
        pic.custom_ptr = std::ptr::from_mut(&mut out).cast::<c_void>();

        let ok = libwebp_sys::WebPEncode(&config, &mut pic);
        libwebp_sys::WebPPictureFree(&mut pic);
        assert!(ok != 0, "WebPEncode failed for {cfg:?}");
    }
    out
}

/// Encodes YUV 4:2:0 planes (`y` is `width * height`, `u`/`v` the ceiling-halved size, rows
/// packed) to a lossy WebP under `cfg`, returning the file bytes and the quantizer index libwebp
/// coded each macroblock at, in raster order (`WebPPicture::extra_info` with
/// `extra_info_type = 3`: `dqm_[segment].quant_`). Feeding planes rather than RGB keeps libwebp's
/// own RGB→YUV conversion out of the comparison, so this pins gamut's macroblock analysis and
/// spatial noise shaping per macroblock. Panics (these are tests) on a bad plane size or a
/// libwebp error.
#[must_use]
pub fn libwebp_encode_yuv_mb_quants(
    planes: [&[u8]; 3],
    width: u32,
    height: u32,
    cfg: &LibwebpLossyConfig,
) -> (Vec<u8>, Vec<u8>) {
    let (w, h) = (width as usize, height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    assert_eq!(planes[0].len(), w * h, "Y plane is not width*height bytes");
    assert_eq!(planes[1].len(), cw * ch, "U plane is not the 4:2:0 size");
    assert_eq!(planes[2].len(), cw * ch, "V plane is not the 4:2:0 size");
    let mut mb_quant = vec![0u8; w.div_ceil(16) * h.div_ceil(16)];
    let mut out: Vec<u8> = Vec::new();
    // SAFETY: the config and picture are zero-initialised then `*Init`-filled; with
    // `use_argb = 0` `WebPPictureAlloc` allocates y/u/v planes of `rows * stride` bytes, each
    // filled row by row within those bounds below. `extra_info` points at `mb_quant`, sized to the
    // macroblock grid libwebp writes, and `custom_ptr` at `out`; both outlive `WebPEncode`.
    unsafe {
        let mut config: libwebp_sys::WebPConfig = std::mem::zeroed();
        assert!(
            libwebp_sys::WebPConfigInit(&mut config) != 0,
            "WebPConfigInit failed (version mismatch?)"
        );
        config.quality = cfg.quality;
        config.filter_type = cfg.filter_type;
        config.segments = cfg.segments;
        config.method = cfg.method;
        config.filter_strength = cfg.filter_strength;
        config.filter_sharpness = cfg.filter_sharpness;
        config.sns_strength = cfg.sns_strength;
        assert!(
            libwebp_sys::WebPValidateConfig(&config) != 0,
            "WebPValidateConfig rejected {cfg:?}"
        );

        let mut pic: libwebp_sys::WebPPicture = std::mem::zeroed();
        assert!(
            libwebp_sys::WebPPictureInit(&mut pic) != 0,
            "WebPPictureInit failed (version mismatch?)"
        );
        pic.width = width as c_int;
        pic.height = height as c_int;
        pic.use_argb = 0;
        assert!(
            libwebp_sys::WebPPictureAlloc(&mut pic) != 0,
            "WebPPictureAlloc failed"
        );
        let fill = |dst: *mut u8, stride: c_int, src: &[u8], pw: usize, ph: usize| {
            for row in 0..ph {
                let dst = slice::from_raw_parts_mut(dst.add(row * stride as usize), pw);
                dst.copy_from_slice(&src[row * pw..(row + 1) * pw]);
            }
        };
        fill(pic.y, pic.y_stride, planes[0], w, h);
        fill(pic.u, pic.uv_stride, planes[1], cw, ch);
        fill(pic.v, pic.uv_stride, planes[2], cw, ch);
        pic.extra_info_type = 3;
        pic.extra_info = mb_quant.as_mut_ptr();
        pic.writer = Some(collect_writer);
        pic.custom_ptr = std::ptr::from_mut(&mut out).cast::<c_void>();

        let ok = libwebp_sys::WebPEncode(&config, &mut pic);
        pic.extra_info = std::ptr::null_mut();
        libwebp_sys::WebPPictureFree(&mut pic);
        assert!(ok != 0, "WebPEncode failed for {cfg:?}");
    }
    (out, mb_quant)
}

/// Encodes interleaved RGBA to a lossy WebP via libwebp's advanced `WebPEncode` API at `quality`
/// and `alpha_quality` (both `0..=100`), every other knob at `WebPConfigInit`'s default, returning
/// the file bytes. Below `alpha_quality` 100 libwebp level-reduces the alpha plane with
/// `QuantizeLevels` before coding it losslessly, so the alpha libwebp decodes from this file *is*
/// its quantized plane — the reference gamut-webp's own alpha level quantizer is checked against.
/// Panics (these are tests) on a bad buffer size or a libwebp error.
#[must_use]
pub fn libwebp_encode_lossy_rgba_alpha_quality(
    rgba: &[u8],
    width: u32,
    height: u32,
    quality: f32,
    alpha_quality: i32,
) -> Vec<u8> {
    let expected = width as usize * height as usize * 4;
    assert_eq!(
        rgba.len(),
        expected,
        "RGBA buffer is not width*height*4 bytes"
    );

    let mut out: Vec<u8> = Vec::new();
    // SAFETY: as in `libwebp_encode_lossy_rgba_config`: each struct is zero-initialised then filled
    // by its `*Init` function, and every raw pointer stays valid across the calls.
    unsafe {
        let mut config: libwebp_sys::WebPConfig = std::mem::zeroed();
        assert!(
            libwebp_sys::WebPConfigInit(&mut config) != 0,
            "WebPConfigInit failed (version mismatch?)"
        );
        config.quality = quality;
        config.alpha_quality = alpha_quality;
        assert!(
            libwebp_sys::WebPValidateConfig(&config) != 0,
            "WebPValidateConfig rejected alpha_quality {alpha_quality}"
        );

        let mut pic: libwebp_sys::WebPPicture = std::mem::zeroed();
        assert!(
            libwebp_sys::WebPPictureInit(&mut pic) != 0,
            "WebPPictureInit failed (version mismatch?)"
        );
        pic.width = width as c_int;
        pic.height = height as c_int;
        assert!(
            libwebp_sys::WebPPictureImportRGBA(&mut pic, rgba.as_ptr(), width as c_int * 4) != 0,
            "WebPPictureImportRGBA failed"
        );
        pic.writer = Some(collect_writer);
        pic.custom_ptr = std::ptr::from_mut(&mut out).cast::<c_void>();

        let ok = libwebp_sys::WebPEncode(&config, &mut pic);
        libwebp_sys::WebPPictureFree(&mut pic);
        assert!(
            ok != 0,
            "WebPEncode failed at alpha_quality {alpha_quality}"
        );
    }
    out
}

/// Reads the canvas dimensions of a WebP file with libwebp, or `None` if it is not a valid WebP.
#[must_use]
pub fn libwebp_get_info(webp: &[u8]) -> Option<(u32, u32)> {
    let mut width: c_int = 0;
    let mut height: c_int = 0;
    // SAFETY: `webp` is a valid slice of `webp.len()` bytes; `width`/`height` are out-params.
    let ok =
        unsafe { libwebp_sys::WebPGetInfo(webp.as_ptr(), webp.len(), &mut width, &mut height) };
    if ok == 0 {
        return None;
    }
    Some((width as u32, height as u32))
}

/// Decodes a WebP file with libwebp into interleaved 8-bit RGBA. Panics (these are tests) if libwebp
/// rejects the input.
#[must_use]
pub fn libwebp_decode_rgba(webp: &[u8]) -> DecodedRgba {
    let mut width: c_int = 0;
    let mut height: c_int = 0;
    // SAFETY: `webp` is a valid slice; `width`/`height` are out-params; the returned pointer is a
    // libwebp-allocated RGBA buffer (or null on error).
    let ptr =
        unsafe { libwebp_sys::WebPDecodeRGBA(webp.as_ptr(), webp.len(), &mut width, &mut height) };
    assert!(!ptr.is_null(), "libwebp decode failed");
    let len = width as usize * height as usize * 4;
    // SAFETY: libwebp returned a buffer of `width * height * 4` bytes.
    let rgba = unsafe { slice::from_raw_parts(ptr, len) }.to_vec();
    // SAFETY: `ptr` was allocated by libwebp and must be released with WebPFree.
    unsafe { libwebp_sys::WebPFree(ptr.cast::<c_void>()) };
    DecodedRgba {
        width: width as u32,
        height: height as u32,
        rgba,
    }
}

/// Decodes a WebP file with libwebp into interleaved 8-bit RGBA with fancy upsampling **off**
/// (`dwebp -nofancy`): 4:2:0 chroma is replicated. Panics (these are tests) if libwebp rejects the
/// input.
#[must_use]
pub fn libwebp_decode_rgba_nofancy(webp: &[u8]) -> DecodedRgba {
    decode_rgba_advanced(webp, |options| options.no_fancy_upsampling = 1)
}

/// Decodes a WebP file with libwebp's in-decoder rescaler (`WebPDecoderOptions::use_scaling`, the
/// path libvips' `webpload` `scale` and `dwebp -scale` take) into interleaved 8-bit RGBA of
/// `width`×`height`. A zero side is derived from the other by libwebp's
/// `WebPRescalerGetScaledDimensions` (the source's aspect ratio, rounded up). Panics (these are
/// tests) if libwebp rejects the input or the size.
#[must_use]
pub fn libwebp_decode_rgba_scaled(webp: &[u8], width: u32, height: u32) -> DecodedRgba {
    let width = c_int::try_from(width).expect("scaled width fits a C int");
    let height = c_int::try_from(height).expect("scaled height fits a C int");
    decode_rgba_advanced(webp, |options| {
        options.use_scaling = 1;
        options.scaled_width = width;
        options.scaled_height = height;
    })
}

/// Decodes `webp` to RGBA through libwebp's advanced `WebPDecode` API, after `configure` has set
/// the decoder options it needs. Panics if libwebp rejects the input.
fn decode_rgba_advanced(
    webp: &[u8],
    configure: impl FnOnce(&mut libwebp_sys::WebPDecoderOptions),
) -> DecodedRgba {
    // SAFETY: an all-zero `WebPDecoderConfig` is a valid starting value (plain integers and null
    // pointers); `WebPInitDecoderConfig` then initializes it for this libwebp's ABI.
    let mut config: libwebp_sys::WebPDecoderConfig = unsafe { std::mem::zeroed() };
    assert!(
        unsafe { libwebp_sys::WebPInitDecoderConfig(&mut config) } != 0,
        "libwebp ABI mismatch"
    );
    configure(&mut config.options);
    config.output.colorspace = libwebp_sys::MODE_RGBA;
    // SAFETY: `webp` is a valid slice and `config` was initialized above; on success libwebp owns
    // an internal RGBA buffer described by `config.output`, released below.
    let status = unsafe { libwebp_sys::WebPDecode(webp.as_ptr(), webp.len(), &mut config) };
    assert_eq!(status, libwebp_sys::VP8_STATUS_OK, "libwebp decode failed");
    let (width, height) = (config.output.width as usize, config.output.height as usize);
    // SAFETY: the output colorspace is RGBA, so the union holds the RGBA view.
    let buf = unsafe { config.output.u.RGBA };
    let mut rgba = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        // SAFETY: each of the `height` rows starts `stride` bytes after the last and holds at
        // least `width * 4` bytes.
        let line =
            unsafe { slice::from_raw_parts(buf.rgba.add(row * buf.stride as usize), width * 4) };
        rgba.extend_from_slice(line);
    }
    // SAFETY: releases the internal buffer `WebPDecode` allocated into `config.output`.
    unsafe { libwebp_sys::WebPFreeDecBuffer(&mut config.output) };
    DecodedRgba {
        width: width as u32,
        height: height as u32,
        rgba,
    }
}

pub mod fixtures {
    //! Deterministic, RNG-free RGBA inputs the differential suite feeds both libwebp and gamut. They
    //! carry no libwebp dependency; they live here so the integration tests and gamut-webp's inline
    //! oracle tests draw from one corpus.

    /// Larger canvases that push past the small-block regime (≤255px): VP8 macroblock grids spanning
    /// many rows, and VP8L entropy-image regions plus LZ77 back-references whose distances only exceed
    /// 256 above this size. `(300, 70)` is deliberately not a multiple of libwebp's histogram block
    /// size, so it straddles entropy-image tile boundaries.
    pub const LARGE_DIMENSIONS: &[(u32, u32)] =
        &[(256, 256), (384, 288), (640, 480), (1024, 768), (300, 70)];

    /// Generates a deterministic, fully-opaque RGBA test image with enough structure and variation to
    /// exercise the codec. Alpha is held at 255 so libwebp's default lossless mode (which may rewrite
    /// the RGB of transparent pixels) preserves every channel bit-exactly.
    #[must_use]
    pub fn pattern_rgba(width: u32, height: u32) -> Vec<u8> {
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            for x in 0..width {
                rgba.push(((x * 7 + y * 3) & 0xff) as u8); // R
                rgba.push(((x ^ (y * 5)) & 0xff) as u8); // G
                rgba.push(((x * x + y) & 0xff) as u8); // B
                rgba.push(0xff); // A (opaque)
            }
        }
        rgba
    }

    /// Generates a deterministic, fully-opaque RGBA image with **photographic-like statistics**: smooth
    /// low-frequency gradients and a coarse blob (large correlated regions, the bulk of a real photo)
    /// overlaid with low-amplitude high-frequency detail and a few hard rectangle edges. This drives the
    /// encoder down realistic residual/token/back-reference paths that the purely algebraic
    /// [`pattern_rgba`] never reaches, while staying RNG-free so the corpus is reproducible and
    /// version-controlled. `seed` varies the content. Alpha is held at 255 (see [`pattern_rgba`]).
    #[must_use]
    pub fn photo_like_rgba(width: u32, height: u32, seed: u32) -> Vec<u8> {
        let (w, h) = (i64::from(width).max(1), i64::from(height).max(1));
        // Small integer value-noise: hash (x, y, seed) into a high-frequency byte in `0..=255`.
        let hash = |x: i64, y: i64| -> i64 {
            let mut v = x.wrapping_mul(374_761_393)
                ^ y.wrapping_mul(668_265_263)
                ^ i64::from(seed).wrapping_mul(2_246_822_519);
            v = (v ^ (v >> 13)).wrapping_mul(1_274_126_177);
            (v ^ (v >> 16)) & 0xff
        };
        let clamp = |v: i64| v.clamp(0, 255) as u8;
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..h {
            for x in 0..w {
                // Low-frequency smooth base: per-channel ramps plus a shared diagonal so large regions
                // correlate (what spatial prediction and LZ77 exploit).
                let base_r = x * 200 / w + y * 30 / h;
                let base_g = y * 200 / h + (x + y) * 20 / (w + h);
                let base_b = (x + y) * 160 / (w + h) + 40;
                // Low-amplitude detail (sensor-noise / texture analogue) and a few hard luminance steps
                // (sharp edges exercise B_PRED mode selection and the loop filter).
                let detail = (hash(x, y) - 128) / 12;
                let edge = if (x * 3 / w) % 2 == 0 && (y * 3 / h) % 2 == 0 {
                    40
                } else {
                    0
                };
                rgba.push(clamp(base_r + detail + edge)); // R
                rgba.push(clamp(base_g + detail)); // G
                rgba.push(clamp(base_b - detail + edge)); // B
                rgba.push(0xff); // A (opaque)
            }
        }
        rgba
    }
}

/// The metadata a WebP file carries, as libwebp's **muxer** reads it: the three chunk payloads plus
/// the raw `VP8X` feature-flag word. This is the reference view of the metadata surface — libwebpmux
/// is the library behind `webpmux` and `cwebp -metadata all`.
pub struct LibwebpMetadata {
    /// The `ICCP` chunk payload (ICC colour profile), or `None` if libwebp found no such chunk.
    pub icc: Option<Vec<u8>>,
    /// The `EXIF` chunk payload.
    pub exif: Option<Vec<u8>>,
    /// The `XMP ` chunk payload.
    pub xmp: Option<Vec<u8>>,
    /// libwebp's decoded `VP8X` feature flags (`ICCP_FLAG`, `EXIF_FLAG`, `XMP_FLAG`, `ALPHA_FLAG`).
    pub feature_flags: u32,
}

/// Borrows `bytes` as a libwebp `WebPData` (a pointer/length pair, no ownership transfer).
fn as_webp_data(bytes: &[u8]) -> libwebp_sys::WebPData {
    libwebp_sys::WebPData {
        bytes: bytes.as_ptr(),
        size: bytes.len(),
    }
}

/// Copies the bytes a `WebPData` points at into a `Vec`, without taking ownership.
///
/// # Safety
///
/// `data.bytes` must be valid for `data.size` bytes (or null, which yields an empty `Vec`).
unsafe fn copy_webp_data(data: &libwebp_sys::WebPData) -> Vec<u8> {
    if data.bytes.is_null() || data.size == 0 {
        // A zero-length payload may come back with a null pointer, which `from_raw_parts` forbids.
        return Vec::new();
    }
    // SAFETY: the caller guarantees `bytes` is valid for `size` bytes.
    unsafe { slice::from_raw_parts(data.bytes, data.size) }.to_vec()
}

/// Copies a libwebp-**allocated** `WebPData` out to a `Vec` and releases it.
///
/// # Safety
///
/// `data` must be a `WebPData` libwebp allocated for the caller to free — `WebPMuxAssemble`'s output,
/// not `WebPMuxGetChunk`'s, which returns a reference into the mux that must NOT be freed.
unsafe fn take_webp_data(data: &mut libwebp_sys::WebPData) -> Vec<u8> {
    // SAFETY: delegated to the caller's guarantee on `data`.
    let out = unsafe { copy_webp_data(data) };
    // SAFETY: as above — `WebPDataClear` frees `bytes` (a no-op for null) and re-initialises it.
    unsafe { libwebp_sys::WebPDataClear(data) };
    out
}

/// Rebuilds `webp` through libwebp's muxer with the given metadata chunks attached, returning the
/// assembled file. This is exactly how `cwebp -metadata all` embeds `ICCP`/`EXIF`/`XMP ` — the muxer
/// promotes the file to the extended format, sets the `VP8X` flags, and orders the chunks itself — so
/// the result is the reference fixture for gamut's decode side.
///
/// Panics (these are tests) if libwebp reports an error.
#[must_use]
pub fn libwebp_mux_set_metadata(
    webp: &[u8],
    icc: Option<&[u8]>,
    exif: Option<&[u8]>,
    xmp: Option<&[u8]>,
) -> Vec<u8> {
    // SAFETY: `WebPMuxNew` returns an owned mux deleted below on every path. Each `WebPData` borrows
    // a live slice for the duration of the call and `copy_data = 1` makes libwebp copy the bytes, so
    // no borrow outlives this scope. `assembled` is libwebp-allocated and freed by `take_webp_data`.
    unsafe {
        let mux = libwebp_sys::WebPMuxNew();
        assert!(!mux.is_null(), "WebPMuxNew failed");
        let image = as_webp_data(webp);
        let status = libwebp_sys::WebPMuxSetImage(mux, &image, 1);
        assert_eq!(
            status,
            libwebp_sys::WEBP_MUX_OK,
            "WebPMuxSetImage failed ({status})"
        );
        for (fourcc, payload) in [
            (c"ICCP", icc),
            (c"EXIF", exif),
            // libwebp names the chunk "XMP " with its significant trailing space.
            (c"XMP ", xmp),
        ] {
            let Some(payload) = payload else { continue };
            let data = as_webp_data(payload);
            let status = libwebp_sys::WebPMuxSetChunk(mux, fourcc.as_ptr(), &data, 1);
            assert_eq!(
                status,
                libwebp_sys::WEBP_MUX_OK,
                "WebPMuxSetChunk({fourcc:?}) failed ({status})"
            );
        }
        let mut assembled = libwebp_sys::WebPData {
            bytes: std::ptr::null(),
            size: 0,
        };
        let status = libwebp_sys::WebPMuxAssemble(mux, &mut assembled);
        libwebp_sys::WebPMuxDelete(mux);
        assert_eq!(
            status,
            libwebp_sys::WEBP_MUX_OK,
            "WebPMuxAssemble failed ({status})"
        );
        take_webp_data(&mut assembled)
    }
}

/// Reads a WebP file's metadata chunks and `VP8X` feature flags with libwebp's muxer — the reverse
/// direction of [`libwebp_mux_set_metadata`], used to check that gamut's *encoder* produces chunks
/// and flags the reference implementation agrees with.
///
/// Panics (these are tests) if libwebp cannot parse the file.
#[must_use]
pub fn libwebp_mux_read_metadata(webp: &[u8]) -> LibwebpMetadata {
    // SAFETY: `WebPMuxCreate` parses the borrowed `bitstream` (with `copy_data = 1`, into memory it
    // owns) and returns an owned mux deleted before returning. `WebPMuxGetChunk` fills a `WebPData`
    // *referencing* the mux's own storage — the caller must not free it, so it is only copied out,
    // and the copy happens while the mux is still alive.
    unsafe {
        let bitstream = as_webp_data(webp);
        let mux = libwebp_sys::WebPMuxCreate(&bitstream, 1);
        assert!(!mux.is_null(), "WebPMuxCreate rejected the file");
        let get = |fourcc: &std::ffi::CStr| -> Option<Vec<u8>> {
            let mut data = libwebp_sys::WebPData {
                bytes: std::ptr::null(),
                size: 0,
            };
            match libwebp_sys::WebPMuxGetChunk(mux, fourcc.as_ptr(), &mut data) {
                libwebp_sys::WEBP_MUX_OK => Some(copy_webp_data(&data)),
                libwebp_sys::WEBP_MUX_NOT_FOUND => None,
                status => panic!("WebPMuxGetChunk({fourcc:?}) failed ({status})"),
            }
        };
        let icc = get(c"ICCP");
        let exif = get(c"EXIF");
        let xmp = get(c"XMP ");
        let mut feature_flags: u32 = 0;
        let status = libwebp_sys::WebPMuxGetFeatures(mux, &mut feature_flags);
        libwebp_sys::WebPMuxDelete(mux);
        assert_eq!(
            status,
            libwebp_sys::WEBP_MUX_OK,
            "WebPMuxGetFeatures failed ({status})"
        );
        LibwebpMetadata {
            icc,
            exif,
            xmp,
            feature_flags,
        }
    }
}

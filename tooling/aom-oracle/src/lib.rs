//! Dev-only differential oracle around a vendored, statically-linked **libaom** — the AV1
//! **reference codec** (AOMedia's reference encoder *and* decoder).
//!
//! gamut's AV1 still-image encoder maintains a reconstruction buffer that must equal, sample
//! for sample, what a conformant decoder produces. [`decode_av1`] runs the encoder's raw AV1
//! stream through libaom's reference decoder so the cross-check tests can assert byte-exact
//! equality against the most authoritative implementation — without depending on a system
//! `aom` install.
//!
//! [`encode_still_intra`] and [`encode_still_with`] are the mirror direction: libaom's reference
//! **encoder** produces conformant AV1 still bitstreams for gamut's decoder to decode and check
//! against. `encode_still_with` takes caller-chosen encoder controls (and an explicit tile
//! layout), which is how `gamut-av1`'s `tests/decode_profile0.rs` builds its committed fixtures;
//! [`encode_superres_still_with`] is the same with superres on, for its `restoration` module;
//! `encode_still_intra` is exercised by this crate's own lossless round-trip self-test.
//!
//! The C library is built from the `third_party/aom` git submodule by `build.rs`; see that
//! file for the build wiring. All `unsafe` FFI is confined here behind safe entry points.

#![allow(non_upper_case_globals, non_camel_case_types, non_snake_case)]

use std::ffi::CStr;
use std::os::raw::c_int;
use std::ptr;

mod sys {
    #![allow(dead_code)]
    include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
}

/// A decoded planar picture: one tightly packed `width * height` plane per component, with each
/// sample widened to `u16` (8-bit samples occupy `0..=255`, 10-/12-bit use the wider range).
///
/// For 4:2:0 / 4:2:2 content the chroma planes are subsampled, so `planes[1]` / `planes[2]` are
/// smaller than `planes[0]`; for the 4:4:4 stills gamut emits, all three are `width * height`.
pub struct DecodedPicture {
    /// Luma width in pixels.
    pub width: u32,
    /// Luma height in pixels.
    pub height: u32,
    /// Bits per component (8, 10, or 12).
    pub bit_depth: u8,
    /// `[Y, U, V]` planes, each in raster order with no row padding; samples widened to `u16`.
    pub planes: [Vec<u16>; 3],
}

/// Decodes a single still frame from an AV1 temporal unit with libaom's reference decoder.
///
/// `data` must contain a complete temporal unit (a temporal-delimiter OBU followed by the
/// sequence/frame OBUs, each carrying its own size field). Returns the first decoded picture.
///
/// # Errors
///
/// Returns a message if libaom cannot be initialized, the stream produces no picture, or the
/// decoded picture is not 8/10/12-bit (the bit depths gamut emits).
pub fn decode_av1(data: &[u8]) -> Result<DecodedPicture, String> {
    // SAFETY: the context is a stack value we own for the call; every successful `*_init` is
    // paired with `aom_codec_destroy` before returning on both the ok and err paths, and the
    // `aom_image_t` we read is owned by (and outlives our read within) that context.
    unsafe { decode_inner(data) }
}

unsafe fn decode_inner(data: &[u8]) -> Result<DecodedPicture, String> {
    // SAFETY (whole body): FFI calls into libaom; the context is destroyed before every return.
    unsafe {
        let iface = sys::aom_codec_av1_dx();
        let mut ctx: sys::aom_codec_ctx_t = std::mem::zeroed();
        let r = sys::aomshim_dec_init(&mut ctx, iface);
        if r != sys::AOM_CODEC_OK {
            return Err(format!("aom_codec_dec_init failed: {}", err_str(r)));
        }

        let r = sys::aom_codec_decode(&mut ctx, data.as_ptr(), data.len(), ptr::null_mut());
        let result = if r != sys::AOM_CODEC_OK {
            Err(format!("aom_codec_decode failed: {}", err_str(r)))
        } else {
            let mut iter: sys::aom_codec_iter_t = ptr::null();
            let img = sys::aom_codec_get_frame(&mut ctx, &mut iter);
            if img.is_null() {
                Err("aom produced no picture from the stream".to_string())
            } else {
                extract(&*img)
            }
        };

        sys::aom_codec_destroy(&mut ctx);
        result
    }
}

/// Copies the (up to) three planes out of a decoded libaom picture into owned, unpadded buffers.
unsafe fn extract(img: &sys::aom_image_t) -> Result<DecodedPicture, String> {
    let bpc = img.bit_depth as u8;
    if !matches!(bpc, 8 | 10 | 12) {
        return Err(format!("unexpected bit depth: {bpc} bpc"));
    }
    let w = img.d_w as usize;
    let h = img.d_h as usize;
    // Chroma plane dimensions follow the reported subsampling shifts (0/0 for the 4:4:4 stills
    // gamut emits, 1/1 for 4:2:0, 1/0 for 4:2:2). A null plane (monochrome) yields an empty Vec.
    let cw = w.div_ceil(1usize << img.x_chroma_shift);
    let ch = h.div_ceil(1usize << img.y_chroma_shift);

    // SAFETY: `img` is a live libaom picture; its `planes`/`stride` describe planes of at least
    // the dimensions reported in the image header for its format.
    unsafe {
        let y = copy_plane(img.planes[0], img.stride[0], w, h, bpc);
        let u = copy_plane(img.planes[1], img.stride[1], cw, ch, bpc);
        let v = copy_plane(img.planes[2], img.stride[2], cw, ch, bpc);
        Ok(DecodedPicture {
            width: w as u32,
            height: h as u32,
            bit_depth: bpc,
            planes: [y, u, v],
        })
    }
}

/// Copies a `w`×`h` plane from a strided libaom buffer into a tightly packed `u16` `Vec`. `bpc`
/// is the bit depth: at 8 the source samples are bytes (widened to `u16`); at 10/12 they are
/// native-endian `u16` and `byte_stride` is in bytes. A null base or zero-sized plane yields an
/// empty `Vec`.
unsafe fn copy_plane(base: *const u8, byte_stride: c_int, w: usize, h: usize, bpc: u8) -> Vec<u16> {
    if base.is_null() || w == 0 || h == 0 {
        return Vec::new();
    }
    let byte_stride = byte_stride as isize;
    let mut out = vec![0u16; w * h];
    // SAFETY: caller guarantees `base` addresses `h` rows of at least `w` samples spaced
    // `byte_stride` bytes apart; each read stays within row `row`'s `w` samples and `out` is
    // exactly `w * h` elements.
    unsafe {
        for row in 0..h {
            let row_base = base.offset(byte_stride * row as isize);
            for col in 0..w {
                out[row * w + col] = if bpc == 8 {
                    u16::from(*row_base.add(col))
                } else {
                    *row_base.cast::<u16>().add(col)
                };
            }
        }
    }
    out
}

/// Reference-encodes an 8-bit 4:4:4 still with libaom's all-intra encoder, returning the AV1
/// temporal unit (OBUs, each carrying its own size field — the low-overhead stream a decoder
/// consumes directly).
///
/// The three planes are Y, U, V in raster order, each exactly `width * height` bytes (full
/// resolution — 4:4:4). `qindex` selects the quantizer: `0` requests a bit-exact **lossless**
/// encode (the mode the round-trip self-test relies on); `1..=255` is mapped monotonically onto
/// libaom's constant-quality level (`0..=63`), coarser for higher `qindex`, matching gamut's
/// `base_q_idx` sense.
///
/// This is the reference-encoder half of the oracle; it does not attempt to reproduce gamut's
/// exact bitstream choices.
///
/// # Errors
///
/// Returns a message if the plane lengths are inconsistent with `width * height`, or if libaom
/// fails to configure, initialize, or encode.
pub fn encode_still_intra(
    width: u32,
    height: u32,
    y: &[u8],
    u: &[u8],
    v: &[u8],
    qindex: u8,
) -> Result<Vec<u8>, String> {
    let n = (width as usize)
        .checked_mul(height as usize)
        .ok_or("width * height overflows")?;
    if y.len() != n || u.len() != n || v.len() != n {
        return Err(format!(
            "each plane must be width*height = {n} bytes (got {}, {}, {})",
            y.len(),
            u.len(),
            v.len()
        ));
    }
    if width == 0 || height == 0 {
        return Err("width and height must be non-zero".to_string());
    }
    let rate = if qindex == 0 {
        Rate::Lossless
    } else {
        // Map base_q_idx sense (0..255, coarser as it grows) onto CQ level (0..63).
        Rate::CqLevel((i32::from(qindex) * 63 / 255).clamp(0, 63))
    };
    // SAFETY: every libaom resource acquired below (image, encoder context) is freed before
    // each return path.
    let samples = Samples::Eight([y, u, v]);
    unsafe {
        encode_inner(
            width,
            height,
            samples,
            Layout::Yuv444,
            rate,
            &[],
            None,
            None,
        )
    }
}

/// A libaom encoder control ID (`aome_enc_control_id`, e.g. [`ctrl::AV1E_SET_ENABLE_CDEF`]).
pub type ControlId = sys::aome_enc_control_id;

/// The libaom encoder controls the fixture generators set, re-exported under their C names. Each
/// takes one `int`.
pub mod ctrl {
    pub use crate::sys::{
        AOM_CONTENT_SCREEN, AOM_TUNE_IQ, AOME_SET_CPUUSED, AOME_SET_SHARPNESS, AOME_SET_TUNING,
        AV1E_SET_AQ_MODE, AV1E_SET_CDF_UPDATE_MODE, AV1E_SET_DELTALF_MODE, AV1E_SET_DELTAQ_MODE,
        AV1E_SET_ENABLE_CDEF, AV1E_SET_ENABLE_FILTER_INTRA, AV1E_SET_ENABLE_INTRA_EDGE_FILTER,
        AV1E_SET_ENABLE_INTRABC, AV1E_SET_ENABLE_PALETTE, AV1E_SET_ENABLE_QM,
        AV1E_SET_ENABLE_RESTORATION, AV1E_SET_ENABLE_SUPERRES, AV1E_SET_ENABLE_TX64,
        AV1E_SET_LOOPFILTER_CONTROL, AV1E_SET_LOSSLESS, AV1E_SET_QM_MAX, AV1E_SET_QM_MIN,
        AV1E_SET_REDUCED_TX_TYPE_SET, AV1E_SET_SUPERBLOCK_SIZE, AV1E_SET_TILE_COLUMNS,
        AV1E_SET_TILE_ROWS, AV1E_SET_TUNE_CONTENT,
    };
}

/// An explicit (non-uniform) tile layout: each tile column's width and each tile row's height in
/// superblocks, which libaom codes with `uniform_tile_spacing_flag = 0` (`aom_codec_enc_cfg_t`'s
/// `tile_widths` / `tile_heights`; libaom cycles a list shorter than the frame).
#[derive(Clone, Copy, Debug)]
pub struct ExplicitTiles<'a> {
    /// Tile-column widths in superblocks (`1..=64` entries).
    pub widths: &'a [i32],
    /// Tile-row heights in superblocks (`1..=64` entries).
    pub heights: &'a [i32],
}

/// Reference-encodes an 8-bit still in chroma layout `layout` with libaom's all-intra encoder at
/// constant-quality level `cq_level` (`0..=63`), applying each `(control, value)` of `controls`
/// after libaom's defaults, and returns the AV1 temporal unit. `tiles`, when given, replaces the
/// uniform tile layout (`AV1E_SET_TILE_COLUMNS` / `AV1E_SET_TILE_ROWS`) with explicit sizes.
///
/// `y` is `width * height` bytes; `u` and `v` are each the layout's chroma plane size
/// ([`Layout::chroma_dimensions`]).
///
/// # Errors
///
/// Returns a message if the plane lengths do not match those dimensions, if an explicit tile
/// list is empty or longer than libaom's 64 entries, or if libaom fails to configure,
/// initialize, or encode.
pub fn encode_still_with(
    width: u32,
    height: u32,
    layout: Layout,
    [y, u, v]: [&[u8]; 3],
    cq_level: u8,
    controls: &[(ControlId, i32)],
    tiles: Option<ExplicitTiles<'_>>,
) -> Result<Vec<u8>, String> {
    let samples = Samples::Eight([y, u, v]);
    encode_checked(
        width, height, layout, samples, cq_level, controls, tiles, None,
    )
}

/// [`encode_still_with`] at a deeper sample depth: reference-encodes a `bit_depth`-bit still
/// (10 or 12) from planes of samples in `0..(1 << bit_depth)`, with libaom's high-bitdepth
/// pipeline (`AOM_CODEC_USE_HIGHBITDEPTH`). A 10-bit 4:2:0 still is `seq_profile = 0` (Main),
/// 10-bit 4:4:4 is 1 (High), and every 12-bit still is 2 (Professional).
///
/// # Errors
///
/// As [`encode_still_with`], and a message for a `bit_depth` other than 10 or 12.
#[allow(clippy::too_many_arguments)]
pub fn encode_still16_with(
    width: u32,
    height: u32,
    layout: Layout,
    bit_depth: u8,
    planes: [&[u16]; 3],
    cq_level: u8,
    controls: &[(ControlId, i32)],
    tiles: Option<ExplicitTiles<'_>>,
) -> Result<Vec<u8>, String> {
    if !matches!(bit_depth, 10 | 12) {
        return Err(format!("a deep encode is 10- or 12-bit (got {bit_depth})"));
    }
    let samples = Samples::Deep { bit_depth, planes };
    encode_checked(
        width, height, layout, samples, cq_level, controls, tiles, None,
    )
}

/// [`encode_still_with`] or [`encode_still16_with`] (whichever `samples` names) with superres on
/// (§7.16): libaom codes the frame at about `width * 8 / superres_denom` samples across and
/// signals `SuperresDenom = superres_denom` (`rc_superres_mode = AOM_SUPERRES_FIXED`, with both
/// `rc_superres_denominator` and the key frame's `rc_superres_kf_denominator`). It turns
/// `AV1E_SET_ENABLE_SUPERRES` on after `controls`, which therefore cannot switch it off. Tile
/// widths, in `tiles` or `controls`, count superblocks of the *coded* frame.
///
/// # Errors
///
/// As the function `samples` names, and a message for a `superres_denom` outside `9..=16`, the
/// denominators that scale (`SUPERRES_DENOM_MIN` to its 3-bit maximum).
#[allow(clippy::too_many_arguments)]
pub fn encode_superres_still_with(
    width: u32,
    height: u32,
    layout: Layout,
    samples: Samples<'_>,
    cq_level: u8,
    controls: &[(ControlId, i32)],
    tiles: Option<ExplicitTiles<'_>>,
    superres_denom: u8,
) -> Result<Vec<u8>, String> {
    if let Samples::Deep { bit_depth, .. } = samples
        && !matches!(bit_depth, 10 | 12)
    {
        return Err(format!("a deep encode is 10- or 12-bit (got {bit_depth})"));
    }
    if !(9..=16).contains(&superres_denom) {
        return Err(format!(
            "a superres denominator is 9..=16 (got {superres_denom})"
        ));
    }
    encode_checked(
        width,
        height,
        layout,
        samples,
        cq_level,
        controls,
        tiles,
        Some(superres_denom),
    )
}

/// The planes an encode takes, at their sample depth.
#[derive(Clone, Copy)]
pub enum Samples<'a> {
    /// 8-bit samples.
    Eight([&'a [u8]; 3]),
    /// 10- or 12-bit samples, one `u16` each.
    Deep {
        /// `BitDepth`: 10 or 12.
        bit_depth: u8,
        /// The Y, U and V planes, each sample in `0..(1 << bit_depth)`.
        planes: [&'a [u16]; 3],
    },
}

impl Samples<'_> {
    /// Each plane's sample count.
    fn lens(self) -> [usize; 3] {
        match self {
            Self::Eight(p) => p.map(<[u8]>::len),
            Self::Deep { planes, .. } => planes.map(<[u16]>::len),
        }
    }

    /// `BitDepth`.
    fn bit_depth(self) -> u8 {
        match self {
            Self::Eight(_) => 8,
            Self::Deep { bit_depth, .. } => bit_depth,
        }
    }
}

/// Checks the plane sizes against the frame, then encodes at constant quality.
#[allow(clippy::too_many_arguments)]
fn encode_checked(
    width: u32,
    height: u32,
    layout: Layout,
    samples: Samples<'_>,
    cq_level: u8,
    controls: &[(ControlId, i32)],
    tiles: Option<ExplicitTiles<'_>>,
    superres_denom: Option<u8>,
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("width and height must be non-zero".to_string());
    }
    let luma = width as usize * height as usize;
    let (cw, ch) = layout.chroma_dimensions(width, height);
    let chroma = cw as usize * ch as usize;
    let [y, u, v] = samples.lens();
    if y != luma || u != chroma || v != chroma {
        return Err(format!(
            "planes must be {luma}, {chroma}, {chroma} samples (got {y}, {u}, {v})"
        ));
    }
    let rate = Rate::CqLevel(i32::from(cq_level.min(63)));
    // SAFETY: every libaom resource acquired below (image, encoder context) is freed before
    // each return path.
    unsafe {
        encode_inner(
            width,
            height,
            samples,
            layout,
            rate,
            controls,
            tiles,
            superres_denom,
        )
    }
}

/// The chroma layout an encode takes its planes in, which (with the bit depth) fixes its
/// `seq_profile`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// 4:4:4, `seq_profile = 1` (High).
    Yuv444,
    /// 4:2:0, `seq_profile = 0` (Main).
    Yuv420,
    /// 4:2:2, `seq_profile = 2` (Professional).
    Yuv422,
    /// Luma only (`mono_chrome = 1`), `seq_profile = 0` (Main): the `u` and `v` planes are
    /// empty.
    Monochrome,
}

impl Layout {
    /// The chroma plane size of a `width × height` frame in this layout: `(0, 0)` for
    /// [`Layout::Monochrome`].
    #[must_use]
    pub fn chroma_dimensions(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Self::Yuv444 => (width, height),
            Self::Yuv420 => (width.div_ceil(2), height.div_ceil(2)),
            Self::Yuv422 => (width.div_ceil(2), height),
            Self::Monochrome => (0, 0),
        }
    }

    /// The `seq_profile` a `bit_depth`-bit encode in this layout takes (Annex A): 2 at 12 bits
    /// or 4:2:2, 1 at 4:4:4, otherwise 0.
    fn profile(self, bit_depth: u8) -> u32 {
        match self {
            _ if bit_depth == 12 => 2,
            Self::Yuv422 => 2,
            Self::Yuv444 => 1,
            Self::Yuv420 | Self::Monochrome => 0,
        }
    }
}

/// The rate control an encode runs under.
#[derive(Clone, Copy)]
enum Rate {
    /// `AV1E_SET_LOSSLESS`.
    Lossless,
    /// `AOME_SET_CQ_LEVEL` at this level.
    CqLevel(i32),
}

#[allow(clippy::too_many_arguments)]
unsafe fn encode_inner(
    width: u32,
    height: u32,
    samples: Samples<'_>,
    layout: Layout,
    rate: Rate,
    controls: &[(ControlId, i32)],
    tiles: Option<ExplicitTiles<'_>>,
    superres_denom: Option<u8>,
) -> Result<Vec<u8>, String> {
    let bit_depth = samples.bit_depth();
    let deep = bit_depth > 8;
    // SAFETY (whole body): FFI into libaom; the image and context are freed before every return.
    unsafe {
        let iface = sys::aom_codec_av1_cx();

        let mut cfg: sys::aom_codec_enc_cfg_t = std::mem::zeroed();
        let r = sys::aom_codec_enc_config_default(iface, &mut cfg, sys::AOM_USAGE_ALL_INTRA);
        if r != sys::AOM_CODEC_OK {
            return Err(format!(
                "aom_codec_enc_config_default failed: {}",
                err_str(r)
            ));
        }
        cfg.g_w = width;
        cfg.g_h = height;
        cfg.g_profile = layout.profile(bit_depth);
        cfg.monochrome = u32::from(layout == Layout::Monochrome);
        cfg.g_bit_depth = sys::aom_bit_depth_t::from(bit_depth);
        cfg.g_input_bit_depth = u32::from(bit_depth);
        cfg.g_threads = 1;
        cfg.rc_end_usage = sys::AOM_Q;
        if let Some(t) = tiles {
            let (widths, heights) = (&mut cfg.tile_widths, &mut cfg.tile_heights);
            for (list, slot) in [(t.widths, &mut widths[..]), (t.heights, &mut heights[..])] {
                if list.is_empty() || list.len() > slot.len() {
                    return Err(format!(
                        "an explicit tile list takes 1..={} entries (got {})",
                        slot.len(),
                        list.len()
                    ));
                }
                slot[..list.len()].copy_from_slice(list);
            }
            cfg.tile_width_count = t.widths.len() as c_int;
            cfg.tile_height_count = t.heights.len() as c_int;
        }

        if let Some(denom) = superres_denom {
            cfg.rc_superres_mode = sys::AOM_SUPERRES_FIXED;
            cfg.rc_superres_denominator = u32::from(denom);
            cfg.rc_superres_kf_denominator = u32::from(denom);
        }

        let mut ctx: sys::aom_codec_ctx_t = std::mem::zeroed();
        let flags = if deep {
            sys::aom_codec_flags_t::from(sys::AOM_CODEC_USE_HIGHBITDEPTH)
        } else {
            0
        };
        let r = sys::aomshim_enc_init(&mut ctx, iface, &cfg, flags);
        if r != sys::AOM_CODEC_OK {
            return Err(format!("aom_codec_enc_init failed: {}", err_str(r)));
        }

        // Fastest encode: this is an oracle, not a quality benchmark.
        control(&mut ctx, sys::AOME_SET_CPUUSED, 6);
        match rate {
            Rate::Lossless => control(&mut ctx, sys::AV1E_SET_LOSSLESS, 1),
            Rate::CqLevel(cq) => control(&mut ctx, sys::AOME_SET_CQ_LEVEL, cq),
        }
        for &(id, value) in controls {
            control(&mut ctx, id, value);
        }
        if superres_denom.is_some() {
            control(&mut ctx, sys::AV1E_SET_ENABLE_SUPERRES, 1);
        }

        // A monochrome encode takes a 4:2:0 image whose chroma libaom does not code; it is
        // filled with mid-grey below rather than left uninitialized.
        let fmt = match layout {
            Layout::Yuv444 => sys::AOM_IMG_FMT_I444,
            Layout::Yuv420 | Layout::Monochrome => sys::AOM_IMG_FMT_I420,
            Layout::Yuv422 => sys::AOM_IMG_FMT_I422,
        } | if deep {
            sys::AOM_IMG_FMT_HIGHBITDEPTH
        } else {
            0
        };
        let (cw, ch) = layout.chroma_dimensions(width, height);
        let mut img: sys::aom_image_t = std::mem::zeroed();
        if sys::aom_img_alloc(&mut img, fmt, width, height, 1).is_null() {
            sys::aom_codec_destroy(&mut ctx);
            return Err("aom_img_alloc failed".to_string());
        }
        if layout == Layout::Monochrome {
            let (gw, gh) = Layout::Yuv420.chroma_dimensions(width, height);
            let grey = vec![1u16 << (bit_depth - 1); gw as usize * gh as usize];
            for p in 1..3 {
                if deep {
                    copy_into_plane(img.planes[p].cast(), img.stride[p], &grey, gw, gh);
                } else {
                    let grey: Vec<u8> = grey.iter().map(|&g| g as u8).collect();
                    copy_into_plane(img.planes[p], img.stride[p], &grey, gw, gh);
                }
            }
        }
        let sizes = [(width, height), (cw, ch), (cw, ch)];
        for (p, &(w, h)) in sizes.iter().enumerate() {
            match samples {
                Samples::Eight(planes) => {
                    copy_into_plane(img.planes[p], img.stride[p], planes[p], w, h);
                }
                Samples::Deep { planes, .. } => {
                    copy_into_plane(img.planes[p].cast(), img.stride[p], planes[p], w, h);
                }
            }
        }

        // Encode the frame, then flush by passing a null image; drain packets after each call.
        let mut out = Vec::new();
        let mut encode_err = None;
        for frame in [ptr::addr_of!(img), ptr::null()] {
            let r = sys::aom_codec_encode(&mut ctx, frame, 0, 1, 0);
            if r != sys::AOM_CODEC_OK {
                encode_err = Some(format!("aom_codec_encode failed: {}", err_str(r)));
                break;
            }
            let mut iter: sys::aom_codec_iter_t = ptr::null();
            loop {
                let pkt = sys::aom_codec_get_cx_data(&mut ctx, &mut iter);
                if pkt.is_null() {
                    break;
                }
                if (*pkt).kind == sys::AOM_CODEC_CX_FRAME_PKT {
                    let f = &(*pkt).data.frame;
                    out.extend_from_slice(std::slice::from_raw_parts(f.buf.cast::<u8>(), f.sz));
                }
            }
        }

        sys::aom_img_free(&mut img);
        sys::aom_codec_destroy(&mut ctx);

        match encode_err {
            Some(e) => Err(e),
            None if out.is_empty() => Err("aom produced no compressed data".to_string()),
            None => Ok(out),
        }
    }
}

/// Sets an integer-valued encoder control, ignoring the return code (the IDs used here are all
/// valid for the AV1 encoder; a failure would surface as a downstream encode error).
unsafe fn control(ctx: *mut sys::aom_codec_ctx_t, id: sys::aome_enc_control_id, value: c_int) {
    // SAFETY: `ctx` is a live encoder context; `aom_codec_control` is variadic and these control
    // IDs each take a single `int` argument.
    unsafe {
        sys::aom_codec_control(ctx, id as c_int, value);
    }
}

/// Copies a `w`×`h` plane of `T` samples (`u8`, or `u16` for a high-bitdepth image) into a
/// strided libaom image buffer whose stride is in bytes.
unsafe fn copy_into_plane<T: Copy>(dst: *mut T, byte_stride: c_int, src: &[T], w: u32, h: u32) {
    let (w, h, stride) = (w as usize, h as usize, byte_stride as usize);
    // SAFETY: `dst` addresses `h` rows spaced `stride` bytes apart with room for `w` samples of
    // `T` each (libaom allocated it for a `w`×`h` plane of that sample size, aligned for it);
    // `src` is exactly `w * h` samples.
    unsafe {
        for row in 0..h {
            let line = dst.cast::<u8>().add(row * stride).cast::<T>();
            ptr::copy_nonoverlapping(src[row * w..].as_ptr(), line, w);
        }
    }
}

/// Maps a libaom error code to its human-readable string.
fn err_str(err: sys::aom_codec_err_t) -> String {
    // SAFETY: `aom_codec_err_to_string` maps a code to a static C string and is always safe.
    let p = unsafe { sys::aom_codec_err_to_string(err) };
    if p.is_null() {
        format!("aom error {err}")
    } else {
        // SAFETY: `p` is a non-null static NUL-terminated string owned by libaom.
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

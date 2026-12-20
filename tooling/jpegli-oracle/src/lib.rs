//! Dev-only differential oracle around a vendored, statically-linked **jpegli** (libjxl v0.11.2's
//! `lib/jpegli`, compiled from the `jpegxl-src` 0.11.4 package; see `Cargo.toml` for why that
//! release).
//!
//! gamut-jpeg's XYB colour mode follows jpegli's, and an XYB JPEG is only useful if jpegli's
//! decoder reads it: this crate wraps jpegli's encoder ([`encode`], including the XYB mode `cjpegli
//! --xyb` drives) and decoder ([`decode`]) behind a safe API returning owned buffers, plus the XYB
//! ICC profile libjxl itself generates ([`xyb_icc_profile`]).
//!
//! jpegli reports fatal errors through `longjmp`, so the C++ surface lives behind the
//! `src/shim.cc` bridge, which owns the `setjmp` guard and reports failure through return codes; a
//! malformed input yields an `Err` rather than aborting the process. All `unsafe` FFI is confined
//! to this crate.
//!
//! jpegli, like every libjpeg-API decoder, applies **no colour management**: an XYB stream decodes
//! to its stored scaled-XYB samples with the profile beside them, and turning those into sRGB is a
//! CMS's job (libjxl's own tools hand the pair to skcms/lcms2). The gamut tests do that step with
//! the lcms2 oracle.

use std::os::raw::{c_int, c_uint};

unsafe extern "C" {
    fn oracle_jpegli_free(p: *mut u8);
    fn oracle_jpegli_xyb_icc(out: *mut *mut u8, out_len: *mut usize) -> c_int;
    #[allow(clippy::too_many_arguments)]
    fn oracle_jpegli_encode(
        rgb: *const u8,
        width: c_uint,
        height: c_uint,
        quality: c_int,
        xyb: c_int,
        xyb_full_res: c_int,
        out: *mut *mut u8,
        out_len: *mut usize,
    ) -> c_int;
    fn oracle_jpegli_quality_to_distance(quality: c_int) -> f32;
    #[allow(clippy::too_many_arguments)]
    fn oracle_jpegli_encode_distance(
        samples: *const u8,
        width: c_uint,
        height: c_uint,
        channels: c_int,
        h0: c_int,
        v0: c_int,
        distance: f32,
        aq: c_int,
        std_tables: c_int,
        cicp_transfer: c_int,
        out: *mut *mut u8,
        out_len: *mut usize,
    ) -> c_int;
    fn oracle_jpegli_read_coefficients(
        data: *const u8,
        len: usize,
        num_components: *mut c_int,
        wb: *mut c_uint,
        hb: *mut c_uint,
        coeffs: *mut *mut i16,
        coeffs_len: *mut usize,
    ) -> c_int;
    fn oracle_jpegli_distance_tables(
        space: c_int,
        h0: c_int,
        v0: c_int,
        distance: f32,
        std_tables: c_int,
        cicp_transfer: c_int,
        num_components: *mut c_int,
        tq: *mut c_int,
        tables: *mut u16,
    ) -> c_int;
    #[allow(clippy::too_many_arguments)]
    fn oracle_jpegli_decode(
        data: *const u8,
        len: usize,
        width: *mut c_uint,
        height: *mut c_uint,
        channels: *mut c_uint,
        pixels: *mut *mut u8,
        pixels_len: *mut usize,
        icc: *mut *mut u8,
        icc_len: *mut usize,
    ) -> c_int;
}

/// Copies a shim-allocated buffer into a `Vec` and frees the original.
///
/// # Safety
///
/// `ptr` must be null or a `malloc` allocation of at least `len` bytes that nothing else owns.
unsafe fn take(ptr: *mut u8, len: usize) -> Option<Vec<u8>> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: the caller guarantees `ptr` addresses `len` initialized bytes it owns.
    let v = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
    // SAFETY: `ptr` came from `malloc` in the shim and is released exactly once here.
    unsafe { oracle_jpegli_free(ptr) };
    Some(v)
}

/// The XYB colour mode's channel sampling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XybSampling {
    /// jpegli's default: X and Y at 2x2, B at 1x1 — only B is subsampled, 2:1 both ways.
    SubsampledB,
    /// Every component at 1x1 (4:4:4).
    Full,
}

/// Reference-encoder parameters.
#[derive(Debug, Clone, Copy)]
pub struct EncodeParams {
    /// jpegli quality (1..=100), mapped to a butteraugli distance as `cjpegli -q` maps it.
    pub quality: i32,
    /// `Some` selects jpegli's XYB mode with that sampling; `None` encodes YCbCr 4:4:4.
    pub xyb: Option<XybSampling>,
}

/// Encodes interleaved sRGB `rgb` (`width * height * 3` bytes) with jpegli.
///
/// In XYB mode the stream is what `cjpegli --xyb` writes: libjxl's sRGB → scaled-XYB transform,
/// libjxl's XYB ICC profile embedded, jpegli's three XYB quantization tables, adaptive
/// quantization, optimized Huffman coding and progressive level 2.
///
/// # Errors
///
/// A message when the buffer size does not match the dimensions or jpegli fails.
pub fn encode(
    rgb: &[u8],
    width: u32,
    height: u32,
    params: EncodeParams,
) -> Result<Vec<u8>, String> {
    let expected = width as usize * height as usize * 3;
    if rgb.len() != expected {
        return Err(format!(
            "pixel buffer is {} bytes, expected {expected}",
            rgb.len()
        ));
    }
    let mut out = std::ptr::null_mut();
    let mut out_len = 0usize;
    // SAFETY: `rgb` holds `width * height * 3` bytes (checked above); the out-params are valid.
    let rc = unsafe {
        oracle_jpegli_encode(
            rgb.as_ptr(),
            width,
            height,
            params.quality,
            c_int::from(params.xyb.is_some()),
            c_int::from(params.xyb == Some(XybSampling::Full)),
            &mut out,
            &mut out_len,
        )
    };
    if rc != 0 {
        return Err(format!("jpegli encode failed (code {rc})"));
    }
    // SAFETY: on success the shim hands over a malloc'd buffer of `out_len` bytes.
    unsafe { take(out, out_len) }.ok_or_else(|| "jpegli produced no output".to_owned())
}

/// jpegli's quality → butteraugli distance mapping, `jpegli_quality_to_distance` itself.
#[must_use]
pub fn quality_to_distance(quality: i32) -> f32 {
    // SAFETY: a pure function of its integer argument.
    unsafe { oracle_jpegli_quality_to_distance(quality) }
}

/// The frame a [`distance_tables`] query builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableSpace {
    /// One grayscale component.
    Gray,
    /// YCbCr from RGB input.
    Ycbcr,
    /// jpegli's XYB mode (RGB input under `jpegli_set_xyb_mode`).
    Xyb,
}

/// One frame component's quantization table as jpegli assigns it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComponentTable {
    /// The DQT destination (`Tq`) the component reads.
    pub tq: u8,
    /// The table, natural (row-major) order.
    pub table: [u16; 64],
}

/// The options a [`distance_tables_with`] query sets before `jpegli_set_defaults`, as
/// `EncodeJpeg` (`cjpegli`) sets them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableOptions {
    /// Calls `jpegli_use_standard_quant_tables` (`cjpegli --std_quant`).
    pub standard_tables: bool,
    /// The CICP transfer characteristics code point handed to
    /// `jpegli_set_cicp_transfer_function`; 2 ("unspecified") is jpegli's default, 16 (PQ) and
    /// 18 (HLG) scale the YCbCr tables.
    pub cicp_transfer: u8,
}

impl Default for TableOptions {
    /// jpegli's defaults: its own YCbCr tables, transfer function unspecified.
    fn default() -> Self {
        Self {
            standard_tables: false,
            cicp_transfer: 2,
        }
    }
}

/// The per-component quantization tables `jpegli_set_distance(distance, TRUE)` — what `cjpegli
/// --distance` calls — stores for a `space` frame whose component 0 (and, in XYB mode, component 1)
/// is sampled `h0 × v0` and every other component 1×1, in frame component order, under jpegli's
/// default [`TableOptions`].
///
/// # Errors
///
/// A message when jpegli rejects the configuration.
pub fn distance_tables(
    space: TableSpace,
    sampling: (u8, u8),
    distance: f32,
) -> Result<Vec<ComponentTable>, String> {
    distance_tables_with(space, sampling, distance, TableOptions::default())
}

/// [`distance_tables`] with `options` set first.
///
/// # Errors
///
/// A message when jpegli rejects the configuration.
pub fn distance_tables_with(
    space: TableSpace,
    (h0, v0): (u8, u8),
    distance: f32,
    options: TableOptions,
) -> Result<Vec<ComponentTable>, String> {
    let code = match space {
        TableSpace::Gray => 0,
        TableSpace::Ycbcr => 1,
        TableSpace::Xyb => 2,
    };
    let mut n: c_int = 0;
    let mut tq = [0 as c_int; 3];
    let mut tables = [0u16; 3 * 64];
    // SAFETY: `tq` holds three entries and `tables` three 64-entry tables, the most the shim writes.
    let rc = unsafe {
        oracle_jpegli_distance_tables(
            code,
            c_int::from(h0),
            c_int::from(v0),
            distance,
            c_int::from(options.standard_tables),
            c_int::from(options.cicp_transfer),
            &mut n,
            tq.as_mut_ptr(),
            tables.as_mut_ptr(),
        )
    };
    if rc != 0 {
        return Err(format!("jpegli rejected the table query (code {rc})"));
    }
    Ok((0..n.clamp(0, 3) as usize)
        .map(|c| {
            let mut table = [0u16; 64];
            table.copy_from_slice(&tables[c * 64..c * 64 + 64]);
            ComponentTable {
                tq: tq[c] as u8,
                table,
            }
        })
        .collect())
}

/// A JPEG decoded by jpegli.
#[derive(Debug, Clone)]
pub struct DecodedImage {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Samples per pixel (1 = grayscale, 3 = RGB or stored XYB, 4 = CMYK).
    pub channels: u32,
    /// Interleaved samples, tightly packed.
    pub pixels: Vec<u8>,
    /// The embedded ICC profile, reassembled from its APP2 chunks.
    pub icc: Option<Vec<u8>>,
}

/// Decodes `data` with jpegli's default settings (fancy upsampling, its own IDCT). No colour
/// management is applied; see the crate docs.
///
/// # Errors
///
/// A message when jpegli rejects the stream.
pub fn decode(data: &[u8]) -> Result<DecodedImage, String> {
    let (mut w, mut h, mut ch) = (0, 0, 0);
    let (mut px, mut px_len) = (std::ptr::null_mut(), 0usize);
    let (mut icc, mut icc_len) = (std::ptr::null_mut(), 0usize);
    // SAFETY: `data` is a valid slice; every out-param points to a live local.
    let rc = unsafe {
        oracle_jpegli_decode(
            data.as_ptr(),
            data.len(),
            &mut w,
            &mut h,
            &mut ch,
            &mut px,
            &mut px_len,
            &mut icc,
            &mut icc_len,
        )
    };
    if rc != 0 {
        return Err(format!("jpegli decode failed (code {rc})"));
    }
    // SAFETY: on success both buffers (the profile may be null) are the shim's malloc'd output.
    let pixels = unsafe { take(px, px_len) }.unwrap_or_default();
    // SAFETY: as above.
    let icc = unsafe { take(icc, icc_len) };
    Ok(DecodedImage {
        width: w,
        height: h,
        channels: ch,
        pixels,
        icc,
    })
}

/// The source a [`encode_distance`] call codes.
#[derive(Debug, Clone, Copy)]
pub enum DistanceSource<'a> {
    /// One grayscale sample per pixel.
    Gray(&'a [u8]),
    /// Interleaved sRGB, converted to YCbCr by jpegli.
    Rgb(&'a [u8]),
}

/// Encodes a `width × height` source the way `cjpegli --distance` codes its coefficients:
/// `jpegli_set_distance(distance, TRUE)`, component 0 sampled `luma` (`(h, v)`) and every other
/// component 1×1, jpegli's adaptive quantization on or off, `options` set before
/// `jpegli_set_defaults`, a sequential stream.
///
/// # Errors
///
/// A message when the buffer size does not match the dimensions or jpegli fails.
pub fn encode_distance(
    source: DistanceSource<'_>,
    (width, height): (u32, u32),
    (h0, v0): (u8, u8),
    distance: f32,
    adaptive_quantization: bool,
    options: TableOptions,
) -> Result<Vec<u8>, String> {
    let (samples, channels) = match source {
        DistanceSource::Gray(s) => (s, 1),
        DistanceSource::Rgb(s) => (s, 3),
    };
    let expected = width as usize * height as usize * channels;
    if samples.len() != expected {
        return Err(format!(
            "sample buffer is {} bytes, expected {expected}",
            samples.len()
        ));
    }
    let mut out = std::ptr::null_mut();
    let mut out_len = 0usize;
    // SAFETY: `samples` holds `width * height * channels` bytes (checked above); the out-params
    // are valid.
    let rc = unsafe {
        oracle_jpegli_encode_distance(
            samples.as_ptr(),
            width,
            height,
            channels as c_int,
            c_int::from(h0),
            c_int::from(v0),
            distance,
            c_int::from(adaptive_quantization),
            c_int::from(options.standard_tables),
            c_int::from(options.cicp_transfer),
            &mut out,
            &mut out_len,
        )
    };
    if rc != 0 {
        return Err(format!("jpegli encode failed (code {rc})"));
    }
    // SAFETY: on success the shim hands over a malloc'd buffer of `out_len` bytes.
    unsafe { take(out, out_len) }.ok_or_else(|| "jpegli produced no output".to_owned())
}

/// One component's quantized DCT coefficients, as `jpegli_read_coefficients` reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentCoefficients {
    /// Blocks per row (`width_in_blocks`: the blocks the image covers, no MCU padding).
    pub width_in_blocks: u32,
    /// Block rows (`height_in_blocks`).
    pub height_in_blocks: u32,
    /// The blocks, row-major, each block's 64 coefficients in natural order.
    pub blocks: Vec<[i16; 64]>,
}

/// Reads the quantized DCT coefficients of every component (at most three) of `data` with
/// jpegli's `jpegli_read_coefficients`.
///
/// # Errors
///
/// A message when jpegli rejects the stream.
pub fn read_coefficients(data: &[u8]) -> Result<Vec<ComponentCoefficients>, String> {
    let mut n: c_int = 0;
    let (mut wb, mut hb) = ([0 as c_uint; 3], [0 as c_uint; 3]);
    let (mut ptr, mut len) = (std::ptr::null_mut::<i16>(), 0usize);
    // SAFETY: `data` is a valid slice; `wb`/`hb` hold three entries, the most the shim writes;
    // every other out-param points to a live local.
    let rc = unsafe {
        oracle_jpegli_read_coefficients(
            data.as_ptr(),
            data.len(),
            &mut n,
            wb.as_mut_ptr(),
            hb.as_mut_ptr(),
            &mut ptr,
            &mut len,
        )
    };
    if rc != 0 {
        return Err(format!("jpegli coefficient read failed (code {rc})"));
    }
    // SAFETY: on success `ptr` is a malloc'd buffer of `len` coefficients the shim hands over.
    let all = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
    // SAFETY: released exactly once; the shim's free takes any malloc'd pointer.
    unsafe { oracle_jpegli_free(ptr.cast()) };
    let mut rest = all.as_slice();
    Ok((0..n.clamp(0, 3) as usize)
        .map(|c| {
            let count = (wb[c] * hb[c]) as usize;
            let (mine, tail) = rest.split_at(count * 64);
            rest = tail;
            ComponentCoefficients {
                width_in_blocks: wb[c],
                height_in_blocks: hb[c],
                blocks: mine.as_chunks::<64>().0.to_vec(),
            }
        })
        .collect())
}

/// The ICC profile libjxl generates for the scaled-XYB encoding — the bytes `cjpegli --xyb` embeds.
#[must_use]
pub fn xyb_icc_profile() -> Vec<u8> {
    let mut out = std::ptr::null_mut();
    let mut len = 0usize;
    // SAFETY: both out-params point to live locals.
    let rc = unsafe { oracle_jpegli_xyb_icc(&mut out, &mut len) };
    assert_eq!(rc, 0, "libjxl failed to create its XYB profile");
    // SAFETY: on success the shim hands over a malloc'd buffer of `len` bytes.
    unsafe { take(out, len) }.expect("profile buffer")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xyb_stream_carries_libjxls_profile_and_decodes_to_its_geometry() {
        let (w, h) = (19u32, 13u32);
        let rgb: Vec<u8> = (0..w * h * 3).map(|i| (i * 7 % 256) as u8).collect();
        for sampling in [XybSampling::SubsampledB, XybSampling::Full] {
            let jpeg = encode(
                &rgb,
                w,
                h,
                EncodeParams {
                    quality: 90,
                    xyb: Some(sampling),
                },
            )
            .unwrap();
            let decoded = decode(&jpeg).unwrap();
            assert_eq!((decoded.width, decoded.height, decoded.channels), (w, h, 3));
            assert_eq!(decoded.icc, Some(xyb_icc_profile()));
        }
    }

    #[test]
    fn distance_tables_follow_jpeglis_component_assignment() {
        // `jpegli_set_distance` gives Cr its own table (destination 2) and XYB one table per
        // channel; grayscale has one component on destination 0.
        let tq = |space, sampling| -> Vec<u8> {
            distance_tables(space, sampling, 1.0)
                .unwrap()
                .iter()
                .map(|c| c.tq)
                .collect()
        };
        assert_eq!(tq(TableSpace::Gray, (1, 1)), [0]);
        assert_eq!(tq(TableSpace::Ycbcr, (2, 2)), [0, 1, 2]);
        assert_eq!(tq(TableSpace::Xyb, (2, 2)), [0, 1, 2]);
        // At distance 0 every entry rounds to the floor of 1; quality 100 maps to distance 0.01.
        let zero = distance_tables(TableSpace::Ycbcr, (1, 1), 0.0).unwrap();
        assert!(zero.iter().all(|c| c.table == [1; 64]));
        assert_eq!(quality_to_distance(100), 0.01);
        assert_eq!(quality_to_distance(90), 0.1 + 10.0 * 0.09);
    }

    #[test]
    fn table_options_reach_jpeglis_table_construction() {
        let query = |standard_tables, cicp_transfer| {
            let options = TableOptions {
                standard_tables,
                cicp_transfer,
            };
            distance_tables_with(TableSpace::Ycbcr, (1, 1), 1.0, options).unwrap()
        };
        let default = query(false, 2);
        assert_eq!(
            default,
            distance_tables(TableSpace::Ycbcr, (1, 1), 1.0).unwrap()
        );
        // Standard tables share one chroma table (Cb and Cr on destination 1), and its luma
        // table is Annex K's scaled by 0.01 · DistanceToLinearQuality(1) = 0.2: 16 → 3.
        let std = query(true, 2);
        assert_eq!(std.iter().map(|c| c.tq).collect::<Vec<_>>(), [0, 1, 1]);
        assert_eq!(std[0].table[0], 3);
        // PQ (16) and HLG (18) shrink the YCbCr tables; another code point does not.
        let sum = |tables: &[ComponentTable]| -> u32 {
            tables.iter().flat_map(|c| c.table).map(u32::from).sum()
        };
        assert!(sum(&query(false, 16)) < sum(&query(false, 18)));
        assert!(sum(&query(false, 18)) < sum(&default));
        assert_eq!(query(false, 13), default);
    }

    #[test]
    fn distance_encode_reads_back_each_components_own_block_grid() {
        let (w, h) = (37u32, 29u32);
        let rgb: Vec<u8> = (0..w * h * 3).map(|i| (i * 7 % 256) as u8).collect();
        let options = TableOptions::default();
        let encode = |aq| {
            let jpeg = encode_distance(DistanceSource::Rgb(&rgb), (w, h), (2, 2), 2.0, aq, options)
                .unwrap();
            read_coefficients(&jpeg).unwrap()
        };
        let plain = encode(false);
        // 4:2:0: luma covers ceil(37/8) × ceil(29/8) blocks, chroma ceil(19/8) × ceil(15/8).
        let grids: Vec<_> = plain
            .iter()
            .map(|c| (c.width_in_blocks, c.height_in_blocks, c.blocks.len()))
            .collect();
        assert_eq!(grids, [(5, 4, 20), (3, 2, 6), (3, 2, 6)]);
        // Adaptive quantization moves coefficients without moving the grid.
        assert_ne!(encode(true), plain);
        let gray = vec![128u8; (w * h) as usize];
        let flat = encode_distance(
            DistanceSource::Gray(&gray),
            (w, h),
            (1, 1),
            1.0,
            true,
            options,
        )
        .unwrap();
        let flat = read_coefficients(&flat).unwrap();
        assert_eq!(flat.len(), 1);
        assert!(flat[0].blocks.iter().all(|b| *b == [0; 64]));
        assert!(read_coefficients(&[0xFF, 0xD8, 0xFF]).is_err());
        assert!(
            encode_distance(
                DistanceSource::Rgb(&rgb[1..]),
                (w, h),
                (1, 1),
                1.0,
                true,
                options
            )
            .is_err()
        );
    }

    #[test]
    fn malformed_input_is_an_error() {
        assert!(decode(&[0xFF, 0xD8, 0xFF]).is_err());
        assert!(
            encode(
                &[0; 5],
                2,
                2,
                EncodeParams {
                    quality: 90,
                    xyb: None
                }
            )
            .is_err()
        );
    }
}

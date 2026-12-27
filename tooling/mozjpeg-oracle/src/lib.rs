//! Dev-only oracle around a vendored, statically-linked **mozjpeg** (v4.1.5): the encoder `cjpeg`
//! drives ([`encode`]), at its defaults and at each of its `-tune-*` settings.
//!
//! It exists to be measured against, not to check conformance: `libjpeg-oracle` stays gamut-jpeg's
//! conformance oracle, and the two must never share a binary (see `Cargo.toml`). So this crate also
//! carries the three operations such a measurement needs beside the encoder: a libjpeg [`decode`],
//! mozjpeg's [`quant_tables`], and [`transcode`], which recodes a stream's coefficients in a given
//! scan script.
//!
//! All `unsafe` FFI is confined to this crate; libjpeg's `longjmp` errors end in `src/shim.c`.

use std::os::raw::{c_int, c_uint, c_void};

unsafe extern "C" {
    fn oracle_mozjpeg_free(p: *mut c_void);
    #[allow(clippy::too_many_arguments)]
    fn oracle_mozjpeg_encode(
        rgb: *const u8,
        width: c_uint,
        height: c_uint,
        quality: c_int,
        tuning: c_int,
        h0: c_int,
        v0: c_int,
        out: *mut *mut u8,
        out_len: *mut usize,
    ) -> c_int;
    fn oracle_mozjpeg_quant_tables(quality: c_int, tuning: c_int, tables: *mut u16) -> c_int;
    fn oracle_mozjpeg_transcode(
        data: *const u8,
        len: usize,
        scans: *const c_int,
        num_scans: c_int,
        out: *mut *mut u8,
        out_len: *mut usize,
    ) -> c_int;
    fn oracle_mozjpeg_decode(
        data: *const u8,
        len: usize,
        width: *mut c_uint,
        height: *mut c_uint,
        pixels: *mut *mut u8,
        pixels_len: *mut usize,
    ) -> c_int;
}

/// Copies a shim-allocated buffer into a `Vec` and frees the original.
///
/// # Safety
///
/// `ptr` must be a `malloc` allocation of at least `len` bytes that nothing else owns.
unsafe fn take(ptr: *mut u8, len: usize) -> Vec<u8> {
    // SAFETY: the caller hands over `len` readable bytes.
    let copy = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
    // SAFETY: released exactly once.
    unsafe { oracle_mozjpeg_free(ptr.cast()) };
    copy
}

/// The metric mozjpeg's trellis and base quantization table are tuned for: `cjpeg`'s `-tune-*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum Tuning {
    /// `-tune-hvs-psnr`, `cjpeg`'s default.
    HvsPsnr = 0,
    /// `-tune-ms-ssim`.
    MsSsim = 1,
    /// `-tune-ssim`.
    Ssim = 2,
    /// `-tune-psnr`.
    Psnr = 3,
}

/// Encodes interleaved sRGB `rgb` as `cjpeg -quality QUALITY -tune-TUNING` does, luma sampled
/// `luma` (`(h, v)`) and chroma 1x1. `cjpeg`'s own default sampling depends on the quality, so it is
/// always given here.
///
/// # Errors
///
/// A message when the buffer size does not match the dimensions or mozjpeg fails.
pub fn encode(
    rgb: &[u8],
    (width, height): (u32, u32),
    luma: (u8, u8),
    quality: u8,
    tuning: Tuning,
) -> Result<Vec<u8>, String> {
    let expected = width as usize * height as usize * 3;
    if rgb.len() != expected {
        return Err(format!(
            "pixel buffer is {} bytes, expected {expected}",
            rgb.len()
        ));
    }
    let (mut out, mut out_len) = (std::ptr::null_mut(), 0usize);
    // SAFETY: `rgb` holds `width * height * 3` bytes (checked above); the out-params are valid.
    let rc = unsafe {
        oracle_mozjpeg_encode(
            rgb.as_ptr(),
            width,
            height,
            quality.into(),
            tuning as c_int,
            luma.0.into(),
            luma.1.into(),
            &mut out,
            &mut out_len,
        )
    };
    if rc != 0 {
        return Err(format!("mozjpeg encode failed (code {rc})"));
    }
    // SAFETY: on success the shim hands over a malloc'd buffer of `out_len` bytes.
    Ok(unsafe { take(out, out_len) })
}

/// The luma and chroma quantization tables [`encode`] writes, natural (row-major) order.
#[must_use]
pub fn quant_tables(quality: u8, tuning: Tuning) -> [[u16; 64]; 2] {
    let mut tables = [[0u16; 64]; 2];
    // SAFETY: `tables` holds the 128 entries the shim writes.
    let rc = unsafe {
        oracle_mozjpeg_quant_tables(
            quality.into(),
            tuning as c_int,
            tables.as_flattened_mut().as_mut_ptr(),
        )
    };
    assert_eq!(rc, 0, "mozjpeg failed to build its quantization tables");
    tables
}

/// One scan of a progressive script (T.81 §G.1.1.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    /// The frame indices of the components it codes, one to four.
    pub components: Vec<u8>,
    /// First coefficient of the band, zig-zag order (`Ss`).
    pub start: u8,
    /// Last coefficient of the band (`Se`).
    pub end: u8,
    /// Successive-approximation bit position high (`Ah`): 0 for a first pass.
    pub high: u8,
    /// Successive-approximation bit position low (`Al`).
    pub low: u8,
}

/// Rewrites `data` as a progressive stream of exactly `scans`, each with its own fitted Huffman
/// table. The quantized coefficients, and so the decoded pixels, are unchanged.
///
/// # Errors
///
/// A message when libjpeg rejects the stream or the script.
pub fn transcode(data: &[u8], scans: &[Scan]) -> Result<Vec<u8>, String> {
    let mut flat: Vec<c_int> = Vec::with_capacity(scans.len() * 9);
    for scan in scans {
        if scan.components.len() > 4 {
            return Err("a scan codes at most four components".to_owned());
        }
        flat.push(scan.components.len() as c_int);
        flat.extend((0..4).map(|i| scan.components.get(i).map_or(0, |&c| c_int::from(c))));
        flat.extend([scan.start, scan.end, scan.high, scan.low].map(c_int::from));
    }
    let (mut out, mut out_len) = (std::ptr::null_mut(), 0usize);
    // SAFETY: `flat` holds nine ints per scan; `data` is a valid slice; the out-params are valid.
    let rc = unsafe {
        oracle_mozjpeg_transcode(
            data.as_ptr(),
            data.len(),
            flat.as_ptr(),
            scans.len() as c_int,
            &mut out,
            &mut out_len,
        )
    };
    if rc != 0 {
        return Err(format!("mozjpeg transcode failed (code {rc})"));
    }
    // SAFETY: on success the shim hands over a malloc'd buffer of `out_len` bytes.
    Ok(unsafe { take(out, out_len) })
}

/// Decodes `data` to `(width, height, interleaved RGB)` with libjpeg's defaults, the accurate
/// integer IDCT and fancy upsampling. No colour management is applied.
///
/// # Errors
///
/// A message when libjpeg rejects the stream.
pub fn decode(data: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let (mut width, mut height) = (0, 0);
    let (mut pixels, mut len) = (std::ptr::null_mut(), 0usize);
    // SAFETY: `data` is a valid slice; every out-param points to a live local.
    let rc = unsafe {
        oracle_mozjpeg_decode(
            data.as_ptr(),
            data.len(),
            &mut width,
            &mut height,
            &mut pixels,
            &mut len,
        )
    };
    if rc != 0 {
        return Err(format!("mozjpeg decode failed (code {rc})"));
    }
    // SAFETY: on success the shim hands over a malloc'd buffer of `len` bytes.
    Ok((width, height, unsafe { take(pixels, len) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (64, 48);

    fn image() -> Vec<u8> {
        (0..SIZE.0 * SIZE.1)
            .flat_map(|i| {
                let (x, y) = (i % SIZE.0, i / SIZE.0);
                [(x * 4) as u8, (y * 5) as u8, ((x * y) % 251) as u8]
            })
            .collect()
    }

    /// The marker codes of `jpeg`'s segments up to the last scan header.
    fn markers(jpeg: &[u8]) -> Vec<u8> {
        jpeg.windows(2)
            .filter(|w| w[0] == 0xFF && !matches!(w[1], 0x00 | 0xFF))
            .map(|w| w[1])
            .collect()
    }

    #[test]
    fn encodes_a_progressive_stream_near_the_source() {
        let rgb = image();
        let jpeg = encode(&rgb, SIZE, (1, 1), 90, Tuning::HvsPsnr).unwrap();
        assert!(markers(&jpeg).contains(&0xC2), "cjpeg defaults to SOF2");
        let (w, h, shown) = decode(&jpeg).unwrap();
        assert_eq!((w, h), SIZE);
        let error: u64 = rgb
            .iter()
            .zip(&shown)
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        assert!(error / (rgb.len() as u64) < 8, "mean error {error}");
    }

    #[test]
    fn the_base_table_follows_the_tuning() {
        // jcparam.c: base table 1 is flat, 16 everywhere, and quality 50 leaves a table unscaled.
        let flat = quant_tables(50, Tuning::Psnr);
        assert_eq!(flat, [[16; 64]; 2]);
        assert_eq!(flat, quant_tables(50, Tuning::Ssim));
        let robidoux = quant_tables(50, Tuning::HvsPsnr);
        assert_ne!(robidoux, flat);
        assert_eq!(robidoux, quant_tables(50, Tuning::MsSsim));
    }

    #[test]
    fn the_tunings_code_different_streams() {
        let rgb = image();
        let sizes = [Tuning::HvsPsnr, Tuning::MsSsim, Tuning::Ssim, Tuning::Psnr]
            .map(|t| encode(&rgb, SIZE, (2, 2), 60, t).unwrap());
        for (i, a) in sizes.iter().enumerate() {
            assert!(sizes[..i].iter().all(|b| a != b), "tuning {i} repeats one");
        }
    }

    #[test]
    fn transcoding_keeps_the_pixels_and_writes_the_script() {
        let jpeg = encode(&image(), SIZE, (2, 2), 70, Tuning::HvsPsnr).unwrap();
        let mut scans = vec![Scan {
            components: vec![0, 1, 2],
            start: 0,
            end: 0,
            high: 0,
            low: 0,
        }];
        scans.extend((0..3).map(|c| Scan {
            components: vec![c],
            start: 1,
            end: 63,
            high: 0,
            low: 0,
        }));
        let recoded = transcode(&jpeg, &scans).unwrap();
        assert_eq!(markers(&recoded).iter().filter(|&&m| m == 0xDA).count(), 4);
        assert_eq!(decode(&recoded).unwrap(), decode(&jpeg).unwrap());
    }

    #[test]
    fn bad_input_is_an_error() {
        assert!(decode(&[0xFF, 0xD8, 0xFF]).is_err());
        assert!(encode(&[0; 5], (2, 2), (1, 1), 90, Tuning::Psnr).is_err());
        let jpeg = encode(&image(), SIZE, (1, 1), 70, Tuning::Psnr).unwrap();
        // DC and AC may not share a progressive scan.
        let scan = Scan {
            components: vec![0],
            start: 0,
            end: 5,
            high: 0,
            low: 0,
        };
        assert!(transcode(&jpeg, &[scan]).is_err());
    }
}

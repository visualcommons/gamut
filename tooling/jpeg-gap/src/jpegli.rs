//! `cjpegli`'s YCbCr encode through `src/jpegli_shim.c`, which says why `jpegli-oracle` alone does
//! not cover it.

use std::ffi::{c_int, c_uint, c_void};

// Named so the crate, whose archive the shim's symbols resolve from, is linked.
use jpegli_oracle as _;

unsafe extern "C" {
    #[allow(clippy::too_many_arguments)]
    fn jpeg_gap_cjpegli(
        rgb: *const u8,
        width: c_uint,
        height: c_uint,
        quality: c_int,
        std_quant: c_int,
        h0: c_int,
        v0: c_int,
        out: *mut *mut u8,
        out_len: *mut usize,
    ) -> c_int;
    fn jpeg_gap_free(p: *mut c_void);
}

/// Codes interleaved sRGB `rgb` as `cjpegli -q QUALITY` (`--std_quant` with `standard_tables`) does,
/// luma sampled `luma` (`(h, v)`) and chroma 1x1.
pub fn encode(
    rgb: &[u8],
    (width, height): (u32, u32),
    luma: (u8, u8),
    quality: u8,
    standard_tables: bool,
) -> Vec<u8> {
    assert_eq!(rgb.len(), width as usize * height as usize * 3);
    let (mut out, mut len) = (std::ptr::null_mut(), 0usize);
    // SAFETY: `rgb` holds `width * height * 3` bytes (checked above); the out-params are valid.
    let rc = unsafe {
        jpeg_gap_cjpegli(
            rgb.as_ptr(),
            width,
            height,
            quality.into(),
            standard_tables.into(),
            luma.0.into(),
            luma.1.into(),
            &mut out,
            &mut len,
        )
    };
    assert_eq!(rc, 0, "jpegli failed");
    // SAFETY: on success `out` is a malloc'd buffer of `len` bytes that the shim hands over.
    let jpeg = unsafe { std::slice::from_raw_parts(out, len) }.to_vec();
    // SAFETY: released exactly once.
    unsafe { jpeg_gap_free(out.cast()) };
    jpeg
}

#[cfg(test)]
mod tests {
    use jpegli_oracle::EncodeParams;

    use super::*;

    #[test]
    fn it_writes_the_stream_jpegli_oracle_writes_where_that_has_one() {
        let size = (40u32, 24u32);
        let rgb: Vec<u8> = (0..size.0 * size.1 * 3)
            .map(|i| (i * 7 % 256) as u8)
            .collect();
        for quality in [20, 80, 95] {
            let params = EncodeParams {
                quality: quality.into(),
                xyb: None,
            };
            let expected = jpegli_oracle::encode(&rgb, size.0, size.1, params).unwrap();
            assert_eq!(encode(&rgb, size, (1, 1), quality, false), expected);
            assert_ne!(encode(&rgb, size, (1, 1), quality, true), expected);
        }
    }
}

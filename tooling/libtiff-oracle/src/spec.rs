//! A layout-driven writer and reader: every strip, tile, plane and codec option gamut's TIFF
//! support for JPEG, Group 3, `PlanarConfiguration = 2` and 4-bit grey needs, stated in one
//! [`Spec`] rather than in one function per combination.

use std::ffi::CString;
use std::os::raw::{c_int, c_void};

use crate::{c_path, sys};

/// How a file's samples are coded, laid out and tagged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    /// `ImageWidth`.
    pub width: u32,
    /// `ImageLength`.
    pub height: u32,
    /// `SamplesPerPixel`.
    pub spp: u16,
    /// `BitsPerSample`: 1 or 4 (one sample per pixel only), 8 or 16.
    pub bits: u16,
    /// `PhotometricInterpretation` as stored.
    pub photometric: u16,
    /// The scheme.
    pub codec: Codec,
    /// `Predictor`, written unless 1.
    pub predictor: u16,
    /// `PlanarConfiguration = 2`.
    pub separate: bool,
    /// Tile size; `None` writes strips.
    pub tile: Option<(u32, u32)>,
    /// `RowsPerStrip`; `None` takes libtiff's default.
    pub rows_per_strip: Option<u32>,
}

/// The scheme of a [`Spec`], with the options that belong to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// A scheme without options.
    Plain(crate::Compression),
    /// CCITT T.4 with the raw `T4Options` (bit 0 two-dimensional, bit 2 byte-aligned EOLs).
    Group3 {
        /// `T4Options`.
        options: u32,
    },
    /// New-style JPEG. For a YCbCr photometric the samples are handed over, and read back, as RGB
    /// (`JPEGCOLORMODE_RGB`).
    Jpeg {
        /// The IJG quality, 1 to 100.
        quality: u8,
        /// `YCbCrSubSampling`, applied to a YCbCr photometric.
        subsampling: (u16, u16),
        /// Whether the tables go into `JPEGTables` or into every strip or tile.
        shared_tables: bool,
    },
}

impl Spec {
    /// An uncompressed, chunky, single-default-strips layout.
    pub fn new(width: u32, height: u32, spp: u16, bits: u16, photometric: u16) -> Self {
        Self {
            width,
            height,
            spp,
            bits,
            photometric,
            codec: Codec::Plain(crate::Compression::None),
            predictor: 1,
            separate: false,
            tile: None,
            rows_per_strip: None,
        }
    }

    /// Bytes of one packed row of `columns` pixels of `spp` samples.
    fn row_bytes(&self, columns: u32, spp: u16) -> usize {
        (columns as usize * usize::from(spp) * usize::from(self.bits)).div_ceil(8)
    }
}

/// Samples read back by [`read`]: interleaved, rows packed to whole bytes, 16-bit samples in host
/// order, whatever the file's plane, strip or tile layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Samples {
    /// `ImageWidth`.
    pub width: u32,
    /// `ImageLength`.
    pub height: u32,
    /// `SamplesPerPixel`.
    pub spp: u16,
    /// `BitsPerSample`.
    pub bits: u16,
    /// `PhotometricInterpretation` as stored.
    pub photometric: u16,
    /// `PlanarConfiguration = 2`.
    pub separate: bool,
    /// The packed rows.
    pub data: Vec<u8>,
}

/// Writes `data` (interleaved samples, rows packed to whole bytes, 16-bit samples in host order) as
/// the file `spec` describes.
///
/// # Errors
///
/// Returns a message if `data` does not match `spec` or libtiff refuses any part of it.
pub fn write(spec: &Spec, data: &[u8]) -> Result<Vec<u8>, String> {
    let row = spec.row_bytes(spec.width, spec.spp);
    if data.len() != row * spec.height as usize {
        return Err("data does not match the spec's dimensions".into());
    }
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let path = dir.path().join("oracle.tiff");
    let cpath = c_path(&path)?;
    let mode = CString::new("w").map_err(|e| e.to_string())?;
    // SAFETY: both strings are valid and NUL-terminated; the handle is closed before the file is
    // read back.
    unsafe {
        let t = sys::TIFFOpen(cpath.as_ptr(), mode.as_ptr());
        if t.is_null() {
            return Err("TIFFOpen (write) failed".into());
        }
        let result = set_tags(t, spec).and_then(|()| write_blocks(t, spec, data));
        sys::TIFFClose(t);
        result?;
    }
    std::fs::read(&path).map_err(|e| e.to_string())
}

/// Reads a file's first page back through libtiff's strip or tile decoder.
///
/// # Errors
///
/// Returns a message if libtiff cannot open or decode it.
pub fn read(bytes: &[u8]) -> Result<Samples, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let path = dir.path().join("oracle.tiff");
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    let cpath = c_path(&path)?;
    let mode = CString::new("r").map_err(|e| e.to_string())?;
    // SAFETY: both strings are valid and NUL-terminated; the handle is closed on every path.
    unsafe {
        let t = sys::TIFFOpen(cpath.as_ptr(), mode.as_ptr());
        if t.is_null() {
            return Err("TIFFOpen (read) failed".into());
        }
        let out = read_blocks(t);
        sys::TIFFClose(t);
        out
    }
}

/// `TIFFSetField` for a `uint16` tag, which the variadic call promotes to `int`.
unsafe fn set16(t: *mut sys::TIFF, tag: u32, value: u16) -> Result<(), String> {
    // SAFETY: the caller passes a live handle and a tag whose field is `uint16`.
    match unsafe { sys::TIFFSetField(t, tag, c_int::from(value)) } {
        1 => Ok(()),
        _ => Err(format!("TIFFSetField({tag}) failed")),
    }
}

/// `TIFFSetField` for a `uint32` tag.
unsafe fn set32(t: *mut sys::TIFF, tag: u32, value: u32) -> Result<(), String> {
    // SAFETY: the caller passes a live handle and a tag whose field is `uint32` or `int`.
    match unsafe { sys::TIFFSetField(t, tag, value) } {
        1 => Ok(()),
        _ => Err(format!("TIFFSetField({tag}) failed")),
    }
}

unsafe fn set_tags(t: *mut sys::TIFF, spec: &Spec) -> Result<(), String> {
    // SAFETY: `t` is a live write handle, and each tag is set with its registered type.
    unsafe {
        set32(t, sys::TIFFTAG_IMAGEWIDTH, spec.width)?;
        set32(t, sys::TIFFTAG_IMAGELENGTH, spec.height)?;
        set16(t, sys::TIFFTAG_BITSPERSAMPLE, spec.bits)?;
        set16(t, sys::TIFFTAG_SAMPLESPERPIXEL, spec.spp)?;
        let planar = if spec.separate {
            sys::PLANARCONFIG_SEPARATE
        } else {
            sys::PLANARCONFIG_CONTIG
        };
        set16(t, sys::TIFFTAG_PLANARCONFIG, planar as u16)?;
        set16(t, sys::TIFFTAG_PHOTOMETRIC, spec.photometric)?;
        let ycbcr = u32::from(spec.photometric) == sys::PHOTOMETRIC_YCBCR;
        match spec.codec {
            Codec::Plain(scheme) => set16(t, sys::TIFFTAG_COMPRESSION, scheme.code())?,
            Codec::Group3 { options } => {
                set16(
                    t,
                    sys::TIFFTAG_COMPRESSION,
                    sys::COMPRESSION_CCITTFAX3 as u16,
                )?;
                set32(t, sys::TIFFTAG_GROUP3OPTIONS, options)?;
            }
            Codec::Jpeg {
                quality,
                subsampling: (h, v),
                shared_tables,
            } => {
                set16(t, sys::TIFFTAG_COMPRESSION, sys::COMPRESSION_JPEG as u16)?;
                set32(t, sys::TIFFTAG_JPEGQUALITY, quality.into())?;
                let tables = if shared_tables {
                    sys::JPEGTABLESMODE_QUANT | sys::JPEGTABLESMODE_HUFF
                } else {
                    0
                };
                set32(t, sys::TIFFTAG_JPEGTABLESMODE, tables)?;
                if ycbcr {
                    set32(t, sys::TIFFTAG_JPEGCOLORMODE, sys::JPEGCOLORMODE_RGB)?;
                    let set = sys::TIFFSetField(
                        t,
                        sys::TIFFTAG_YCBCRSUBSAMPLING,
                        c_int::from(h),
                        c_int::from(v),
                    );
                    if set != 1 {
                        return Err("TIFFSetField(YCbCrSubSampling) failed".into());
                    }
                }
            }
        }
        if spec.predictor != 1 {
            set16(t, sys::TIFFTAG_PREDICTOR, spec.predictor)?;
        }
        match spec.tile {
            Some((w, h)) => {
                set32(t, sys::TIFFTAG_TILEWIDTH, w)?;
                set32(t, sys::TIFFTAG_TILELENGTH, h)
            }
            None => {
                let rows = spec
                    .rows_per_strip
                    .unwrap_or_else(|| sys::TIFFDefaultStripSize(t, 0));
                set32(t, sys::TIFFTAG_ROWSPERSTRIP, rows)
            }
        }
    }
}

/// The plane count and samples per pixel within one plane.
fn planes(separate: bool, spp: u16) -> (u16, u16) {
    if separate { (spp, 1) } else { (1, spp) }
}

unsafe fn write_blocks(t: *mut sys::TIFF, spec: &Spec, data: &[u8]) -> Result<(), String> {
    let row = spec.row_bytes(spec.width, spec.spp);
    let (planes, within) = planes(spec.separate, spec.spp);
    // Bytes of one pixel of the interleaved data and of one plane; meaningless (and unused) below
    // eight bits, where neither planes nor tiles are written.
    let (pixel, unit) = (
        usize::from(spec.spp) * usize::from(spec.bits / 8),
        usize::from(within) * usize::from(spec.bits / 8),
    );
    let sub_byte = spec.bits < 8;
    if sub_byte && (spec.spp != 1 || spec.tile.is_some()) {
        return Err("sub-byte samples are written one per pixel, in strips".into());
    }
    for plane in 0..planes {
        let plane_row = |y: usize, x0: usize, columns: usize| -> Vec<u8> {
            let line = &data[y * row..(y + 1) * row];
            if sub_byte {
                return line.to_vec();
            }
            let at = usize::from(plane) * unit;
            line.chunks_exact(pixel)
                .skip(x0)
                .take(columns)
                .flat_map(|p| p[at..at + unit].iter().copied())
                .collect()
        };
        let Some((tw, th)) = spec.tile else {
            for y in 0..spec.height {
                let mut line = plane_row(y as usize, 0, spec.width as usize);
                // SAFETY: `line` is one full scanline of the plane; libtiff may swab it in place.
                let rc = unsafe {
                    sys::TIFFWriteScanline(t, line.as_mut_ptr().cast::<c_void>(), y, plane)
                };
                if rc != 1 {
                    return Err(format!("TIFFWriteScanline failed at row {y}"));
                }
            }
            continue;
        };
        for ty in (0..spec.height).step_by(th as usize) {
            for tx in (0..spec.width).step_by(tw as usize) {
                let tile_row = tw as usize * unit;
                let mut tile = vec![0u8; tile_row * th as usize];
                for (r, dst) in tile.chunks_exact_mut(tile_row).enumerate() {
                    let y = ty as usize + r;
                    if y < spec.height as usize {
                        let columns = (tw as usize).min((spec.width - tx) as usize);
                        let line = plane_row(y, tx as usize, columns);
                        dst[..line.len()].copy_from_slice(&line);
                    }
                }
                // SAFETY: `tile` is exactly one tile of the plane.
                let rc = unsafe {
                    let index = sys::TIFFComputeTile(t, tx, ty, 0, plane);
                    sys::TIFFWriteEncodedTile(
                        t,
                        index,
                        tile.as_mut_ptr().cast::<c_void>(),
                        tile.len() as i64,
                    )
                };
                if rc < 0 {
                    return Err(format!("TIFFWriteEncodedTile failed at ({tx},{ty})"));
                }
            }
        }
    }
    Ok(())
}

unsafe fn read_blocks(t: *mut sys::TIFF) -> Result<Samples, String> {
    let (mut width, mut height) = (0u32, 0u32);
    let (mut spp, mut bits, mut planar, mut photometric, mut compression) =
        (1u16, 1u16, 1u16, 1u16, 1u16);
    // SAFETY: `t` is a live read handle and each pointer is to the tag's registered type.
    let tiled = unsafe {
        if sys::TIFFGetField(t, sys::TIFFTAG_IMAGEWIDTH, &raw mut width) != 1
            || sys::TIFFGetField(t, sys::TIFFTAG_IMAGELENGTH, &raw mut height) != 1
        {
            return Err("missing dimensions".into());
        }
        sys::TIFFGetFieldDefaulted(t, sys::TIFFTAG_SAMPLESPERPIXEL, &raw mut spp);
        sys::TIFFGetFieldDefaulted(t, sys::TIFFTAG_BITSPERSAMPLE, &raw mut bits);
        sys::TIFFGetFieldDefaulted(t, sys::TIFFTAG_PLANARCONFIG, &raw mut planar);
        sys::TIFFGetFieldDefaulted(t, sys::TIFFTAG_COMPRESSION, &raw mut compression);
        if sys::TIFFGetField(t, sys::TIFFTAG_PHOTOMETRIC, &raw mut photometric) != 1 {
            return Err("missing PhotometricInterpretation".into());
        }
        if u32::from(compression) == sys::COMPRESSION_JPEG
            && u32::from(photometric) == sys::PHOTOMETRIC_YCBCR
        {
            set32(t, sys::TIFFTAG_JPEGCOLORMODE, sys::JPEGCOLORMODE_RGB)?;
        }
        sys::TIFFIsTiled(t) != 0
    };
    let separate = u32::from(planar) == sys::PLANARCONFIG_SEPARATE;
    let layout = Spec {
        separate,
        ..Spec::new(width, height, spp, bits, photometric)
    };
    let row = layout.row_bytes(width, spp);
    let (planes, within) = planes(separate, spp);
    let mut data = vec![0u8; row * height as usize];
    if bits < 8 {
        if spp != 1 || tiled {
            return Err("sub-byte samples are read one per pixel, from strips".into());
        }
        for (y, dst) in data.chunks_exact_mut(row).enumerate() {
            // SAFETY: `line` holds the scanline size libtiff reports.
            unsafe {
                let mut line = vec![0u8; (sys::TIFFScanlineSize(t) as usize).max(row)];
                if sys::TIFFReadScanline(t, line.as_mut_ptr().cast::<c_void>(), y as u32, 0) != 1 {
                    return Err(format!("TIFFReadScanline failed at row {y}"));
                }
                dst.copy_from_slice(&line[..row]);
            }
        }
    } else {
        let (pixel, unit) = (
            usize::from(spp) * usize::from(bits / 8),
            usize::from(within) * usize::from(bits / 8),
        );
        let (mut bw, mut bh) = (width, 0u32);
        // SAFETY: as above.
        unsafe {
            if tiled {
                sys::TIFFGetField(t, sys::TIFFTAG_TILEWIDTH, &raw mut bw);
                sys::TIFFGetField(t, sys::TIFFTAG_TILELENGTH, &raw mut bh);
            } else {
                sys::TIFFGetFieldDefaulted(t, sys::TIFFTAG_ROWSPERSTRIP, &raw mut bh);
            }
        }
        let bh = if tiled { bh } else { bh.min(height) };
        if bw == 0 || bh == 0 {
            return Err("empty strip or tile geometry".into());
        }
        for plane in 0..planes {
            for y0 in (0..height).step_by(bh as usize) {
                for x0 in (0..width).step_by(bw as usize) {
                    let block_row = bw as usize * unit;
                    let mut block = vec![0u8; block_row * bh as usize];
                    let buf = block.as_mut_ptr().cast::<c_void>();
                    let size = block.len() as i64;
                    // SAFETY: `block` holds one whole strip or tile of the plane.
                    let rc = unsafe {
                        if tiled {
                            let index = sys::TIFFComputeTile(t, x0, y0, 0, plane);
                            sys::TIFFReadEncodedTile(t, index, buf, size)
                        } else {
                            let index = sys::TIFFComputeStrip(t, y0, plane);
                            sys::TIFFReadEncodedStrip(t, index, buf, size)
                        }
                    };
                    if rc < 0 {
                        return Err(format!("decoding the block at ({x0},{y0}) failed"));
                    }
                    let columns = bw.min(width - x0) as usize;
                    for r in 0..bh.min(height - y0) as usize {
                        let src = &block[r * block_row..][..columns * unit];
                        let dst = &mut data[(y0 as usize + r) * row..][..row];
                        for (c, s) in src.chunks_exact(unit).enumerate() {
                            let at = (x0 as usize + c) * pixel + usize::from(plane) * unit;
                            dst[at..at + unit].copy_from_slice(s);
                        }
                    }
                }
            }
        }
    }
    Ok(Samples {
        width,
        height,
        spp,
        bits,
        photometric,
        separate,
        data,
    })
}

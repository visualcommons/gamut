//! Hand-built stream tests: the decoder is driven by JPEG byte vectors assembled from the
//! crate's own marker/table writers plus a private entropy emitter (the inverse of §F.2), so
//! each colour path, scan layout, and marker case is exercised against an independently computed
//! expectation. These cover ground the encoder round-trips cannot (non-interleaved multi-scan,
//! CMYK/YCCK, Adobe/RGB colour, SOF1).

use gamut_color::{ColorRange, bt601_ycbcr_to_rgb};
use gamut_core::{Cmyk8, DecodeImage, Dimensions, Gray8, ImageBuf, Rgb8};
use gamut_dsp::jpeg::inverse_dct8x8_int;

use super::*;
use crate::bitwriter::BitWriter;
use crate::huffman::{self, EncTable};
use crate::zigzag::ZIGZAG;
use crate::{marker, quant};

/// Magnitude category (bit length of `|value|`; 0 for 0) — the §F.1.2 SSSS.
fn magcat(value: i32) -> u8 {
    (32 - value.unsigned_abs().leading_zeros()) as u8
}

/// The SSSS additional bits for `value` (the encoder's inverse of `EXTEND`).
fn addbits(value: i32, cat: u8) -> u16 {
    let v = if value < 0 { value - 1 } else { value };
    (v as u32 & ((1u32 << cat) - 1)) as u16
}

/// Emits one block's DC + AC entropy for natural-order quantized `coeffs` against the running
/// `pred` (§F.1.2), mirroring the encoder's coder so the decoder can be pinned independently.
fn emit_block(w: &mut BitWriter, coeffs: &[i32; 64], pred: &mut i32, dc: &EncTable, ac: &EncTable) {
    let diff = coeffs[0] - *pred;
    *pred = coeffs[0];
    let cat = magcat(diff);
    let (c, l) = dc.lookup(cat).unwrap();
    w.write_bits(c, l);
    w.write_bits(addbits(diff, cat), cat);
    let mut run = 0u8;
    for &nat in &ZIGZAG[1..] {
        let v = coeffs[nat];
        if v == 0 {
            run += 1;
            continue;
        }
        while run >= 16 {
            let (c, l) = ac.lookup(0xF0).unwrap();
            w.write_bits(c, l);
            run -= 16;
        }
        let cat = magcat(v);
        let (c, l) = ac.lookup((run << 4) | cat).unwrap();
        w.write_bits(c, l);
        w.write_bits(addbits(v, cat), cat);
        run = 0;
    }
    if run > 0 {
        let (c, l) = ac.lookup(0x00).unwrap();
        w.write_bits(c, l);
    }
}

/// Encodes an ordered list of `(component_table_index, block)` into a flushed entropy segment,
/// resetting one predictor per table slot.
fn entropy(order: &[(usize, [i32; 64])], tables: &[(EncTable, EncTable)]) -> Vec<u8> {
    let mut preds = vec![0i32; tables.len()];
    let mut out = Vec::new();
    let mut w = BitWriter::new(&mut out);
    for (ci, coeffs) in order {
        emit_block(
            &mut w,
            coeffs,
            &mut preds[*ci],
            &tables[*ci].0,
            &tables[*ci].1,
        );
    }
    w.flush();
    out
}

/// The four standard `(EncTable)` pairs used throughout: `(luma_dc, luma_ac, chroma_dc,
/// chroma_ac)`.
fn std_enc() -> (EncTable, EncTable, EncTable, EncTable) {
    (
        EncTable::from_spec(&huffman::STD_LUMA_DC),
        EncTable::from_spec(&huffman::STD_LUMA_AC),
        EncTable::from_spec(&huffman::STD_CHROMA_DC),
        EncTable::from_spec(&huffman::STD_CHROMA_AC),
    )
}

/// Appends an Adobe APP14 segment carrying `transform` (TN #5116).
fn write_app14(out: &mut Vec<u8>, transform: u8) {
    marker::write_segment_header(out, marker::code::APP14, 14);
    out.extend_from_slice(b"Adobe");
    out.extend_from_slice(&[0x00, 0x64]); // version 100
    out.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]); // flags0, flags1
    out.push(transform);
}

/// A natural-order block with only the DC coefficient set — a flat block.
fn flat(dc: i32) -> [i32; 64] {
    let mut b = [0i32; 64];
    b[0] = dc;
    b
}

/// A quantization table whose DC step is 8 (so a flat block of quantized DC `d` reconstructs to
/// the uniform sample `128 + d`) and all other steps 1.
fn dc8_quant() -> [u16; 64] {
    let mut q = [1u16; 64];
    q[0] = 8;
    q
}

#[test]
fn exact_8x8_gray_block() {
    // A single 8×8 gray block with hand-chosen quantized coefficients decoded to exact pixels,
    // computed independently: dequantize (coeff · Q, natural order) → integer IDCT → +128 →
    // clamp.
    let quant = quant::LUMINANCE; // a non-trivial Annex K table exercises the AC dequant multiply
    let mut coeffs = [0i32; 64];
    coeffs[0] = 5; // DC
    coeffs[1] = -3; // first AC (natural index 1 = zig-zag position 1)
    coeffs[ZIGZAG[5]] = 2; // an AC further along the zig-zag
    coeffs[ZIGZAG[16]] = 1;

    // Independent expected pixels.
    let mut zz = [0i32; 64];
    for (i, cell) in zz.iter_mut().enumerate() {
        *cell = coeffs[i] * i32::from(quant[i]);
    }
    inverse_dct8x8_int(&mut zz);
    let expected: Vec<u8> = zz.iter().map(|&s| (s + 128).clamp(0, 255) as u8).collect();

    let (ldc, lac, ..) = std_enc();
    let body = entropy(&[(0, coeffs)], &[(ldc, lac)]);

    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    quant::emit_dqt(&mut jpeg, &[(0, &quant)]);
    marker::write_sof(&mut jpeg, marker::code::SOF0, 8, 8, &[(1, 1, 1, 0)]);
    huffman::emit_dht(
        &mut jpeg,
        &[(0, 0, &huffman::STD_LUMA_DC), (1, 0, &huffman::STD_LUMA_AC)],
    );
    marker::write_sos(&mut jpeg, &[(1, 0, 0)]);
    jpeg.extend_from_slice(&body);
    marker::write_marker(&mut jpeg, marker::code::EOI);

    let out: ImageBuf<Gray8> = JpegDecoder::new().decode_image(&jpeg).unwrap();
    assert_eq!(out.as_samples(), expected.as_slice());
}

/// Builds a 16×16 three-component 4:4:4 YCbCr stream. `scans` lists, per SOS, the `(cs, td, ta)`
/// component triples; the entropy for each scan is built from the shared `grids` (per component,
/// a 2×2 block grid in row-major order). This lets the interleaved and non-interleaved layouts
/// be produced from identical coefficients.
fn ycbcr444_16(grids: &[[[i32; 64]; 4]; 3], interleaved: bool) -> Vec<u8> {
    let (ldc, lac, cdc, cac) = std_enc();
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    marker::write_app0_jfif(&mut jpeg, marker::DensityUnit::AspectRatio, 1, 1);
    quant::emit_dqt(&mut jpeg, &[(0, &[1u16; 64]), (1, &[1u16; 64])]);
    marker::write_sof(
        &mut jpeg,
        marker::code::SOF0,
        16,
        16,
        &[(1, 1, 1, 0), (2, 1, 1, 1), (3, 1, 1, 1)],
    );
    huffman::emit_dht(
        &mut jpeg,
        &[
            (0, 0, &huffman::STD_LUMA_DC),
            (1, 0, &huffman::STD_LUMA_AC),
            (0, 1, &huffman::STD_CHROMA_DC),
            (1, 1, &huffman::STD_CHROMA_AC),
        ],
    );
    // Component table pairs by frame index: Y uses luma tables, Cb/Cr chroma tables.
    let comp_tables = |ci: usize| {
        if ci == 0 {
            (ldc.clone(), lac.clone())
        } else {
            (cdc.clone(), cac.clone())
        }
    };
    if interleaved {
        marker::write_sos(&mut jpeg, &[(1, 0, 0), (2, 1, 1), (3, 1, 1)]);
        // MCU order: for each of the 4 MCUs (row-major), one block per component.
        let mut order = Vec::new();
        for mcu in 0..4 {
            for (ci, grid) in grids.iter().enumerate() {
                order.push((ci, grid[mcu]));
            }
        }
        let tables = [comp_tables(0), comp_tables(1), comp_tables(2)];
        jpeg.extend_from_slice(&entropy(&order, &tables));
    } else {
        for (ci, grid) in grids.iter().enumerate() {
            let cs = (ci + 1) as u8;
            let (td, ta) = if ci == 0 { (0, 0) } else { (1, 1) };
            marker::write_sos(&mut jpeg, &[(cs, td, ta)]);
            let order: Vec<(usize, [i32; 64])> = grid.iter().map(|blk| (0usize, *blk)).collect();
            jpeg.extend_from_slice(&entropy(&order, &[comp_tables(ci)]));
        }
    }
    marker::write_marker(&mut jpeg, marker::code::EOI);
    jpeg
}

/// Builds a 16×16 4:2:0 stream (Y at 2×2, Cb/Cr at 1×1) from a 4-block luma grid (row-major) and
/// one Cb/one Cr block, as either one interleaved scan or three non-interleaved scans. This
/// exercises the component-dimension arithmetic (§A.1.1) for a component with `Hi = Vi = 2`.
fn ycbcr420_16(luma: [[i32; 64]; 4], cb: [i32; 64], cr: [i32; 64], interleaved: bool) -> Vec<u8> {
    let (ldc, lac, cdc, cac) = std_enc();
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    marker::write_app0_jfif(&mut jpeg, marker::DensityUnit::AspectRatio, 1, 1);
    quant::emit_dqt(&mut jpeg, &[(0, &[1u16; 64]), (1, &[1u16; 64])]);
    marker::write_sof(
        &mut jpeg,
        marker::code::SOF0,
        16,
        16,
        &[(1, 2, 2, 0), (2, 1, 1, 1), (3, 1, 1, 1)],
    );
    huffman::emit_dht(
        &mut jpeg,
        &[
            (0, 0, &huffman::STD_LUMA_DC),
            (1, 0, &huffman::STD_LUMA_AC),
            (0, 1, &huffman::STD_CHROMA_DC),
            (1, 1, &huffman::STD_CHROMA_AC),
        ],
    );
    if interleaved {
        marker::write_sos(&mut jpeg, &[(1, 0, 0), (2, 1, 1), (3, 1, 1)]);
        // One MCU: the four luma blocks (row-major) then Cb then Cr.
        let order = vec![
            (0usize, luma[0]),
            (0, luma[1]),
            (0, luma[2]),
            (0, luma[3]),
            (1, cb),
            (2, cr),
        ];
        let tables = [
            (ldc.clone(), lac.clone()),
            (cdc.clone(), cac.clone()),
            (cdc, cac),
        ];
        jpeg.extend_from_slice(&entropy(&order, &tables));
    } else {
        marker::write_sos(&mut jpeg, &[(1, 0, 0)]);
        let luma_order: Vec<(usize, [i32; 64])> = luma.iter().map(|b| (0usize, *b)).collect();
        jpeg.extend_from_slice(&entropy(&luma_order, &[(ldc, lac.clone())]));
        marker::write_sos(&mut jpeg, &[(2, 1, 1)]);
        jpeg.extend_from_slice(&entropy(&[(0, cb)], &[(cdc.clone(), cac.clone())]));
        marker::write_sos(&mut jpeg, &[(3, 1, 1)]);
        jpeg.extend_from_slice(&entropy(&[(0, cr)], &[(cdc, cac)]));
    }
    marker::write_marker(&mut jpeg, marker::code::EOI);
    jpeg
}

#[test]
fn non_interleaved_420_matches_interleaved() {
    // A subsampled (4:2:0) frame coded as one interleaved scan vs three non-interleaved scans
    // must decode identically — pinning the component-dimension arithmetic for Hi = Vi = 2.
    let mut luma = [[0i32; 64]; 4];
    for (i, blk) in luma.iter_mut().enumerate() {
        blk[0] = i as i32 * 4 - 6;
        blk[1] = i as i32 - 2;
    }
    let mut cb = [0i32; 64];
    cb[0] = 5;
    let mut cr = [0i32; 64];
    cr[0] = -7;
    let inter = ycbcr420_16(luma, cb, cr, true);
    let non = ycbcr420_16(luma, cb, cr, false);
    let a: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&inter).unwrap();
    let b: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&non).unwrap();
    assert_eq!(a, b);
    assert_eq!(a.dimensions(), gamut_core::Dimensions::new(16, 16).unwrap());
}

#[test]
fn non_interleaved_three_scans_match_interleaved() {
    // Identical coefficients emitted as one interleaved scan vs three non-interleaved scans must
    // decode to the exact same image — pinning both the MCU walk and the multi-scan driver.
    let mut grids = [[[0i32; 64]; 4]; 3];
    for (ci, grid) in grids.iter_mut().enumerate() {
        for (b, blk) in grid.iter_mut().enumerate() {
            // Distinct DC per (component, block) plus a low AC, so block placement is testable.
            blk[0] = (ci as i32 * 7 + b as i32 * 3) - 6;
            blk[1] = ci as i32 - 1;
        }
    }
    let inter = ycbcr444_16(&grids, true);
    let non = ycbcr444_16(&grids, false);
    let a: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&inter).unwrap();
    let b: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&non).unwrap();
    assert_eq!(a, b);
}

#[test]
fn sof1_decodes_like_sof0() {
    // Flipping the SOF0 marker (0xC0) to SOF1 (0xC1) must not change the decoded image.
    let mut g = [[[0i32; 64]; 4]; 3];
    for (ci, grid) in g.iter_mut().enumerate() {
        for (b, blk) in grid.iter_mut().enumerate() {
            blk[0] = ci as i32 * 5 + b as i32;
        }
    }
    let base = ycbcr444_16(&g, true);
    let mut sof1 = base.clone();
    let idx = sof1.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
    sof1[idx + 1] = 0xC1;
    let a: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&base).unwrap();
    let b: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&sof1).unwrap();
    assert_eq!(a, b);
}

/// Builds an 8×8 four-component stream (ids 1..4, all 1×1, quant [`dc8_quant`]) with flat blocks
/// of quantized DC `d`, optionally tagged with an Adobe APP14 `transform`.
fn four_comp_8x8(d: [i32; 4], app14: Option<u8>) -> Vec<u8> {
    let (ldc, lac, ..) = std_enc();
    let quant = dc8_quant();
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    if let Some(t) = app14 {
        write_app14(&mut jpeg, t);
    }
    quant::emit_dqt(&mut jpeg, &[(0, &quant)]);
    marker::write_sof(
        &mut jpeg,
        marker::code::SOF0,
        8,
        8,
        &[(1, 1, 1, 0), (2, 1, 1, 0), (3, 1, 1, 0), (4, 1, 1, 0)],
    );
    huffman::emit_dht(
        &mut jpeg,
        &[(0, 0, &huffman::STD_LUMA_DC), (1, 0, &huffman::STD_LUMA_AC)],
    );
    marker::write_sos(&mut jpeg, &[(1, 0, 0), (2, 0, 0), (3, 0, 0), (4, 0, 0)]);
    let tables: Vec<(EncTable, EncTable)> = (0..4).map(|_| (ldc.clone(), lac.clone())).collect();
    let order: Vec<(usize, [i32; 64])> = (0..4).map(|ci| (ci, flat(d[ci]))).collect();
    jpeg.extend_from_slice(&entropy(&order, &tables));
    marker::write_marker(&mut jpeg, marker::code::EOI);
    jpeg
}

#[test]
fn cmyk_four_component_passthrough() {
    // No APP14 → CMYK stored verbatim. Flat DCs 10/20/30/40 → uniform 138/148/158/168.
    let jpeg = four_comp_8x8([10, 20, 30, 40], None);
    let out: ImageBuf<Cmyk8> = JpegDecoder::new().decode_image(&jpeg).unwrap();
    assert_eq!(&out.as_samples()[..4], &[138, 148, 158, 168]);
    assert!(
        out.as_samples()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [138, 148, 158, 168])
    );
}

#[test]
fn ycck_four_component_inverts_to_cmyk() {
    // APP14 transform=2 → YCCK: the first three channels are inverse-YCbCr'd to RGB, then CMY =
    // 255 − RGB, K passes through.
    let d = [10, -20, 30, 40];
    let jpeg = four_comp_8x8(d, Some(2));
    let (y, cb, cr) = ((128 + d[0]) as u8, (128 + d[1]) as u8, (128 + d[2]) as u8);
    let (r, g, b) = bt601_ycbcr_to_rgb(y, cb, cr, ColorRange::Full);
    let expected = [255 - r, 255 - g, 255 - b, (128 + d[3]) as u8];
    let out: ImageBuf<Cmyk8> = JpegDecoder::new().decode_image(&jpeg).unwrap();
    assert_eq!(&out.as_samples()[..4], &expected);
}

#[test]
fn decode_image_into_reuses_a_matching_cmyk_buffer() {
    // The Cmyk8 counterpart of the tests/decode.rs reuse tests (only unit tests can build a
    // four-component stream): a matching destination keeps its allocation, and the pixels
    // equal a fresh decode.
    let jpeg = four_comp_8x8([10, 20, 30, 40], None);
    let mut dst: ImageBuf<Cmyk8> = ImageBuf::zeroed(Dimensions::new(8, 8).unwrap()).unwrap();
    let ptr = dst.as_samples().as_ptr();
    JpegDecoder::new()
        .decode_image_into(&jpeg, &mut dst)
        .unwrap();
    assert_eq!(dst.as_samples().as_ptr(), ptr, "allocation must be reused");
    assert!(
        dst.as_samples()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [138, 148, 158, 168])
    );

    // A mismatched destination falls back to replacement with the right dimensions.
    let mut small: ImageBuf<Cmyk8> = ImageBuf::zeroed(Dimensions::new(2, 2).unwrap()).unwrap();
    JpegDecoder::new()
        .decode_image_into(&jpeg, &mut small)
        .unwrap();
    assert_eq!(small.dimensions(), Dimensions::new(8, 8).unwrap());
    assert_eq!(&small.as_samples()[..4], &[138, 148, 158, 168]);
}

#[test]
fn decode_image_into_converts_a_gray_stream_into_a_matching_rgb_buffer() {
    // The native layout (Gray8) is not the requested one (Rgb8), so `present_into` must go
    // through `gamut_core::convert` even though `dst` already has the decoded dimensions. Two
    // blocks of different level make the rows non-uniform, so a gray row written straight into
    // the RGB buffer would land samples of the second block under the first block's pixels.
    let jpeg = gray_stream(16, 8, &[flat(-40), flat(40)], None);
    let mut dst: ImageBuf<Rgb8> = ImageBuf::zeroed(Dimensions::new(16, 8).unwrap()).unwrap();
    let ptr = dst.as_samples().as_ptr();
    JpegDecoder::new()
        .decode_image_into(&jpeg, &mut dst)
        .unwrap();
    assert_eq!(dst.as_samples().as_ptr(), ptr, "allocation must be reused");
    let row: Vec<u8> = [[88u8; 3]; 8]
        .into_iter()
        .chain([[168u8; 3]; 8])
        .flatten()
        .collect();
    assert_eq!(dst.as_samples(), row.repeat(8));
}

/// Builds an 8×8 three-component stream (given component ids, all 1×1, quant [`dc8_quant`]) with
/// flat blocks, optionally tagged with a JFIF APP0 or Adobe APP14.
fn three_comp_8x8(ids: [u8; 3], d: [i32; 3], jfif: bool, app14: Option<u8>) -> Vec<u8> {
    let (ldc, lac, ..) = std_enc();
    let quant = dc8_quant();
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    if jfif {
        marker::write_app0_jfif(&mut jpeg, marker::DensityUnit::AspectRatio, 1, 1);
    }
    if let Some(t) = app14 {
        write_app14(&mut jpeg, t);
    }
    quant::emit_dqt(&mut jpeg, &[(0, &quant)]);
    marker::write_sof(
        &mut jpeg,
        marker::code::SOF0,
        8,
        8,
        &[(ids[0], 1, 1, 0), (ids[1], 1, 1, 0), (ids[2], 1, 1, 0)],
    );
    huffman::emit_dht(
        &mut jpeg,
        &[(0, 0, &huffman::STD_LUMA_DC), (1, 0, &huffman::STD_LUMA_AC)],
    );
    marker::write_sos(&mut jpeg, &[(ids[0], 0, 0), (ids[1], 0, 0), (ids[2], 0, 0)]);
    let tables: Vec<(EncTable, EncTable)> = (0..3).map(|_| (ldc.clone(), lac.clone())).collect();
    let order: Vec<(usize, [i32; 64])> = (0..3).map(|ci| (ci, flat(d[ci]))).collect();
    jpeg.extend_from_slice(&entropy(&order, &tables));
    marker::write_marker(&mut jpeg, marker::code::EOI);
    jpeg
}

#[test]
fn adobe_transform0_three_component_is_rgb_passthrough() {
    // APP14 transform=0 with 3 components → the samples are R,G,B directly (no colour transform).
    let d = [10, 20, 30];
    let jpeg = three_comp_8x8([1, 2, 3], d, false, Some(0));
    let out: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&jpeg).unwrap();
    assert_eq!(&out.as_samples()[..3], &[138, 148, 158]);
}

#[test]
fn component_ids_rgb_without_app14_is_rgb() {
    // Component ids 'R','G','B' and no JFIF/Adobe → RGB passthrough (the de-facto rule).
    let jpeg = three_comp_8x8(*b"RGB", [10, 20, 30], false, None);
    let out: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&jpeg).unwrap();
    assert_eq!(&out.as_samples()[..3], &[138, 148, 158]);
}

#[test]
fn jfif_three_component_is_ycbcr() {
    // A JFIF APP0 (and ids 1,2,3, no Adobe) selects the YCbCr transform.
    let d = [10, -20, 30];
    let jpeg = three_comp_8x8([1, 2, 3], d, true, None);
    let (r, g, b) = bt601_ycbcr_to_rgb(
        (128 + d[0]) as u8,
        (128 + d[1]) as u8,
        (128 + d[2]) as u8,
        ColorRange::Full,
    );
    let out: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&jpeg).unwrap();
    assert_eq!(&out.as_samples()[..3], &[r, g, b]);
}

#[test]
fn jfif_overrides_rgb_component_ids() {
    // Component ids 'R','G','B' would default to RGB, but a JFIF APP0 forces YCbCr — the decision
    // tree checks JFIF before the id heuristic. This pins that the APP0 flag is actually read.
    let d = [10, -20, 30];
    let jpeg = three_comp_8x8(*b"RGB", d, true, None);
    let (r, g, b) = bt601_ycbcr_to_rgb(
        (128 + d[0]) as u8,
        (128 + d[1]) as u8,
        (128 + d[2]) as u8,
        ColorRange::Full,
    );
    let out: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&jpeg).unwrap();
    // Not the RGB passthrough [138, 108, 158]; the YCbCr conversion instead.
    assert_eq!(&out.as_samples()[..3], &[r, g, b]);
}

#[test]
fn undefined_table_and_bad_component_are_rejected() {
    // A SOS whose component references an undefined quant table (Tq=2 never DQT'd) is rejected.
    let (ldc, lac, ..) = std_enc();
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    quant::emit_dqt(&mut jpeg, &[(0, &dc8_quant())]);
    marker::write_sof(&mut jpeg, marker::code::SOF0, 8, 8, &[(1, 1, 1, 2)]); // Tq=2, never defined
    huffman::emit_dht(
        &mut jpeg,
        &[(0, 0, &huffman::STD_LUMA_DC), (1, 0, &huffman::STD_LUMA_AC)],
    );
    marker::write_sos(&mut jpeg, &[(1, 0, 0)]);
    jpeg.extend_from_slice(&entropy(&[(0, flat(1))], &[(ldc, lac)]));
    marker::write_marker(&mut jpeg, marker::code::EOI);
    assert!(<JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), &jpeg).is_err());
}

#[test]
fn ac_index_past_63_is_rejected() {
    // A block whose AC run overruns coefficient 63 is malformed: three ZRLs advance the index to
    // 49, then a run/size symbol 0xF1 (run 15, size 1) pushes it to 64 > 63 — a hard reject.
    let (ldc, lac, ..) = std_enc();
    let mut body = Vec::new();
    let mut w = BitWriter::new(&mut body);
    // DC category 0.
    let (c, l) = ldc.lookup(0).unwrap();
    w.write_bits(c, l);
    // Three ZRLs → coefficient index 1 + 3·16 = 49.
    for _ in 0..3 {
        let (c, l) = lac.lookup(0xF0).unwrap();
        w.write_bits(c, l);
    }
    // Symbol 0xF1: run 15 pushes the index to 49 + 15 = 64, past the last coefficient.
    let (c, l) = lac.lookup(0xF1).unwrap();
    w.write_bits(c, l);
    w.write_bits(1, 1);
    w.flush();

    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    quant::emit_dqt(&mut jpeg, &[(0, &dc8_quant())]);
    marker::write_sof(&mut jpeg, marker::code::SOF0, 8, 8, &[(1, 1, 1, 0)]);
    huffman::emit_dht(
        &mut jpeg,
        &[(0, 0, &huffman::STD_LUMA_DC), (1, 0, &huffman::STD_LUMA_AC)],
    );
    marker::write_sos(&mut jpeg, &[(1, 0, 0)]);
    jpeg.extend_from_slice(&body);
    marker::write_marker(&mut jpeg, marker::code::EOI);
    assert!(<JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), &jpeg).is_err());
}

/// Builds a single-component (gray) stream `x` wide with `y_field` in the SOF `Y` field, coding
/// the flat blocks `blocks` (one block column, top to bottom), optionally followed by a raw DNL
/// segment (`dnl_len`/`dnl_nl`) and always closed by EOI.
fn gray_stream(x: u16, y_field: u16, blocks: &[[i32; 64]], dnl: Option<(u16, u16)>) -> Vec<u8> {
    let (ldc, lac, ..) = std_enc();
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    quant::emit_dqt(&mut jpeg, &[(0, &dc8_quant())]);
    marker::write_sof(&mut jpeg, marker::code::SOF0, x, y_field, &[(1, 1, 1, 0)]);
    huffman::emit_dht(
        &mut jpeg,
        &[(0, 0, &huffman::STD_LUMA_DC), (1, 0, &huffman::STD_LUMA_AC)],
    );
    marker::write_sos(&mut jpeg, &[(1, 0, 0)]);
    let order: Vec<(usize, [i32; 64])> = blocks.iter().map(|b| (0usize, *b)).collect();
    jpeg.extend_from_slice(&entropy(&order, &[(ldc, lac)]));
    if let Some((len, nl)) = dnl {
        marker::write_segment_header(&mut jpeg, marker::code::DNL, usize::from(len));
        jpeg.extend_from_slice(&nl.to_be_bytes());
    }
    marker::write_marker(&mut jpeg, marker::code::EOI);
    jpeg
}

#[test]
fn zero_height_resolved_by_dnl() {
    // Y=0 in the SOF, two flat block rows decoded until the entropy ends, then DNL(16) supplies
    // the height. Exercises the unknown-row MCU loop, the marker-boundary end detection, and the
    // DNL height application (§B.2.5). A fill 0xFF is inserted before the DNL marker so the
    // end-of-data peek must skip it (§B.1.1.2).
    let mut jpeg = gray_stream(8, 0, &[flat(10), flat(-30)], Some((4, 16)));
    let dnl = jpeg.windows(2).position(|w| w == [0xFF, 0xDC]).unwrap();
    jpeg.insert(dnl, 0xFF); // fill byte: now 0xFF 0xFF 0xDC
    let out: ImageBuf<Gray8> = JpegDecoder::new().decode_image(&jpeg).unwrap();
    assert_eq!(
        out.dimensions(),
        gamut_core::Dimensions::new(8, 16).unwrap()
    );
    assert!(out.as_samples()[..64].iter().all(|&s| s == 138)); // top block: 128 + 10
    assert!(out.as_samples()[64..].iter().all(|&s| s == 98)); // bottom block: 128 − 30
}

#[test]
fn zero_height_without_dnl_is_rejected() {
    // Y=0 and the scan ends at EOI with no DNL: the height is never defined → InvalidInput.
    let jpeg = gray_stream(8, 0, &[flat(5)], None);
    assert!(<JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), &jpeg).is_err());
}

#[test]
fn deferred_height_limits_are_exact_and_bound_missing_dnl_growth() {
    let resolved = gray_stream(8, 0, &[flat(5), flat(6)], Some((4, 16)));
    assert!(
        DecodeImage::<Gray8>::decode_image(
            &JpegDecoder::new()
                .with_limits(DecodeLimits::new().with_max_width(8).with_max_height(16)),
            &resolved,
        )
        .is_ok()
    );
    assert_eq!(
        err_msg(DecodeImage::<Gray8>::decode_image(
            &JpegDecoder::new()
                .with_limits(DecodeLimits::new().with_max_width(8).with_max_height(15)),
            &resolved,
        )),
        "JPEG: image exceeds the dimension limit"
    );
    // The pixel count is checked against the height the DNL resolves, at its exact boundary.
    assert!(
        DecodeImage::<Gray8>::decode_image(
            &JpegDecoder::new().with_limits(DecodeLimits::new().with_max_pixels(8 * 16)),
            &resolved,
        )
        .is_ok()
    );
    assert_eq!(
        err_msg(DecodeImage::<Gray8>::decode_image(
            &JpegDecoder::new().with_limits(DecodeLimits::new().with_max_pixels(8 * 16 - 1)),
            &resolved,
        )),
        "JPEG: image exceeds the dimension limit"
    );
    assert!(
        DecodeImage::<Gray8>::decode_image(
            &JpegDecoder::new().with_limits(DecodeLimits::new().with_max_image_bytes(8 * 16)),
            &resolved,
        )
        .is_ok()
    );
    assert_eq!(
        err_msg(DecodeImage::<Gray8>::decode_image(
            &JpegDecoder::new().with_limits(DecodeLimits::new().with_max_image_bytes(8 * 16 - 1)),
            &resolved,
        )),
        "JPEG: image exceeds the size limit"
    );

    // With no DNL, the configured ceiling must stop a third entropy row before the later
    // "height never defined" error. This makes the allocation guard itself observable.
    let no_dnl = gray_stream(8, 0, &[flat(1), flat(2), flat(3)], None);
    assert_eq!(
        err_msg(DecodeImage::<Gray8>::decode_image(
            &JpegDecoder::new()
                .with_limits(DecodeLimits::new().with_max_width(8).with_max_height(8)),
            &no_dnl,
        )),
        "JPEG: image exceeds the dimension limit"
    );
    assert_eq!(
        err_msg(DecodeImage::<Gray8>::decode_image(
            &JpegDecoder::new().with_limits(DecodeLimits::new().with_max_image_bytes(8 * 8)),
            &no_dnl,
        )),
        "JPEG: image exceeds the size limit"
    );
}

#[test]
fn deferred_scan_row_geometry_covers_both_scan_shapes() {
    use crate::syntax::{FrameComponent, ScanComponent, ScanHeader};

    let frame = Frame {
        x: 16,
        y: 0,
        components: vec![
            FrameComponent {
                id: 1,
                h: 2,
                v: 2,
                tq: 0,
            },
            FrameComponent {
                id: 2,
                h: 1,
                v: 1,
                tq: 0,
            },
            FrameComponent {
                id: 3,
                h: 1,
                v: 1,
                tq: 0,
            },
        ],
    };
    let component = |frame_index| ScanComponent {
        frame_index,
        td: 0,
        ta: 0,
    };
    let scan = |components| ScanHeader {
        components,
        ss: 0,
        se: 63,
        ah: 0,
        al: 0,
    };
    let interleaved = scan(vec![component(0), component(1), component(2)]);
    assert_eq!(scan_mcu_rows(&frame, &interleaved, 16), 1);
    assert_eq!(scan_mcu_rows(&frame, &interleaved, 17), 2);

    let luma_only = scan(vec![component(0)]);
    assert_eq!(scan_mcu_rows(&frame, &luma_only, 16), 2);
    assert_eq!(scan_mcu_rows(&frame, &luma_only, 17), 3);

    let chroma_only = scan(vec![component(1)]);
    assert_eq!(scan_mcu_rows(&frame, &chroma_only, 16), 1);
    assert_eq!(scan_mcu_rows(&frame, &chroma_only, 17), 2);
}

#[test]
fn deferred_row_limit_uses_the_tighter_budget_and_dimension_precedence_on_ties() {
    use crate::syntax::{FrameComponent, ScanComponent, ScanHeader};

    let frame = Frame {
        x: 8,
        y: 0,
        components: vec![FrameComponent {
            id: 1,
            h: 1,
            v: 1,
            tq: 0,
        }],
    };
    let scan = ScanHeader {
        components: vec![ScanComponent {
            frame_index: 0,
            td: 0,
            ta: 0,
        }],
        ss: 0,
        se: 63,
        ah: 0,
        al: 0,
    };
    let selected = |decoder: JpegDecoder| {
        let limit = decoder.deferred_row_limit(&frame, &scan).unwrap();
        (limit.rows, limit.message)
    };

    assert_eq!(
        selected(
            JpegDecoder::new().with_limits(
                DecodeLimits::new()
                    .with_max_width(8)
                    .with_max_height(24)
                    .with_max_image_bytes(8 * 8)
            ),
        ),
        (1, "JPEG: image exceeds the size limit")
    );
    assert_eq!(
        selected(
            JpegDecoder::new().with_limits(
                DecodeLimits::new()
                    .with_max_width(8)
                    .with_max_height(8)
                    .with_max_image_bytes(8 * 24)
            ),
        ),
        (1, "JPEG: image exceeds the dimension limit")
    );
    assert_eq!(
        selected(
            JpegDecoder::new().with_limits(
                DecodeLimits::new()
                    .with_max_width(8)
                    .with_max_height(8)
                    .with_max_image_bytes(8 * 8)
            ),
        ),
        (1, "JPEG: image exceeds the dimension limit")
    );
    // The pixel count over the width bounds the deferred height like an explicit height does.
    assert_eq!(
        selected(JpegDecoder::new().with_limits(DecodeLimits::new().with_max_pixels(8 * 8))),
        (1, "JPEG: image exceeds the dimension limit")
    );
    assert_eq!(
        selected(JpegDecoder::new().with_limits(DecodeLimits::new().with_max_pixels(8 * 9))),
        (2, "JPEG: image exceeds the dimension limit")
    );
}

#[test]
fn dnl_is_ignored_when_height_is_known() {
    // A DNL after a normal Y≠0 frame is advisory and ignored (§B.2.5): the image still decodes at
    // the SOF-declared height.
    let jpeg = gray_stream(8, 8, &[flat(20)], Some((4, 999)));
    let out: ImageBuf<Gray8> = JpegDecoder::new().decode_image(&jpeg).unwrap();
    assert_eq!(out.dimensions(), gamut_core::Dimensions::new(8, 8).unwrap());
    // A malformed DNL (NL=0) is rejected even though the height is already known.
    let bad = gray_stream(8, 8, &[flat(20)], Some((4, 0)));
    assert!(<JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), &bad).is_err());
    // A DNL with the wrong segment length is rejected.
    let bad_len = gray_stream(8, 8, &[flat(20)], Some((5, 8)));
    assert!(
        <JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), &bad_len).is_err()
    );
}

#[test]
fn fill_bytes_before_marker_are_skipped() {
    // A fill 0xFF before the terminating EOI (§B.1.1.2) must be skipped by the entropy reader.
    let mut jpeg = gray_stream(8, 8, &[flat(7)], None);
    let eoi = jpeg.len() - 2; // the 0xFF of the final EOI
    jpeg.insert(eoi, 0xFF); // now 0xFF 0xFF 0xD9
    let out: ImageBuf<Gray8> = JpegDecoder::new().decode_image(&jpeg).unwrap();
    assert!(out.as_samples().iter().all(|&s| s == 135)); // 128 + 7
}

#[test]
fn four_component_cannot_present_as_rgb() {
    // The Rgb8 impl rejects a 4-component (CMYK) stream — the caller must use Cmyk8.
    let jpeg = four_comp_8x8([10, 20, 30, 40], None);
    assert!(<JpegDecoder as DecodeImage<Rgb8>>::decode_image(&JpegDecoder::new(), &jpeg).is_err());
}

/// A frame header's `Y = 0` defers the height to a DNL segment (§B.2.5): `info` reports it as
/// no height, and any other `Y` as that height.
#[test]
fn info_reports_a_dnl_deferred_height_as_none() {
    let sof = |y: u8| {
        vec![
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 8, 0x00, y, 0x00, 0x08, 1, 1, 0x11, 0, 0xFF, 0xD9,
        ]
    };
    let decoder = JpegDecoder::new();
    assert_eq!(decoder.info(&sof(0)).unwrap().height, None);
    assert_eq!(decoder.info(&sof(1)).unwrap().height, Some(1));
}

#[test]
fn unsupported_and_structural_markers_are_classified() {
    let base = gray_stream(8, 8, &[flat(3)], None);
    let sof = base.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
    let flip = |code: u8| {
        let mut m = base.clone();
        m[sof + 1] = code;
        m
    };
    // info() distinguishes each supported process by its SOFn marker.
    assert_eq!(
        JpegDecoder::new().info(&base).unwrap().process,
        JpegProcess::Baseline
    );
    assert_eq!(
        JpegDecoder::new().info(&flip(0xC1)).unwrap().process,
        JpegProcess::ExtendedSequential
    );
    assert_eq!(
        JpegDecoder::new().info(&flip(0xC2)).unwrap().process,
        JpegProcess::Progressive
    );
    // The unsupported processes (lossless, hierarchical, arithmetic) decode to a specific
    // `Unsupported` error (not merely any error). SOF2 (0xC2) is now a supported process, so it
    // is excluded here: a baseline SOS under a SOF2 header fails the progressive DC-scan check
    // (Se ≠ 0) as InvalidInput, exercised by the progressive-validation tests instead.
    for code in [0xC3u8, 0xC5, 0xC9, 0xCC, 0xCF] {
        let m = flip(code);
        assert!(
            matches!(
                <JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), &m),
                Err(error) if error.kind() == gamut_core::ErrorKind::Unsupported
            ),
            "marker {code:#x} must be Unsupported"
        );
    }
    // info() reports Unsupported for an unsupported process, InvalidInput for a scan-before-frame
    // stream (SOS with no preceding SOF).
    assert!(matches!(
        JpegDecoder::new().info(&flip(0xC3)),
        Err(error) if error.kind() == gamut_core::ErrorKind::Unsupported
    ));
    let early = [0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x08, 1, 1, 0x00, 0, 63, 0];
    assert!(matches!(
        JpegDecoder::new().info(&early),
        Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
    ));

    // Duplicate SOF: splice a second SOF0 segment before SOS → InvalidInput.
    let sos = base.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
    let mut dup = base.clone();
    let mut extra = Vec::new();
    marker::write_sof(&mut extra, marker::code::SOF0, 8, 8, &[(1, 1, 1, 0)]);
    dup.splice(sos..sos, extra);
    assert!(matches!(
        <JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), &dup),
        Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
    ));
}

#[test]
fn corrupt_soi_on_otherwise_valid_stream_is_rejected() {
    // The rest of the stream is valid, so only the SOI check can reject it — pinning that the
    // first two bytes really are validated as 0xFF 0xD8.
    let mut s = gray_stream(8, 8, &[flat(5)], None);
    s[0] = 0x00;
    s[1] = 0x00;
    assert!(<JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), &s).is_err());
}

#[test]
fn empty_advisory_segment_is_accepted() {
    // A length-2 (empty payload) COM segment is valid and must not be rejected by the segment
    // length check (`len < 2` boundary).
    let mut s = gray_stream(8, 8, &[flat(9)], None);
    let dqt = s.windows(2).position(|w| w == [0xFF, 0xDB]).unwrap();
    s.splice(dqt..dqt, [0xFF, 0xFE, 0x00, 0x02]); // COM marker, empty payload
    let out: ImageBuf<Gray8> = JpegDecoder::new().decode_image(&s).unwrap();
    assert!(out.as_samples().iter().all(|&v| v == 137)); // 128 + 9
}

#[test]
fn dnl_claiming_more_lines_than_coded_is_rejected() {
    // Y=0, one 8-row block decoded, then DNL claims 100 lines — more than were coded. The
    // plane-coverage check in `assemble` must reject it (a lenient `&&` there would read past the
    // plane).
    let jpeg = gray_stream(8, 0, &[flat(5)], Some((4, 100)));
    assert!(<JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), &jpeg).is_err());
}

#[test]
fn dc_category_11_is_accepted() {
    // A DC difference of category 11 (magnitude 1024–2047) is the largest legal 8-bit DC
    // category; the `> 11` guard must admit it. Quantized DC 1024 · step 8 → 8192, IDCT flat →
    // 1024, +128 → clamps to 255.
    let jpeg = gray_stream(8, 8, &[flat(1024)], None);
    let out: ImageBuf<Gray8> = JpegDecoder::new().decode_image(&jpeg).unwrap();
    assert!(out.as_samples().iter().all(|&v| v == 255));
}

#[test]
fn crafted_table_and_scan_segments_are_validated() {
    let d = |b: &[u8]| <JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), b);
    // DHT with class Tc=2 (only 0/1 valid).
    let mut dht = Vec::new();
    marker::write_marker(&mut dht, marker::code::SOI);
    quant::emit_dqt(&mut dht, &[(0, &dc8_quant())]);
    marker::write_sof(&mut dht, marker::code::SOF0, 8, 8, &[(1, 1, 1, 0)]);
    // A hand-written DHT segment with Tc=2: length 2 + 1 + 16 + 0 = 19, no values.
    marker::write_segment_header(&mut dht, marker::code::DHT, 19);
    dht.push(0x20); // Tc=2, Th=0
    dht.extend_from_slice(&[0u8; 16]);
    marker::write_sos(&mut dht, &[(1, 0, 0)]);
    marker::write_marker(&mut dht, marker::code::EOI);
    assert!(d(&dht).is_err(), "DHT Tc=2");

    // DRI with a 5-byte (wrong) length.
    let mut dri = Vec::new();
    marker::write_marker(&mut dri, marker::code::SOI);
    marker::write_segment_header(&mut dri, marker::code::DRI, 5);
    dri.extend_from_slice(&[0, 1, 0]);
    marker::write_marker(&mut dri, marker::code::EOI);
    assert!(d(&dri).is_err(), "DRI bad length");

    // A 16-bit DQT (Pq=1) carrying a zero value is rejected.
    let mut dqt = Vec::new();
    marker::write_marker(&mut dqt, marker::code::SOI);
    marker::write_segment_header(&mut dqt, marker::code::DQT, 2 + 1 + 128);
    dqt.push(0x10); // Pq=1, Tq=0
    dqt.extend_from_slice(&[0u8; 128]); // all-zero 16-bit values
    marker::write_marker(&mut dqt, marker::code::EOI);
    assert!(d(&dqt).is_err(), "16-bit DQT zero value");

    // SOS with a duplicate component selector.
    let mut sos = Vec::new();
    marker::write_marker(&mut sos, marker::code::SOI);
    quant::emit_dqt(&mut sos, &[(0, &dc8_quant())]);
    marker::write_sof(
        &mut sos,
        marker::code::SOF0,
        8,
        8,
        &[(1, 1, 1, 0), (2, 1, 1, 0)],
    );
    huffman::emit_dht(
        &mut sos,
        &[(0, 0, &huffman::STD_LUMA_DC), (1, 0, &huffman::STD_LUMA_AC)],
    );
    marker::write_sos(&mut sos, &[(1, 0, 0), (1, 0, 0)]); // component 1 twice
    marker::write_marker(&mut sos, marker::code::EOI);
    assert!(d(&sos).is_err(), "duplicate SOS component");

    // SOS appearing before any SOF.
    let early = [0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x08, 1, 1, 0x00, 0, 63, 0];
    assert!(d(&early).is_err(), "SOS before SOF");

    // A SOS with Ns=0 (empty component list) is rejected — a lenient count check would let it
    // through to a zero-component scan.
    let mut ns0 = Vec::new();
    marker::write_marker(&mut ns0, marker::code::SOI);
    quant::emit_dqt(&mut ns0, &[(0, &dc8_quant())]);
    marker::write_sof(&mut ns0, marker::code::SOF0, 8, 8, &[(1, 1, 1, 0)]);
    huffman::emit_dht(
        &mut ns0,
        &[(0, 0, &huffman::STD_LUMA_DC), (1, 0, &huffman::STD_LUMA_AC)],
    );
    // Hand-written SOS: Ls=6, Ns=0, Ss=0, Se=63, Ah|Al=0.
    ns0.extend_from_slice(&[0xFF, marker::code::SOS, 0x00, 0x06, 0x00, 0x00, 0x3F, 0x00]);
    marker::write_marker(&mut ns0, marker::code::EOI);
    assert!(d(&ns0).is_err(), "SOS Ns=0");
}
/// The static message carried by a decode error (`"ok"` for success) — used where a mutant
/// would change WHICH error is reported, not merely whether one is.
fn err_msg<T>(r: gamut_core::Result<T>) -> &'static str {
    match r {
        Err(error)
            if matches!(
                error.kind(),
                gamut_core::ErrorKind::InvalidInput | gamut_core::ErrorKind::Unsupported
            ) =>
        {
            error.static_message().unwrap_or("other")
        }
        Err(_) => "other",
        Ok(_) => "ok",
    }
}

/// Decodes as Gray8, returning the error message (or `"ok"`).
fn gray_msg(data: &[u8]) -> &'static str {
    err_msg(<JpegDecoder as DecodeImage<Gray8>>::decode_image(
        &JpegDecoder::new(),
        data,
    ))
}

#[test]
fn soi_validation_is_exact() {
    // A bare SOI passes the SOI check and fails at the NEXT marker read with that read's own
    // message — pinning the `len < 2` boundary (an off-by-one would misreport "missing SOI").
    assert_eq!(gray_msg(&[0xFF, 0xD8]), "JPEG: expected a marker");
    // Each half of the SOI check rejects independently, on an otherwise fully valid stream:
    // right prefix byte + wrong code, and wrong prefix byte + right code. A weakened check
    // would let either stream decode successfully.
    let mut not_soi = gray_stream(8, 8, &[flat(5)], None);
    not_soi[1] = 0xD0;
    assert_eq!(gray_msg(&not_soi), "JPEG: missing SOI marker");
    let mut not_ff = gray_stream(8, 8, &[flat(5)], None);
    not_ff[0] = 0x00;
    assert_eq!(gray_msg(&not_ff), "JPEG: missing SOI marker");
}

#[test]
fn truncation_after_entropy_reports_missing_marker_exactly() {
    // flat(64) codes to exactly 16 bits (cat-7 DC: 5+7, EOB: 4), so the scan consumes its final
    // data byte completely. Stripping the EOI must yield the end-of-scan message — an eagerly
    // over-fetching bit reader (fetching when the buffered bits already suffice) would hit EOF
    // mid-block and misreport truncated entropy data instead.
    let full = gray_stream(8, 8, &[flat(64)], None);
    assert_eq!(
        gray_msg(&full[..full.len() - 2]),
        "JPEG: missing marker after scan"
    );
}

#[test]
fn missing_block_decodes_from_all_ones_padding() {
    // 8×16 gray declares two blocks but the entropy codes only one: the second block is decoded
    // from the reader's 1-padding past the EOI marker (§F.2.2.5) and must fail as an undecodable
    // all-ones Huffman walk. Pins the padding VALUE — corrupted padding (0-bits) would decode
    // spurious category-0 blocks and succeed.
    let (ldc, lac, ..) = std_enc();
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    quant::emit_dqt(&mut jpeg, &[(0, &dc8_quant())]);
    marker::write_sof(&mut jpeg, marker::code::SOF0, 8, 16, &[(1, 1, 1, 0)]);
    huffman::emit_dht(
        &mut jpeg,
        &[(0, 0, &huffman::STD_LUMA_DC), (1, 0, &huffman::STD_LUMA_AC)],
    );
    marker::write_sos(&mut jpeg, &[(1, 0, 0)]);
    jpeg.extend_from_slice(&entropy(&[(0, flat(7))], &[(ldc, lac)]));
    marker::write_marker(&mut jpeg, marker::code::EOI);
    assert_eq!(gray_msg(&jpeg), "JPEG: undecodable Huffman code");
}

/// Searches for a flat-DC + tail-coefficient block whose entropy segment ends in a stuffed
/// `0xFF 0x00` pair (the 1-padding completes the final byte to `0xFF`, which the writer stuffs).
/// Returns the block; panics if no combination in the small search space aligns.
fn block_with_stuffed_tail() -> [i32; 64] {
    let (ldc, lac, ..) = std_enc();
    for dc in 0..512 {
        for tail in [1i32, 3, 7, 15, 31] {
            let mut b = [0i32; 64];
            b[0] = dc;
            b[63] = tail; // natural 63 == zig-zag 63: last coefficient, suppresses EOB
            let mut out = Vec::new();
            let mut w = BitWriter::new(&mut out);
            emit_block(&mut w, &b, &mut 0, &ldc, &lac);
            w.flush();
            if out.len() >= 2 && out[out.len() - 2..] == [0xFF, 0x00] {
                return b;
            }
        }
    }
    panic!("no block aligned to a stuffed 0xFF tail");
}

#[test]
fn dnl_end_detection_survives_stuffed_tail_and_fill_bytes() {
    // A Y=0 frame whose entropy ends in a stuffed 0xFF 0x00 pair, with a fill 0xFF before the
    // DNL marker: the end-of-data peek must byte-align past the stuffed pair, skip the fill, and
    // stop at DNL. This makes the peek's forward lookahead and fill-skip both load-bearing (a
    // backwards peek would see the stuffed 0x00 and keep decoding).
    let block = block_with_stuffed_tail();
    let mut jpeg = gray_stream(8, 0, &[block], Some((4, 8)));
    let dnl = jpeg.windows(2).position(|w| w == [0xFF, 0xDC]).unwrap();
    jpeg.insert(dnl, 0xFF); // fill byte: 0xFF 0xFF 0xDC
    let out: ImageBuf<Gray8> = JpegDecoder::new().decode_image(&jpeg).unwrap();
    assert_eq!(out.dimensions(), gamut_core::Dimensions::new(8, 8).unwrap());
}

/// Builds a single-component (gray) 8-wide stream with restart interval 1 (an RSTm between every
/// MCU row), coding one flat block per row (predictor resets each interval). `y_field` goes in the
/// SOF `Y`; an optional raw DNL segment (`len`/`nl`) follows the entropy, then EOI.
fn gray_restart_stream(blocks: &[[i32; 64]], y_field: u16, dnl: Option<(u16, u16)>) -> Vec<u8> {
    let (ldc, lac, ..) = std_enc();
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    quant::emit_dqt(&mut jpeg, &[(0, &dc8_quant())]);
    marker::write_sof(&mut jpeg, marker::code::SOF0, 8, y_field, &[(1, 1, 1, 0)]);
    huffman::emit_dht(
        &mut jpeg,
        &[(0, 0, &huffman::STD_LUMA_DC), (1, 0, &huffman::STD_LUMA_AC)],
    );
    marker::write_dri(&mut jpeg, 1); // restart after every MCU
    marker::write_sos(&mut jpeg, &[(1, 0, 0)]);
    for (i, blk) in blocks.iter().enumerate() {
        let mut seg = Vec::new();
        let mut w = BitWriter::new(&mut seg);
        let mut pred = 0i32; // predictor resets at each restart interval (§E.2.5)
        emit_block(&mut w, blk, &mut pred, &ldc, &lac);
        w.flush();
        jpeg.extend_from_slice(&seg);
        // No trailing restart after the final MCU (a complete scan never emits one).
        if i + 1 < blocks.len() {
            marker::write_marker(&mut jpeg, marker::code::RST0 + (i as u8 & 7));
        }
    }
    if let Some((len, nl)) = dnl {
        marker::write_segment_header(&mut jpeg, marker::code::DNL, usize::from(len));
        jpeg.extend_from_slice(&nl.to_be_bytes());
    }
    marker::write_marker(&mut jpeg, marker::code::EOI);
    jpeg
}

#[test]
fn zero_height_with_restarts_is_not_truncated_at_restart_boundary() {
    // A Y=0 (DNL) frame that uses restart intervals: each RSTm falls exactly on an MCU-row start.
    // The end-of-data heuristic must NOT mistake a restart marker for the end of the scan — a
    // complete scan never emits a trailing RST, so an RSTm always precedes more MCUs. The DNL
    // form (height deferred) must decode identically to the explicit-Y form (no DNL). Before the
    // fix, the Y=0 form truncated after the first block and failed the plane-coverage check.
    let blocks = [flat(10), flat(-30), flat(20)];
    let deferred = gray_restart_stream(&blocks, 0, Some((4, 24)));
    let explicit = gray_restart_stream(&blocks, 24, None);
    let a: ImageBuf<Gray8> = JpegDecoder::new().decode_image(&deferred).unwrap();
    let b: ImageBuf<Gray8> = JpegDecoder::new().decode_image(&explicit).unwrap();
    assert_eq!(a.dimensions(), gamut_core::Dimensions::new(8, 24).unwrap());
    assert_eq!(a, b);
    // Spot-check the three block rows reconstruct to 128 + DC (dc8_quant step 8).
    assert!(a.as_samples()[..64].iter().all(|&s| s == 138)); // 128 + 10
    assert!(a.as_samples()[64..128].iter().all(|&s| s == 98)); // 128 − 30
    assert!(a.as_samples()[128..].iter().all(|&s| s == 148)); // 128 + 20
}

#[test]
fn info_and_decode_classify_stray_markers_exactly() {
    // info() on SOI+EOI (no frame header): the SOS/EOI arm's own message — a deleted arm would
    // fall into the skip-segment path and misreport a truncated segment.
    assert_eq!(
        err_msg(JpegDecoder::new().info(&[0xFF, 0xD8, 0xFF, 0xD9])),
        "JPEG: no frame header before scan/end"
    );
    // info() on a standalone TEM after SOI: the standalone-marker arm's own message.
    assert_eq!(
        err_msg(JpegDecoder::new().info(&[0xFF, 0xD8, 0xFF, 0x01, 0xFF, 0xD9])),
        "JPEG: unexpected standalone marker"
    );
    // Decode: a TEM outside a scan is the decode loop's own standalone-marker message.
    let mut s = gray_stream(8, 8, &[flat(1)], None);
    let dqt = s.windows(2).position(|w| w == [0xFF, 0xDB]).unwrap();
    s.splice(dqt..dqt, [0xFF, 0x01]);
    assert_eq!(
        gray_msg(&s),
        "JPEG: unexpected standalone marker outside a scan"
    );
}

/// Builds a 20×12 4:2:0 stream (luma 2×2, chroma 1×1) whose luma block grid is NOT MCU-aligned
/// (20 = 1¼ MCUs wide): non-interleaved luma is 3×2 blocks (§A.2.2, ceil(20/8)×ceil(12/8)) while
/// the interleaved walk is 4×2 (2 MCUs × 2 blocks, partial-MCU completion). `luma(bx, by)` and
/// `chroma(ci, bx)` supply each block's coefficients by grid position.
fn ycbcr420_20x12(interleaved: bool) -> Vec<u8> {
    let luma = |bx: i32, by: i32| {
        let mut b = [0i32; 64];
        b[0] = bx * 3 + by * 5 - 4;
        b[1] = bx - by;
        b
    };
    let chroma = |ci: i32, bx: i32| {
        let mut b = [0i32; 64];
        b[0] = ci * 6 - 3 + bx;
        b
    };
    let (ldc, lac, cdc, cac) = std_enc();
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    marker::write_app0_jfif(&mut jpeg, marker::DensityUnit::AspectRatio, 1, 1);
    quant::emit_dqt(&mut jpeg, &[(0, &[1u16; 64]), (1, &[1u16; 64])]);
    marker::write_sof(
        &mut jpeg,
        marker::code::SOF0,
        20,
        12,
        &[(1, 2, 2, 0), (2, 1, 1, 1), (3, 1, 1, 1)],
    );
    huffman::emit_dht(
        &mut jpeg,
        &[
            (0, 0, &huffman::STD_LUMA_DC),
            (1, 0, &huffman::STD_LUMA_AC),
            (0, 1, &huffman::STD_CHROMA_DC),
            (1, 1, &huffman::STD_CHROMA_AC),
        ],
    );
    if interleaved {
        marker::write_sos(&mut jpeg, &[(1, 0, 0), (2, 1, 1), (3, 1, 1)]);
        // 2×1 MCUs; per MCU: luma (2×2 blocks row-major), then Cb, then Cr (§A.2.3).
        let mut order = Vec::new();
        for mx in 0..2i32 {
            for by in 0..2i32 {
                for bx in 0..2i32 {
                    order.push((0usize, luma(mx * 2 + bx, by)));
                }
            }
            order.push((1, chroma(1, mx)));
            order.push((2, chroma(2, mx)));
        }
        let tables = [
            (ldc.clone(), lac.clone()),
            (cdc.clone(), cac.clone()),
            (cdc, cac),
        ];
        jpeg.extend_from_slice(&entropy(&order, &tables));
    } else {
        // Luma scan: 3×2 blocks over the COMPONENT's own grid, row-major (§A.2.2).
        marker::write_sos(&mut jpeg, &[(1, 0, 0)]);
        let mut order = Vec::new();
        for by in 0..2i32 {
            for bx in 0..3i32 {
                order.push((0usize, luma(bx, by)));
            }
        }
        jpeg.extend_from_slice(&entropy(&order, &[(ldc, lac)]));
        // Chroma scans: comp 10×6 → 2×1 blocks each.
        marker::write_sos(&mut jpeg, &[(2, 1, 1)]);
        let cb: Vec<(usize, [i32; 64])> = (0..2).map(|bx| (0usize, chroma(1, bx))).collect();
        jpeg.extend_from_slice(&entropy(&cb, &[(cdc.clone(), cac.clone())]));
        marker::write_sos(&mut jpeg, &[(3, 1, 1)]);
        let cr: Vec<(usize, [i32; 64])> = (0..2).map(|bx| (0usize, chroma(2, bx))).collect();
        jpeg.extend_from_slice(&entropy(&cr, &[(cdc, cac)]));
    }
    marker::write_marker(&mut jpeg, marker::code::EOI);
    jpeg
}

#[test]
fn non_aligned_420_non_interleaved_matches_interleaved() {
    // 20×12 4:2:0: the luma block grid is not MCU-aligned, so a decoder that walked a
    // non-interleaved scan with the interleaved MCU geometry would consume the wrong number of
    // blocks (8 vs 6) and misplace every sample. The two encodings of the same content must
    // decode identically over the visible region.
    let a: ImageBuf<Rgb8> = JpegDecoder::new()
        .decode_image(&ycbcr420_20x12(true))
        .unwrap();
    let b: ImageBuf<Rgb8> = JpegDecoder::new()
        .decode_image(&ycbcr420_20x12(false))
        .unwrap();
    assert_eq!(a.dimensions(), gamut_core::Dimensions::new(20, 12).unwrap());
    assert_eq!(a, b);
}

// --- Progressive (SOF2) hand-built streams -------------------------------------------------
//
// These build progressive byte streams from the crate's writers plus small test-only entropy
// emitters that mirror the T.81 Annex G encoding procedures (Figures G.3/G.4/G.6 for the AC
// first pass, Figure G.7 for AC refinement, §G.1.2.1/§G.1.2.3 for DC). They pin the progressive
// decoder against independently computed expectations and against the sequential twin, ground
// the successive-approximation and EOBRUN edge cases the oracle battery cannot isolate, and
// exercise the scan-ordering validation corpus.

/// Writes a SOF2 (progressive) frame header.
fn write_sof2(out: &mut Vec<u8>, w: u16, h: u16, comps: &[(u8, u8, u8, u8)]) {
    marker::write_sof(out, marker::code::SOF2, w, h, comps);
}

/// Writes a progressive SOS header carrying the band `[Ss..=Se]` and precision `(Ah, Al)`.
fn write_sos_prog(out: &mut Vec<u8>, comps: &[(u8, u8, u8)], ss: u8, se: u8, ah: u8, al: u8) {
    marker::write_segment_header(out, marker::code::SOS, 6 + 2 * comps.len());
    out.push(comps.len() as u8);
    for &(cs, td, ta) in comps {
        out.push(cs);
        out.push(marker::pack_nibbles(td, ta));
    }
    out.push(ss);
    out.push(se);
    out.push(marker::pack_nibbles(ah, al));
}

/// DC first pass (§G.1.2.1): DPCM of the point-transformed DC (arithmetic-shift-right by `al`,
/// §A.4), coded with the DC Huffman table.
fn pg_dc_first(w: &mut BitWriter, blocks: &[[i32; 64]], al: u8, dc: &EncTable, pred: &mut i32) {
    for blk in blocks {
        let dcv = blk[0] >> al;
        let diff = dcv - *pred;
        *pred = dcv;
        let cat = magcat(diff);
        let (c, l) = dc.lookup(cat).unwrap();
        w.write_bits(c, l);
        w.write_bits(addbits(diff, cat), cat);
    }
}

/// DC refinement (§G.1.2.3): one raw bit per block — the next lower bit of the DC coefficient.
fn pg_dc_refine(w: &mut BitWriter, blocks: &[[i32; 64]], al: u8) {
    for blk in blocks {
        w.write_bits(((blk[0] >> al) & 1) as u16, 1);
    }
}

/// The size (appended-bit count) of an EOB run and its symbol, then flush it (Figure G.4).
fn pg_flush_eobrun(w: &mut BitWriter, eobrun: &mut u32, ac: &EncTable) {
    if *eobrun == 0 {
        return;
    }
    let e = *eobrun;
    let n = 31 - e.leading_zeros(); // EOBSIZE = floor(log2(run))
    let (c, l) = ac.lookup((n as u8) << 4).unwrap();
    w.write_bits(c, l);
    if n > 0 {
        w.write_bits((e & ((1u32 << n) - 1)) as u16, n as u8);
    }
    *eobrun = 0;
}

/// AC first pass over one scan's blocks (§G.1.2.2, Figure G.3): run/size symbols within the band
/// `[ss..=se]` on the point-transformed (integer-divide-by-2^al) coefficients, with EOB runs
/// accumulated across blocks.
fn pg_ac_first(
    w: &mut BitWriter,
    blocks: &[[i32; 64]],
    ss: usize,
    se: usize,
    al: u8,
    ac: &EncTable,
) {
    let mut eobrun = 0u32;
    for blk in blocks {
        let mut run = 0usize;
        for k in ss..=se {
            let coef = blk[ZIGZAG[k]];
            // Point transform: integer divide by 2^al, rounding toward zero (§A.4).
            let v = if coef < 0 {
                -((-coef) >> al)
            } else {
                coef >> al
            };
            if v == 0 {
                run += 1;
                continue;
            }
            pg_flush_eobrun(w, &mut eobrun, ac);
            while run >= 16 {
                let (c, l) = ac.lookup(0xF0).unwrap();
                w.write_bits(c, l);
                run -= 16;
            }
            let cat = magcat(v);
            let (c, l) = ac.lookup(((run as u8) << 4) | cat).unwrap();
            w.write_bits(c, l);
            w.write_bits(addbits(v, cat), cat);
            run = 0;
        }
        if run > 0 {
            eobrun += 1;
        }
    }
    pg_flush_eobrun(w, &mut eobrun, ac);
}

/// AC refinement over one scan's blocks (§G.1.2.3, Figure G.7 — the libjpeg-faithful buffered
/// correction-bit encoder). Correction bits for non-zero-history coefficients are buffered and
/// appended after the associated ZRL / newly-nonzero symbol or the trailing EOB run.
fn pg_ac_refine(
    w: &mut BitWriter,
    blocks: &[[i32; 64]],
    ss: usize,
    se: usize,
    al: u8,
    ac: &EncTable,
) {
    let mut eobrun = 0u32;
    let mut be: Vec<u16> = Vec::new(); // buffered correction bits for pending EOB-run blocks
    for blk in blocks {
        // Point-transformed absolute values and the EOB (last newly-nonzero) index.
        let mut absv = [0i32; 64];
        let mut eob = 0usize;
        for k in ss..=se {
            let t = blk[ZIGZAG[k]].abs() >> al;
            absv[k] = t;
            if t == 1 {
                eob = k;
            }
        }
        let mut run = 0usize;
        let mut br: Vec<u16> = Vec::new(); // this block's pending correction bits
        for k in ss..=se {
            let t = absv[k];
            if t == 0 {
                run += 1;
                continue;
            }
            while run > 15 && k <= eob {
                pg_flush_eobrun(w, &mut eobrun, ac);
                for &b in &be {
                    w.write_bits(b, 1);
                }
                be.clear();
                let (c, l) = ac.lookup(0xF0).unwrap();
                w.write_bits(c, l);
                run -= 16;
                for &b in &br {
                    w.write_bits(b, 1);
                }
                br.clear();
            }
            if t > 1 {
                // Non-zero-history coefficient: buffer its correction bit (bit al of |coef|).
                br.push((t & 1) as u16);
                continue;
            }
            // Newly non-zero coefficient (|value| == 1 at this precision).
            pg_flush_eobrun(w, &mut eobrun, ac);
            for &b in &be {
                w.write_bits(b, 1);
            }
            be.clear();
            let (c, l) = ac.lookup(((run as u8) << 4) | 1).unwrap();
            w.write_bits(c, l);
            w.write_bits(u16::from(blk[ZIGZAG[k]] > 0), 1); // sign: 1 = positive
            for &b in &br {
                w.write_bits(b, 1);
            }
            br.clear();
            run = 0;
        }
        if run > 0 || !br.is_empty() {
            eobrun += 1;
            be.extend_from_slice(&br);
        }
    }
    pg_flush_eobrun(w, &mut eobrun, ac);
    for &b in &be {
        w.write_bits(b, 1);
    }
}

/// Flushes a `BitWriter` body and appends it to `jpeg`.
fn append_entropy(jpeg: &mut Vec<u8>, build: impl FnOnce(&mut BitWriter)) {
    let mut body = Vec::new();
    let mut w = BitWriter::new(&mut body);
    build(&mut w);
    w.flush();
    jpeg.extend_from_slice(&body);
}

/// A custom AC Huffman table carrying the EOBn run codes (`0x10` = EOB1, `0x20` = EOB2) that the
/// Annex K "typical" tables omit — needed to hand-code EOB runs longer than one block. Eight
/// symbols, all length-3 (a complete code): EOB0/1/2, run/size 0x01/0x02/0x03/0x12, and ZRL.
const PROG_AC: huffman::TableSpec = huffman::TableSpec {
    bits: [0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    values: &[0x00, 0x01, 0x02, 0x03, 0x10, 0x12, 0x20, 0xF0],
};

/// A single-component (gray) progressive stream prefix: SOI, DQT, SOF2, DHT (std luma DC + the
/// given AC table in destination 0).
fn prog_gray_prefix_ac(quant: &[u16; 64], x: u16, y: u16, ac: &huffman::TableSpec) -> Vec<u8> {
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    quant::emit_dqt(&mut jpeg, &[(0, quant)]);
    write_sof2(&mut jpeg, x, y, &[(1, 1, 1, 0)]);
    huffman::emit_dht(&mut jpeg, &[(0, 0, &huffman::STD_LUMA_DC), (1, 0, ac)]);
    jpeg
}

/// The common case: a prefix using the standard luma AC table.
fn prog_gray_prefix(quant: &[u16; 64], x: u16, y: u16) -> Vec<u8> {
    prog_gray_prefix_ac(quant, x, y, &huffman::STD_LUMA_AC)
}

/// A single-component (gray) SEQUENTIAL twin over the same coefficient blocks (block column,
/// top to bottom) — the reference every progressive stream must match exactly.
fn seq_gray(quant: &[u16; 64], x: u16, y: u16, blocks: &[[i32; 64]]) -> Vec<u8> {
    let (ldc, lac, ..) = std_enc();
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    quant::emit_dqt(&mut jpeg, &[(0, quant)]);
    marker::write_sof(&mut jpeg, marker::code::SOF0, x, y, &[(1, 1, 1, 0)]);
    huffman::emit_dht(
        &mut jpeg,
        &[(0, 0, &huffman::STD_LUMA_DC), (1, 0, &huffman::STD_LUMA_AC)],
    );
    marker::write_sos(&mut jpeg, &[(1, 0, 0)]);
    let order: Vec<(usize, [i32; 64])> = blocks.iter().map(|b| (0usize, *b)).collect();
    jpeg.extend_from_slice(&entropy(&order, &[(ldc, lac)]));
    marker::write_marker(&mut jpeg, marker::code::EOI);
    jpeg
}

fn decode_gray(jpeg: &[u8]) -> Vec<u8> {
    let out: ImageBuf<Gray8> = JpegDecoder::new().decode_image(jpeg).unwrap();
    out.as_samples().to_vec()
}

/// The first `n` scans of the longest progression T.81 §G.1.1.1 admits for one component — for
/// each of the 64 zig-zag positions a first pass at `Al = 13` and its 13 refinements, 896 scans —
/// over one all-zero 8 × 8 grey block, then EOI. Generated, not a fixture: ~10 bytes per scan.
fn longest_progression(n: usize) -> Vec<u8> {
    let (ldc, lac, ..) = std_enc();
    let block = [[0i32; 64]];
    let scans: Vec<(u8, u8, u8)> = (0..64u8)
        .flat_map(|k| {
            std::iter::once((k, 0, 13)).chain((0..13u8).rev().map(move |al| (k, al + 1, al)))
        })
        .collect();
    assert_eq!(scans.len(), 896);
    let mut jpeg = prog_gray_prefix(&quant::LUMINANCE, 8, 8);
    let mut pred = 0;
    for &(k, ah, al) in &scans[..n] {
        write_sos_prog(&mut jpeg, &[(1, 0, 0)], k, k, ah, al);
        let band = usize::from(k);
        append_entropy(&mut jpeg, |w| match (k, ah) {
            (0, 0) => pg_dc_first(w, &block, al, &ldc, &mut pred),
            (0, _) => pg_dc_refine(w, &block, al),
            (_, 0) => pg_ac_first(w, &block, band, band, al, &lac),
            _ => pg_ac_refine(w, &block, band, band, al, &lac),
        });
    }
    marker::write_marker(&mut jpeg, marker::code::EOI);
    jpeg
}

/// Decodes as Gray8 under `limits`, returning the error message (or `"ok"`).
fn gray_msg_under(limits: DecodeLimits, data: &[u8]) -> &'static str {
    err_msg(<JpegDecoder as DecodeImage<Gray8>>::decode_image(
        &JpegDecoder::new().with_limits(limits),
        data,
    ))
}

#[test]
fn a_progressive_frame_past_the_default_scan_limit_is_refused() {
    // Issue #1286: each scan walks the whole block grid, so 896 near-empty scan headers cost 896
    // full-grid passes. The default refuses the stream; the same stream is otherwise valid.
    let jpeg = longest_progression(896);
    assert!(jpeg.len() < 16 * 1024, "{} bytes", jpeg.len());
    assert_eq!(
        gray_msg(&jpeg),
        "JPEG: frame exceeds the scan limit",
        "default limits"
    );
    assert_eq!(
        gray_msg_under(DecodeLimits::new().with_max_scans(896), &jpeg),
        "ok",
        "raised limit"
    );
}

#[test]
fn the_scan_limit_admits_exactly_max_scans_and_refuses_one_more() {
    let limits = DecodeLimits::new().with_max_scans(15);
    assert_eq!(gray_msg_under(limits, &longest_progression(15)), "ok");
    assert_eq!(
        gray_msg_under(limits, &longest_progression(16)),
        "JPEG: frame exceeds the scan limit"
    );
    // The default bound sits at exactly 500.
    assert_eq!(gray_msg(&longest_progression(500)), "ok");
    assert_eq!(
        gray_msg(&longest_progression(501)),
        "JPEG: frame exceeds the scan limit"
    );
}

/// A progressive stream whose DC first pass (`Al = 1`) codes every block of the frame's grid as a
/// zero difference -- `00` in the standard DC table, so all-zero bytes -- followed by a DC
/// refinement scan of a single entropy byte, whose remaining blocks decode from the `1`-padding
/// past its marker. `comps` are `(Hi, Vi)`, all coded in one interleaved scan when there are
/// several; `blocks` is the block count of that scan's walk.
fn one_byte_dc_refinement(x: u16, y: u16, comps: &[(u8, u8)], blocks: usize) -> Vec<u8> {
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    quant::emit_dqt(&mut jpeg, &[(0, &quant::LUMINANCE)]);
    let sof: Vec<_> = (1u8..)
        .zip(comps)
        .map(|(id, &(h, v))| (id, h, v, 0))
        .collect();
    write_sof2(&mut jpeg, x, y, &sof);
    huffman::emit_dht(&mut jpeg, &[(0, 0, &huffman::STD_LUMA_DC)]);
    let sos: Vec<_> = sof.iter().map(|&(id, ..)| (id, 0, 0)).collect();
    write_sos_prog(&mut jpeg, &sos, 0, 0, 0, 1);
    jpeg.resize(jpeg.len() + blocks.div_ceil(4), 0);
    write_sos_prog(&mut jpeg, &sos, 0, 0, 1, 0);
    jpeg.push(0);
    marker::write_marker(&mut jpeg, marker::code::EOI);
    jpeg
}

#[test]
fn a_progressive_scan_past_its_entropy_capacity_is_refused() {
    // Issue #1322: one entropy byte codes at most 17 475 blocks (an EOB14 run is 32 767 blocks
    // for 15 bits, T.81 §G.1.2.2). A one-component scan walks the component's own block grid:
    // 233 × 75 = 17 475 blocks are admitted, 68 × 257 = 17 476 refused.
    let refused = "JPEG: progressive scan visits more blocks than its entropy data can code";
    assert_eq!(
        gray_msg(&one_byte_dc_refinement(233 * 8, 75 * 8, &[(1, 1)], 17_475)),
        "ok"
    );
    assert_eq!(
        gray_msg(&one_byte_dc_refinement(68 * 8, 257 * 8, &[(1, 1)], 17_476)),
        refused
    );
    // An interleaved scan walks the MCU grid, `Hi × Vi` blocks per component per MCU: with
    // sampling (1, 2), (1, 1), (1, 1) that is four, so 48 × 91 MCUs of 8 × 16 samples are 17 472
    // visits, admitted, and 17 × 257 MCUs are 17 476, refused.
    let rgb_msg = |jpeg: &[u8]| {
        err_msg(<JpegDecoder as DecodeImage<Rgb8>>::decode_image(
            &JpegDecoder::new(),
            jpeg,
        ))
    };
    let sampling = [(1, 2), (1, 1), (1, 1)];
    assert_eq!(
        rgb_msg(&one_byte_dc_refinement(48 * 8, 91 * 16, &sampling, 17_472)),
        "ok"
    );
    assert_eq!(
        rgb_msg(&one_byte_dc_refinement(17 * 8, 257 * 16, &sampling, 17_476)),
        refused
    );
}

#[test]
fn progressive_dc_then_ac_first_matches_sequential() {
    // Spectral selection with no successive approximation (Al = 0): a DC-only scan followed by
    // one full AC-band scan reconstructs the exact pixels of the equivalent single-scan
    // sequential file. Pins the coefficient accumulation, the DC/AC scan split, and the EOB0
    // block terminator.
    let quant = quant::LUMINANCE;
    let mut c = [0i32; 64];
    c[0] = 5;
    c[ZIGZAG[1]] = -3;
    c[ZIGZAG[5]] = 2;
    c[ZIGZAG[20]] = 1;
    let (ldc, lac, ..) = std_enc();

    let mut prog = prog_gray_prefix(&quant, 8, 8);
    write_sos_prog(&mut prog, &[(1, 0, 0)], 0, 0, 0, 0);
    let mut pred = 0;
    append_entropy(&mut prog, |w| pg_dc_first(w, &[c], 0, &ldc, &mut pred));
    write_sos_prog(&mut prog, &[(1, 0, 0)], 1, 63, 0, 0);
    append_entropy(&mut prog, |w| pg_ac_first(w, &[c], 1, 63, 0, &lac));
    marker::write_marker(&mut prog, marker::code::EOI);

    assert_eq!(
        decode_gray(&prog),
        decode_gray(&seq_gray(&quant, 8, 8, &[c]))
    );
}

#[test]
fn progressive_successive_approximation_matches_full_precision() {
    // A full successive-approximation progression (DC first Al=1 + DC refine Al=0, AC first
    // Al=1 + AC refine Al=0) must reconstruct the exact same block as the full-precision
    // sequential twin. Coefficients are chosen to exercise every refinement path: an even AC
    // (correction bit 0), an odd AC ≥ 2 (correction bit 1), a magnitude-1 AC (newly nonzero in
    // the refinement scan), and a negative AC.
    let quant = [1u16; 64];
    let mut c = [0i32; 64];
    c[0] = 5; // odd DC
    c[ZIGZAG[1]] = 4; // even, |>>1| = 2 → correction bit 0
    c[ZIGZAG[2]] = 5; // odd ≥ 2 → correction bit 1
    c[ZIGZAG[3]] = 1; // magnitude 1 → newly nonzero in the Al=0 refinement
    c[ZIGZAG[4]] = -3; // odd negative → correction bit 1, sign preserved
    let (ldc, lac, ..) = std_enc();

    let mut prog = prog_gray_prefix(&quant, 8, 8);
    // DC first (Al = 1) then DC refine (Al = 0).
    write_sos_prog(&mut prog, &[(1, 0, 0)], 0, 0, 0, 1);
    let mut pred = 0;
    append_entropy(&mut prog, |w| pg_dc_first(w, &[c], 1, &ldc, &mut pred));
    write_sos_prog(&mut prog, &[(1, 0, 0)], 0, 0, 1, 0);
    append_entropy(&mut prog, |w| pg_dc_refine(w, &[c], 0));
    // AC first (Al = 1) then AC refine (Al = 0).
    write_sos_prog(&mut prog, &[(1, 0, 0)], 1, 63, 0, 1);
    append_entropy(&mut prog, |w| pg_ac_first(w, &[c], 1, 63, 1, &lac));
    write_sos_prog(&mut prog, &[(1, 0, 0)], 1, 63, 1, 0);
    append_entropy(&mut prog, |w| pg_ac_refine(w, &[c], 1, 63, 0, &lac));
    marker::write_marker(&mut prog, marker::code::EOI);

    assert_eq!(
        decode_gray(&prog),
        decode_gray(&seq_gray(&quant, 8, 8, &[c]))
    );
}

#[test]
fn progressive_eobrun_spans_multiple_blocks() {
    // Three blocks whose AC bands are entirely zero, then a fourth with a nonzero AC: the first
    // pass must encode an EOB run of 3 (EOB1 + one appended bit) that the decoder unwinds across
    // the three all-zero blocks before decoding the fourth. Matches the sequential twin exactly.
    let quant = quant::LUMINANCE;
    let blocks = [flat(10), flat(-20), flat(30), {
        let mut b = flat(-5);
        b[ZIGZAG[1]] = 4; // a nonzero AC in the fourth block flushes the EOB run
        b
    }];
    let (ldc, ..) = std_enc();
    let pac = EncTable::from_spec(&PROG_AC);

    let mut prog = prog_gray_prefix_ac(&quant, 8, 32, &PROG_AC);
    write_sos_prog(&mut prog, &[(1, 0, 0)], 0, 0, 0, 0);
    let mut pred = 0;
    append_entropy(&mut prog, |w| pg_dc_first(w, &blocks, 0, &ldc, &mut pred));
    write_sos_prog(&mut prog, &[(1, 0, 0)], 1, 63, 0, 0);
    append_entropy(&mut prog, |w| pg_ac_first(w, &blocks, 1, 63, 0, &pac));
    marker::write_marker(&mut prog, marker::code::EOI);

    assert_eq!(
        decode_gray(&prog),
        decode_gray(&seq_gray(&quant, 8, 32, &blocks))
    );
}

#[test]
fn progressive_ac_scan_restart_resets_eobrun() {
    // A four-block AC scan with restart interval 2 (an RST between blocks 1 and 2). Blocks 0/1
    // have zero AC (an EOB run flushed at the interval end); block 2 opens the next interval
    // with a nonzero AC. Decoding must match the sequential twin — exercising restart-marker
    // consumption, DC-predictor reset, and the EOBRUN reset at the interval boundary.
    let quant = quant::LUMINANCE;
    let blocks = [
        flat(6),
        flat(-6),
        {
            let mut b = flat(12);
            b[ZIGZAG[2]] = 3;
            b
        },
        flat(9),
    ];
    let (ldc, ..) = std_enc();
    let pac = EncTable::from_spec(&PROG_AC);

    let mut prog = prog_gray_prefix_ac(&quant, 8, 32, &PROG_AC);
    marker::write_dri(&mut prog, 2);
    // DC scan, restart every 2 MCUs: predictor resets at the interval boundary.
    write_sos_prog(&mut prog, &[(1, 0, 0)], 0, 0, 0, 0);
    let mut pred = 0;
    append_entropy(&mut prog, |w| {
        pg_dc_first(w, &blocks[..2], 0, &ldc, &mut pred)
    });
    marker::write_marker(&mut prog, marker::code::RST0);
    let mut pred = 0;
    append_entropy(&mut prog, |w| {
        pg_dc_first(w, &blocks[2..], 0, &ldc, &mut pred)
    });
    // AC scan, same restart interval: each interval's EOB run is flushed independently.
    write_sos_prog(&mut prog, &[(1, 0, 0)], 1, 63, 0, 0);
    append_entropy(&mut prog, |w| pg_ac_first(w, &blocks[..2], 1, 63, 0, &pac));
    marker::write_marker(&mut prog, marker::code::RST0);
    append_entropy(&mut prog, |w| pg_ac_first(w, &blocks[2..], 1, 63, 0, &pac));
    marker::write_marker(&mut prog, marker::code::EOI);

    // Sequential twin also uses restart interval 2 (identical coefficients, DC reset per RST).
    assert_eq!(
        decode_gray(&prog),
        decode_gray(&seq_gray_restart(&quant, 8, 32, &blocks, 2))
    );
}

/// A gray sequential twin with a restart interval (one block per MCU column).
fn seq_gray_restart(quant: &[u16; 64], x: u16, y: u16, blocks: &[[i32; 64]], ri: u16) -> Vec<u8> {
    let (ldc, lac, ..) = std_enc();
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    quant::emit_dqt(&mut jpeg, &[(0, quant)]);
    marker::write_sof(&mut jpeg, marker::code::SOF0, x, y, &[(1, 1, 1, 0)]);
    huffman::emit_dht(
        &mut jpeg,
        &[(0, 0, &huffman::STD_LUMA_DC), (1, 0, &huffman::STD_LUMA_AC)],
    );
    marker::write_dri(&mut jpeg, ri);
    marker::write_sos(&mut jpeg, &[(1, 0, 0)]);
    let mut rst = 0u8;
    for (i, chunk) in blocks.chunks(usize::from(ri)).enumerate() {
        if i > 0 {
            marker::write_marker(&mut jpeg, marker::code::RST0 + (rst & 7));
            rst += 1;
        }
        let order: Vec<(usize, [i32; 64])> = chunk.iter().map(|b| (0usize, *b)).collect();
        jpeg.extend_from_slice(&entropy(&order, &[(ldc.clone(), lac.clone())]));
    }
    marker::write_marker(&mut jpeg, marker::code::EOI);
    jpeg
}

/// One scan descriptor for [`prog_scans`]: `(components, (ss, se, ah, al), entropy_body)`.
type ScanDesc<'a> = (&'a [(u8, u8, u8)], (u8, u8, u8, u8), Vec<u8>);

/// Assembles a minimal progressive gray stream from raw scan descriptors for the validation
/// corpus.
fn prog_scans(quant: &[u16; 64], x: u16, y: u16, scans: &[ScanDesc]) -> Vec<u8> {
    let mut jpeg = prog_gray_prefix(quant, x, y);
    for (comps, (ss, se, ah, al), body) in scans {
        write_sos_prog(&mut jpeg, comps, *ss, *se, *ah, *al);
        jpeg.extend_from_slice(body);
    }
    marker::write_marker(&mut jpeg, marker::code::EOI);
    jpeg
}

/// The entropy body of a single-block gray DC first scan (used to satisfy the DC-precedes-AC
/// rule in the validation corpus).
fn dc_first_body(dc: i32) -> Vec<u8> {
    let (ldc, ..) = std_enc();
    let mut body = Vec::new();
    let mut w = BitWriter::new(&mut body);
    let mut pred = 0;
    pg_dc_first(&mut w, &[flat(dc)], 0, &ldc, &mut pred);
    w.flush();
    body
}

#[test]
fn progressive_scan_ordering_is_validated() {
    let quant = quant::LUMINANCE;
    let d = |b: &[u8]| <JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), b);

    // An AC scan before any DC scan of the component → InvalidInput (§G.1.1.1.1).
    let ac_before_dc = prog_scans(&quant, 8, 8, &[(&[(1, 0, 0)], (1, 63, 0, 0), Vec::new())]);
    assert!(matches!(
        d(&ac_before_dc),
        Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
    ));

    // A refinement scan of a band whose first pass never happened → InvalidInput. DC first, then
    // an AC *refinement* (Ah=1, Al=0) with no AC first pass.
    let refine_first = prog_scans(
        &quant,
        8,
        8,
        &[
            (&[(1, 0, 0)], (0, 0, 0, 0), dc_first_body(3)),
            (&[(1, 0, 0)], (1, 63, 1, 0), Vec::new()),
        ],
    );
    assert!(matches!(
        d(&refine_first),
        Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
    ));

    // The same band coded twice at the first pass (overlap) → InvalidInput. DC first, AC band
    // [1..5] first pass, then AC band [3..8] first pass overlapping at 3..5.
    let overlap = prog_scans(
        &quant,
        8,
        8,
        &[
            (&[(1, 0, 0)], (0, 0, 0, 0), dc_first_body(3)),
            (&[(1, 0, 0)], (1, 5, 0, 0), ac_eob_body()),
            (&[(1, 0, 0)], (3, 8, 0, 0), ac_eob_body()),
        ],
    );
    assert!(matches!(
        d(&overlap),
        Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
    ));

    // A multi-component AC scan (Ns = 2) is rejected at header parse (§B.2.3).
    let multi_ac = {
        let mut j = prog_gray_prefix(&quant, 8, 8);
        write_sos_prog(&mut j, &[(1, 0, 0), (1, 0, 0)], 1, 63, 0, 0);
        marker::write_marker(&mut j, marker::code::EOI);
        j
    };
    assert!(matches!(
        d(&multi_ac),
        Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
    ));

    // EOI after a DC-only scan leaves the frame renderable (partial-render policy): decode Ok.
    let dc_only = prog_scans(
        &quant,
        8,
        8,
        &[(&[(1, 0, 0)], (0, 0, 0, 0), dc_first_body(4))],
    );
    assert!(d(&dc_only).is_ok());
}

/// A single-block AC first-pass entropy body that codes an immediate EOB (empty band).
fn ac_eob_body() -> Vec<u8> {
    let (_, lac, ..) = std_enc();
    let mut body = Vec::new();
    let mut w = BitWriter::new(&mut body);
    pg_ac_first(&mut w, &[flat(0)], 1, 63, 0, &lac);
    w.flush();
    body
}

#[test]
fn progressive_missing_dc_component_is_rejected() {
    // A three-component progressive frame where only two components receive a DC scan: the third
    // never gets a baseline, so the partial-render policy rejects the frame as InvalidInput.
    let (ldc, ..) = std_enc();
    let quant = [1u16; 64];
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    quant::emit_dqt(&mut jpeg, &[(0, &quant)]);
    write_sof2(&mut jpeg, 8, 8, &[(1, 1, 1, 0), (2, 1, 1, 0), (3, 1, 1, 0)]);
    huffman::emit_dht(&mut jpeg, &[(0, 0, &huffman::STD_LUMA_DC)]);
    // Interleaved DC scan over only components 1 and 2 (component 3 omitted).
    write_sos_prog(&mut jpeg, &[(1, 0, 0), (2, 0, 0)], 0, 0, 0, 0);
    append_entropy(&mut jpeg, |w| {
        let mut pred = [0i32; 2];
        pg_dc_first(w, &[flat(3)], 0, &ldc, &mut pred[0]);
        pg_dc_first(w, &[flat(4)], 0, &ldc, &mut pred[1]);
    });
    marker::write_marker(&mut jpeg, marker::code::EOI);
    assert!(matches!(
        <JpegDecoder as DecodeImage<Rgb8>>::decode_image(&JpegDecoder::new(), &jpeg),
        Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
    ));
}

#[test]
fn progressive_zero_height_is_unsupported() {
    // A Y=0 (DNL-deferred height) progressive frame is a clean Unsupported error (see STATUS.md
    // — the coefficient buffers need the full block grid before the first scan), never a panic.
    let quant = [1u16; 64];
    let mut jpeg = Vec::new();
    marker::write_marker(&mut jpeg, marker::code::SOI);
    quant::emit_dqt(&mut jpeg, &[(0, &quant)]);
    write_sof2(&mut jpeg, 8, 0, &[(1, 1, 1, 0)]);
    huffman::emit_dht(&mut jpeg, &[(0, 0, &huffman::STD_LUMA_DC)]);
    write_sos_prog(&mut jpeg, &[(1, 0, 0)], 0, 0, 0, 0);
    marker::write_marker(&mut jpeg, marker::code::EOI);
    assert!(matches!(
        <JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), &jpeg),
        Err(error) if error.kind() == gamut_core::ErrorKind::Unsupported
    ));
}

#[test]
fn progressive_truncated_mid_scan_errors_without_panic() {
    // Truncating a progressive stream inside the AC scan's entropy data must yield an Err (the
    // bit reader hits EOF with no terminating marker), never a panic.
    let quant = quant::LUMINANCE;
    let mut c = [0i32; 64];
    c[0] = 7;
    c[ZIGZAG[1]] = 5;
    let (ldc, lac, ..) = std_enc();
    let mut prog = prog_gray_prefix(&quant, 8, 8);
    write_sos_prog(&mut prog, &[(1, 0, 0)], 0, 0, 0, 0);
    let mut pred = 0;
    append_entropy(&mut prog, |w| pg_dc_first(w, &[c], 0, &ldc, &mut pred));
    write_sos_prog(&mut prog, &[(1, 0, 0)], 1, 63, 0, 0);
    append_entropy(&mut prog, |w| pg_ac_first(w, &[c], 1, 63, 0, &lac));
    // Drop the final EOI and the last entropy byte.
    let truncated = &prog[..prog.len() - 3];
    assert!(
        <JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), truncated).is_err()
    );
}

#[test]
fn progressive_dc_category_11_is_accepted() {
    // A DC first-pass difference of category 11 (the largest legal 8-bit DC category) must pass
    // the `t > 11` guard — pinning the boundary (a `>=` mutant would reject it). DC 1024 · step 8
    // → 8192, IDCT flat → 1024, +128 → clamps to 255.
    let quant = dc8_quant();
    let (ldc, ..) = std_enc();
    let mut prog = prog_gray_prefix(&quant, 8, 8);
    write_sos_prog(&mut prog, &[(1, 0, 0)], 0, 0, 0, 0);
    let mut pred = 0;
    append_entropy(&mut prog, |w| {
        pg_dc_first(w, &[flat(1024)], 0, &ldc, &mut pred)
    });
    marker::write_marker(&mut prog, marker::code::EOI);
    assert!(decode_gray(&prog).iter().all(|&v| v == 255));
}

#[test]
fn progressive_ac_first_run_at_and_past_band_end() {
    // In an AC band [1..=5], a run/size symbol whose run lands the index exactly on Se (0x41 =
    // run 4, size 1, from k=1 → k=5) is legal and places a coefficient; a run that overshoots
    // (0xF1 = run 15 → k=16 > 5) is rejected. Together these pin `k > se` at its boundary.
    let quant = quant::LUMINANCE;
    let (ldc, lac, ..) = std_enc();
    let mut ok = prog_gray_prefix(&quant, 8, 8);
    write_sos_prog(&mut ok, &[(1, 0, 0)], 0, 0, 0, 0);
    let mut pred = 0;
    append_entropy(&mut ok, |w| pg_dc_first(w, &[flat(3)], 0, &ldc, &mut pred));
    write_sos_prog(&mut ok, &[(1, 0, 0)], 1, 5, 0, 0);
    append_entropy(&mut ok, |w| {
        // Symbol 0x41 (run 4, size 1) then a magnitude bit → coefficient at k = Se = 5.
        let (c, l) = lac.lookup(0x41).unwrap();
        w.write_bits(c, l);
        w.write_bits(1, 1);
        // EOB0 terminates the block.
        let (c, l) = lac.lookup(0x00).unwrap();
        w.write_bits(c, l);
    });
    marker::write_marker(&mut ok, marker::code::EOI);
    assert!(<JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), &ok).is_ok());

    // Overshoot: 0xF1 (run 15) from k = 1 pushes the index to 16 > Se = 5.
    let mut bad = prog_gray_prefix(&quant, 8, 8);
    write_sos_prog(&mut bad, &[(1, 0, 0)], 0, 0, 0, 0);
    let mut pred = 0;
    append_entropy(&mut bad, |w| pg_dc_first(w, &[flat(3)], 0, &ldc, &mut pred));
    write_sos_prog(&mut bad, &[(1, 0, 0)], 1, 5, 0, 0);
    append_entropy(&mut bad, |w| {
        let (c, l) = lac.lookup(0xF1).unwrap();
        w.write_bits(c, l);
        w.write_bits(1, 1);
    });
    marker::write_marker(&mut bad, marker::code::EOI);
    assert!(matches!(
        <JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), &bad),
        Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
    ));
}

#[test]
fn progressive_refinement_history_must_match() {
    // A band's first pass at Al = 2 followed by a refinement claiming Ah = 1 (history mismatch:
    // the band was coded at Al = 2, not 1) must be rejected — pinning the `prev == ah` history
    // guard (a `true` mutant would accept any prior precision). The DC scan precedes so the AC
    // ordering rule is satisfied; the AC first/refine bodies are empty bands (immediate EOB).
    let quant = quant::LUMINANCE;
    let (ldc, lac, ..) = std_enc();
    let mut jpeg = prog_gray_prefix(&quant, 8, 8);
    write_sos_prog(&mut jpeg, &[(1, 0, 0)], 0, 0, 0, 0);
    let mut pred = 0;
    append_entropy(&mut jpeg, |w| {
        pg_dc_first(w, &[flat(3)], 0, &ldc, &mut pred)
    });
    // AC first pass of band [1..=5] at Al = 2 (empty band → EOB0). coded_al[1..=5] = Some(2).
    write_sos_prog(&mut jpeg, &[(1, 0, 0)], 1, 5, 0, 2);
    append_entropy(&mut jpeg, |w| pg_ac_first(w, &[flat(3)], 1, 5, 2, &lac));
    // AC refinement of the same band with Ah = 1 (≠ the stored Al = 2), Al = 0.
    write_sos_prog(&mut jpeg, &[(1, 0, 0)], 1, 5, 1, 0);
    append_entropy(&mut jpeg, |w| pg_ac_refine(w, &[flat(3)], 1, 5, 0, &lac));
    marker::write_marker(&mut jpeg, marker::code::EOI);
    assert!(matches!(
        <JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), &jpeg),
        Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
    ));
}

#[test]
fn progressive_dc_three_level_refinement_matches_sequential() {
    // A three-scan DC successive approximation (first Al=2, refine Al=1, refine Al=0) on DC = 7
    // (binary 111). The Al=1 refinement bit sets `1 << 1`, pinning the DC-refine shift (a `>>`
    // mutant sets nothing there and loses the bit, reconstructing 5 not 7). The DC step of 8
    // scales the difference above the IDCT-rounding floor so the wrong value is visible.
    let quant = dc8_quant();
    let c = flat(7);
    let (ldc, ..) = std_enc();
    let mut prog = prog_gray_prefix(&quant, 8, 8);
    write_sos_prog(&mut prog, &[(1, 0, 0)], 0, 0, 0, 2);
    let mut pred = 0;
    append_entropy(&mut prog, |w| pg_dc_first(w, &[c], 2, &ldc, &mut pred));
    write_sos_prog(&mut prog, &[(1, 0, 0)], 0, 0, 2, 1);
    append_entropy(&mut prog, |w| pg_dc_refine(w, &[c], 1));
    write_sos_prog(&mut prog, &[(1, 0, 0)], 0, 0, 1, 0);
    append_entropy(&mut prog, |w| pg_dc_refine(w, &[c], 0));
    marker::write_marker(&mut prog, marker::code::EOI);
    assert_eq!(
        decode_gray(&prog),
        decode_gray(&seq_gray(&quant, 8, 8, &[c]))
    );
}

#[test]
fn progressive_ac_refine_newly_nonzero_at_band_end() {
    // A single-coefficient band [Ss=Se=1]: the coefficient (magnitude 1) is zero at the first
    // pass (Al=1) and becomes newly-nonzero in the refinement (Al=0), inserted at k == Se. Pins
    // the `k > se` insertion guard at its boundary (a `>=` mutant would reject the valid insert).
    let quant = [1u16; 64];
    let mut c = flat(4);
    c[ZIGZAG[1]] = 1; // magnitude-1 AC at the single band position
    let (ldc, lac, ..) = std_enc();
    let mut prog = prog_gray_prefix(&quant, 8, 8);
    write_sos_prog(&mut prog, &[(1, 0, 0)], 0, 0, 0, 0);
    let mut pred = 0;
    append_entropy(&mut prog, |w| pg_dc_first(w, &[c], 0, &ldc, &mut pred));
    write_sos_prog(&mut prog, &[(1, 0, 0)], 1, 1, 0, 1);
    append_entropy(&mut prog, |w| pg_ac_first(w, &[c], 1, 1, 1, &lac));
    write_sos_prog(&mut prog, &[(1, 0, 0)], 1, 1, 1, 0);
    append_entropy(&mut prog, |w| pg_ac_refine(w, &[c], 1, 1, 0, &lac));
    marker::write_marker(&mut prog, marker::code::EOI);
    assert_eq!(
        decode_gray(&prog),
        decode_gray(&seq_gray(&quant, 8, 8, &[c]))
    );
}

#[test]
fn progressive_ac_refine_run_past_band_end_is_rejected() {
    // A refinement whose newly-nonzero symbol cannot find its target zero within the band (both
    // band positions are non-zero history, so the advance loop reaches k > Se without a target)
    // must be rejected. This pins the `k > se` break in the advance loop (line ~894): a `>=`
    // mutant would break one position early and silently insert the coefficient over the last
    // history coefficient instead of erroring.
    let quant = quant::LUMINANCE;
    let (ldc, lac, ..) = std_enc();
    let mut c = flat(3);
    c[ZIGZAG[1]] = 4; // both band positions non-zero at the first pass (history coefficients)
    c[ZIGZAG[2]] = 4;
    let mut jpeg = prog_gray_prefix(&quant, 8, 8);
    write_sos_prog(&mut jpeg, &[(1, 0, 0)], 0, 0, 0, 0);
    let mut pred = 0;
    append_entropy(&mut jpeg, |w| pg_dc_first(w, &[c], 0, &ldc, &mut pred));
    write_sos_prog(&mut jpeg, &[(1, 0, 0)], 1, 2, 0, 1);
    append_entropy(&mut jpeg, |w| pg_ac_first(w, &[c], 1, 2, 1, &lac));
    // Hand-built refinement: a newly-nonzero symbol (run 0, size 1) with a positive sign, then
    // correction bits for the two history coefficients. The advance loop walks both, never finds
    // a target zero, and runs past Se = 2.
    write_sos_prog(&mut jpeg, &[(1, 0, 0)], 1, 2, 1, 0);
    append_entropy(&mut jpeg, |w| {
        let (code, len) = lac.lookup(0x01).unwrap();
        w.write_bits(code, len);
        w.write_bits(1, 1); // sign: positive
        w.write_bits(1, 1); // correction bit for k = 1
        w.write_bits(1, 1); // correction bit for k = 2
    });
    marker::write_marker(&mut jpeg, marker::code::EOI);
    assert!(matches!(
        <JpegDecoder as DecodeImage<Gray8>>::decode_image(&JpegDecoder::new(), &jpeg),
        Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
    ));
}

#[test]
fn progressive_interleaved_dc_matches_sequential_420() {
    // A 32×32 4:2:0 frame (luma 2×2, chroma 1×1) = 2×2 MCUs, DC-only, coded as an interleaved
    // progressive DC scan and as the sequential twin. The multiple MCUs with sampling factors > 1
    // pin the interleaved block-position arithmetic `mx·Hi` / `my·Vi` (a `/` mutant collapses
    // distinct blocks onto each other). DC-only renders under the partial-render policy.
    let luma_dc = |bx: usize, by: usize| bx as i32 * 3 + by as i32 * 5 - 7;
    let cb_dc = |bx: usize, by: usize| bx as i32 - by as i32 * 2 + 1;
    let cr_dc = |bx: usize, by: usize| by as i32 - bx as i32 + 2;
    let (ldc, lac, cdc, cac) = std_enc();

    // Progressive: SOI, DQT (one table for all), SOF2, DHT (luma+chroma DC), interleaved DC scan.
    let mut prog = Vec::new();
    marker::write_marker(&mut prog, marker::code::SOI);
    marker::write_app0_jfif(&mut prog, marker::DensityUnit::AspectRatio, 1, 1);
    quant::emit_dqt(&mut prog, &[(0, &[1u16; 64])]);
    write_sof2(
        &mut prog,
        32,
        32,
        &[(1, 2, 2, 0), (2, 1, 1, 0), (3, 1, 1, 0)],
    );
    huffman::emit_dht(
        &mut prog,
        &[
            (0, 0, &huffman::STD_LUMA_DC),
            (0, 1, &huffman::STD_CHROMA_DC),
        ],
    );
    write_sos_prog(&mut prog, &[(1, 0, 0), (2, 1, 1), (3, 1, 1)], 0, 0, 0, 0);
    append_entropy(&mut prog, |w| {
        let mut pred = [0i32; 3];
        for my in 0..2 {
            for mx in 0..2 {
                for by in 0..2 {
                    for bx in 0..2 {
                        pg_dc_first(
                            w,
                            &[flat(luma_dc(mx * 2 + bx, my * 2 + by))],
                            0,
                            &ldc,
                            &mut pred[0],
                        );
                    }
                }
                pg_dc_first(w, &[flat(cb_dc(mx, my))], 0, &cdc, &mut pred[1]);
                pg_dc_first(w, &[flat(cr_dc(mx, my))], 0, &cdc, &mut pred[2]);
            }
        }
    });
    marker::write_marker(&mut prog, marker::code::EOI);

    // Sequential 4:2:0 twin: same MCU order, one interleaved baseline scan of flat blocks.
    let mut seq = Vec::new();
    marker::write_marker(&mut seq, marker::code::SOI);
    marker::write_app0_jfif(&mut seq, marker::DensityUnit::AspectRatio, 1, 1);
    quant::emit_dqt(&mut seq, &[(0, &[1u16; 64])]);
    marker::write_sof(
        &mut seq,
        marker::code::SOF0,
        32,
        32,
        &[(1, 2, 2, 0), (2, 1, 1, 0), (3, 1, 1, 0)],
    );
    huffman::emit_dht(
        &mut seq,
        &[
            (0, 0, &huffman::STD_LUMA_DC),
            (1, 0, &huffman::STD_LUMA_AC),
            (0, 1, &huffman::STD_CHROMA_DC),
            (1, 1, &huffman::STD_CHROMA_AC),
        ],
    );
    marker::write_sos(&mut seq, &[(1, 0, 0), (2, 1, 1), (3, 1, 1)]);
    let mut order = Vec::new();
    for my in 0..2 {
        for mx in 0..2 {
            for by in 0..2 {
                for bx in 0..2 {
                    order.push((0usize, flat(luma_dc(mx * 2 + bx, my * 2 + by))));
                }
            }
            order.push((1usize, flat(cb_dc(mx, my))));
            order.push((2usize, flat(cr_dc(mx, my))));
        }
    }
    seq.extend_from_slice(&entropy(
        &order,
        &[(ldc, lac), (cdc.clone(), cac.clone()), (cdc, cac)],
    ));
    marker::write_marker(&mut seq, marker::code::EOI);

    let a: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&prog).unwrap();
    let b: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&seq).unwrap();
    assert_eq!(a.dimensions(), gamut_core::Dimensions::new(32, 32).unwrap());
    assert_eq!(a, b);
}

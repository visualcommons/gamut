//! CCITT T.6 (Group 4) two-dimensional bilevel coding (TIFF 6.0 §11, `Compression = 4`).
//!
//! Every row is coded relative to the row above it (the first row's reference is an imaginary
//! all-white line). Each coding step picks one of three modes — pass, horizontal, or vertical —
//! from the positions of the next changing elements `a1`/`a2` on the coding line and `b1`/`b2` on
//! the reference line, exactly as in CCITT T.4 two-dimensional coding. There are no EOL codes; the
//! stream ends with an End-of-Facsimile-Block. Run lengths in horizontal mode reuse the T.4
//! make-up/terminating tables from [`super`].

use gamut_bitstream::BitWriter;
use gamut_core::{Error, Result};

use super::{BitReader, decode_run, encode_run};

/// The two End-of-Line codes that form an End-of-Facsimile-Block.
pub(super) const EOL: u32 = 0b0000_0000_0001;

/// Positions of the changing elements of a packed row (where the colour differs from the pixel to
/// the left; the imaginary pixel before column 0 is white).
pub(super) fn changing_elements(row: &[u8], width: usize) -> Vec<usize> {
    let mut t = Vec::new();
    let mut prev = 0u8;
    for x in 0..width {
        let bit = (row[x / 8] >> (7 - (x % 8))) & 1;
        if bit != prev {
            t.push(x);
            prev = bit;
        }
    }
    t
}

/// `a1`/`a2`: the next two changing elements on the coding line strictly to the right of `a0`.
///
/// `cod` is ascending, so the first element right of `a0` is a partition point: a bounded search
/// rather than a hand-stepped cursor, which hung under the `+= -> *=` mutation (#585).
fn coding_changes(cod: &[usize], a0: Option<usize>, width: usize) -> (usize, usize) {
    let k = cod.partition_point(|&c| a0.is_some_and(|a0| c <= a0));
    let a1 = cod.get(k).copied().unwrap_or(width);
    let a2 = cod.get(k + 1).copied().unwrap_or(width);
    (a1, a2)
}

/// `b1`/`b2`: the first changing element on the reference line to the right of `a0` and of the
/// colour opposite `a0`, and the one after it.
fn reference_changes(
    refr: &[usize],
    a0: Option<usize>,
    a0_color: u8,
    width: usize,
) -> (usize, usize) {
    let opposite = 1 - a0_color;
    // Ascending, so a partition point; see `coding_changes`.
    let mut k = refr.partition_point(|&c| a0.is_some_and(|a0| c <= a0));
    // The colour to the right of `refr[k]` is black when `k` is even. Skip one if it doesn't match.
    if refr.get(k).is_none() {
        return (width, width);
    }
    let color = u8::from(k % 2 == 0);
    if color != opposite {
        k += 1;
    }
    let b1 = refr.get(k).copied().unwrap_or(width);
    let b2 = refr.get(k + 1).copied().unwrap_or(width);
    (b1, b2)
}

/// The vertical-mode offset `a1 − b1`, or `None` when `|a1 − b1| > 3` and the pair
/// needs pass or horizontal mode.
///
/// The difference is taken modulo `usize` and read back signed, which is exact for any two
/// positions up to `isize::MAX`, so no position is ever narrowed to a smaller type (#1272).
fn vertical_offset(a1: usize, b1: usize) -> Option<isize> {
    let d = a1.wrapping_sub(b1).cast_signed();
    (d.unsigned_abs() <= 3).then_some(d)
}

/// Writes a vertical-mode code for the offset `d` (|d| ≤ 3).
fn put_vertical(out: &mut BitWriter, d: isize) {
    match d {
        0 => out.put_bits(0b1, 1),
        1 => out.put_bits(0b011, 3),
        -1 => out.put_bits(0b010, 3),
        2 => out.put_bits(0b000011, 6),
        -2 => out.put_bits(0b000010, 6),
        3 => out.put_bits(0b0000011, 7),
        _ => out.put_bits(0b0000010, 7), // -3
    }
}

/// Two-dimensionally encodes one coding row against `refr` into `out`.
///
/// Every mode moves `a0` strictly right onto a changing element of one of the two lines or onto
/// `width` (pass mode to `b2`, vertical to `a1`, horizontal to `a2`), so a row takes at most
/// `cod.len() + refr.len() + 1` steps. The loop is bounded by that count rather than only by
/// `a0 < width`, so a mutant that stalls `a0` — a constant `coding_changes`/`reference_changes`,
/// or a relaxed bound — runs out of steps and emits a wrong row instead of hanging (#585).
pub(super) fn encode_row(
    out: &mut BitWriter,
    cod: &[usize],
    refr: &[usize],
    width: usize,
) -> Result<()> {
    // `None` is the imaginary position just before column 0 where every row starts.
    let mut a0: Option<usize> = None;
    let mut a0_color = 0u8;
    for _ in 0..=cod.len() + refr.len() {
        if a0.is_some_and(|a0| a0 >= width) {
            break;
        }
        let (a1, a2) = coding_changes(cod, a0, width);
        let (b1, b2) = reference_changes(refr, a0, a0_color, width);
        if b2 < a1 {
            out.put_bits(0b0001, 4); // pass mode
            a0 = Some(b2);
        } else if let Some(d) = vertical_offset(a1, b1) {
            put_vertical(out, d);
            a0 = Some(a1);
            a0_color = 1 - a0_color;
        } else {
            out.put_bits(0b001, 3); // horizontal mode
            let start = a0.unwrap_or(0);
            encode_run(out, a1 - start, a0_color == 0)?;
            encode_run(out, a2 - a1, a0_color != 0)?;
            a0 = Some(a2);
        }
    }
    Ok(())
}

/// T.6-encodes a strip of `rows` packed bilevel rows.
///
/// # Errors
///
/// Returns an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error only on an
/// internal table inconsistency (never for valid input).
pub fn g4_encode_strip(
    packed: &[u8],
    stored_row_bytes: usize,
    rows: usize,
    width: usize,
) -> Result<Vec<u8>> {
    let mut out = BitWriter::new();
    let mut refr: Vec<usize> = Vec::new();
    for r in 0..rows {
        let row = &packed[r * stored_row_bytes..(r + 1) * stored_row_bytes];
        let cod = changing_elements(row, width);
        encode_row(&mut out, &cod, &refr, width)?;
        refr = cod;
    }
    out.put_bits(EOL, 12);
    out.put_bits(EOL, 12);
    out.align();
    Ok(out.into_bytes())
}

/// Sets pixels `[from, to)` of `dst` to `color` (only black needs writing; `dst` starts white).
/// The colour code for black, as `changing_elements` and `decode_row` carry it.
const BLACK: u8 = 1;

/// Sets `from..to` black, or leaves the span white.
///
/// Takes a `bool` rather than the raw colour code on purpose. It used to take `u8` and act only
/// `if color == 1`, which silently ignored every other value -- and that made
/// `fill(dst, a1, a2, 1 - a0_color, ..)` unfalsifiable: with `a0_color` in `{0, 1}`, the mutation
/// `1 - a0_color` -> `1 + a0_color` yields `{1, 2}` against `{1, 0}`, and since neither 0 nor 2
/// is 1 the two behave identically. The mutant survived the suite because it could not be
/// distinguished, not because a test was missing (#110). Asking for a bool at the boundary moves
/// the decision to the call site, where `== BLACK` and `!= BLACK` are killable.
fn fill(dst: &mut [u8], from: usize, to: usize, black: bool, width: usize) {
    if black {
        for p in from..to.min(width) {
            dst[p / 8] |= 0x80 >> (p % 8);
        }
    }
}

/// A decoded 2D mode: pass, horizontal, or vertical with a signed offset in `-3..=3`.
enum Mode {
    Pass,
    Horizontal,
    Vertical(isize),
}

fn read_mode(r: &mut BitReader) -> Result<Mode> {
    let mut bit = || {
        r.get_bits(1)
            .map_err(|_| Error::invalid_input(env!("CARGO_PKG_NAME"), "CCITT: truncated mode code"))
    };
    if bit()? == 1 {
        return Ok(Mode::Vertical(0));
    }
    // 0…
    if bit()? == 1 {
        // 01x
        return Ok(Mode::Vertical(if bit()? == 1 { 1 } else { -1 }));
    }
    if bit()? == 1 {
        return Ok(Mode::Horizontal); // 001
    }
    if bit()? == 1 {
        return Ok(Mode::Pass); // 0001
    }
    if bit()? == 1 {
        // 00001x
        return Ok(Mode::Vertical(if bit()? == 1 { 2 } else { -2 }));
    }
    if bit()? == 1 {
        // 000001x
        return Ok(Mode::Vertical(if bit()? == 1 { 3 } else { -3 }));
    }
    Err(Error::invalid_input(
        env!("CARGO_PKG_NAME"),
        "CCITT: unsupported 2D mode (EOFB or extension)",
    ))
}

/// `a1` in vertical mode: `b1` moved by `d`, kept inside `0..=width`.
///
/// Positions stay `usize` for every width the caller passes. They were `i32` before #1272, so a
/// caller-raised `max_width` past `i32::MAX − 3` overflowed `b1 + d`, and a width of 2³¹ or more
/// cast negative and decoded every row white without an error.
fn vertical_a1(b1: usize, d: isize, width: usize) -> usize {
    b1.saturating_add_signed(d).min(width)
}

/// `a1` and `a2` in horizontal mode: the two runs laid end to end from `start`, each kept inside
/// `0..=width`.
///
/// The sums saturate (#1314). `start` is below `width` and each run is at most `width`, so a
/// plain `start + run1` reached `2 · width`, which passes a 32-bit `usize` once a caller-raised
/// `max_width` passes 2³¹.
fn horizontal_ends(start: usize, run1: usize, run2: usize, width: usize) -> (usize, usize) {
    let a1 = start.saturating_add(run1).min(width);
    (a1, a1.saturating_add(run2).min(width))
}

/// Two-dimensionally decodes one row into `dst`, returning its changing elements (the next
/// reference line).
pub(super) fn decode_row(
    r: &mut BitReader,
    refr: &[usize],
    width: usize,
    dst: &mut [u8],
) -> Result<Vec<usize>> {
    // `None` is the imaginary position just before column 0 where every row starts.
    let mut a0: Option<usize> = None;
    let mut a0_color = 0u8;
    while a0.is_none_or(|a0| a0 < width) {
        let (b1, b2) = reference_changes(refr, a0, a0_color, width);
        let start = a0.unwrap_or(0);
        match read_mode(r)? {
            Mode::Pass => {
                fill(dst, start, b2, a0_color == BLACK, width);
                a0 = Some(b2);
            }
            Mode::Horizontal => {
                // Each run is held to the row, not to what is left of it: a pair that passes the
                // row's end is clamped there, as before #1314, so only a run longer than the
                // whole row is refused.
                //
                // That refusal narrows the reader: libtiff decodes such a row. Its horizontal
                // mode (`S_Horiz`, `third_party/libtiff/libtiff/tif_fax3.h` `EXPAND2D`) adds the
                // run unchecked, and `CLEANUP_RUNS` at the row's end trims the runs back to the
                // row after `Fax3BadLength` (`tif_fax3.c`) warns "Line length mismatch". gamut
                // refuses the file instead, because no row whose runs sum to its width (TIFF 6.0
                // §10) holds a run longer than the row, and #1314 asks for the refusal.
                let run1 = decode_run(r, a0_color == 0, width)?;
                let run2 = decode_run(r, a0_color != 0, width)?;
                let (a1, a2) = horizontal_ends(start, run1, run2, width);
                fill(dst, start, a1, a0_color == BLACK, width);
                fill(dst, a1, a2, a0_color != BLACK, width);
                a0 = Some(a2);
            }
            Mode::Vertical(d) => {
                let a1 = vertical_a1(b1, d, width);
                fill(dst, start, a1, a0_color == BLACK, width);
                a0 = Some(a1);
                a0_color = 1 - a0_color;
            }
        }
    }
    Ok(changing_elements(dst, width))
}

/// T.6-decodes a strip into `rows` packed bilevel rows of `width` pixels each.
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the stream is truncated, a code is invalid, or a horizontal-mode run is longer than
/// the row.
///
/// The output grows a row at a time as rows decode rather than being reserved from `rows` up
/// front: `rows` and `width` come from the file's header, so a strip of a few bytes claiming a
/// huge height fails on truncation having held only the rows its bits actually coded (every row
/// of a non-zero `width` consumes at least one mode code, so at most eight rows per byte).
pub fn g4_decode_strip(data: &[u8], rows: usize, width: usize) -> Result<Vec<u8>> {
    let stored = width.div_ceil(8);
    let mut reader = BitReader::new(data);
    let mut out = Vec::new();
    let mut refr: Vec<usize> = Vec::new();
    for _ in 0..rows {
        let start = out.len();
        out.resize(start + stored, 0u8);
        let dst = &mut out[start..];
        refr = decode_row(&mut reader, &refr, width, dst)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every vertical-mode code, against ITU-T T.6 Table 4 (V0 / VR1-3 / VL1-3).
    ///
    /// `put_vertical` ends in a catch-all `_ => VL3`, so *deleting* any arm silently re-routes
    /// that offset to VL3 rather than failing to compile. Only fixtures whose rows step by that
    /// exact offset can notice, and the crate's G4 fixtures never step by +2 -- so the VR2 arm
    /// could be deleted with the suite green (#110). Pinning the table asserts each arm directly,
    /// which does not depend on any fixture reaching it.
    #[test]
    fn the_vertical_mode_codes_match_t6_table_4() {
        // (offset, code, bit length) exactly as tabulated.
        for (d, code, bits) in [
            (0, 0b1, 1),
            (1, 0b011, 3),
            (-1, 0b010, 3),
            (2, 0b000011, 6),
            (-2, 0b000010, 6),
            (3, 0b0000011, 7),
            (-3, 0b0000010, 7),
        ] {
            let mut out = BitWriter::new();
            put_vertical(&mut out, d);
            // Left-justified in the first byte: the writer is MSB-first and pads with zeros.
            let expected = (code << (8 - bits)) as u8;
            assert_eq!(
                out.into_bytes(),
                vec![expected],
                "vertical offset {d} must encode as the {bits}-bit code {code:b}"
            );
        }
    }

    fn pack(bits: &[u8]) -> Vec<u8> {
        let mut row = vec![0u8; bits.len().div_ceil(8)];
        for (i, &b) in bits.iter().enumerate() {
            if b != 0 {
                row[i / 8] |= 0x80 >> (i % 8);
            }
        }
        row
    }

    /// A row whose reference line changes twice before it does is encoded in **pass mode**.
    ///
    /// The mode decision `b2 < a1` had no test (#110). Mutating it to `==` makes the encoder pick
    /// horizontal mode instead -- which is still *valid* G4 and still decodes to the same image,
    /// so the round-trip test passes and so does the libtiff differential oracle: libtiff happily
    /// decodes any well-formed stream. Neither can see *which* mode was chosen, only that the
    /// result is right.
    ///
    /// What separates them is size. Row 0 is black in 8..16 and row 1 is all white, so when
    /// encoding row 1 the reference line's second change (16) precedes the coding line's first
    /// (32, i.e. none) -- the definition of pass mode, a 4-bit code. Choosing horizontal instead
    /// spends a 3-bit mode code plus two run codes:
    ///
    ///   pass       6 bytes
    ///   horizontal 8 bytes
    ///
    /// So the length is asserted exactly, and the round trip is asserted alongside it because a
    /// smaller encoding that decoded wrongly would be worse than a larger one.
    #[test]
    fn a_reference_line_change_before_the_coding_line_uses_pass_mode() {
        let w = 32;
        let mut row0 = vec![0u8; w];
        for b in row0.iter_mut().take(16).skip(8) {
            *b = 1;
        }
        let row1 = vec![0u8; w];
        let packed: Vec<u8> = [pack(&row0), pack(&row1)].concat();

        let enc = g4_encode_strip(&packed, w / 8, 2, w).expect("encode");
        assert_eq!(
            enc.len(),
            6,
            "pass mode is a 4-bit code; horizontal would cost two more bytes here"
        );
        assert_eq!(
            g4_decode_strip(&enc, 2, w).expect("decode"),
            packed,
            "and it still decodes to the original rows"
        );
    }

    fn roundtrip(rows: &[Vec<u8>], width: usize) {
        let stored = width.div_ceil(8);
        let packed: Vec<u8> = rows.iter().flatten().copied().collect();
        let enc = g4_encode_strip(&packed, stored, rows.len(), width).expect("encode");
        let dec = g4_decode_strip(&enc, rows.len(), width).expect("decode");
        assert_eq!(dec, packed);
    }

    /// A strip of a few bytes whose header claims a huge height fails on truncation rather than
    /// reserving every claimed row first (#1261). Three bytes per row times `usize::MAX / 3` rows
    /// is past `isize::MAX`, so a decoder that sized its output from `rows` up front panics with
    /// a capacity overflow here instead of returning the error. The strip is eight V0 codes --
    /// eight all-white rows against an all-white reference -- filling its one byte exactly, so
    /// the ninth row runs out of bits rather than meeting zero padding.
    #[test]
    fn a_tiny_strip_claiming_huge_rows_fails_on_truncation() {
        let error = g4_decode_strip(&[0xFF], usize::MAX / 3, 24).expect_err("truncated strip");
        assert!(
            error
                .static_message()
                .is_some_and(|message| message.contains("truncated mode code"))
        );
    }

    /// Past `i32::MAX`, as a caller-raised `max_width` allows.
    const WIDE: usize = 1 << 31;

    /// Vertical mode moves `b1` by `d` without overflow at the widest row (#1272). With `i32`
    /// positions, `b1 = width = i32::MAX` plus 3 overflowed. A full row that wide is 256 MiB
    /// whose changing elements take 2³¹ steps to scan, so the arithmetic is pinned here.
    #[test]
    fn vertical_mode_addresses_positions_past_i32_max() {
        let max = i32::MAX as usize;
        assert_eq!(vertical_a1(max, 3, max), max, "clamped to the row end");
        assert_eq!(vertical_a1(WIDE + 5, -3, 2 * WIDE), WIDE + 2);
        assert_eq!(vertical_a1(WIDE + 5, 3, 2 * WIDE), WIDE + 8);
        assert_eq!(vertical_a1(2, -3, WIDE), 0, "clamped to the row start");

        assert_eq!(vertical_offset(WIDE + 3, WIDE), Some(3));
        assert_eq!(vertical_offset(WIDE, WIDE + 3), Some(-3));
        assert_eq!(vertical_offset(WIDE + 4, WIDE), None);
        assert_eq!(vertical_offset(WIDE, WIDE + 4), None);
    }

    /// The changing-element searches compare positions past `i32::MAX` as positions (#1272).
    /// An `i32` cast read them as negative, so they sorted before `a0`.
    #[test]
    fn changing_elements_are_found_past_i32_max() {
        let width = 2 * WIDE;
        assert_eq!(
            coding_changes(&[WIDE + 7], Some(WIDE), width),
            (WIDE + 7, width)
        );
        assert_eq!(
            reference_changes(&[WIDE, WIDE + 1], Some(WIDE - 1), 0, width),
            (WIDE, WIDE + 1)
        );
    }

    /// Horizontal mode lays its runs end to end without overflow at the widest row (#1314).
    /// `start + run1` reached `2 · width`, past a 32-bit `usize` once `width` passes 2³¹; it is
    /// pinned at `usize::MAX` here, as `vertical_a1` is, since no buffer that wide exists.
    #[test]
    fn horizontal_mode_ends_saturate_at_the_row_end() {
        let max = usize::MAX;
        assert_eq!(horizontal_ends(max - 1, max, 5, max), (max, max));
        assert_eq!(horizontal_ends(max - 9, 4, max, max), (max - 5, max));
        assert_eq!(horizontal_ends(2, 3, 4, 16), (5, 9));
        assert_eq!(
            horizontal_ends(10, 4, 4, 12),
            (12, 12),
            "clamped to the row end"
        );
    }

    /// Encodes a strip of horizontal-mode codes, one `(white, black)` pair each.
    fn horizontal_strip(pairs: &[(usize, usize)]) -> Vec<u8> {
        let mut out = BitWriter::new();
        for &(white, black) in pairs {
            out.put_bits(0b001, 3);
            encode_run(&mut out, white, true).expect("white run");
            encode_run(&mut out, black, false).expect("black run");
        }
        out.align();
        out.into_bytes()
    }

    /// A horizontal-mode run longer than the whole row is refused as it is read (#1314), so
    /// repeated make-up codes cannot sum past a 32-bit `usize`.
    #[test]
    fn a_horizontal_run_longer_than_the_row_is_refused() {
        let error = g4_decode_strip(&horizontal_strip(&[(9, 0)]), 1, 8).expect_err("overlong run");
        assert!(
            error
                .static_message()
                .is_some_and(|message| message.contains("run overruns"))
        );
    }

    /// A horizontal pair that passes the row's end without either run passing the row is
    /// clamped there, as before #1314: only the whole-row bound is new. Row of 8: white 4,
    /// black 2, then white 3 from `a0 = 6`, which overruns the two pixels left.
    #[test]
    fn a_horizontal_pair_past_the_row_end_is_clamped() {
        let row = g4_decode_strip(&horizontal_strip(&[(4, 2), (3, 0)]), 1, 8).expect("clamped");
        assert_eq!(row, [0b0000_1100]);
    }

    #[test]
    fn roundtrips_patterns() {
        let w = 24;
        roundtrip(&[pack(&[0; 24])], w);
        roundtrip(&[pack(&[1; 24])], w);
        let alt: Vec<u8> = (0..24).map(|i| (i % 2) as u8).collect();
        roundtrip(&[pack(&alt), pack(&alt), pack(&alt)], w);
        // Vertical/pass coding shines when rows resemble their predecessor.
        let a: Vec<u8> = (0..24).map(|i| u8::from((6..18).contains(&i))).collect();
        let b: Vec<u8> = (0..24).map(|i| u8::from((5..17).contains(&i))).collect();
        roundtrip(&[pack(&a), pack(&b), pack(&a), pack(&b)], w);
        // Wide rows with long runs (make-up codes in horizontal mode).
        let mut wide = vec![0u8; 300];
        for x in wide.iter_mut().take(200).skip(50) {
            *x = 1;
        }
        roundtrip(&[pack(&wide), pack(&wide)], 300);
    }
}

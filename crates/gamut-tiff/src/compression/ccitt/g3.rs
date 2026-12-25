//! CCITT T.4 (Group 3) bilevel coding (TIFF 6.0 §11, `Compression = 3`), one- and two-dimensional.
//!
//! Unlike the other two schemes every row is preceded by an End-of-Line code. Under two-dimensional
//! coding (`T4Options` bit 0) the code is followed by a tag bit: 1 for a row coded like Modified
//! Huffman's, 0 for one coded against the row above it exactly as in Group 4. Rows are not
//! byte-aligned, but fill bits (zeros) may lengthen an End-of-Line, which `T4Options` bit 2 says a
//! writer did to end each one on a byte boundary; a reader needs no more than to accept them.

use gamut_bitstream::{BitReader, BitWriter};
use gamut_core::{Error, Result};

use super::g4::{EOL, changing_elements, decode_row, encode_row};
use super::{decode_runs, encode_runs};

/// `T4Options` bit 0: two-dimensional coding.
const TWO_DIMENSIONAL: u32 = 1;
/// `T4Options` bit 1: uncompressed mode may be used.
const UNCOMPRESSED_MODE: u32 = 1 << 1;

/// The `T4Options` (292) value [`g3_encode_strip`] codes under: two-dimensional, no fill bits.
pub const ENCODED_OPTIONS: u32 = TWO_DIMENSIONAL;

/// T.4's parameter K at standard vertical resolution (T.4 §4.2.1): at most one two-dimensional row
/// follows each one-dimensional one, so a transmission error cannot travel further.
const K: usize = 2;

/// T.4-encodes a strip of packed bilevel rows, two-dimensionally ([`ENCODED_OPTIONS`]).
///
/// Every strip starts with a one-dimensional row, since a strip is decodable on its own, and ends
/// after its last row: no Return-to-Control follows, the row count being the directory's to state.
///
/// # Errors
///
/// Returns an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error only on an
/// internal table inconsistency (never for valid input).
pub fn g3_encode_strip(packed: &[u8], stored_row_bytes: usize, width: usize) -> Result<Vec<u8>> {
    let mut out = BitWriter::new();
    let mut refr: Vec<usize> = Vec::new();
    for (y, row) in packed.chunks(stored_row_bytes).enumerate() {
        out.put_bits(EOL, 12);
        let cod = changing_elements(row, width);
        if y % K == 0 {
            out.put_bits(1, 1);
            encode_runs(&mut out, row, width)?;
        } else {
            out.put_bits(0, 1);
            encode_row(&mut out, &cod, &refr, width)?;
        }
        refr = cod;
    }
    out.align();
    Ok(out.into_bytes())
}

/// Reads one End-of-Line: eleven or more zeros, any past the eleventh being fill, then a one.
fn read_eol(r: &mut BitReader) -> Result<()> {
    let mut zeros = 0u64;
    while bit(r)? == 0 {
        zeros += 1;
    }
    if zeros < 11 {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "CCITT: missing end-of-line code",
        )
        .with_byte_offset((r.bit_position() / 8) as u64));
    }
    Ok(())
}

/// Reads one bit.
fn bit(r: &mut BitReader) -> Result<u32> {
    r.get_bits(1).map_err(|_| {
        Error::invalid_input(env!("CARGO_PKG_NAME"), "CCITT: truncated end-of-line code")
            .with_byte_offset((r.bit_position() / 8) as u64)
    })
}

/// T.4-decodes a strip into `rows` packed bilevel rows of `width` pixels each, as `options`
/// (`T4Options`, 292) says it was coded. What follows the last row, a Return-to-Control included,
/// is not read.
///
/// The output grows a row at a time, as [`super::mh_decode_strip`]'s does and for the same reason:
/// every row consumes at least its End-of-Line.
///
/// # Errors
///
/// Returns an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error if `options`
/// admits uncompressed mode, and an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput)
/// error if the stream is truncated, a row lacks its End-of-Line, a code is invalid, or a row's
/// runs do not sum to `width`.
pub fn g3_decode_strip(data: &[u8], rows: usize, width: usize, options: u32) -> Result<Vec<u8>> {
    if options & UNCOMPRESSED_MODE != 0 {
        return Err(Error::unsupported(
            env!("CARGO_PKG_NAME"),
            "CCITT: Group 3 uncompressed mode not supported",
        ));
    }
    let two_dimensional = options & TWO_DIMENSIONAL != 0;
    let stored = width.div_ceil(8);
    let mut reader = BitReader::new(data);
    let mut out = Vec::new();
    let mut refr: Vec<usize> = Vec::new();
    for _ in 0..rows {
        read_eol(&mut reader)?;
        let start = out.len();
        out.resize(start + stored, 0u8);
        let dst = &mut out[start..];
        if two_dimensional && bit(&mut reader)? == 0 {
            refr = decode_row(&mut reader, &refr, width, dst)?;
        } else {
            decode_runs(&mut reader, width, dst)?;
            refr = changing_elements(dst, width);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use gamut_core::ErrorKind;

    use super::*;

    /// Assembles a stream from its written-out bit groups.
    fn bits(groups: &[&str]) -> Vec<u8> {
        let mut out = BitWriter::new();
        for b in groups.concat().bytes() {
            out.put_bits(u32::from(b == b'1'), 1);
        }
        out.align();
        out.into_bytes()
    }

    const EOL_BITS: &str = "000000000001";
    /// White 4, black 4 (T.4 tables 2 and 3).
    const ROW: [&str; 2] = ["1011", "011"];

    /// The strip's bits as T.4 writes them: End-of-Line, tag bit, then the row, alternating one-
    /// and two-dimensional rows. The second row repeats the first, so it is three V0 codes.
    #[test]
    fn encodes_alternating_rows_behind_tagged_end_of_lines() {
        let got = g3_encode_strip(&[0x0F, 0x0F, 0x0F], 1, 8).unwrap();
        let [w, b] = ROW;
        let want = bits(&[
            EOL_BITS, "1", w, b, EOL_BITS, "0", "11", EOL_BITS, "1", w, b,
        ]);
        assert_eq!(got, want);
        assert_eq!(
            g3_decode_strip(&got, 3, 8, ENCODED_OPTIONS).unwrap(),
            [0x0F, 0x0F, 0x0F]
        );
    }

    /// One-dimensional streams carry no tag bit, fill before an End-of-Line is skipped, and a
    /// Return-to-Control after the last row is left unread.
    #[test]
    fn decodes_one_dimensional_rows_with_fill_and_a_return_to_control() {
        let [w, b] = ROW;
        let mut groups = vec!["0000", EOL_BITS, w, b, "00000", EOL_BITS, w, b];
        groups.extend([EOL_BITS; 6]);
        for options in [0, 4] {
            assert_eq!(
                g3_decode_strip(&bits(&groups), 2, 8, options).unwrap(),
                [0x0F, 0x0F]
            );
        }
    }

    /// Eleven zeros make an End-of-Line; ten do not, wherever a row must start.
    #[test]
    fn a_row_without_its_end_of_line_is_refused() {
        let [w, b] = ROW;
        assert!(g3_decode_strip(&bits(&["00000000000", "1", w, b]), 1, 8, 0).is_ok());
        for bad in [
            bits(&["0000000000", "1", w, b]),
            bits(&[w, b]),
            bits(&[EOL_BITS]),
            Vec::new(),
        ] {
            let error = g3_decode_strip(&bad, 1, 8, 0).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput);
        }
    }

    /// Uncompressed mode is the one option refused outright, whatever else is set.
    #[test]
    fn uncompressed_mode_is_unsupported() {
        for options in [2, 3, 6, 7] {
            let error = g3_decode_strip(&[0, 0x10], 1, 8, options).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Unsupported, "{options}");
        }
    }

    /// A strip of a few bytes whose header claims a huge height fails on truncation rather than
    /// reserving every claimed row first (#1261).
    #[test]
    fn a_tiny_strip_claiming_huge_rows_fails_on_truncation() {
        let strip = g3_encode_strip(&[0x0F], 1, 8).unwrap();
        let error = g3_decode_strip(&strip, usize::MAX / 2, 8, ENCODED_OPTIONS).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
    }
}

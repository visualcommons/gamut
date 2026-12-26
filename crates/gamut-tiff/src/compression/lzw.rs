//! LZW compression (TIFF 6.0 §13, `Compression = 5`).
//!
//! TIFF LZW codes the *bytes* of a strip (whatever the bit depth) with variable-width codes,
//! 9 to 12 bits, MSB-first (`FillOrder = 1`). Code 256 is `ClearCode`, 257 is `EndOfInformation`,
//! and the first string-table entry is 258. Each strip begins with a `ClearCode` and ends with an
//! `EndOfInformation`. Following TIFF's "early change" convention, the encoder widens the code one
//! step before the table fills (at 2^width) and the decoder — which lags one entry — widens at
//! 2^width − 1.

use std::ops::Range;

use gamut_bitstream::{BitReader, BitWriter};
use gamut_core::{Error, Result};

const CLEAR: u32 = 256;
const EOI: u32 = 257;
const FIRST: u32 = 258;
const MAX_WIDTH: u32 = 12;
/// The table is reset when the next free code reaches this value (one before the 12-bit limit).
const RESET_AT: u32 = 4094;

/// The table is cleared before a code could ever need a thirteenth bit.
///
/// `encode` widens at `next_code == 1 << width`, so the widths step 9 -> 10 -> 11 -> 12 at 512,
/// 1024 and 2048. Reaching `1 << MAX_WIDTH` would ask for width 13, and this assertion is why that
/// cannot happen: the reset fires first. It replaces a runtime `width < MAX_WIDTH` guard that
/// could never be false when it was evaluated -- an equivalent mutant no test could kill (#110) --
/// with a relationship the compiler checks once.
const _: () = assert!(RESET_AT < (1 << MAX_WIDTH));

/// LZW-encodes `data` (one strip's bytes) into a self-delimiting `ClearCode … EndOfInformation`
/// stream.
#[must_use]
pub fn encode(data: &[u8]) -> Vec<u8> {
    use std::collections::HashMap;

    let mut out = BitWriter::new();
    let mut width = 9u32;
    out.put_bits(CLEAR, width);

    let Some((&first, rest)) = data.split_first() else {
        out.put_bits(EOI, width);
        return out.into_bytes();
    };

    let mut table: HashMap<(u32, u8), u32> = HashMap::new();
    let mut next_code = FIRST;
    let mut omega = u32::from(first);
    for &k in rest {
        if let Some(&code) = table.get(&(omega, k)) {
            omega = code;
        } else {
            out.put_bits(omega, width);
            table.insert((omega, k), next_code);
            next_code += 1;
            if next_code == (1 << width) {
                width += 1;
            }
            if next_code == RESET_AT {
                out.put_bits(CLEAR, width);
                table.clear();
                next_code = FIRST;
                width = 9;
            }
            omega = u32::from(k);
        }
    }
    out.put_bits(omega, width);
    out.put_bits(EOI, width);
    out.into_bytes()
}

/// The most strings the table defines: one for every code from [`FIRST`] that fits [`MAX_WIDTH`].
const MAX_STRINGS: usize = 3838;

/// The cap is exactly the codes from [`FIRST`] up that [`MAX_WIDTH`] bits can name.
///
/// No test can see a cap that is too high: `decode` stops widening at [`MAX_WIDTH`], so a string
/// past the last 12-bit code is stored and never named. Only memory use would change. So the count
/// is written out and this assertion holds it to the width: a wrong one does not build (#1394).
const _: () = assert!(FIRST as usize + MAX_STRINGS == 1 << MAX_WIDTH);

/// LZW-decodes a strip into exactly `expected` bytes.
///
/// The string table holds no bytes of its own. Each string it defines is the previous code's
/// string and the byte after it, and those are already next to each other in the output, so an
/// entry is a range of the output and decoding a code allocates nothing.
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the stream is truncated, a code is out of range, or the
/// output is shorter than `expected`.
pub fn decode(data: &[u8], expected: usize) -> Result<Vec<u8>> {
    let mut reader = BitReader::new(data);
    // Cap the pre-allocation so a malformed `expected` can't reserve a huge buffer up front; the
    // buffer still grows as the (input-bounded) decode produces bytes.
    let mut out = Vec::with_capacity(expected.min(1 << 16));
    // `strings[i]` is the string of code `FIRST + i`.
    let mut strings: Vec<Range<usize>> = Vec::with_capacity(MAX_STRINGS);
    let mut width = 9u32;
    // Where the previous code's string starts in `out`; it runs to the end of `out`.
    let mut prev: Option<usize> = None;

    // A final code cut short by the end of the strip ends the decode quietly, as EndOfInformation
    // would: the read fails without moving the cursor, and the length check below decides.
    while let Ok(code) = reader.get_bits(width) {
        if code == EOI {
            break;
        }
        if code == CLEAR {
            strings.clear();
            width = 9;
            prev = None;
            continue;
        }
        // Every range in `strings` lay inside `out` when it was pushed, and `out` only grows, so no
        // copy below can leave `out`. `code - FIRST` cannot wrap: the literals are the first arm,
        // and the two reserved codes are handled above.
        let start = out.len();
        if let Ok(literal) = u8::try_from(code) {
            out.push(literal);
        } else if let Some(string) = strings.get((code - FIRST) as usize) {
            out.extend_from_within(string.clone());
        } else if (code - FIRST) as usize == strings.len() {
            // `KwKwK`: the code names the entry being defined this step, the previous string and
            // that string's own first byte.
            let p = prev.ok_or_else(|| {
                Error::invalid_input(env!("CARGO_PKG_NAME"), "LZW: code before ClearCode")
                    .with_byte_offset((reader.bit_position() / 8) as u64)
            })?;
            out.extend_from_within(p..);
            out.push(out[p]);
        } else {
            return Err(
                Error::invalid_input(env!("CARGO_PKG_NAME"), "LZW: code out of range")
                    .with_byte_offset((reader.bit_position() / 8) as u64),
            );
        }
        // Stop once the strip is satisfied. The trailing bytes are dropped by the `truncate`
        // below either way, so this changes no output -- what it changes is that a hostile stream
        // can no longer make the decoder run past the size the IFD declared. Without it a stream
        // that never sends EndOfInformation is bounded only by its own length.
        if out.len() >= expected {
            break;
        }

        // A full table defines nothing more until a ClearCode: no code could name the entry.
        if let Some(p) = prev
            && strings.len() != MAX_STRINGS
        {
            strings.push(p..start + 1);
            if FIRST as usize + strings.len() == (1 << width) - 1 && width < MAX_WIDTH {
                width += 1;
            }
        }
        prev = Some(start);
    }

    if out.len() < expected {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "LZW: decoded fewer bytes than expected",
        )
        .with_byte_offset((reader.bit_position() / 8) as u64));
    }
    out.truncate(expected);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The width a code occupies, as a function of the table size before it is read.
    fn width_for(table_len: usize) -> u32 {
        match table_len {
            ..=510 => 9,
            511..=1022 => 10,
            1023..=2046 => 11,
            _ => 12,
        }
    }

    /// The decoder holds the code width at 12 bits when the table fills without a `ClearCode`.
    ///
    /// TIFF 6.0 section 13 steps the width 9 -> 10 -> 11 -> 12 as the table fills and stops there.
    /// Our *encoder* resets at 4094, so it never approaches the cap -- which is why the round-trip
    /// tests and the libtiff differential both miss this: no cooperative encoder emits the one
    /// stream that reaches it. A decoder reads whatever it is given (#489).
    ///
    /// Every code is `0`, so the stream is entirely zero bytes and the only thing that varies is
    /// how many bits each code occupies. That is exactly what the cap governs: relaxing
    /// `width < MAX_WIDTH` to `<=` widens to 13 bits at 4095 entries, the reader then consumes 13
    /// bits where 12 were written, and it runs off the end of the stream before producing the
    /// expected bytes.
    #[test]
    fn the_code_width_stops_at_twelve_when_the_table_fills() {
        // Enough literal codes to carry the table past 4095 entries -- the boundary the cap
        // guards -- and eight more beyond it.
        const CODES: usize = 3846;
        let mut table_len = 258usize;
        let mut bits = 0usize;
        let mut grows = false;
        for _ in 0..CODES {
            bits += width_for(table_len) as usize;
            // The decoder appends an entry for every code after the first.
            if grows {
                table_len += 1;
            }
            grows = true;
        }
        assert!(
            table_len > 4095,
            "the stream must reach the cap, got {table_len}"
        );

        let stream = vec![0u8; bits.div_ceil(8)];
        let decoded =
            decode(&stream, CODES).expect("a full table without a ClearCode still decodes");
        assert_eq!(decoded, vec![0u8; CODES]);
    }

    /// The table defines every 12-bit code: the last, 4095, still names its own string.
    ///
    /// The literals never repeat side by side, so were the table one string shorter, 4095 would
    /// read as `KwKwK` and repeat the last literal instead. Our encoder clears at 4094, so no round
    /// trip reaches this code.
    #[test]
    fn the_last_twelve_bit_code_names_its_string() {
        // Every literal after the first defines a code, from 258; the last one defines 4095.
        let mut expected: Vec<u8> = (0..=4095 - 257).map(|i| (i % 251) as u8).collect();
        let mut writer = BitWriter::new();
        for (i, &literal) in expected.iter().enumerate() {
            writer.put_bits(u32::from(literal), width_for(258 + i.saturating_sub(1)));
        }
        writer.put_bits(4095, 12);

        expected.extend_from_within(expected.len() - 2..);
        assert_eq!(
            decode(&writer.into_bytes(), expected.len()).expect("decode"),
            expected
        );
    }

    fn roundtrip(data: &[u8]) {
        let enc = encode(data);
        let dec = decode(&enc, data.len()).expect("decode");
        assert_eq!(dec, data);
    }

    /// Repetitive input actually compresses -- the encoder's whole purpose.
    ///
    /// Every other LZW test is a round trip or a libtiff differential, and none of them can see an
    /// encoder that has stopped compressing: the output stays valid LZW and decodes correctly, it
    /// is merely enormous. Mutating the table-reset test `next_code == RESET_AT` to `!=` fires a
    /// CLEAR after nearly every code, and the whole suite still passed (#110).
    ///
    /// Measured on this input: 8192 bytes in, **391 out** correctly, **18 434** under that mutant
    /// -- a compressor that more than doubles what it is given. The bound below is deliberately
    /// loose (4x, against the ~21x actually achieved), because this pins "compression happens at
    /// all", not a particular ratio a legitimate tuning change might move.
    #[test]
    fn repetitive_input_compresses() {
        let src: Vec<u8> = (0..8192).map(|i| (i % 7) as u8).collect();
        let enc = encode(&src);

        assert!(
            enc.len() * 4 < src.len(),
            "expected at least 4x compression, got {} -> {}",
            src.len(),
            enc.len()
        );
        assert_eq!(
            decode(&enc, src.len()).expect("decode"),
            src,
            "and it still decodes to the original"
        );
    }

    #[test]
    fn roundtrips_varied_inputs() {
        roundtrip(&[]);
        roundtrip(&[42]);
        roundtrip(&[1, 2, 3, 4, 5]);
        roundtrip(&[7, 7, 7, 7, 7, 7, 7, 7]);
        roundtrip(b"TOBEORNOTTOBEORTOBEORNOT");
        // Enough distinct strings to cross the 9->10->11->12-bit width boundaries and reset.
        let big: Vec<u8> = (0..20000u32)
            .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
            .collect();
        roundtrip(&big);
        roundtrip(&vec![0xABu8; 10000]);
    }

    fn codes(codes: &[u32]) -> Vec<u8> {
        let mut writer = BitWriter::new();
        for &code in codes {
            writer.put_bits(code, 9);
        }
        writer.into_bytes()
    }

    /// Each way a code names its string, by hand: a literal, an entry two codes old, the entry the
    /// code itself completes (`KwKwK`), and a code whose meaning a `ClearCode` has replaced.
    #[test]
    fn each_kind_of_code_writes_its_string() {
        let stream = codes(&[
            CLEAR,
            1,
            2,         // defines 258 = [1, 2]
            FIRST,     // [1, 2], defines 259 = [2, 1]
            FIRST + 2, // KwKwK, defines 260 = [1, 2, 1]
            FIRST + 1, // [2, 1], defines 261 = [1, 2, 1, 2]
            FIRST + 3, // [1, 2, 1, 2]
            CLEAR,
            3,
            FIRST, // KwKwK, defines 258 = [3, 3]
            EOI,
        ]);
        let expected = [1, 2, 1, 2, 1, 2, 1, 2, 1, 1, 2, 1, 2, 3, 3, 3];
        assert_eq!(decode(&stream, expected.len()).expect("decode"), expected);
    }

    /// A final code cut short by the end of the strip ends the decode quietly, like
    /// `EndOfInformation`, and only the length check judges the result.
    ///
    /// Strips with no `EndOfInformation`, whose zero padding after the last code is too short to
    /// hold another, are the case this keeps readable; the leniency is deliberate (#1110), so it is
    /// pinned here on exact bytes rather than left to the encoder round trips, which always end
    /// with `EndOfInformation`.
    #[test]
    fn a_partial_final_code_ends_the_decode_quietly() {
        // ClearCode in 9 bits, then 7 padding bits: too few for the next code, so the decode
        // stops with nothing owed and succeeds.
        assert_eq!(decode(&[0x80, 0x00], 0).expect("lenient stop"), []);

        // ClearCode, then the literal 0x41, then 6 padding bits. The cut-short third code is not
        // an error of its own; the strip is short, and that is what is reported, at the byte the
        // unread code starts in.
        let error = decode(&[0x80, 0x10, 0x40], 2).unwrap_err();
        assert_eq!(
            error.static_message(),
            Some("LZW: decoded fewer bytes than expected")
        );
        assert_eq!(error.byte_offset(), Some(2));
    }

    #[test]
    fn malformed_streams_report_the_consumed_byte_offset() {
        let mut before_clear = vec![CLEAR; 7];
        before_clear.push(FIRST);
        let error = decode(&codes(&before_clear), 1).unwrap_err();
        assert_eq!(error.static_message(), Some("LZW: code before ClearCode"));
        assert_eq!(error.byte_offset(), Some(9));

        let mut out_of_range = vec![CLEAR; 7];
        out_of_range.push(FIRST + 1);
        let error = decode(&codes(&out_of_range), 1).unwrap_err();
        assert_eq!(error.static_message(), Some("LZW: code out of range"));
        assert_eq!(error.byte_offset(), Some(9));

        let mut short = vec![CLEAR];
        short.extend(0..7);
        short.push(EOI);
        let error = decode(&codes(&short), 8).unwrap_err();
        assert_eq!(
            error.static_message(),
            Some("LZW: decoded fewer bytes than expected")
        );
        assert_eq!(error.byte_offset(), Some(10));
    }
}

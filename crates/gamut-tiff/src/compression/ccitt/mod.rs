//! CCITT bilevel coding.
//!
//! This module implements **Modified Huffman** (TIFF 6.0 §10, `Compression = 2`): each row is
//! coded as alternating white/black runs using the T.4 run-length tables ([`tables`]). A row
//! always begins with a (possibly zero-length) white run; a run is zero or more make-up codes
//! followed by exactly one terminating code; and each row starts on a byte boundary (no EOL, no
//! fill bits, no RTC). [`g3`] (T.4) and [`g4`] (T.6) reuse these tables, and [`g3`] these rows.

mod g3;
mod g4;
mod tables;

use std::collections::HashMap;
use std::sync::OnceLock;

pub use g3::{ENCODED_OPTIONS, g3_decode_strip, g3_encode_strip};
pub use g4::{g4_decode_strip, g4_encode_strip};
use gamut_bitstream::{BitReader, BitWriter};
use gamut_core::{Error, Result};

/// Parsed code tables: run → (codeword value, bit length) for encoding, and (bit length,
/// codeword value) → run for decoding, separately for white and black runs.
struct Codes {
    white_enc: HashMap<u16, (u32, u8)>,
    black_enc: HashMap<u16, (u32, u8)>,
    white_dec: HashMap<(u8, u32), u16>,
    black_dec: HashMap<(u8, u32), u16>,
}

/// Parses a MSB-first binary string into `(value, bit length)`.
///
/// Accumulated as `acc * 2 + bit` rather than `(acc << 1) | bit`. The two compute the same thing,
/// but the bitwise form had an equivalent mutant: `acc << 1` always leaves a zero in the low bit,
/// where `|` and `^` agree, so no test could tell them apart (#110). The arithmetic form has no
/// such twin -- every operator mutation of `*` or `+` changes the parsed code.
fn parse(code: &str) -> (u32, u8) {
    let value = code
        .bytes()
        .fold(0u32, |acc, b| acc * 2 + u32::from(b == b'1'));
    (value, code.len() as u8)
}

fn codes() -> &'static Codes {
    static CODES: OnceLock<Codes> = OnceLock::new();
    CODES.get_or_init(|| {
        let mut c = Codes {
            white_enc: HashMap::new(),
            black_enc: HashMap::new(),
            white_dec: HashMap::new(),
            black_dec: HashMap::new(),
        };
        for &(run, code) in tables::WHITE.iter().chain(tables::SHARED_MAKEUP) {
            let (v, l) = parse(code);
            c.white_enc.insert(run, (v, l));
            c.white_dec.insert((l, v), run);
        }
        for &(run, code) in tables::BLACK.iter().chain(tables::SHARED_MAKEUP) {
            let (v, l) = parse(code);
            c.black_enc.insert(run, (v, l));
            c.black_dec.insert((l, v), run);
        }
        c
    })
}

/// Reads `1` bit at `index` (MSB-first) from a packed row, or `0` past the end.
fn bit_at(row: &[u8], index: usize) -> u8 {
    (row[index / 8] >> (7 - (index % 8))) & 1
}

/// Emits one run of `length` pixels (zero or more make-up codes + one terminating code).
fn encode_run(out: &mut BitWriter, length: usize, white: bool) -> Result<()> {
    let codes = codes();
    let enc = if white {
        &codes.white_enc
    } else {
        &codes.black_enc
    };
    let put = |out: &mut BitWriter, run: u16| -> Result<()> {
        let &(v, l) = enc
            .get(&run)
            .ok_or_else(|| Error::unsupported(env!("CARGO_PKG_NAME"), "CCITT: missing run code"))?;
        out.put_bits(v, u32::from(l));
        Ok(())
    };
    // Runs longer than the largest make-up code repeat it, then one make-up code
    // takes the remaining multiple of 64 and a terminating code the rest. Computed rather than
    // looped on `r`: the former `while r >= 64 { r -= m }` never terminated when a mutation made
    // `m` zero (#585).
    for _ in 0..length / 2560 {
        put(out, 2560)?;
    }
    let mut r = length % 2560;
    if r >= 64 {
        put(out, (r / 64 * 64) as u16)?;
        r %= 64;
    }
    put(out, r as u16)
}

/// Codes one packed bilevel row of `width` pixels into `out` as alternating runs, unaligned.
///
/// Following the CCITT convention (and libtiff), a `0` bit is a white pixel; the image's
/// photometric interpretation is applied separately when the bits become samples.
///
/// One pass over the `width` pixels, closing the current run at each colour change: the walk is
/// bounded by the pixels it reads, where the former nested `while x < width { … x += 1 }` hung
/// under its `<`/`+=` mutations (#585). `width` is never zero (an image edge is non-zero), so the
/// final run is always a real one.
fn encode_runs(out: &mut BitWriter, row: &[u8], width: usize) -> Result<()> {
    let white_bit = 0u8;
    // A row starts with a white run; a row that starts black opens with a zero-length one.
    let mut white = true;
    let mut run = 0;
    for x in 0..width {
        if (bit_at(row, x) == white_bit) != white {
            encode_run(out, run, white)?;
            white = !white;
            run = 0;
        }
        run += 1;
    }
    encode_run(out, run, white)
}

/// Modified-Huffman-encodes a strip of `packed` bilevel rows (`stored_row_bytes` each).
///
/// # Errors
///
/// Returns an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error only on an
/// internal table inconsistency (never for valid input).
pub fn mh_encode_strip(packed: &[u8], stored_row_bytes: usize, width: usize) -> Result<Vec<u8>> {
    let mut out = BitWriter::new();
    for row in packed.chunks(stored_row_bytes) {
        encode_runs(&mut out, row, width)?;
        out.align();
    }
    Ok(out.into_bytes())
}

/// Skips to the next byte boundary, whatever the skipped fill bits hold: Modified Huffman starts
/// each row on a byte boundary (TIFF 6.0 §10), and its fill bits carry no meaning. (The shared
/// reader's `align` is AV1's `byte_alignment()`, which rejects non-zero padding.)
fn skip_to_byte_boundary(r: &mut BitReader) -> Result<()> {
    let position = r.bit_position();
    r.skip_bits(position.next_multiple_of(8) - position)
}

/// Decodes one run-length code (white or black), returning its run length.
fn decode_code(r: &mut BitReader, white: bool) -> Result<u16> {
    let dec = if white {
        &codes().white_dec
    } else {
        &codes().black_dec
    };
    let mut value = 0u32;
    let mut len = 0u8;
    loop {
        let bit = r.get_bits(1).map_err(|_| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "CCITT: truncated code")
                .with_byte_offset((r.bit_position() / 8) as u64)
        })?;
        // `value * 2 + bit`, not `(value << 1) | bit`: the shift leaves a zero in the low bit
        // where `|` and `^` agree, which made the bitwise form an equivalent mutant (#110).
        value = value * 2 + bit;
        len += 1;
        if let Some(&run) = dec.get(&(len, value)) {
            return Ok(run);
        }
        if len >= 14 {
            return Err(
                Error::invalid_input(env!("CARGO_PKG_NAME"), "CCITT: invalid code")
                    .with_byte_offset((r.bit_position() / 8) as u64),
            );
        }
    }
}

/// Decodes a full run (make-up codes + one terminating code) of the given colour, refusing it
/// as soon as it passes `limit` pixels.
///
/// The limit is asked at every code, not once the terminating code arrives (#1314). A strip may
/// repeat the 12-bit 2560-pixel make-up code without end, and about 2.5 MB of them summed with
/// `+=` passed a 32-bit `usize`: a debug-build panic, and in release a wrapped run small enough
/// to pass the row check after it. Held to `limit`, the sum stays below `limit + 2560`, and the
/// `checked_add` refuses the one case that bound itself overflows, a `limit` within 2560 of
/// `usize::MAX`. Every caller's `limit` is at most the row width, and a conformant run never
/// passes the row (TIFF 6.0 §10 makes a line whose runs do not sum to `ImageWidth` an
/// unrecoverable error), so this refuses nothing conformant.
fn decode_run(r: &mut BitReader, white: bool, limit: usize) -> Result<usize> {
    let mut total = 0usize;
    loop {
        let run = usize::from(decode_code(r, white)?);
        total = total
            .checked_add(run)
            .filter(|&sum| sum <= limit)
            .ok_or_else(|| {
                Error::invalid_input(env!("CARGO_PKG_NAME"), "CCITT: run overruns the row")
                    .with_byte_offset((r.bit_position() / 8) as u64)
            })?;
        if run < 64 {
            return Ok(total);
        }
    }
}

/// Decodes one row of alternating runs into `dst`, which starts all white.
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the stream
/// is truncated, a code is invalid, or the runs do not sum to `width`.
fn decode_runs(r: &mut BitReader, width: usize, dst: &mut [u8]) -> Result<()> {
    let white_bit = 0u8;
    let mut pos = 0;
    let mut white = true;
    let mut previous_run_was_zero = false;
    while pos < width {
        // `pos < width` here, so the remainder cannot underflow, and a run held to it keeps
        // `pos + run` within `width` on every pointer width (#1314).
        let run = decode_run(r, white, width - pos)?;
        if run == 0 {
            if previous_run_was_zero {
                return Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "CCITT: consecutive zero-length runs make no row progress",
                )
                .with_byte_offset((r.bit_position() / 8) as u64));
            }
            previous_run_was_zero = true;
        } else {
            previous_run_was_zero = false;
        }
        // Asked as a bool, not as a colour code compared against 1. With `white_bit` in
        // {0, 1}, `1 - white_bit` yields {1, 0} and the mutation `1 + white_bit` yields
        // {1, 2}; since the test below was `== 1`, and neither 0 nor 2 is 1, the two behaved
        // identically and the mutant was unkillable (#110). Same shape as `g4::fill`.
        let set = if white {
            white_bit == 1
        } else {
            white_bit != 1
        };
        if set {
            for p in pos..pos + run {
                dst[p / 8] |= 0x80 >> (p % 8);
            }
        }
        pos += run;
        white = !white;
    }
    Ok(())
}

/// Modified-Huffman-decodes a strip into `rows` packed bilevel rows of `width` pixels each.
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the stream is truncated, a code is invalid, or a row's runs
/// do not sum to `width`.
///
/// The output grows a row at a time as rows decode rather than being reserved from `rows` up
/// front: `rows` and `width` come from the file's header, so a strip of a few bytes claiming a
/// huge height fails on truncation having held only the rows its bytes actually coded (every
/// row of a non-zero `width` consumes at least one byte, its codes padded to a byte boundary).
pub fn mh_decode_strip(data: &[u8], rows: usize, width: usize) -> Result<Vec<u8>> {
    let stored_row_bytes = width.div_ceil(8);
    let mut reader = BitReader::new(data);
    let mut out = Vec::new();
    for _ in 0..rows {
        let start = out.len();
        out.resize(start + stored_row_bytes, 0u8);
        decode_runs(&mut reader, width, &mut out[start..])?;
        skip_to_byte_boundary(&mut reader)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(rows: &[Vec<u8>], width: usize) {
        let stored = width.div_ceil(8);
        let packed: Vec<u8> = rows.iter().flatten().copied().collect();
        let enc = mh_encode_strip(&packed, stored, width).expect("encode");
        let dec = mh_decode_strip(&enc, rows.len(), width).expect("decode");
        assert_eq!(dec, packed);
    }

    /// Packs a row of 0/1 pixel values into MSB-first bytes.
    fn pack(bits: &[u8]) -> Vec<u8> {
        let mut row = vec![0u8; bits.len().div_ceil(8)];
        for (i, &b) in bits.iter().enumerate() {
            if b != 0 {
                row[i / 8] |= 0x80 >> (i % 8);
            }
        }
        row
    }

    #[test]
    fn roundtrips_simple_rows() {
        // all white, all black, alternating, starts-black.
        let w = 16;
        roundtrip(&[pack(&[0; 16])], w);
        roundtrip(&[pack(&[1; 16])], w);
        let alt: Vec<u8> = (0..16).map(|i| (i % 2) as u8).collect();
        roundtrip(&[pack(&alt)], w);
        let starts_black: Vec<u8> = (0..16).map(|i| u8::from(i < 5)).collect();
        roundtrip(&[pack(&starts_black)], w);
    }

    /// The second row is read from the byte boundary after the first, skipping its fill bits.
    ///
    /// The `starts_black` row codes in 17 bits (white 0, black 5, white 11), so the decoder must
    /// skip 7 fill bits before the next row; every single-row fixture ends its strip there and
    /// cannot see a wrong skip.
    #[test]
    fn rows_after_the_first_start_on_a_byte_boundary() {
        let starts_black: Vec<u8> = (0..16).map(|i| u8::from(i < 5)).collect();
        let alt: Vec<u8> = (0..16).map(|i| (i % 2) as u8).collect();
        let packed = [pack(&starts_black), pack(&alt)].concat();
        let enc = mh_encode_strip(&packed, 2, 16).expect("encode");
        assert_eq!(enc[..3], [0b0011_0101, 0b0011_0100, 0b0000_0000]);
        assert_eq!(mh_decode_strip(&enc, 2, 16).expect("decode"), packed);
    }

    /// A strip of a few bytes whose header claims a huge height fails on truncation rather than
    /// reserving every claimed row first (#1261). Two bytes per row times `usize::MAX / 2` rows
    /// is past `isize::MAX`, so a decoder that sized its output from `rows` up front panics with
    /// a capacity overflow here instead of returning the error.
    #[test]
    fn a_tiny_strip_claiming_huge_rows_fails_on_truncation() {
        let enc = mh_encode_strip(&pack(&[0; 16]), 2, 16).expect("encode");
        let error = mh_decode_strip(&enc, usize::MAX / 2, 16).expect_err("truncated strip");
        assert!(
            error
                .static_message()
                .is_some_and(|message| message.contains("truncated code"))
        );
    }

    /// Fill bits are skipped whatever they hold: Modified Huffman gives them no meaning (TIFF 6.0
    /// §10), so a writer that leaves them set still decodes. This pins `skip_to_byte_boundary`
    /// against the shared reader's `align`, which rejects non-zero padding.
    #[test]
    fn skips_set_fill_bits_between_rows() {
        let starts_black: Vec<u8> = (0..16).map(|i| u8::from(i < 5)).collect();
        let alt: Vec<u8> = (0..16).map(|i| (i % 2) as u8).collect();
        let packed = [pack(&starts_black), pack(&alt)].concat();
        let mut enc = mh_encode_strip(&packed, 2, 16).expect("encode");
        // The first row's 17th code bit is enc[2]'s top bit; the 7 bits below it are fill.
        enc[2] |= 0b0111_1111;
        assert_eq!(mh_decode_strip(&enc, 2, 16).expect("decode"), packed);
    }

    /// A run whose length needs the make-up code for exactly 64.
    ///
    /// `decode_run` accumulates make-up codes and stops at the first *terminating* code, which is
    /// the test `run < 64`: terminating codes are 0..=63 and make-ups are multiples of 64. At
    /// exactly 64 the two forms disagree -- `<=` treats the make-up as terminating, returns
    /// early, and leaves the terminating code that follows it unread, desynchronising everything
    /// after.
    ///
    /// The existing long-run fixture uses 2700, which decomposes as 2560 + 128 + 12 and never
    /// produces a 64, so `<` and `<=` behaved identically there (#110). Runs of 64..=127 are the
    /// ones that use the 64 make-up, so this covers both ends of that band and the boundary just
    /// below it.
    #[test]
    fn roundtrips_runs_that_use_the_64_make_up_code() {
        let w = 256;
        for run in [63usize, 64, 65, 127, 128] {
            let mut bits = vec![0u8; w];
            for b in bits.iter_mut().take(run) {
                *b = 1;
            }
            let stored = w.div_ceil(8);
            let packed = pack(&bits);
            let enc = mh_encode_strip(&packed, stored, w).expect("encode");
            let dec = mh_decode_strip(&enc, 1, w).expect("decode");
            assert_eq!(dec, packed, "a black run of exactly {run} pixels");
        }
    }

    #[test]
    fn roundtrips_long_runs() {
        // A run longer than 64 forces a make-up code; > 2623 forces repeated 2560 make-ups.
        let w = 3000;
        let mut bits = vec![0u8; w];
        for b in bits.iter_mut().take(2700) {
            *b = 1;
        }
        roundtrip(&[pack(&bits)], w);
    }

    /// `decode_run` refuses a run at the make-up code that takes it past its limit, before the
    /// terminating code arrives (#1314), and accepts a run of exactly the limit.
    ///
    /// `encode_run(5120)` is two 2560 make-up codes and a terminating 0. Held to 5119 the second
    /// make-up code is refused; the stream is then cut after it, so a sum checked only at the
    /// terminating code would report truncation instead. Refusing at every code is what keeps
    /// a strip of repeated make-up codes from summing past a 32-bit `usize`.
    #[test]
    fn decode_run_refuses_a_run_as_soon_as_it_passes_the_limit() {
        let mut stream = BitWriter::new();
        encode_run(&mut stream, 5120, true).expect("two 2560 make-ups and a terminating 0");
        stream.align();
        let whole = stream.into_bytes();

        let run = decode_run(&mut BitReader::new(&whole), true, 5120).expect("exactly the limit");
        assert_eq!(run, 5120);

        // The 2560 white make-up code is 12 bits, so the two of them end at byte 3.
        let error = decode_run(&mut BitReader::new(&whole[..3]), true, 5119)
            .expect_err("a run one past the limit");
        assert_eq!(error.byte_offset(), Some(3));
        assert!(
            error
                .static_message()
                .is_some_and(|message| message.contains("run overruns"))
        );
    }

    /// A run after the first is held to what is left of the row, so `pos + run` stays within
    /// `width` (#1314). The row is one white pixel then four black in a width of 4: the black run
    /// fits the row but not the three pixels after `pos = 1`.
    #[test]
    fn a_later_run_is_held_to_the_rest_of_the_row() {
        let mut stream = BitWriter::new();
        encode_run(&mut stream, 1, true).expect("one white pixel");
        encode_run(&mut stream, 4, false).expect("four black pixels");
        stream.align();
        let error = mh_decode_strip(&stream.into_bytes(), 1, 4).expect_err("run overrun");
        assert!(
            error
                .static_message()
                .is_some_and(|message| message.contains("run overruns"))
        );
    }

    #[test]
    fn decode_errors_report_exact_byte_offsets() {
        let mut truncated = BitReader::new(&[0]);
        truncated.skip_bits(8).expect("one whole byte");
        let error = decode_code(&mut truncated, true).expect_err("truncated code");
        assert_eq!(error.byte_offset(), Some(1));
        assert!(
            error
                .static_message()
                .is_some_and(|message| message.contains("truncated code"))
        );

        let mut invalid = BitReader::new(&[0, 0]);
        let error = decode_code(&mut invalid, true).expect_err("invalid code");
        assert_eq!(error.byte_offset(), Some(1));
        assert!(
            error
                .static_message()
                .is_some_and(|message| message.contains("invalid code"))
        );

        let encoded = mh_encode_strip(&[0], 1, 2).expect("two-white-pixel row");
        let error = mh_decode_strip(&encoded, 1, 1).expect_err("run overrun");
        assert_eq!(error.byte_offset(), Some(0));
        assert!(
            error
                .static_message()
                .is_some_and(|message| message.contains("run overruns"))
        );

        let mut zeros = BitWriter::new();
        encode_run(&mut zeros, 1, true).expect("one white pixel");
        encode_run(&mut zeros, 0, false).expect("zero black run");
        encode_run(&mut zeros, 0, true).expect("zero white run");
        zeros.align();
        let error = mh_decode_strip(&zeros.into_bytes(), 1, 2)
            .expect_err("consecutive zero runs must not hang");
        assert_eq!(error.byte_offset(), Some(3));
        assert!(
            error
                .static_message()
                .is_some_and(|message| message.contains("no row progress"))
        );
    }
}

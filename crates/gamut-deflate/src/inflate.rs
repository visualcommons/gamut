//! Bounded zlib inflation (RFC 1950/1951) behind the optional `inflate` feature — the workspace's
//! one point of contact with [`miniz_oxide`].
//!
//! Every compressed payload a gamut decoder inflates (PNG `IDAT`/`iCCP`/`zTXt`/`iTXt`, TIFF and
//! DNG Deflate strips and tiles) is attacker-controlled, so every inflation carries a hard output
//! cap: a tiny stream claiming to inflate without bound (a "zlib bomb") fails cleanly instead of
//! exhausting memory. Inflating short of the cap is *not* an error here: whether a short stream is
//! acceptable is the caller's format rule, so the length check stays with the caller.

use gamut_core::Error;
use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress, inflate_flags};

/// Inflates the zlib stream `data`, refusing to produce more than `max_out` bytes.
///
/// `origin` is the Cargo package or format layer calling — the decoder whose input this is — and
/// becomes the returned error's [`Error::origin`], so a failure is attributed to the format that
/// read the stream rather than to this primitive. Pass `env!("CARGO_PKG_NAME")`.
///
/// The output may be shorter than `max_out`; a caller whose format fixes the inflated length
/// checks it.
///
/// The cap bounds memory as well as the result: the output buffer starts at twice `data`'s length
/// and doubles only when the stream has filled it, each step clamped to `max_out`. No allocation
/// made for the output exceeds `max_out`, nor the larger of twice `data`'s length and twice the
/// bytes the stream has produced, so a large cap costs nothing a stream does not use.
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error, carrying
/// `origin` and miniz's status as its [`Error::detail`]:
///
/// - `"zlib stream inflates past the expected size"` when the stream would produce more than
///   `max_out` bytes — a bomb, or a stream longer than the caller's geometry allows;
/// - `"corrupt zlib stream"` for every other failure: a bad header, a malformed block, a
///   truncated stream or a wrong Adler-32 trailer.
pub fn inflate_zlib(data: &[u8], max_out: usize, origin: &'static str) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    inflate_zlib_into(data, max_out, origin, &mut out)?;
    Ok(out)
}

/// Inflates the zlib stream `data` onto the end of `out`, refusing to produce more than `max_out`
/// bytes, and returns how many it produced.
///
/// For a decoder that assembles one buffer from several streams, such as a TIFF page from its
/// strips: the bytes land where they are wanted, with no buffer per stream to copy from. The
/// stream is self-contained. A back-reference reaching past its own first byte is corrupt, so it
/// cannot read what `out` already held.
///
/// `max_out` and `origin` are as for [`inflate_zlib`], and `out` grows as that function's buffer
/// does, counting only this stream's bytes. The one difference is a buffer that already holds
/// bytes: it grows by [`Vec::reserve`]'s amortised steps, so that appending many streams does not
/// reallocate for each, and its capacity can reach twice its length at that step.
///
/// # Errors
///
/// As [`inflate_zlib`]. `out` is then as long as it was, holding the bytes it held.
pub fn inflate_zlib_into(
    data: &[u8],
    max_out: usize,
    origin: &'static str,
    out: &mut Vec<u8>,
) -> Result<usize, Error> {
    // miniz_oxide's own `decompress_to_vec_zlib_with_limit` runs this same loop, but grows its
    // buffer with `Vec::resize`, whose amortized reservation can double the capacity at the step
    // that clamps it to the cap: a bomb refused under a 64 KiB cap reserved 130 752 bytes (#1275). This
    // loop reserves each step of a fresh buffer exactly, so no allocation exceeds `max_out`, nor
    // twice the bytes the stream has produced.
    //
    // The stream's part of the buffer starts at twice the input, as miniz's does, and doubles.
    // Each step is clamped to the cap, so once the cap is reached every remaining step is the cap
    // again, and a full buffer makes miniz return `HasMoreOutput` without progress. The loop is
    // bounded by its own count: a size that starts at one byte saturates `usize` within
    // `usize::BITS` doublings, so `usize::BITS + 1` steps always offer the decoder the whole cap.
    // It needs no comparison against the cap that could stop it short or run it forever.
    let start = out.len();
    let mut state = Box::<DecompressorOxide>::default();
    let mut input = data;
    let mut written = 0;
    let mut size = data.len().saturating_mul(2);
    let mut last = TINFLStatus::HasMoreOutput;
    for _ in 0..=usize::BITS {
        let room = size.min(max_out) - (out.len() - start);
        if start == 0 {
            out.reserve_exact(room);
        } else {
            out.reserve(room);
        }
        out.resize(out.len() + room, 0);
        // miniz sees only this stream's part, so no distance can reach the bytes before it.
        let (status, consumed, produced) =
            decompress(&mut state, input, &mut out[start..], written, FLAGS);
        written += produced;
        input = input.get(consumed..).unwrap_or_default();
        match status {
            TINFLStatus::Done => {
                out.truncate(start + written);
                return Ok(written);
            }
            TINFLStatus::HasMoreOutput => size = size.saturating_mul(2),
            status => {
                last = status;
                break;
            }
        }
    }
    out.truncate(start);
    Err(refusal(origin, last))
}

/// The decoder flags `inflate_zlib` runs under: a zlib (RFC 1950) wrapper around the DEFLATE
/// stream, with its Adler-32 checked, and one output buffer holding the whole inflated stream, so
/// a back-reference reads straight from it.
///
/// The two flags are disjoint bits (1 and 4), so their sum is their union. It is written as a sum
/// because `|` has an equivalent twin on disjoint bits, `^`, that no input can tell apart; `+`
/// has none (`-` underflows at compile time, `*` drops the zlib header flag).
const FLAGS: u32 = inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER
    + inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;

/// The error `inflate_zlib` returns for miniz's terminal `status`: the cap refusal for
/// `HasMoreOutput`, the corrupt-stream refusal for every other status.
fn refusal(origin: &'static str, status: TINFLStatus) -> Error {
    let message = match status {
        TINFLStatus::HasMoreOutput => "zlib stream inflates past the expected size",
        _ => "corrupt zlib stream",
    };
    Error::invalid_input(origin, message).with_detail(format!("miniz status {status:?}"))
}

#[cfg(test)]
mod tests {
    use gamut_core::ErrorKind;

    use super::*;
    use crate::DeflateEncoder;

    const ORIGIN: &str = "gamut-test";

    fn zlib(payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        DeflateEncoder::new().zlib_compress(payload, &mut out);
        out
    }

    #[test]
    fn round_trips_own_encoder_output() {
        let payload: Vec<u8> = (0..2000u32).map(|i| (i * 7) as u8).collect();
        assert_eq!(
            inflate_zlib(&zlib(&payload), payload.len(), ORIGIN).unwrap(),
            payload
        );
    }

    /// Short output is the caller's check, not this function's: a cap above the stream's length
    /// still succeeds with the stream's own bytes.
    #[test]
    fn output_short_of_the_cap_is_returned_as_is() {
        let payload = [1u8, 2, 3, 4];
        assert_eq!(inflate_zlib(&zlib(&payload), 16, ORIGIN).unwrap(), payload);
    }

    /// A stream inflating to exactly `max_out` is accepted; one byte over is the *cap* error,
    /// distinct from corruption so a caller reports a bomb rather than a damaged file.
    #[test]
    fn caps_output_size() {
        let payload = vec![0u8; 4096];
        let stream = zlib(&payload);
        assert!(inflate_zlib(&stream, payload.len(), ORIGIN).is_ok());
        let error = inflate_zlib(&stream, payload.len() - 1, ORIGIN).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert_eq!(
            error.static_message(),
            Some("zlib stream inflates past the expected size")
        );
        assert_eq!(error.origin(), Some(ORIGIN));
        assert_eq!(error.detail(), Some("miniz status HasMoreOutput"));
    }

    /// Streams append in turn, each capped on its own bytes, and a refused one leaves what the
    /// buffer held. Small inputs that inflate far make every stream grow the buffer.
    #[test]
    fn into_appends_each_stream_and_a_refusal_restores_the_buffer() {
        let payloads = [vec![1u8; 5000], vec![2; 3], Vec::new(), vec![3; 9000]];
        let mut out = vec![7, 8];
        let mut want = out.clone();
        for payload in &payloads {
            let stream = zlib(payload);
            let n = inflate_zlib_into(&stream, payload.len(), ORIGIN, &mut out).unwrap();
            assert_eq!(n, payload.len());
            want.extend_from_slice(payload);
            assert_eq!(out, want);
        }
        let stream = zlib(&payloads[0]);
        let over = inflate_zlib_into(&stream, 4999, ORIGIN, &mut out).unwrap_err();
        assert_eq!(
            over.static_message(),
            Some("zlib stream inflates past the expected size")
        );
        assert_eq!(out, want);
        let cut = inflate_zlib_into(&stream[..stream.len() - 1], 5000, ORIGIN, &mut out);
        assert_eq!(
            cut.unwrap_err().static_message(),
            Some("corrupt zlib stream")
        );
        assert_eq!(out, want);
    }

    /// The buffer a fresh stream fills is never reserved past the cap (#1275).
    #[test]
    fn a_fresh_buffer_is_never_reserved_past_the_cap() {
        let stream = zlib(&vec![0u8; 1 << 20]);
        let mut out = Vec::new();
        inflate_zlib_into(&stream, 1 << 16, ORIGIN, &mut out).unwrap_err();
        assert!(out.capacity() <= 1 << 16, "{}", out.capacity());
    }

    /// A back-reference before the stream's first byte is corrupt even when the buffer holds
    /// earlier bytes it could reach: one stream of an image must not read another's output.
    #[test]
    fn a_distance_cannot_reach_the_bytes_already_in_the_buffer() {
        // One fixed-Huffman block (RFC 1951 §3.2.6): length 3 (symbol 257), distance 1 (code 0),
        // end-of-block. Bits, first to last: 1 10 | 0000001 | 00000 | 0000000.
        let mut stream = vec![0x78, 0x01, 0x03, 0x02, 0x00];
        stream.extend(crate::adler32(1, &[9, 9, 9]).to_be_bytes());
        let mut out = vec![9u8; 4];
        let got = inflate_zlib_into(&stream, 16, ORIGIN, &mut out).unwrap_err();
        assert_eq!(got.static_message(), Some("corrupt zlib stream"));
        assert_eq!(out, [9; 4]);
    }

    /// Every non-cap failure is the corrupt-stream error, carrying the caller's origin.
    fn assert_corrupt(result: Result<Vec<u8>, Error>) {
        let error = result.expect_err("corrupt input must be rejected");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert_eq!(error.static_message(), Some("corrupt zlib stream"));
        assert_eq!(error.origin(), Some(ORIGIN));
        assert!(
            error
                .detail()
                .is_some_and(|d| d.starts_with("miniz status "))
        );
    }

    #[test]
    fn rejects_garbage_and_truncation() {
        assert_corrupt(inflate_zlib(&[], 16, ORIGIN));
        assert_corrupt(inflate_zlib(&[0xFF, 0xFF, 0x00], 16, ORIGIN)); // bad zlib header
        let mut stream = zlib(&[1, 2, 3, 4]);
        assert_corrupt(inflate_zlib(&stream[..stream.len() - 1], 16, ORIGIN)); // truncated Adler-32
        let last = stream.len() - 1;
        stream[last] ^= 0xFF;
        assert_corrupt(inflate_zlib(&stream, 16, ORIGIN)); // wrong Adler-32
    }

    /// A zlib stream of no bytes: one dynamic block whose literal/length table holds only
    /// end-of-block, with a code of `bits` bits, 1 or 2.
    fn lone_end_of_block(bits: usize) -> Vec<u8> {
        // Each field as RFC 1951 §3.2.7 orders it, written least significant bit first.
        let mut fields = vec![(1, 1), (2, 2), (0, 5), (0, 5), (14, 4)];
        // Code-length code: 1 bit for 18, 2 bits for 0 and for `bits`, in the RFC's order.
        for symbol in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1] {
            let len = match symbol {
                18 => 1,
                0 => 2,
                _ if symbol == bits => 2,
                _ => 0,
            };
            fields.push((len, 3));
        }
        // 138 + 118 zero lengths, end-of-block's length, no distance code, then end-of-block.
        fields.extend([
            (0, 1),
            (127, 7),
            (0, 1),
            (107, 7),
            (3, 2),
            (1, 2),
            (0, bits),
        ]);
        let bit_string = fields
            .iter()
            .flat_map(|&(value, width)| (0..width).map(move |i| (value >> i & 1) as u8))
            .collect::<Vec<_>>();
        let mut stream = vec![0x78, 0x01];
        stream.extend(
            bit_string
                .chunks(8)
                .map(|byte| byte.iter().rev().fold(0, |acc, bit| acc << 1 | bit)),
        );
        stream.extend(1u32.to_be_bytes()); // the Adler-32 of nothing
        stream
    }

    #[test]
    fn a_lone_code_longer_than_one_bit_is_refused() {
        assert_eq!(inflate_zlib(&lone_end_of_block(1), 16, ORIGIN).unwrap(), []);
        assert_corrupt(inflate_zlib(&lone_end_of_block(2), 16, ORIGIN));
    }

    /// The bounded-inflate law (`crate::invariants`), sampled here at a pinned seed and searched
    /// unbounded by the fuzz tier's `deflate_inflate_zlib` target.
    mod cap_law {
        use proptest::collection;
        use proptest::prelude::{Just, Strategy, prop_oneof, proptest};
        use proptest::test_runner::{Config, RngSeed};

        use super::zlib;
        use crate::invariants::inflation_stays_within_cap;

        /// The workspace property-test configuration (`docs/testing.md`): pinned seed, bounded
        /// shrinking, no failure persistence.
        fn config() -> Config {
            Config {
                cases: 512,
                max_shrink_iters: 2048,
                max_shrink_time: 10_000,
                rng_seed: RngSeed::Fixed(0x6761_6D75_745F_6466),
                failure_persistence: None,
                ..Config::default()
            }
        }

        /// A stream and a cap: this crate's own zlib output — intact, or with one byte flipped or
        /// the tail cut — so most cases reach a real decode, plus arbitrary bytes for the
        /// header-refusal path. Payloads draw from four symbols so they compress into
        /// back-references, and the cap lands on either side of the payload's length.
        fn stream_and_cap() -> impl Strategy<Value = (Vec<u8>, usize)> {
            let payload = collection::vec(0u8..4, 0..512);
            let encoded = (payload, any_flip(), 0usize..1024).prop_map(|(payload, flip, cap)| {
                let mut stream = zlib(&payload);
                match flip {
                    Damage::None => {}
                    Damage::Flip(at, mask) => {
                        let at = at % stream.len();
                        stream[at] ^= mask;
                    }
                    Damage::Cut(keep) => stream.truncate(keep % stream.len()),
                }
                (stream, cap)
            });
            let arbitrary = (collection::vec(proptest::num::u8::ANY, 0..64), 0usize..1024);
            prop_oneof![3 => encoded, 1 => arbitrary]
        }

        #[derive(Debug, Clone)]
        enum Damage {
            None,
            Flip(usize, u8),
            Cut(usize),
        }

        fn any_flip() -> impl Strategy<Value = Damage> {
            prop_oneof![
                Just(Damage::None),
                (proptest::num::usize::ANY, 1u8..=255)
                    .prop_map(|(at, mask)| Damage::Flip(at, mask)),
                proptest::num::usize::ANY.prop_map(Damage::Cut),
            ]
        }

        proptest! {
            #![proptest_config(config())]

            #[test]
            fn inflation_stays_within_cap_holds((stream, cap) in stream_and_cap()) {
                if let Err(violation) = inflation_stays_within_cap(&stream, cap) {
                    panic!("{violation}");
                }
            }
        }
    }
}

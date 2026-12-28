# gamut-bitstream

`gamut-bitstream` holds the low-level bit readers, bit writers and entropy coders the gamut codecs
share — the parsing processes defined in the codec specs and their encoder-side mirrors.

## Goals

Part of the [gamut](../../README.md) workspace, this crate exists to:

- **Provide the bit-level building blocks once.** The pieces here implement the parsing processes
  of the AV1 Bitstream & Decoding Process Specification
  ([`../../references/av1/`](../../references/av1)) and their encoder-side mirrors:
  - [`BitWriter`] / [`BitReader`] — most-significant-bit-first fixed-width fields and byte
    alignment under mirrored names (`put_bits`/`get_bits`, `align`/`align`, `put_leb128`/`leb128`),
    used by the AV1 uncompressed sequence/frame headers (AV1 §4, §8.1); the reader keeps the spec's
    descriptor names `f(n)` (an alias of `get_bits`), `su(n)`, `ns(n)`, `uvlc()`, `le(n)` and
    `leb128()`.
  - [`write_leb128`] / [`leb128_len`] — unsigned LEB128 for OBU sizes (AV1 §4.10.5, Annex B).
  - [`SymbolDecoder`] / [`SymbolEncoder`] — the AV1 multi-symbol arithmetic (range) coder of
    §8.2, the entropy back-end for coded tile data, under mirrored `decode_*` / `encode_*` verbs;
    the encoder is derived by inverting the normative decoder.
  - [`pack_msb_rows`] / [`unpack_msb_rows`] / [`row_bytes`] — MSB-first packing of fixed-width
    samples into byte-aligned rows, the sub-byte layout the TIFF-family raw formats share.
- **Read both bit orders.** Beside the MSB-first [`BitReader`], [`LsbBitReader`] reads the
  least-significant-bit-first order of VP8L's `ReadBits(n)` (RFC 9649 §3.3,
  [`../../references/webp/`](../../references/webp)), bounds-checked with the failing byte offset
  on every error.
- **Own the Huffman table construction the JPEG family shares.** [`build_optimal_table`] is the
  ITU-T T.81 Annex K.2 optimal 16-bit length-limited table over measured symbol frequencies, for
  any alphabet of at most 256 symbols (JPEG DC/AC symbols, the lossless-JPEG difference categories
  DNG uses), returned as a [`HuffmanTable`], and [`CanonicalCodes`] the Annex C canonical [`Code`]
  assignment over a `(BITS, HUFFVAL)` pair ([`../../references/jpeg/`](../../references/jpeg)).
- **Own the length-limited Huffman builder the LSB-first formats share.**
  [`build_length_limited_lengths`] turns a histogram over any alphabet into Huffman code lengths
  capped at a caller-chosen maximum, and [`canonical_codes`] assigns each symbol its canonical
  code from its length (RFC 1951 §3.2.2, [`../../references/deflate/`](../../references/deflate)),
  most significant bit first. `gamut-webp`'s VP8L prefix coder builds on both. `gamut-deflate`
  keeps its own copy of the pair, an accepted duplicate: its default build has no dependency at
  all.
- **Stay byte-exact with decoders.** Each writer is validated to produce streams real decoders
  (`dav1d`, `avifdec`) accept, since it is derived directly from the decode process.
- **Stay allocation-conscious.** Writers append into caller buffers and avoid per-symbol heap churn.
- **Stay memory-safe.** `#![forbid(unsafe_code)]`.

## Usage

```rust
use gamut_bitstream::{leb128_len, write_leb128};

// Unsigned LEB128, as used for AV1 OBU sizes: 300 -> 0xac 0x02 (2 bytes).
let mut out = Vec::new();
write_leb128(&mut out, 300);
assert_eq!(out, [0xac, 0x02]);
assert_eq!(leb128_len(300), 2);
```

## Status

Ships both directions of the AV1 primitives — [`BitReader`] / [`BitWriter`], LEB128
([`write_leb128`] / [`leb128_len`]), and the [`SymbolDecoder`] / [`SymbolEncoder`] range coder.
`gamut-av1` uses [`BitReader`], [`BitWriter`], [`write_leb128`] and [`SymbolEncoder`];
[`SymbolDecoder`] has no workspace consumer yet. [`BitWriter`] and [`BitReader`] also back
`gamut-tiff`'s LZW and CCITT coders, and [`LsbBitReader`] is `gamut-webp`'s VP8L reader. The crate further ships the MSB-first sample packing used by `gamut-dng`, and the T.81
Huffman table side ([`build_optimal_table`], [`CanonicalCodes`]) behind `gamut-jpeg`'s optimized
tables and `gamut-dng`'s lossless JPEG, and the length-limited builder
([`build_length_limited_lengths`], [`canonical_codes`]) behind `gamut-webp`'s VP8L prefix codes.

The [`jxl`] module is the encoding half of JPEG XL's entropy layer, a bit writer and clustered rANS
streams, behind `gamut-jxl`'s pure-Rust encoder. It has no prefix codes and no decoder. An entropy coder
for `gamut-av2` would join behind its own module when that stub crate gains an encoder.

The crate stays on 0.x for the foreseeable future, by design. It holds low-level primitives shaped
by the codecs above it, and its API is expected to churn as they need new ones, so no 1.0
stability promise is planned; under SemVer a 0.x minor release may break.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).

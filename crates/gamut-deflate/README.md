# gamut-deflate

`gamut-deflate` is a pure-Rust **DEFLATE** (RFC 1951) and **zlib** (RFC 1950) *encoder*, tuned for
space efficiency.

## Goals

Part of the [gamut](../../README.md) workspace, this crate is the shared compression primitive
behind the codecs that embed DEFLATE streams — most directly [`gamut-png`](../gamut-png) (`IDAT`,
`zTXt`, `iCCP`), and reusable by TIFF (`Compression=8`) and any other zlib consumer. It is:

- **Space-efficient.** Encode latency is secondary to ratio. `Level::Best` runs a zopfli-style
  optimal parse (a shortest-path LZ77 search against an iteratively refined entropy model) with
  per-block dynamic Huffman codes and cost-driven block splitting, and consistently beats zlib at
  maximum effort — see [Why this crate](#why-this-crate).
- **Encoder in-house, inflate delegated.** Inflating DEFLATE is a solved problem, so — per gamut's
  encoder-first philosophy — this crate implements no decoder; its optional `inflate` feature wraps
  `miniz_oxide` as one bounded inflate for the workspace's decoders. See [Scope](#scope).
  Correctness is proven differentially against the canonical C `zlib` (see
  [Validation](#validation)).
- **Self-contained and safe.** 100% safe Rust (`#![deny(unsafe_code)]`); the default build has no
  dependency at all.

## Why this crate

There are excellent pure-Rust DEFLATE encoders already — [`miniz_oxide`](https://docs.rs/miniz_oxide)
(the fast/general engine behind `flate2` and the `png` crate) and the
[`zopfli`](https://docs.rs/zopfli) crate (state-of-the-art ratio). This crate exists because gamut is
a *space-efficient* image library, and `Level::Best` earns its place on ratio: it produces **smaller
zlib streams than `zlib -9` and `miniz_oxide` at their maximum levels** on every input we measure
against them, while staying close to `zopfli` — all behind one dependency-free `Level` knob that also
spans the fast tiers, so codecs don't juggle two external crates. The head-to-head sizes are in
[STATUS.md](STATUS.md#ratio-measured-zlib-streams), and `cargo bench -p gamut-deflate` prints them.

What remains of the gap to `zopfli` is its 15 optimization passes and package-merge length-limiting,
against this crate's default 6 passes and count-floor heuristic. The pass budget is configurable via
`DeflateEncoder::with_deflate_passes` (0 = the lazy seed parse only; 15 ≈ zopfli's budget), so size-vs-time
curves can be swept along one axis. `DeflateEncoder::with_optimal_parse_limit` is the second axis:
the optimal parse works in spans of at most 1 MiB by default, each with its own refined cost model
and each free to reference the history before it, so input size alone never disables it. If you need
general-purpose inflate, streaming, or gzip framing, reach for
`flate2`/`miniz_oxide` instead — this crate is deliberately narrower (see [Scope](#scope)).

## Usage

```rust
use gamut_deflate::{DeflateEncoder, Level};

let data = b"the quick brown fox jumps over the lazy dog".repeat(8);

// Raw DEFLATE (RFC 1951):
let mut raw = Vec::new();
DeflateEncoder::new().compress(&data, &mut raw);

// zlib-wrapped (RFC 1950) — what PNG's IDAT carries:
let mut zlib = Vec::new();
DeflateEncoder::new().with_level(Level::Best).zlib_compress(&data, &mut zlib);

// Best with a zopfli-class effort budget (more optimal-parse passes, more time) and a wider
// optimal-parse span (one cost model over more data, more memory):
let mut dense = Vec::new();
DeflateEncoder::new()
    .with_level(Level::Best)
    .with_deflate_passes(15)
    .with_optimal_parse_limit(4 << 20)
    .zlib_compress(&data, &mut dense);
```

## Scope

- **Formats:** raw DEFLATE (RFC 1951) and the zlib wrapper (RFC 1950). gzip framing (RFC 1952) is out
  of scope — no gamut image format uses it — as is its CRC-32; zlib's integrity check is Adler-32,
  exposed as `adler32` (PNG's unrelated chunk CRC-32 lives in `gamut-png`).
- **No in-house decoder, by design.** Inflating untrusted input is a security-sensitive,
  fully-solved problem, so the optional **`inflate`** feature delegates it to the safe, fuzzed
  `miniz_oxide` rather than a fresh implementation: `inflate_zlib(data, max_out, origin)` inflates
  one zlib stream, refuses to produce more than `max_out` bytes, and reports a cap overrun apart
  from corruption as a `gamut-core` error carrying the caller's `origin`. Output shorter than the
  cap is returned as is: whether that is acceptable is the caller's format rule. `inflate_zlib_into`
  does the same onto the end of a buffer the caller holds. The PNG, TIFF and DNG decoders all inflate
  through one of the two.
- **One-shot.** The whole input compresses in a single call into a caller-owned `Vec<u8>`; there is
  no streaming encoder, which matches whole-image encoding.

## Status

Stable since 1.0. Each compression level always produces a correct stream; higher levels only
improve the ratio, from stored blocks up through fixed/dynamic Huffman, block splitting, and a
zopfli-style optimal parse. See [STATUS.md](STATUS.md).

## Validation

- **Differential oracle** — the dev-only `tooling/zlib-oracle` (a vendored, statically-linked
  `zlib` v1.3.1) inflates the encoder's output and asserts it round-trips to the original bytes, for
  every level, across an edge-case corpus and a randomized round-trip test.
- **Ratio contract** — the oracle suite asserts `Level::Best` is no larger than `zlib -9` (and no
  larger than `Level::Default`), so regressions in the crate's reason to exist fail the build.
- **Benches** — `cargo bench -p gamut-deflate` reports ratio and throughput per level against
  `miniz_oxide` and `zopfli` baselines.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).

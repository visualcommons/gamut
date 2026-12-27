# gamut-deflate — DEFLATE / zlib encoder status

**v1 stabilization: GitHub issue #195.** A pure-Rust, space-efficient DEFLATE (RFC 1951) + zlib
(RFC 1950) **encoder** — the compression primitive `gamut-png` builds on (grown out of the PNG work,
issue #24). Built as small, individually green phases (each `mise run test`/`lint`/`fmt-check`/
`coverage` ≥ 80%, plus mutation testing).

**Public API: stable since 1.0 (#1355).** Further work lands without breaking it; encoder output
bytes are not part of the promise except where a section below freezes them.

**Keystone:** the bit-exact stored/fixed-Huffman + zlib-framing path (P-D2) — once that round-trips
through the reference inflater, every later phase swaps in a smarter block coder or parse behind the
same framing and Adler-32/FCHECK spine, with the oracle proving each step still decodes.

**Oracle:** differential vs the canonical C **zlib** (`tooling/zlib-oracle` + `third_party/zlib`,
dev-only FFI). gamut implements no inflater of its own, so the gate is: inflate the encoder's
output → byte-exact with the input. The suite also asserts the ratio contract (`Level::Best ≤ zlib -9`, and
`Best ≤ Default`); `cargo bench` reports size + throughput against `miniz_oxide` and `zopfli`.

**An in-house decoder is out of scope:** inflating DEFLATE is solved and security-sensitive. The
optional `inflate` feature wraps `miniz_oxide` as `inflate_zlib` and its appending form
`inflate_zlib_into`, the one bounded inflate the PNG, TIFF and DNG decoders share (cap and caller
origin in, `gamut-core` error out; the short-output check stays with each caller). See the crate
docs' *Encoder in-house, inflate delegated* / *Scope* sections.

## Phases

| Phase | Spec | Scope | Status |
| ----- | ---- | ----- | ------ |
| P-D1 | RFC 1950/1951 | Scaffold + workspace wiring + zlib-oracle/submodule; LSB `BitWriter`; Adler-32; zlib header (CMF/FLG/FCHECK); **stored blocks** (the always-correct floor) | ✅ done |
| P-D2 | §3.2.6 | Fixed-Huffman blocks (literals); per-input choice of stored vs fixed | ✅ done |
| P-D3 | §3.2.5, §4 | Length/distance symbol tables (exhaustive inversion tests); greedy hash-chain LZ77 matcher under fixed Huffman | ✅ done |
| P-D4 | §3.2.2, §3.2.7 | **Dynamic Huffman**: length-limited code build + canonical codes + code-length RLE (16/17/18); stored/fixed/dynamic min-cost selection; lazy matching → `Level::Default` | ✅ done |
| P-D5 | §4 | Cost-driven block splitting (recursive best-split) → `Level::Best` | ✅ done |
| P-D6 | — | **Optimal parse** (zopfli-style shortest-path DP + iterative entropy model) → `Level::Best` | ✅ done |

### Ratio (measured, zlib streams)

Output size in bytes, lower is better. `Level::Best` is 2–7% below `zlib -9` and `miniz_oxide`-10
wherever both were recorded, and within about 1% of `zopfli` on real text and source:

| input                | raw    | `Best` | `zlib -9` | `miniz_oxide`-10 | `zopfli` | `Best` before #479 | gap to `zopfli` before → after |
| -------------------- | -----: | -----: | --------: | ---------------: | -------: | -----------------: | ------------------------------ |
| `text.x300`          | 13 500 |    103 |       110 |              107 |      103 |                103 | 0.0% → 0.0% |
| `ramp20k`            | 20 000 |    399 |         — |                — |      357 |                399 | +11.8% → +11.8% |
| `pseudo20k`          | 20 000 |  2 236 |     2 290 |            2 291 |    2 122 |              2 236 | +5.4% → +5.4% |
| `rfc1951.txt`        | 36 945 | **10 664** | 11 112 |          11 130 |   10 544 |             10 767 | +2.1% → +1.1% |
| `lz77.rs` (`4f2c2a4`)| 25 031 | **8 003** |  8 268 |           8 269 |    7 950 |              8 055 | +1.3% → +0.7% |

`cargo bench -p gamut-deflate --bench compression` prints these sizes. It compresses whatever `lz77.rs`
is by then, so it reproduces the last row only against the revision named there (the #478 head). `—` is
a size that was not recorded.

The optimal parse relaxes **each match length at its own nearest distance** (#479). (The names in
this paragraph and the throughput section below are the ones at the time; #959 since folded both
walks into one `Matcher::walk` that appends run-length coded `Run`s, described under *Match cache*.)
`Matcher::find` walks the hash chain nearest-first and returns only the longest match; `Matcher::find_sublen` runs
the same walk and also fills a caller-owned `[u16; MAX_MATCH + 1]` in which `sublen[len]` is the
nearest distance achieving at least `len` (zopfli's `sublen`) — a candidate records exactly the
lengths it is the first to reach, so the first to reach a length is the nearest that does.
`parse_dp` prices length `len` at `sublen[len]`, where before it priced every length from
`MIN_MATCH` to the longest at the longest match's distance, forcing a short match to pay a far
distance code the cost model had every reason to make expensive. The lazy parser
(`Level::Fast`/`Default`) still uses `find` and is byte-identical. The table's last two columns
measure the change.

In `tests/default_bytes.rs` two `Best` pins moved, both down — `skewed` 1061 → 1048, `mixed`
21643 → 21601 — and no row grew at any level. The synthetic rows are unchanged because their matches
are either all at one period (`ramp20k`, a 256-byte sawtooth, so distance 256; `text.x300`, a
45-byte sentence) or essentially absent (`pseudo20k`), so the nearest distance for a short length
*is* the longest match's distance. The
remaining gap on real inputs is the pass budget and the count-floor length limiter (below).
`Level::Best` pays for the table: on the `rfc1950.txt` throughput input its fastest sample went
22.88 → 24.68 ms (+7.9%; median 23.34 → 24.98 ms), measured back to back in one session — where the
matcher-free `Store` row also moved 7% between the two runs, so that figure is an upper bound.
`Default`/`Fast` do not fill the table and moved within that noise (+1.3% / +0.6%).

### Throughput (measured)

`Matcher::walk` — the hash-chain longest-match loop behind `find` (the lazy parser) and
`find_sublen` (the optimal parse, #479), run up to `max_chain` (1024 at `Level::Best`) times per
input position — measures each candidate that survives its one-byte prune **eight bytes at a
time** (#478): both windows are read as a `u64`, the first differing byte is
`(x ^ y).trailing_zeros() / 8`, and the sub-word tail is compared byte-wise. Pure safe Rust, no
dependency, identical on every target, and byte-identical output — the same matches are found,
only measured faster; `tests/default_bytes.rs` pins the exact bytes at every level and passed
unchanged. Measured with `cargo bench -p gamut-deflate --bench compression` (divan, 100 samples
per row, on the 20 KB `references/png/rfc1950.txt` input; one machine, one session, the
byte-wise loop and the `u64` loop back to back, `after` being the first of two agreeing runs):

| Level              | before (fastest / median) | after (fastest / median) | throughput at fastest (time change) |
| ------------------ | ------------------------: | -----------------------: | ----------------------------------- |
| `Best`             |     24.36 ms / 30.05 ms   |     23.16 ms / 23.66 ms  | 841 → 885 KB/s (−4.9%) |
| `Default`          |    606.0 µs / 618.5 µs    |    566.3 µs / 577.2 µs   | 33.8 → 36.2 MB/s (−6.6%) |
| `Fast`             |    334.5 µs / 340.3 µs    |    315.1 µs / 322.7 µs   | 61.3 → 65.0 MB/s (−5.8%) |
| `Store`            |     5.17 µs / 5.19 µs     |     5.14 µs / 5.18 µs    | unchanged (no matcher) |

The `before` `Best` run was measured under contention (its median sits 23% above its fastest
sample, against 2% for the `after` runs), so its −21% median change overstates; the fastest column
is the honest comparison, and it puts the gain between 4.9% and 6.6% per level on this input. That is the shape one
would expect of prose: most chain candidates are rejected by the single-byte prune before the wide
compare runs at all, so the compare is a real but not dominant share of `find`, and the rest of the
per-position cost (the chain walk itself, hashing, and at `Best` the shortest-path DP) is untouched
by this change. The compare's share grows with the length of the matches actually found.

### Match cache (measured, #959)

Only the cost model changes between the optimal parse's passes, never the match finder's answer,
yet each span used to pay a full chain walk per position for the lazy seed and again for every
pass — up to `1 + effort` walks at chain 1024. `optimal_span` now searches the span once into a
`MatchCache` (each position's per-length nearest distances as run-length coded `Run`s, 2 bytes
per position plus 4 per run) that the seed and every pass read back; `parse_dp` also derives each
length's code cost once per pass instead of at every relaxation. The cache is capped at two runs
per span byte on average, so it never exceeds 10 bytes per span byte; positions past the cap are
searched live in every pass, as before. Cached or live a position's runs are identical, so the
output is **byte-identical** at every level: `tests/default_bytes.rs` passed unchanged, and so did
a throwaway digest sweep over 8 inputs × 3 `Best` configurations (default, 32 KiB spans,
effort 15).

User-space instructions (`perf stat -e instructions:u`, load-independent; billions, for the three
`Best` encodes of each ~50 KB input together):

| input                                | runs/byte | before | after | ratio |
| ------------------------------------ | --------: | -----: | ----: | ----: |
| prose (66-byte sentence, repeated)   |      1.1 |  4.618 | 1.265 | 3.7× |
| gradient (row ramp)                  |      1.0 |  3.587 | 0.986 | 3.6× |
| flat fill                            |      1.0 |  3.806 | 1.040 | 3.7× |
| periodic (700-byte block, repeated)  |      1.0 |  3.756 | 1.029 | 3.7× |
| noisy synthetic photograph           |      0.6 |  0.932 | 0.839 | 1.1× |
| Fibonacci word                       |      5.8 | 10.329 | 4.018 | 2.6× |
| skewed six-letter alphabet           |      3.9 | 21.786 | 13.298 | 1.6× |
| noise                                |    0.002 |  0.258 | 0.237 | 1.1× |

The last two rows are capped: uncapped, the cache brings skew to 4.099 and the Fibonacci word to
3.101 billion, at up to 18 and 25 bytes per span byte. `Level::Default` is unaffected (20 lazy
encodes of the whole set: 2.114 → 2.108 billion instructions). The chain walk itself is unchanged
and stays the dominant cost on low-entropy input; cutting it short (the second suspect in #959)
would change which match is found, and so the bytes. On gradient, flat and periodic input it was
never the problem: the nearest candidate already reaches the maximal match and ends the walk.

### Notes on D6

- The optimal parse spans the input in ≤ 1 MiB pieces
  (`DeflateEncoder::DEFAULT_OPTIMAL_PARSE_LIMIT`, overridable with `with_optimal_parse_limit`).
  Each span carries its own refined cost model and may reference the history before it, so encode
  cost grows linearly in the input while the dynamic program's working set stays bounded. Total
  input size never decides whether the parse runs (#343); before that it did, and inputs over
  1 MiB fell back to lazy + block splitting. A limit below the 32 KiB match window is raised to it:
  a shorter span would re-prime more history than it parses.
- Length-limiting uses the count-floor heuristic (within ~1% of optimal). A **package-merge** 15-bit
  limiter is an *optional* future refinement — it would narrow the remaining gap to `zopfli` but is
  not required for correctness or for the `Best ≤ zlib -9` contract.

## Notes / deferred

- **Decoder security audit (#1275, against #311's checklist):** every item passes;
  `docs/security-audit.md`'s row carries the evidence. The one defect was in `inflate_zlib`'s
  allocation: miniz_oxide's `decompress_to_vec_zlib_with_limit` bounded the output by the cap but
  grew its buffer with `Vec::resize`, whose amortized reservation reached nearly twice the cap.
  `inflate_zlib` now drives miniz_oxide's core `decompress` with the same flags and growth,
  reserving each step exactly, and `tests/robustness.rs` meters it. No refusal changed and nothing
  is deferred.
- **What miniz_oxide 0.9 stops accepting (issue #1380).** Moving from 0.8 makes `inflate_zlib`
  refuse a dynamic block whose literal/length or distance table holds exactly one code, longer than
  one bit, as zlib does. 0.8 already refused every other incomplete table. RFC 1951 §3.2.7 allows an
  incomplete table only for a single distance code, of one bit.
- **LSB `BitWriter`** is this crate's own (ported from `gamut-webp`'s VP8L writer), like the Huffman
  builder (#1104): the default build depends on no crate, and sharing one through `gamut-bitstream`
  would end that.
- The public API surface (`DeflateEncoder`, `Level`, `adler32`) is stable from P-D1; later phases
  only improve the ratio, never change behaviour observable through the inflater. #337 grew it
  additively: a setter exposes the optimal-parse pass budget (default 6 keeps the default output
  byte-identical), and `Level` gained `#[repr(u8)]` with permanent
  discriminants per the workspace C-portability convention. #1064 reshaped it before the freeze:
  the pass budget is `with_deflate_passes` / `DEFAULT_DEFLATE_PASSES`, `Level` is
  `#[non_exhaustive]`, `DeflateEncoder` is `Copy`, and the optional `inflate` feature adds
  `inflate_zlib`. #1401 added `inflate_zlib_into`, which appends to a buffer the
  caller holds: exact steps while that buffer is empty, `Vec`'s amortised ones once it holds bytes.
- `gamut-dng` now encodes its Deflate (`Compression = 8`) chunks with this crate and inflates with
  `miniz_oxide`, matching `gamut-tiff` and `gamut-png` (issue #196). Its whole-image-strip benchmark
  was the concrete case that motivated #343: a DNG written with `RowsPerStrip = ImageLength` hands
  the codec one multi-megabyte chunk, which used to skip the optimal parse entirely and leave
  `Level::Best` **0.6% larger** than `miniz_oxide`-6 on Adobe's `03_jxl_bayer_raw_integer.dng`. With
  the parse spanned it is 13 405 550 bytes against miniz-6's 13 423 208 — 0.13% smaller, same data,
  same level. One row is still adrift: `01_jxl_linear_raw_integer.dng` as a single strip is ~98.5%
  incompressible, and there `Best` lands 0.09% above miniz-6 (it wins by 0.5% tiled). On payloads
  with essentially no exploitable structure the optimal parse has nothing to find, which is a data
  property rather than a chunking one.

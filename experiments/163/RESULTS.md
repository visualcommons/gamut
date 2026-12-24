# Experiment #163: gamut-dng's codec throughput and file sizes against the Adobe DNG SDK

**Question.** #163 asks for encode and decode throughput over gamut-dng's codec matrix, with the
decode next to the Adobe DNG SDK's. This record holds the method, every run, and the before and
after of what the harness found.

**Verdict.**

- **Lossless-JPEG decode was 34× or more slower than the SDK's**; #583 brought it to 1.58–1.80×.
- **A CFA lossless-JPEG file was larger than an uncompressed one**; #584 (like-colour geometry) and
  #824 (fitted Huffman tables) took the Canon 5D3 codestream from 77.6 % to 45.9 % of raw and the
  Leica M10's from 87.5 % to 64.0 %.
- **Deflate decode is at parity** (0.84–1.00× in all but one run) against the stock zlib the oracle
  has linked since #618.
- **Uncompressed whole-file decode is 1.24–1.47× the SDK's** once the preview gamut also decodes is
  accounted for.

The current table is in [`gamut-dng/STATUS.md`](../../crates/gamut-dng/STATUS.md). There is no
`run.sh`, `run.json` or `raw/` here: these runs predate this record. The raw divan output of the
eight runs under "Results" is in the pull request that published them,
[#558](https://github.com/visualcommons/gamut/pull/558).

## Method

`cargo bench -p gamut-dng --bench codec` measures **encode and decode throughput across the whole
shipped codec matrix** — uncompressed, Deflate, lossless JPEG and, behind the `jxl-encode`
feature, JPEG XL (#556), each for CFA and `LinearRaw` photometry — and puts gamut's decode next
to the **Adobe DNG SDK's**. The crate's own `jxl-encode` self-dev-dependency opens that gate for
every bench build, so a plain `cargo bench` measures the JPEG XL cells. (The older `--bench
compression` is narrower and stays as it is: it answers the #196 question, "which DEFLATE encoder
should the ZIP path use", on packed payloads.) The matrix's fixtures are synthesised in-process,
so it needs no sample corpus and runs by default.

Beside the matrix, `decode_dng_file` (#556) times gamut and the SDK as an adjacent pair over DNGs
gamut's encoder did not write: Adobe's `01_jxl_linear_raw_integer.dng`, which the oracle
extracts, and — only when `third_party/gamut-dng-samples/MANIFEST.toml` exists — the three
largest real-camera `*.dng` files both implementations decode. The ~228 MiB corpus behind `mise
run fetch-dng-samples` is not a prerequisite: an absent corpus, or a file either decoder refuses,
prints a `skipped:` line under the fixture table rather than failing. These rows carry no
preview correction (each arm counts its own raw volume) and run at `sample_count = 20`.

**What is timed.** The codec call, the allocation and growth of the buffer it produces, and that
buffer's teardown — the last of those explicitly, because divan would otherwise defer a returned
value's drop past the timed region, which would charge gamut nothing for freeing a decoded image
while the SDK's `dng_negative` destructor runs inside its own call. Fixture synthesis, the
`RawImage`/`CameraProfile` build, and the encode that produces the bytes a decode benchmark reads
are all outside it. No timed region touches the filesystem: `decode_dng_file` reads each file
once, before divan starts, and times only the decode of bytes already in memory.

**Whether the comparison is fair.** Every asymmetry between the two implementations is either
removed or measured; none is left as an adjective.

- **Neither side pays for the FFI boundary on the way in.** The oracle gained a timed entry point,
  `decode_dng_in_memory`, which hands the SDK a `dng_stream` over the caller's own bytes: no
  temporary file, no import copy, the same buffer gamut parses.
- **Neither side pays for it on the way out, in the container comparison.** That entry point
  reports the decoded image's extent and exports no samples, so the reference implementation is not
  charged for a `malloc` + `memcpy` that exists only because the caller is in Rust.
- **The one asymmetry left in `decode_dng` is the IFD-0 preview** (plus the metadata
  reconstruction), which `DngDecoder::decode` performs and `ReadStage1Image` does not. Its volume
  is exact, and it is the volume the *decoder materialises*, not the one the file stores: the
  preview is written at 8 bits, but every sub-image is surfaced as `SubImageData::Decoded(
  Vec<u16>)`, so the buffer gamut allocates, fills and frees is `⌊w/2⌋ × ⌊h/2⌋ × 3 × 2` bytes
  against the raw's `w × h × planes × 2` — 75 % of a 16-bit CFA frame and 25 % of a `LinearRaw`
  one. On the **uncompressed** rows that volume goes into gamut's divan counter, so the
  **median-time** column is the uncorrected ratio and the **throughput** column the corrected one.
  On the **compressed** rows it does not. Correcting there charges preview bytes at the raw path's
  per-byte rate, and under Deflate or lossless JPEG a raw byte carries entropy-coding work a
  preview byte does not, so the arithmetic yields a lower bound on gamut's ratio rather than a
  measurement of it; the harness prints no number for it and says so, in the fixture table and in
  the epilogue below it. Read a compressed row as: gamut's figure includes preview and metadata
  work the reference arm does not do, by an amount this harness does not measure. It is not
  normalised away by changing the codec: gamut exposes no raw-image-only decode entry point, and
  adding one so a benchmark reads better would be the wrong direction of causation.
- **The one asymmetry left in `decode_lossless_jpeg` is the FFI export path, and a third arm
  bounds it.** `adobe-sdk-no-export` runs the identical `DecodeLosslessJPEG<Scalar>` into the
  identical spool buffer and stops before the `malloc`/`memcpy`/`Vec` copies. Across sixteen
  case-runs the gap between the two SDK arms spans −4 % to +64 %: an effect below this harness's
  run-to-run spread on a shared machine, whose *sign* is not resolved. What that supports is a
  **bound** — on the runs where neither SDK arm was disturbed the gap is under 3 %, and the
  fairness claim needs only that the export path cannot account for a 30×-plus ratio — not a
  figure for what the export path costs. Earlier revisions of this section quoted 0.3–1.9 % as
  though it were the cost; it was two samples of a quantity at the noise floor.
- **On the Deflate rows neither arm's inflate is gamut-authored, and both are now pinned.**
  This crate inflates through `gamut_deflate::inflate_zlib`, a bounded wrapper over `miniz_oxide`
  (`gamut-deflate` writes no inflater of its own), and the SDK includes `<zlib.h>`
  unconditionally. A `*/deflate` row is therefore **`miniz_oxide` against stock zlib** — not
  gamut's own codec against the SDK's. The distinction that decides whether the row is reproducible
  is **pinning**, not authorship: `miniz_oxide` is pinned by `Cargo.lock`, and since #618 the
  oracle's zlib is pinned by the `third_party/zlib` submodule commit (see "The reference
  implementation's zlib" below). The rest of this bullet records the state the measurements below
  were taken in, which is why the pin was taken.

  Until #618 the oracle's `build.rs` linked the **system** libz dynamically (`-lz`), and that was
  pinned by nothing. Not by a version: the
  loader chooses between a copy a dev oracle built under `target/` and whatever the platform
  installed, and `zlibVersion()` separates those two only when the platform's build renamed itself.
  This box's did — it answers `"1.3.1.zlib-ng"` where the build-tree copy answers `"1.3.1"` — but a
  box shipping stock zlib 1.3.1 gives two resolutions that answer identically, so what identifies
  the loaded library cannot be the version string.
  And not even by the machine: `cargo bench` puts every build script's native search path on
  `LD_LIBRARY_PATH`, so it resolves whichever stock zlib a dev oracle in the graph has built under
  `target/` (`gamut-dng` dev-depends on `libtiff-oracle`, which builds one, so `cargo bench -p
  gamut-dng` on its own is enough), while running the same binary directly resolves the platform's.
  Measured here, that choice moves the reference arm by 1.2–1.3× and moves gamut's arm not at all —
  enough to reverse which side of 1.0 a Deflate row falls on, with no defect in either
  implementation. The harness printed the resolved library above its divan output
  (`zlibVersion()` plus the path `dladdr` reports; the path is what identifies the resolution,
  because two stock builds of one version are indistinguishable by version string) and warned
  when that path lay inside a build directory. It still prints both; it now **stops** when the
  path names a shared library (`*.so`, `*.so.N`, `*.dylib`, `*.dll`), because that means a shared
  libz is being called again. It does not demand the path equal its own executable's, which is
  what the static link makes the object: for the executable the loader may report only an
  unresolved `argv[0]` (launched through `PATH`, or with `argv[0]` rewritten), so equality would
  stop a correctly pinned run. A Deflate figure below travels with the library it was taken
  against or not at all.

**Each pair is one benchmark, not two.** `decode_dng` and `decode_lossless_jpeg` take the
implementation as a divan *argument* rather than living in a benchmark each. Separate benchmarks
run in name order, which measures every reference case minutes away from its counterpart; on a
shared machine that drifts, a ratio measured minutes apart is not a ratio. As arguments the pair
members run back to back under the same instantaneous load, and the argument names are ordered so
divan's own name sort keeps them adjacent.

Interleaving is kept on that argument alone. An earlier revision of this section also credited it
with a 25–30 % shift in the two Deflate ratios; that attribution is **withdrawn**. Those are the two
rows now known to depend on which libz the machine resolves, an effect of the same magnitude and the
same sign, and this round did not re-run the non-interleaved arrangement under a pinned library, so
the shift is not this section's to explain.

There is no `encode` arm for the SDK: the oracle shim wraps the SDK's *reader*, not its writer, so
no reference encode number exists and none is invented. Encode is reported for gamut alone.

**Alternate the arm order between runs.** Adjacent is not simultaneous: divan cannot interleave a
pair *per sample*, so one arm always runs first and inherits nothing while the second inherits the
caches and the frequency governor the first left. divan's sort is reversible, so the control
already exists — `--sortr name` runs the gamut arm first — and a published ratio is the mean of one
run each way. Measured across the eight runs below, the order is worth about a percent, well under
the run-to-run spread; it is corrected for because it is one-directional, not because it is large.

**No absolute figures are pinned here.** Unlike the #196 numbers in `STATUS.md` — a ratio comparison between
two encoders in the same process, which is robust to a loaded machine — throughput in MB/s is a
property of the machine that produced it. Run the harness on the box you care about.

## Results

**What the harness measured.** Eight runs, 100 samples each, 512×384 at 16 bits, on a shared
machine at one-minute load averages of 15 to 38 (bracketed by `uptime` per run): two repetitions of
`{stock zlib, zlib-ng} × {reference arm first, gamut arm first}`. Ratios only, medians unless
marked; every row of the matrix is here, including the ones that do not fit a tidy story, and the
raw divan output for all eight is published in [#558](https://github.com/visualcommons/gamut/pull/558)
rather than summarised into these cells.

Whole-file decode, gamut ÷ Adobe DNG SDK, median time — uncorrected, which is what the harness now
prints on the compressed rows:

| `decode_dng` case          | stock zlib 1.3.1            | zlib-ng 2.3.3               |
| -------------------------- | --------------------------- | --------------------------- |
| `cfa/uncompressed`         | 2.17, 2.27, 2.23, 2.21      | 2.52, 2.26, 2.14, 2.34      |
| `cfa/deflate`              | 0.94, 0.94, 0.94, (2.71)    | 1.23, 1.25, 1.26, 1.17      |
| `cfa/lossless-jpeg`        | 83, 50, 89, (18)            | 87, 45, 66, 92              |
| `linear-raw/uncompressed`  | 1.73, 1.72, 1.79, 1.79      | 1.84, 1.70, 1.78, 1.82      |
| `linear-raw/deflate`       | 1.00, 0.90, 0.97, 0.84      | 1.41, 1.28, 1.28, 1.28      |
| `linear-raw/lossless-jpeg` | 35, 101, 60, 47             | 47, 47, 75, 57              |

The four cells per column are, in order, `{rep 1, rep 2} × {reference arm first, gamut arm first}`.
The parenthesised `cfa` figures come from the noisiest run in the set (load 36.8); its
*fastest*-sample ratios are 0.97 and 27, in line with the rest. The `uncompressed` rows are quoted
uncorrected here; with the preview correction the harness applies to them, they read 1.24–1.44 and
1.36–1.47 respectively.

Bare codestream decode, which carries no container asymmetry — same SOF3 stream in, same samples
out, one counter for all three arms. Medians are unusable here (gamut's arm is ~100 ms, long enough
to swallow a scheduling event whole), so the fastest-sample ratio is given alongside:

| `decode_lossless_jpeg` case | gamut ÷ SDK, median | gamut ÷ SDK, fastest sample |
| --------------------------- | ------------------- | --------------------------- |
| `cfa`                       | 45–92               | 34–61                       |
| `linear-raw`                | 42–91               | 41–63                       |

**The two Deflate rows depend on a library this repository does not build**, and that is the whole
of a discrepancy an independent re-measurement raised against an earlier revision of this section.
The earlier figures (0.94–0.97, gamut faster) and the independent ones (1.20–1.26, the SDK faster)
are **both correct**, and the eight runs above reproduce both: 0.94 under stock zlib 1.3.1, 1.17–1.26
under zlib-ng 2.3.3, at every load from 15 to 38 and in both arm orders. The isolating evidence is
that the *gamut* arm does not move between the two — its `cfa/deflate` median is 1.04–1.05 ms under
either library — while the reference arm moves from 0.83 ms to 0.97–1.11 ms. Neither measurement was
wrong; the harness failed to say which inflate implementation it had measured, so two correct runs
looked like a contradiction. It now prints it, and since #618 there is only one library it can
print: the stock zlib 1.3.1 column is the configuration the harness now always measures.

**The reference implementation's zlib (#618).** The oracle links one zlib for every use — the
conformance tests and the benchmark alike — and it is the stock zlib `tooling/zlib-oracle` builds
from the `third_party/zlib` submodule, compiled against that build's own headers and linked
statically, so `cargo test`, `cargo bench` and a bench binary launched directly all call the same
code on every machine. Pinning the benchmark alone while the conformance tests kept `-lz` was the
other option and is not taken: Cargo unifies a package's dev-dependencies across its tests and
benches, so the two cannot link different builds of one oracle without a second oracle crate
(which `links = "dng_oracle"` forbids in one graph) or a build-time switch both targets share.
This is a change to what the conformance oracle *is*, recorded as one: the SDK's Deflate and
big-table reads no longer exercise the platform's libz (on the measuring box, zlib-ng 2.3.3 in
compatibility mode) but stock zlib 1.3.1. Its verdicts cannot move on a conformant file: zlib
inflate is a function of the stream (RFC 1950/1951), so every conformant inflater returns the
same bytes and the same Adler-32 verdict. What it stops covering is the SDK running on a
platform's zlib fork, which no gamut claim rests on.

## Findings

**What the harness found.** Two defects, both filed rather than fixed here — a benchmark that
measures the codec is not the place to change it:

- **#583, lossless-JPEG decode speed.** The isolating evidence is the **codestream pair** above,
  which carries no container asymmetry and whose one residual bias — the FFI export path — is
  bounded well below the effect: there gamut is **one and a half to two orders of magnitude
  slower** than the reference implementation. Across eight runs, on both photometries and in both
  arm orders, no fastest-sample ratio is below **34×** and the medians centre near 50–60×; the
  earlier "56–59×" was a two-run figure and is not reproducible to that precision on a loaded box,
  but nothing in the eight runs brings the effect near parity. `lossless_jpeg::decode_symbol` scans
  the whole 256-entry code table once per candidate bit length, so a symbol costs ~1000 comparisons
  where the reference implementation spends one table probe.

  **Fixed by #583.** Each DHT table is now built once into T.81 §F.2.2.3 decoding form
  (`MINCODE`/`MAXCODE`/`VALPTR`, as the SDK's `FixHuffTbl` does) fronted by an eight-bit lookup,
  and the bit reader refills a 64-bit accumulator a byte at a time, so a symbol is one probe and a
  mantissa one shift. Re-measured on the post-#584 stream with the same command, one run in each
  arm order on the same loaded box (load 23–28), old and new back to back — fastest-sample gamut ÷
  SDK:

  | `decode_lossless_jpeg` case | before, reference first / gamut first | after |
  | --------------------------- | ------------------------------------- | ----------- |
  | `cfa`                       | 46.5 / 46.4                           | 1.73 / 1.58 |
  | `linear-raw`                | 27.8 / 47.4                           | 1.80 / 1.68 |

  gamut's own fastest sample went from 51.7 ms to 1.91 ms (`cfa`) and from 133.4 ms to 5.18 ms
  (`linear-raw`); the SDK arm did not move. The tables above predate the fix and stay as the record
  #583 was filed against; the `decode_dng` lossless-JPEG rows were not re-measured.

  The whole-file rows are published above in full rather than filtered to the ones that agree. Two
  of them are not close to parity: `cfa/uncompressed` at 2.1–2.5× and `linear-raw/uncompressed` at
  1.7–1.8×. Those are the rows the preview correction applies to, and corrected they read 1.2–1.4×
  and 1.4–1.5×; the remainder is the fixed IFD and metadata reconstruction, which does not scale
  with the frame and therefore dominates exactly where the raw path is little more than a `memcpy`.
  This harness measures that gap and does not attribute it further — and #583's isolation does not
  rest on it.
- **#584, CFA lossless-JPEG size.** Quoted throughout against **one** denominator, the raw sample
  volume (393 216 bytes for this fixture): `cfa/uncompressed` writes a 541 440-byte file (137.7 %)
  and `cfa/lossless-jpeg` a 618 800-byte one (157.4 %), so turning compression on makes the file
  **14.3 % larger**. The encoder hands the mosaic to `lossless_jpeg::encode` as one full-width
  component, so predictor 1 differences a red photosite against its green neighbour. Declaring the
  same samples as `(width / 2, height, 2)` — the reshape DNG 1.7.1.0 p. 20 describes, which needs
  no sample reordering and which this crate's decoder already reads — takes the codestream from
  470 576 bytes to 359 888. Both files carry an identical 148 224 bytes of preview and directory,
  so the reshaped file would be 508 112 bytes, **129.2 %** of raw: **6.2 % smaller than the
  uncompressed file**, not the ~33 % a reader gets by chaining the codestream ratio onto the file
  ratio.

  **Fixed by #584**, and the fixture table now prints exactly that 508 112 for `cfa/lossless-jpeg`
  (`linear-raw/lossless-jpeg` is unchanged at 1 262 560: its period is 1, so its geometry is its
  own). The decode timings above were taken against the pre-reshape `cfa/lossless-jpeg` stream —
  one component at full width — and are not re-measured here; the `cfa` rows of a new run read a
  different codestream. The gain was measured where *The fixture table is not a codec gate* below says it belongs, on the
  real-camera corpus: each CFA file decoded with gamut and re-encoded with
  `Compression::Jpeg` (lossless JPEG; `Compression::LosslessJpeg` before #1133), same samples,
  before and after.

  | corpus file | raw samples (16-bit) | codestream before | after | whole DNG before | after |
  | --- | --- | --- | --- | --- | --- |
  | Canon 5D3 (5920×3950, RGGB) | 46 768 000 | 36 298 966 (77.6 %) | 24 962 613 (53.4 %) | 53 838 242 | 42 501 889 (**−21.1 %**) |
  | Leica M10 (5984×3992, RGGB) | 47 776 256 | 41 785 281 (87.5 %) | 32 398 714 (67.8 %) | 59 702 425 | 50 315 858 (**−15.7 %**) |

  The codestream shrinks by 31.2 % and 22.5 %; the whole-file deltas equal the codestream deltas
  byte for byte. For scale, the Adobe DNG Converter's own `lossless.DNG` of the same Canon frame
  is 23 206 642 bytes whole — it fits its Huffman table to the data, which gamut's single fixed
  table did not (the remaining gap #584 names as secondary).

  **Fixed by #824**: `lossless_jpeg::encode` now writes, per chunk, the T.81 Annex K.2 optimal
  table over that chunk's own magnitude-category histogram. Same harness, same files, the
  reshaped encoder before and after:

  | corpus file | codestream before | after | whole DNG before | after |
  | --- | --- | --- | --- | --- |
  | Canon 5D3 | 24 962 613 (53.4 %) | 21 467 155 (45.9 %) | 42 501 889 | 39 006 431 (**−8.2 %**) |
  | Leica M10 | 32 398 714 (67.8 %) | 30 578 971 (64.0 %) | 50 315 858 | 48 496 115 (**−3.6 %**) |

  The codestream shrinks by 14.0 % and 5.6 %; the "after" codestreams are the "before" figures
  less the whole-file delta, since nothing outside the codestream changed. The fixture table's
  508 112 and 1 262 560 above are the fixed-table figures: with fitted tables it prints 444 566
  (113.1 %) for `cfa/lossless-jpeg` and 1 037 520 (88.0 %) for `linear-raw/lossless-jpeg`, and the
  decode timings were not re-measured against either. As before, no size is pinned in a test.

  The corpus's other two files are not CFA (`LinearRaw` ProRAW, and a single-plane monochrome
  image that decodes as `LinearRaw`), so #584's reshape does not reach them; #824's fitted table
  does, but neither was re-measured for it.

**The fixture table is not a codec gate, and should not become one.** #584's verification section
proposes pinning the encoder to the sizes this harness prints. It should not be: the margin is a
property of frame-uniform synthetic gains — one gain per CFA colour across the entire frame, which
is what makes the interleaved-component reshape win so cleanly — and pinning an encoder requirement
to a single synthetic fixture is precisely the failure a benchmark harness exists to avoid.
Re-measure on the real-camera corpus (`mise run fetch-dng-samples`, then `mise run test-dng-real`)
before the encoder changes, and gate on that if anything is to be gated.

#584 is a byte quantity and reproduces anywhere. #583 is a ratio, and the only outside code in its
measured path is the SDK's own lossless-JPEG decoder, built here from the committed SDK source — so
unlike the Deflate rows it does not depend on what the machine has installed.

**Both issues were filed from the first revision of this section and still quote figures it has
since withdrawn**: #583 asserts the two Deflate ratios and rests its localisation argument on them,
omitting the uncompressed rows that falsify it, and its verification command names benchmarks that
no longer exist (the arms were merged into one benchmark taking the implementation as an argument —
`cargo bench -p gamut-dng --bench codec -- decode_lossless_jpeg`); #584 quotes a fixture-table
column this harness no longer prints, whose preview model has since doubled. **#617** states
precisely which figure in each is withdrawn and what replaced it. This section is that replacement
text; the two findings themselves stand.

## Reproducing

`cargo bench -p gamut-dng --bench codec` prints the fixture table (the file sizes) and runs the
timings; add `-- --sortr name` for the other arm order. The real-camera size tables re-encode the
decoded `gamut-dng-samples` CFA files (`mise run fetch-dng-samples`); no committed command prints
them. The "before" columns need the commit before each fix.

# Testing

Normative for **where a test lives, what it is allowed to reach, which technique it uses, and how
a property and a fuzz target share one law**. What counts as an acceptable mutation survivor is
`AGENTS.md`'s rule; how a mutation survey is invoked is `docs/mutation-testing.md`. This document
is about writing a test that fails for one reason.

## The rule

> **A test names one thing and fails for one reason.** Minimise its *reach* — the set of modules a
> defect in which can fail it — and name it for that reach. Use the weakest technique that can
> falsify the claim.

Both halves matter, and the second does more work than the first. A round-trip is *self-consistent*:
it cannot see a defect that is symmetric across the encoder and the decoder. `.cargo/mutants.toml`
says so in its own justifications — one entry is excluded because the mutated value is "the
segment-map index it reads back (… self-consistent — the same id is signalled)", another because
"skipping a transform … emits a valid untransformed stream". Widening a test does not strengthen
it; past the point where the claim is expressible, widening blinds it.

## Where a test goes

Placement is mechanical. Two questions, in order:

1. **Does the assertion read a non-`pub` item?** → inline `#[cfg(test)] mod tests` beside it.
   This is the one placement fact the gates can see: `.cargo/mutants.toml` sets
   `test_workspace = false`, and a mutant inside a private function whose effect is masked at the
   public boundary is killable *only* from inside the crate's own lib target.
2. **Is there a hard linkage reason it cannot compile in the lib target?** → `crates/<crate>/tests/`.
   There are exactly three:
   - the assertion needs `unsafe` and the crate is `#![forbid(unsafe_code)]` — which is 22 of the
     33 crates, so this is the common case: `gamut-heic`'s `tests/backend.rs` and
     `tests/abi_borrowed_backend.rs`, `gamut-webp`'s `tests/backends.rs`, `gamut-avif`'s
     `tests/backend.rs`, and the FFI wrappers in `gamut-riff`'s `tests/common/mod.rs`. Moving
     such wrappers into a dev-only `tooling/` oracle crate lifts the reason: the `unsafe` then
     lives in that crate, and the tests can sit inline — `gamut-webp`'s now live in
     `tooling/libwebp-oracle`, and its VP8 frame tests sit in `src/vp8/frame/`. The six
     hot-path crates (`gamut-png`, `gamut-deflate`, `gamut-dsp`, `gamut-color`, `gamut-cmm`,
     `gamut-jpeg`) are `deny`, not `forbid`, so this reason no longer *forces* them up — an
     `unsafe` assertion there can carry
     `#[expect(unsafe_code, reason = "…")]` and sit inline. Their existing suites stay where they
     are: rule 3 makes either legal, and the rule above never authorises a bulk relocation.
     `gamut-png`/`gamut-jpeg`'s `tests/backends.rs` are exactly that case;
   - the whole file is `#[cfg]`-gated on features or target (`gamut-jxl`, whose encoder is libjxl
     and absent on wasm32);
   - `mise run check-release-deps` topology forces it to the umbrella — why
     `crates/gamut/tests/xyb_icc.rs` is not in `gamut-jpeg`.
3. **Otherwise either is legal, and the choice is not policed.**

A **dev-dependency oracle is not a reason to move up**: dev-dependencies link into the lib's own
test build. `gamut-deflate/src/adler32.rs` calls `zlib_oracle::adler32` and
`gamut-jpeg/src/lossless.rs` calls `gamut_dng_oracle`, both from inline `#[cfg(test)]` modules.

A test **may reach a sibling module** when that module is a fixture source, or when the claim is a
mutual-inverse or consistency law over the pair — an encoder and its decoder are siblings, and
"the encoder's reconstruction equals the decoder's output, bit-for-bit" has no narrower home. Name
it for the law, not for either module.

`crates/gamut/tests/` is **mutation-invisible** for every other crate (`test_workspace = false`:
a mutant in a format crate runs that crate's tests only; the umbrella's own mutants — its
`capability` table — are the only ones these tests see). Nothing may be pinned *only* there **by choice**. A test the third linkage
cause forces to the umbrella is the exception, and it carries the cost explicitly: it names the
crate-level test that pins the same behaviour, or its module doc states that the behaviour is
accepted as mutation-invisible and why.

**This rule authorises moving a test only when it names a single module that already exists in
`src/`. It never authorises relocating a crate's suite in bulk.**

## Sharing a costly fixture between tests

**A test-path memo must not assume its consumers share a process.** `cargo test` runs a binary's
tests as threads of one process, but cargo-nextest gives each test its own, so a `static` table is
rebuilt once per test that reads it. Where that rebuild is cheap, keep the `static`. Where it is
material, persist the memo on disk under `env!("CARGO_TARGET_TMPDIR")`, one file per entry, computed
on demand under that entry's file lock, in a directory named by a hash of the test binary.
`gamut-png/tests/size_contract.rs` is the worked example.

Never key a memo on anything coarser than the test binary. A memo of the code under test that
outlives a rebuild hides mutants: the suite would read the unmutated output and pass.

## What a test asserts

A preference ordering over techniques, cheapest first — **not** a partition of all tests. Reach for
the first one that can falsify the claim.

| Technique | Use when |
| --- | --- |
| **example / spec vector** | one named behaviour with a hand-computable or spec-quoted value |
| **exact-byte** | a round-trip would normalise the detail away — reserved bits, flag bytes, box sharing. `gamut-isobmff/tests/structure.rs` and `gamut-jpeg/tests/encode.rs` are the models |
| **law** | a universal predicate over enumerated inputs — the byte-accounting family (`gamut-avif`/`gamut-heic` `tests/accounting.rs`, `gamut-dng/tests/deconstruct.rs`) |
| **property** | a claim quantified over a domain of valid inputs, with no oracle to defer to |
| **differential** | the crate's oracle defines the behaviour |
| **conformance** | the specification ships vectors |
| **pin / drift guard** | an artifact must still equal an authority (`gamut-iptc/tests/techreference.rs`, `gamut-jxl-sys/tests/version.rs`) |
| **null-change invariance** | output must be *unchanged*, correctness belonging elsewhere (`gamut-webp/tests/default_bytes.rs`) |
| **size / effort contract** | an encoder knob's ladder is monotonic, deterministic, and correctness-independent (`gamut-webp/tests/effort.rs`), or its output stays within a budget against the crate's oracle (`crates/gamut-png/tests/size_contract.rs`) |
| **robustness** | input is hostile; the claim is "no panic, bounded allocation, typed error" |

A hand-written sweep over five sizes is a property test written badly. A property asserting one
literal is an example test written expensively. **Where an oracle exists, it is stronger than a
round-trip** — gamut writes both halves of every format, so a symmetric defect survives any
round-trip and only the oracle sees it.

Where an oracle and `references/` disagree, the specification wins (`docs/README.md` precedence) and
the divergence is recorded in that crate's `STATUS.md` — never pinned as expected behaviour.

## Properties and fuzzing are one law

> **A property is the specification a fuzzer checks.**

Write each law **once**, as a plain function over plain data, in the crate's `invariants` module:

```rust
// crates/<crate>/src/invariants.rs
#[cfg(any(test, feature = "test-support"))]
pub mod invariants;
```

It returns a typed violation rather than panicking, and it normalises its inputs into a bounded
universe so an arbitrary byte string maps to a cheap case. Two drivers call it:

- an inline `proptest` with a **pinned seed** — the per-PR gate;
- an out-of-tree corpus-guided driver — extended CI. This is `tooling/gamut-fuzz`, run with
  `mise run fuzz <target>` (issues #264, #311). It calls the same law functions the property
  calls: a law written twice is a law that can disagree with itself, and each tier would keep
  passing against its own copy. The `test-support` feature and the plain-function shape of the
  laws are what it attaches to.

`gamut_ifd::invariants` is the worked example: each of its laws has both drivers — the read
ledger's through `ifd_read_ledger`, one-tag-one-store's through `ifd_one_store`. The `test-support`
feature exposes the module to the fuzz driver; it is **never re-exported by the `gamut` umbrella**, so the shipped surface and
`mise run check-ffi-features` are unaffected, and the crate's own tests get the module without it.

### Every property pins its seed

Non-negotiable, and it goes **in code**:

```rust
Config {
    cases: 512,
    max_shrink_iters: 2048,
    max_shrink_time: 10_000,
    rng_seed: RngSeed::Fixed(0x…),
    failure_persistence: None,
    ..Config::default()
}
```

- proptest seeds from OS entropy by default. A mutant revealed by a small fraction of the input
  space would then be reported CAUGHT by one mutation survey and MISSED by the next — and the equivalence proofs in `.cargo/mutants.toml` are only meaningful
  against a deterministic suite.
- The shrink defaults are `u32::MAX` iterations and *no* wall-clock cap, and shrinking runs on the
  failing path — which is most of what a mutation survey does.
- The `PROPTEST_*` environment overrides are `#[cfg]`'d out on `wasm32`, so configuration that
  lives outside the code silently stops applying on any target the workspace tests there.
- **Failure persistence is off**, and for the same reason. cargo-mutants reuses one tree copy
  across many mutants, restoring only the file it mutated, so a `proptest-regressions` file
  written by one mutant's failure would survive into the next mutant's run and be replayed first
  — making CAUGHT/MISSED depend on mutant ordering and shard assignment. A shrunk counterexample
  is promoted into a **named deterministic test** instead, exactly as a fuzz crash is. That is
  where its regression value belongs: a committed seed is only reproducible while the generator
  is unchanged, and a named case is reproducible forever.

An `invariants` module is the **oracle, not the system under test**, so
`.cargo/mutants.toml` excludes `crates/*/src/invariants.rs` from mutation — the same reasoning it
already records for `tooling/**`. Without that exclusion a law weakened to `Ok(())` is a mutant
nothing can kill, because the tests assert exactly that it returns `Ok(())`; cargo-mutants does
not treat `#[cfg(any(test, feature = "test-support"))]` as test-only. Cover the laws' own failure
paths with ordinary `#[cfg(test)]` unit tests on deliberately-broken input.

**Do not convert existing deterministic sweeps to properties.** They run 200–20,000 iterations,
against the 512 a property here budgets, and several encode domain knowledge a generator loses —
raising `cases` to match costs the coverage gate and every one of ~24,000 mutant scenarios. The LZW
sweep in `gamut-tiff/src/compression/lzw.rs` picks inputs that cross the 9→10→11→12-bit code-width
boundaries. Properties are for claims that have no sweep, not a rewrite of the ones that do.

### Why fuzzing is not in the coverage gate

The `coverage` job is the only gate that runs every test, so anything in it must be bounded and
reproducible. A corpus-guided engine under `cargo test` is neither: it is time-bounded rather than
iteration-bounded, re-seeds per iteration, and under `cargo llvm-cov` instrumentation explores an
unrecorded, load-dependent number of inputs — strictly weaker than the *exhaustive* truncation and
single-byte-overwrite sweeps already in `gamut-ifd/tests/robustness.rs`. Fuzzing therefore
lives where the DNG sample corpus lives: an excluded `tooling/` crate, a corpus behind a fetch
task, and an `extended.yml` job. **A crash it finds is minimised and promoted into a named
deterministic case in that crate's `tests/robustness.rs`**, which is where the regression value is.
That job persists each target's search corpus between runs in an `actions/cache` entry, minimised
by `cargo fuzz cmin` before it is saved and kept in an ignored `state/<target>/` directory apart
from the tracked seeds (#603; `tooling/gamut-fuzz/README.md`, "The search corpus"). The cache is a
search aid like the corpus it holds, never the regression record. Because that corpus accumulates,
the job is an exploration run rather than a regression gate: it runs **nightly** on `extended.yml`'s
`schedule:` trigger at an hour per target, whether or not master moved, and on manual dispatch
(#594; `tooling/gamut-fuzz/README.md`, "The cadence").

What the per-PR path *does* carry is the **compile** half, for the reason the excluded real-DNG
tier already carries it: nothing else builds an excluded crate, so an API change in a driven crate
breaks its targets unnoticed until the next nightly run. CI's standalone job runs, when a pull
request affects a driven crate or the tier (`tooling/affected/run.sh`) and always on master, `mise run
check-fuzz` — Clippy under `-D warnings` over every target, so the tier is linted as well as
compiled (#615); no nightly, no sanitizer, no engine, nothing unbounded — and its `Format & Metadata`
job runs `mise run check-fuzz-matrix`, which reconciles the three hand-maintained lists that
describe the target set (the files, the `[[bin]]` entries, the `extended.yml` matrix), because a
target missing from the third is one that never runs and nothing reports it. Both are mise tasks
rather than commands written into the workflow, so a contributor runs exactly what CI runs.

A **robustness** target is not a law and does not route through an `invariants` module: its
primary oracle is the engine's own — a panic, a hang, or an allocation past `-malloc_limit_mb` —
which no function can express. Any check it adds beyond that oracle must be able to *fail*, and
**its module doc records the injected defect that made it fail** — the patch, the message the
target printed, and the command that reproduces it.

**"Can fail" means some defect in the code the check names makes some *input* fail it**, and both
halves bite. A check whose two sides are computed from one another cannot be separated by any
input, however hostile: it can only report a defect in that shared computation, never one in the
subject it advertises. Three shapes recur, and every one of them was found here by injecting the
defect the check named and getting nothing back:

- **a wrapper against the expression its own body is.** `gamut_ifd::read` against
  `IfdReader::open(..)?.read_file()` is one function call written twice.
- **two sides that come from one reader.** A decoded-versus-described geometry check sees nothing
  *of the reader* when the decoder and the probe share one: a defect there moves both sides
  together. What it keeps is only the path the reader's values travel afterwards — in
  `gamut-tiff`, the two lines copying `page_info`'s dimensions into `DecodedImage` and
  `convert_from_vec`'s output dims. That reach is narrow but not empty (a transposition in those
  lines fails it on any non-square file), so such a check may be listed, but with that reach
  written beside it, never as a check on the reader.
- **a value silently derived from the value it is compared with.** A decode's sample count looks
  like the pixel pipeline's own output, but `gamut_core::convert::convert_from_vec` returns either an
  `ImageBuf::<Q>::zeroed(src.dims)` or samples `ImageBuf::new` has held to `dims` — so the count
  *is* the dimensions' product, and comparing it against the declared geometry's product is the
  geometry comparison times a constant. A transposition passes it. In the same shape, "the box cursor strictly advances"
  cannot fail for any declared box size, because `BoxReader`'s `Iterator::next` consumes its
  8-byte header before any success return.

Anchor a check on a value the compared side does not produce, and keep the tautology — if it is
worth keeping at all — as a **structure pin**: named as one at the site, and kept out of the
target's list of checks. A pin earns its one comparison where a future change could genuinely
split the two bodies apart; it is worth nothing as a search.

**Inject once per listed check, not once per target.** A target that lists two checks and records
one injection has evidence for one of them, and the other can sit dead for rounds — two of this
workspace's did. Where a check is an equality between an accessor and a count, inject in both
directions, because one direction is silent on a file that holds no instance of the thing. And
where an injection reports nothing because no *committed seed* reaches the check, add the seed: a
check whose only witness has to be synthesised by the engine is a check the tier is asking luck
for.

## Slow tests

A test that takes more than five seconds on its own on a development machine, which is some fifteen
on a CI runner, goes in a module named `slow`. A pull request runs the tests of the crates it
affects except those (`mise run test-quick`, which passes `-- --skip slow::`), so a break in one
shows up only after the merge. `mise run test` and the `coverage` gate run them.

- Make the test cheaper first: a smaller frame, fewer rungs, one encode shared by two tests. Move it
  only when what makes it slow is what it checks.
- Put the module beside the tests it came from: `mod slow` inside an inline `mod tests`, or in the file
  under `tests/`. Move the one test, never its neighbours with it.
- Leave something fast behind. Where a slow test is the only one that reaches a behaviour, a pull
  request can break that behaviour unseen, so keep its smallest case outside the module.
- Never pass `--skip` to `test`, `coverage` or `coverage-lcov`. `mise run check-test-skip` fails on it.

`#[ignore]` must not be put on a test that checks something: `test` and `coverage` leave it out too, so
an ignored test is not deferred, it is unrun. The one exception is a fixture regenerator, which rewrites
committed fixtures and is run by hand; its `#[ignore = "…"]` reason says so. The five in
`crates/gamut-av1/tests` are the only uses.

## The per-crate selection table

The authority and primary technique for each crate are decided **here, once**. A row changes only
in a pull request that says why. "Authority" is the **in-crate** authority — several crates are
additionally covered by a consuming codec's oracle, which their own `STATUS.md` records. "Fuzz
entry point" names the untrusted-input surface a fuzz target takes; ☑ marks one a target in
`tooling/gamut-fuzz` drives today, ☐ one not yet wired (#264). Every entry point #311 found is
wired; a crate that gains one adds it here as ☐ until its target lands, as `gamut-deflate`'s
`inflate_zlib` (zlib bytes from PNG, TIFF and DNG files) did until #1144. A "—" is a crate with
no untrusted-input surface: they take caller-built values rather than file bytes. A model another
row's parser built is **not** caller-built — every value in a profile or metadata block that parses
is still the file writer's choice — so `gamut-cmm` and `gamut-metadata`, which consume such models,
carry entry points (#311's audit, `docs/security-audit.md`). The binary, binding
and stub crates (`gamut`, `gamut-cli`, `gamut-ffi`, `gamut-jxl-sys`, `gamut-av2`,
`gamut-vvc`) have no row: they are excluded from the coverage and mutation gates, and the stubs
carry no function bodies. `gamut-uniffi` is the one binding crate with a row, because both gates
cover it.

| Crate | Authority | Primary technique | Fuzz entry point |
| --- | --- | --- | --- |
| gamut-core | *none* — no oracle exists | **property** (`convert`, `image` stride math) | — |
| gamut-ifd | *none in-crate* — libtiff/exiv2 reach it via the consuming codecs (STATUS.md P7) | **property** + exact-byte | `IfdReader`, `read` ☑ laws; ☑ driver |
| gamut-tonemap | *none* | **property** (monotonicity, endpoints, no NaN) | — |
| gamut-bitstream | *none* — self-inverse (bit I/O); T.81 Annex C/K.2 derivations (Huffman table builder); ISO/IEC 18181-1 C (rANS), by a test-only decoder | property + exact-byte | — |
| gamut-dsp | AV1 §7.13 / T.81 §A.3 transform definitions | example + in-test reference transform | — |
| gamut-codec-abi | *none* | exact-byte + compile-time assertion | — |
| gamut-color | Little-CMS | differential | — |
| gamut-icc | Little-CMS | differential | `IccProfile::parse` ☑ |
| gamut-cmm | Little-CMS | differential | `IccTransform` constructors over a parsed embedded profile ☑ |
| gamut-deflate | zlib | differential | `inflate_zlib`, `inflate_zlib_into` (`inflate` feature) ☑ law |
| gamut-png | libpng (both directions) | differential + conformance + size contract | `PngDecoder` ☑ |
| gamut-jpeg | libjpeg-turbo; jpegli (XYB mode, with Little-CMS applying the profile, and the `with_jpegli` tables and adaptive quantization); the Adobe DNG SDK's lossless-JPEG codec (`lossless`, SOF3) | differential + exact-byte | `JpegDecoder` ☑ |
| gamut-tiff | libtiff | differential | `TiffDecoder` ☑ |
| gamut-dng | Adobe DNG SDK; libtiff (container) | conformance + differential | `DngDecoder` ☑ |
| gamut-isobmff | ISO/IEC 14496-12 + 23008-12; libavif/dav1d via gamut-avif | exact-byte + law | `IsoBmffImage::parse` ☑ |
| gamut-riff | libwebp demux | differential + law | `RiffReader` ☑ |
| gamut-webp | libwebp (both directions) | differential + size/effort contract | `WebpDecoder` ☑ |
| gamut-heif | none of its own; libavif via gamut-avif and libheif via gamut-heic, which both bind onto it | exact-byte + law | `HeifImage` decode (stub binding) ☑ law |
| gamut-avif | libavif; dav1d | differential + law | `decode` ☑ |
| gamut-heic | libheif + libde265 | differential + law | container `parse`, NAL `parse` ☑ |
| gamut-av1 | libaom (definitive); dav1d | differential | `Av1Decoder::{inspect, decode, decode16}` ☑ |
| gamut-jxl | libjxl (the `jxl` crate is the decoder under test, not an authority) | differential + law | `decode`, `PureJxlEncoder`, `JxlContainer` ☑ |
| gamut-meridian | libjxl and jxl-rs, which both decode every stream | differential + law | `MeridianEncoder` ☑ |
| gamut-exif | exiv2 | differential + golden | `parse` ☑ |
| gamut-xmp | exiv2 XMPCore | differential + golden | `parse` ☑ |
| gamut-iptc | exiv2; IPTC tech reference | differential + drift guard | `read_irb` ☑ |
| gamut-metadata | exiv2 `copyExifToXmp`/`copyXmpToExif` for the EXIF ↔ XMP mapping; otherwise *facade* | differential + law (round-trip through the facade) | `MetadataExtractor::extract` ☑ |
| gamut-uniffi | gamut-avif's Rust API, which each binding wraps | differential (same bytes) + the generated Python module run by `python3`, and the Swift and Kotlin ones by `mise run test-{swift,kotlin}-bindings` | — (`AvifImage` is `AvifContainer::parse`, on gamut-avif's row) |

Nine crates hold no oracle dev-dependency of their own: `gamut-core`, `gamut-ifd`,
`gamut-tonemap`, `gamut-bitstream`, `gamut-dsp`, `gamut-codec-abi`, `gamut-isobmff`,
`gamut-heif` and `gamut-uniffi`. Most have something else standing in — `gamut-isobmff` has specification vectors,
exact-byte assertions and libavif's reach through `gamut-avif`; `gamut-heif` has its inline
exact-sample tests and its decode-limit law (`src/invariants.rs`), driven by a pinned-seed property
and the `heif_decode_limits` fuzz target; `gamut-ifd` is covered through
`gamut-tiff`'s libtiff and `gamut-exif`'s exiv2; `gamut-dsp` checks against a reference
transform; `gamut-bitstream` checks its bit I/O against a self-inverse, its JPEG XL rANS streams
against a test-only decoder written from ISO/IEC 18181-1 (libjxl and jxl-rs decode them inside whole
images, in `gamut-jxl`'s tests), and its T.81 Annex K.2
Huffman table builder against hand derivations from Annexes C and K plus exact-byte regression
goldens (no libjpeg table-byte differential); `gamut-codec-abi` pins its ABI at compile time;
`gamut-uniffi` compares bytes with the Rust API it wraps.

**Where a property is the primary signal rather than a supplement: `gamut-core`, `gamut-ifd` and
`gamut-tonemap`** — real algorithmic content, no reference implementation to defer to, and no
vectors shipped with a specification. Each keeps its laws in `src/invariants.rs`.

## Not governed here

Compile-time assertions (`gamut-codec-abi/src/lib.rs`'s `const _` ABI pins), the `mise run check-*`
gates, doctests (`mise run test-doc`), the use cases (`mise run test-use-cases`), benchmarks, and the
excluded `tooling/gamut-dng-real-conformance` tier. These are real checks; they are simply not tests this
document places or classifies.

On a pull request, the tests, Clippy, rustdoc and the checks of the excluded crates cover only the
crates the change affects; a push to master covers them all. `tooling/affected/run.sh` states the
rules, and two of them bear on where a test's files go. A file under a crate's `tests/`, `benches/` or
`examples/` selects that crate alone, so a helper that crates share belongs in `tests/common/`, which
counts as source. A file that Rust code outside its crate reads is found by the `"../…"` string literal
that names it, so write that path as one literal.

A **use case** is a program in `crates/gamut/examples/` that does one whole job through the public
`gamut` API, built with only the features it declares. It checks that crates combine, so a defect it
finds is pinned by a test in the crate that owns it, never by the use case alone. It imports only
`gamut` and `std` and shares no helper with another. Changing one to keep it passing means the change
that broke it is a breaking change.

Benchmarks have their own document, [`benchmarking.md`](benchmarking.md): where one lives, what its
tables must record, and where the numbers are kept. The boundary is that a benchmark reports and
only a test can fail a build, so a size claim that must not regress is a **size / effort contract**
here — `gamut-png/tests/size_contract.rs` and `gamut-webp/tests/effort.rs` — not a bench.

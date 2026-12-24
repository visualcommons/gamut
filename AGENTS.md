# gamut

A collection of space-efficient image encoding libraries, organized as a Cargo workspace
under `crates/`.

## Workspace layout

The umbrella crate `gamut` re-exports format crates behind Cargo features; everything builds
on shared primitives.

gamut is **image-first**: codec crates named after video formats (`av1`/`av2`/`vvc`,
HEVC-based `heic`, VP8-lineage `webp`) cover only the intra-frame still-image subset — no
inter-frame/motion/sequence coding. Encoder-first; decoders only where the Rust ecosystem
lacks a strong, feature-complete implementation.

Dependency edges (a crate depends on those to its right). Each bullet opens with the crates it
describes in bold and states their edges in exactly one `←` clause, which lists every normal and
build dependency `cargo metadata` reports for each of them and nothing else: a workspace crate by
its name without the `gamut-` prefix (`gamut` for the umbrella), an external crate in backticks,
and `nothing` for none. A parenthesis after a name that opens with `optional` or `build` marks
that kind of edge; any other parenthesis is a note. The clause ends at the first `.` or `;`
outside parentheses and code spans. `mise run check-agents-edges` holds the list to the graph.
The list is the one place edges are written; each crate's oracle is kept in the per-crate table of
[`docs/testing.md`](docs/testing.md#the-per-crate-selection-table), not restated here.

- **gamut** — umbrella; re-exports the other library crates behind Cargo features, with
  `default = []`. The feature-to-crate map is kept once, in
  [`crates/gamut/README.md`](crates/gamut/README.md#features). ← core, av1 (optional), av2
  (optional), avif (optional), bitstream (optional), cmm (optional), codec-abi (optional), color (optional), dng (optional),
  dsp (optional), exif (optional), heic (optional), heif (optional), icc (optional), ifd
  (optional), iptc (optional), isobmff (optional), jpeg (optional), jxl (optional), metadata
  (optional), png (optional), riff (optional), tiff (optional), tonemap (optional), vvc
  (optional), webp (optional), xmp (optional).
- **gamut-core** — `EncodeImage`/`DecodeImage` traits, image buffers, `Dimensions`, `Error`, plus the
  format-agnostic `convert` module: the one place any `Pixel` layout converts to another
  (grey↔RGB, alpha add/drop/composite, 8↔16-bit), lossless by default with loss opted into per
  decoder via a `ConvertPolicy`. Format crates decode to what the file carries and delegate the
  layout change there rather than hand-rolling it. No internal deps of its own; each entry below
  states its own edges, and most — not all — of them include `gamut-core`. ← `thiserror`,
  `serde` (optional, `serde` feature).
- **gamut-color** — shared primitive: coded-plane formats, CICP code points, planar buffers and
  `f64` colour science; its 4:2:0 BT.601 conversion runs `gamut-dsp`'s chroma upsampling kernels.
  ← core, dsp, `serde` (optional, `serde` feature).
- **gamut-bitstream** — shared primitive: bit readers/writers and entropy coders. ← core.
- **gamut-dsp** — shared primitive: per-spec transform kernels, the reference decoders' chroma
  upsampling kernels, and integer arithmetic (rounding, pixel-range clamps). ← nothing.
  Like `gamut-codec-abi`, it depends on no crate at all (`gamut-deflate` does too in its default
  build).
- **gamut-tonemap** — tone-mapping math for HDR→SDR pipelines: the scalar `ToneCurve` trait over
  nine operators (Linear/Clamp/Exposure/Reinhard/ReinhardExtended/ACES/Hable/Drago and the
  BT.2390 EETF) and the RGB-aware `ToneMapper` trait, whose `CurveToneMapper` applies a curve per
  channel, from luma or from max-RGB between explicit peaks with ffmpeg's desaturation, and
  `Bt2446a`, ITU-R BT.2446 Method A as a direct `ToneMapper`; between `gamut-color`'s transfer
  functions and the SDR re-encode. ← core, color (the ST 2084 PQ pair the BT.2390 EETF
  round-trips through, and the BT.1886 EOTF and exponent Method A linearizes with).
- **gamut-codec-abi** — shared codestream-backend seam: `repr(C)` vtables
  (`DecoderVTable`/`EncoderVTable` + `StreamConfig`/`EncodeConfig`/`ImageDesc`) and their
  object-safe Rust twin traits, plus the one `Registry<T>` (behind its `std` feature) that
  implements the fallback contract by which a foreign (C/FFI) or alternate codestream backend
  plugs into a format crate. `#![no_std]` + `alloc` by default and **dependency-free** (not even
  on `gamut-core`); `unsafe` confined to its `bridge` module. ← nothing.
- **gamut-isobmff** (AVIF/HEIC container) / **gamut-riff** (WebP container). ← core.
- **gamut-av1** — AV1 codec. ← core, color, dsp, bitstream.
- **gamut-av2** / **gamut-vvc** — placeholder codecs: module docs only, no items. ← nothing.
- **gamut-jxl** — JPEG XL, uniquely a **wrapper** over the format's reference implementations
  rather than clean-slate (maintainer-approved departure from the pure-Rust rule): encode
  wraps **libjxl 0.12.0** statically via `gamut-jxl-sys` (off wasm32), decode wraps the
  pure-Rust external `jxl` crate. Both are pushable backend tails over `gamut-codec-abi`:
  the seam is the bare `FF 0A` codestream, `with_backend` tries an alternate implementation
  first (and supplies encode on wasm32), and `encode`/`decode` features mean "include the
  built-in tail", not "enable the direction"; container features (ISOBMFF/Exif/XMP/jbrd)
  stay pinned to the built-in path by a host-side veto. ← core, codec-abi, color, jxl-sys (optional,
  `encode` feature; off wasm32 except emscripten), `jxl` (optional, `decode` feature), metadata
  (optional, `metadata` feature).
- **gamut-jxl-sys** — declarations-only `-sys` crate statically building/linking
  **libjxl 0.12.0** via BSD-3-Clause `jpegxl-src` (`links = "jxl"`); native backend for
  gamut-jxl's encoder and its libjxl decode-oracle tests. No gamut deps (C/FFI only);
  honors `GAMUT_JXL_SYS_SKIP_NATIVE=1` to skip cmake for check-only (cross/MSRV) jobs.
  ← `cmake` (build), `jpegxl-src` (build).
- **gamut-jpeg** — JPEG-1 (ISO/IEC 10918-1 / ITU-T T.81) codec: baseline sequential DCT
  Huffman encoder (gray + YCbCr 4:4:4/4:2:2/4:2:0/4:4:0, JFIF; opt-in jpegli-style XYB colour mode
  with a static vendored ICC profile), sequential/progressive decoder and progressive encoder
  phased in per its STATUS.md, plus the T.81 lossless process (SOF3, the `lossless` module) that
  gamut-dng's `Compression = 7` codes with.
  ← core, bitstream (the T.81 Annex K.2 optimal-table builder and Annex C canonical codes),
  codec-abi, color, dsp, cmm (optional, `cmm` feature: `decode_srgb` applies the embedded ICC
  profile), icc (optional, `cmm` feature), metadata (optional, `metadata` feature).
- **gamut-avif** — the AV1 binding over gamut-heif. ← av1, bitstream (the `leb128()` writer
  `full_stream` re-frames a sizeless OBU with), isobmff, core, color, codec-abi
  (the `Av1CodestreamEncoder`/`Av1CodestreamDecoder` seams; `gamut-av1` is the implicit
  software tail of both), heif (the shared item model, derivation walk and RGBA presentation),
  metadata (optional, `metadata` feature).
- **gamut-webp** — WebP codec. ← core, bitstream (the length-limited Huffman builder and canonical
  codes of the VP8L prefix coder, and the LSB-first reader VP8L reads through), codec-abi, color,
  dsp, riff, metadata (optional, `metadata` feature). Like gamut-png it carries the `ICCP`/`EXIF`/`XMP ` chunks verbatim as raw
  `MetadataBlock`-ready payloads, and wires them to the facade's typed models only behind that
  feature.
- **gamut-heic** — decode-only HEIC: the HEVC binding over gamut-heif (`Hevc` + a `HeifDecoder`
  implementing `DecodeImage`), full-fidelity byte-accounting parse (every input byte maps to a
  box, appended motion-photo stream, or explicit trailer), typed `hvcC`/NAL layer, pluggable
  `HevcCodestreamDecoder` backends for platform HEVC decoders (HEVC bitstream decode itself is
  out of scope here). ← heif, isobmff, core, codec-abi, color, bitstream (the `ue(v)` reader
  that sizes `AbiHevcDecoder`'s planes from the SPS), metadata (optional, `metadata` feature).
- **gamut-heif** — the shared HEIF/MIAF still-image layer (issue #1078) under gamut-avif and
  gamut-heic: the role-typed item model, the `iden`/`grid` derivation walk, `DecodeLimits` /
  `DecodeOptions`, planar-to-RGBA presentation (with `iovl`, alpha and `clap`/`irot`/`imir`) and
  the C2PA locator and summary, generic over a per-codec `Codestream` binding whose backends sit in
  a `gamut-codec-abi` `Registry`. ← core, codec-abi, color, dsp (libavif's bilinear chroma
  upsampling), isobmff. `gamut-avif` binds onto it with `Av1` (#1085), `gamut-heic` with `Hevc`
  (#1086).
- **gamut-deflate** — pure-Rust DEFLATE/zlib **encoder** (zopfli-class) under gamut-png,
  gamut-tiff and gamut-dng, and their one shared bounded inflate (`inflate_zlib`, behind the
  optional `inflate` feature, over `miniz_oxide`; no in-house decoder by design). ← core
  (optional, `inflate` feature), `miniz_oxide` (optional, `inflate` feature). The default build
  has no dependency at all.
- **gamut-png** — PNG codec (3rd edition, W3C): space-efficient encoder and spec-compliant
  decoder — all colour types/bit depths, Adam7 *decoding*, all filters, decode limits for
  hostile input, ancillary metadata surfaced as raw `MetadataBlock`-ready payloads
  (eXIf/iCCP/XMP/text) plus parsed gAMA/cHRM/sRGB/cICP. APNG out of scope (decodes as the
  default image). ← core, codec-abi, deflate (encode, and inflate via its `inflate` feature),
  `crc32fast` (**maintainer-approved** for the chunk CRC that every encode pays on its critical
  path — hardware CRC-32 on x86-64/aarch64, table fallback elsewhere including wasm32, and it
  keeps its `unsafe` to itself, so gamut-png stays `#![deny(unsafe_code)]`), metadata
  (optional, `metadata` feature).
- **gamut-ifd** — TIFF/IFD container core (byte order, field types, IFD read/write); a
  low-level container primitive (sibling to bitstream), shared by `gamut-tiff` and EXIF
  metadata. ← core. Optional `bigtiff` feature adds 64-bit BigTIFF. The per-format metadata
  crates below and the `gamut-metadata` facade layer on top under the `metadata` feature;
  format crates consume the facade for embedded metadata.
- **gamut-exif** — EXIF over the shared IFD container. ← core, ifd, `thiserror`,
  `geocoordinates` (optional, `geocoordinates` feature).
- **gamut-icc** — ICC profiles. ← core, color, `md-5`, `thiserror`.
- **gamut-xmp** — XMP packets. ← core, `quick-xml`, `thiserror`.
- **gamut-iptc** — IPTC metadata. ← core, xmp, `thiserror`.
- **gamut-metadata** — the metadata facade. ← core, exif, icc, iptc, xmp, `thiserror`.
- **gamut-cmm** — ICC colour management module (epic #323): the transform engine — a
  validated pipeline/stage model behind the object-safe `Transform` trait — that builds and
  applies colour transforms from the profiles `gamut-icc` parses; f64 Tier-1. ← icc, color, core,
  `thiserror`.
- **gamut-tiff** — natively still-image TIFF 6.0; its IFD/tag container is the shared
  **gamut-ifd** primitive (with `bigtiff`), not isobmff/riff. Adds pixel modes plus
  compressions (None/PackBits/LZW/CCITT/Deflate; JPEG-in-TIFF deferred). ← ifd, core,
  bitstream, deflate (Deflate encode, and decode via its `inflate` feature), exif (the
  `TiffMetadata::exif` model), metadata (optional, `metadata` feature).
- **gamut-dng** — DNG (Adobe Digital Negative) 1.7.1 raw encoder + decoder, a TIFF/EP
  profile on the shared **gamut-ifd** sub-IFD tree (with `bigtiff`). CFA/LinearRaw
  photometry, uncompressed/Deflate/lossless-JPEG/JPEG XL, colour-calibration profile,
  EXIF/XMP/ICC metadata. ← ifd, bitstream, color, core, deflate (Deflate encode, and
  decode via its `inflate` feature), jpeg (lossless JPEG, `Compression = 7`: gamut-jpeg's SOF3
  coder), jxl (JPEG XL, `Compression = 52546`), exif (the `DngMetadata::exif` model), `md-5`
  (the `NewRawImageDigest` MD5), metadata (optional, `metadata` feature). MSB-first sub-byte
  packing reuses `gamut-bitstream`; the DNG §6 `AsShotWhiteXY` → camera-neutral conversion
  reuses `gamut-color`'s chromaticity/3×3/CCT math; `DngMetadata` carries the `ExifIFD` as
  `gamut-exif`'s `Exif` model in every build — the `TiffMetadata::exif` shape — and the
  XMP/IPTC-IIM/ICC payloads verbatim as bytes, wired to the facade's typed models
  (`TypedMetadata`, `MetadataSink`) only behind that feature.
- **gamut-cli** (binary `gamut`) — the sandbox exercising implemented features: decodes
  PNG/JPEG/WebP/JXL input with gamut's own decoders (only PPM uses the third-party `image`
  crate) and encodes only with gamut crates, and exposes `primitives` re-exports as inspection
  subcommands. ← gamut, `clap`, `image`, `thiserror`, `tracing`, `tracing-subscriber`.
- **gamut-ffi** (cdylib/staticlib). ← gamut, codec-abi, color.
- **gamut-uniffi** (cdylib) — UniFFI bindings over the umbrella, generated for Python: AVIF encode
  and container parse. `publish = false`, so `uniffi` (MPL-2.0) reaches no published crate, and
  `forbid(unsafe_code)` holds: only UniFFI's macros emit any. ← gamut, color, `thiserror`, `uniffi`.

## Code correctness

- Correctness: implement the specification claimed; test thoroughly against the crate's
  oracle. Mutation testing should pass with only non-redundant, high-value tests;
  exclusions need strictly strong justification.
- Mutation survivors: **remove the mutant before you exclude it.** A survivor is first a
  question about the code, not about the suite — rewrite so the operator has no equivalent twin
  (disjoint bit lanes `a << n | b` become arithmetic; a `bool` is decided where the question is
  asked; a guard the constructor already makes is deleted; two match arms returning the same
  thing collapse into one), *then* write the test that kills what is left. A mutant that hangs
  the suite is a survivor too — it can be scored only as a TIMEOUT — and a loop bounded by the
  data it walks instead of by its own arithmetic does not produce one. An exclusion is the last
  resort and must argue that **no** input can distinguish the mutant, or that the only thing it
  moves is a choice the format leaves free. Exclusions live only in `.cargo/mutants.toml`, one
  regex per *claim* — several generated mutants only when they are one statement or one site's
  operator class and a single argument covers them all, and the comment says so — anchored so it
  cannot also cover a killable sibling (the mutant's full crate-qualified name,
  `crates/<crate>/src/<path>:line:column: …`, which `mise run check-mutants-anchors` holds to the
  source, and that file's header states the shapes), never as a
  `#[mutants::skip]` attribute in source: one reviewable list beats a scatter, and a glob may
  exclude a path but never a live code path. Removing a mutant structurally is not free either:
  the rewrite takes the site's killable siblings with it, so the code is afterwards covered by
  fewer mutants — say so where the rewrite lands, and never let a shrinking survey read as a
  strengthening one. Before paying to kill a survivor, ask whether the mutated expression is
  observable at all — a capacity hint or a discarded return value is not — and if you buy the
  signal anyway, record what it cost.
- **Never narrow a contract to make a mutant assertable.** The test is whether any conformant
  input can tell the old bound from the new. If none can — the spec's own clause puts every
  conformant value inside the tighter bound — then the loose bound was arbitrary and tightening
  it is a correction, which cites the clause that permits it. If one can, the bound is the
  deliverable and the gate is only the instrument: reach the boundary with a fixture or an
  internal seam, or take the exclusion and write the argument down. A limit lowered to bring a
  boundary within the suite's reach is how an encoder ends up emitting a file its own reader
  refuses. Conformance is the floor of that test, not the whole of it: a **reader**'s loose bound
  is exactly what carries the non-conformant files the world actually holds, so narrowing one
  additionally requires naming what it stops accepting, in the same place as the clause — the
  trade is then visible rather than implied.
- The gate is blind to everything it cannot mutate: a match arm that is *missing*, a literal or
  `const` **inside an expression or a guard operand** (a body that is just a literal is replaced
  wholesale, so that one is reachable), and a single alternative of an or-pattern (only whole
  arms are deleted, so assert each alternative separately). Derive that vocabulary rather than
  trusting a written list of it — `docs/mutation-testing.md` carries the one-line command and
  what it returns today. Completeness against the spec is still the spec's job. Run surveys only
  through the memory-capped `mise run mutants`; `docs/mutation-testing.md` has the rest,
  including that exit code 3 is a timeout, not a clean run.
- Test scope: **a test names one thing and fails for one reason.** Minimise its *reach* — the
  modules a defect in which can fail it — and name it for that reach. Placement is mechanical, not
  taste: if the assertion reads a non-`pub` item it goes inline in `#[cfg(test)] mod tests` beside
  the code, because `.cargo/mutants.toml` sets `test_workspace = false` and a mutant masked at the
  public boundary is killable *only* from there; it goes in `crates/<crate>/tests/` only when
  linkage forces it (`unsafe` under a crate's `forbid(unsafe_code)`, a whole-file `#[cfg]` gate, or
  `check-release-deps` topology); otherwise either is legal. A dev-dependency oracle is **not** a
  reason to move up. `crates/gamut/tests/` is mutation-invisible, so nothing may be pinned only
  there by choice. Before adding a test, name the one function whose mutation it kills — if you
  cannot, it is at the wrong scope. **This rule never authorises relocating a crate's suite in
  bulk.**
- Test technique: use the **weakest technique that can falsify the claim** — example, exact-byte,
  law, property, differential, conformance, drift guard, robustness. A round-trip is
  self-consistent and cannot see a defect symmetric across encoder and decoder, so where the crate
  has an oracle the oracle is the stronger test; where nothing stands in for one — see the
  per-crate authority table in `docs/testing.md` — a property is. Write each law once as a plain
  function in the crate's `invariants` module and drive it from both a **pinned-seed** `proptest`
  and the fuzz tier: a property is the specification a fuzzer checks. Never leave a property's
  `rng_seed`, shrink bounds or failure persistence unpinned — the mutation gate is blocking and
  must be reproducible run to run — and remember an `invariants` module is the oracle, not the
  system under test, so it is excluded from mutation. Do not convert existing deterministic sweeps
  to properties. Placement, techniques, the authority table and the proptest/fuzz contract:
  `docs/testing.md`.
- Specification as source of truth: all implementation and tests are based on the official
  specs (in `references/`) and the oracle claimed in the crate's docs.
- Design and documentation: public API is usable without reading docs; document features
  not yet planned or deferred.
- Authority for a documented claim. Every claim a document makes about a crate — `AGENTS.md`, the
  README crates table, a crate `README.md`, docs.rs module docs, a `Cargo.toml` `description`,
  `STATUS.md` — answers to **the crate's own source, the code that ships**; each of those files is
  a summary, and any of them can be stale (#545, #560). For an **existence or capability** claim
  (*does this module, item, pixel layout, bit depth or feature exist*) consult, in order:
  `lib.rs` and the module tree and `pub` items it declares (its declarations and impls, not its
  doc comments, which are summaries like the rest), then `Cargo.toml` (features, dependencies),
  then `STATUS.md`. A later source never overrides an earlier one on such a claim: a `STATUS.md`
  listing as deferred a module `lib.rs` declares `pub` is wrong, and the fix lands in the
  document, never by withholding the code. `STATUS.md` alone owns **intent and disposition** —
  what is planned, deferred, out of scope, or finished and supported — and the order says nothing
  there: a `pub` item can exist and still be incomplete or unstable, so the source settles
  *that it exists* and `STATUS.md` settles *what is promised about it*. A document that
  contradicts its crate is corrected in the same change that notices it, or filed. Tooling that
  checks a claim (`tooling/check-readme-crates/run.sh`) cites this rule rather than restating it.
- No duplication: maximally depend on other `gamut` crates and maintainer-approved external
  crates over reimplementing.

## Reference

All codec implementations must follow the official specs, vendored/documented under
`references/`.

## Validation

Dev tooling (hk, convco, cargo-llvm-cov, CMake/Ninja/Meson, …) is provisioned by
[mise](https://mise.jdx.dev): run `mise install` and activate mise in your shell.
`mise tasks` lists all tasks. Validate changes:

```bash
mise run test          # correctness
mise run fmt-check     # formatting (nightly rustfmt, auto-installed)
mise run lint          # lint (Clippy, warnings as errors)
mise run coverage      # coverage (minimum 80%)
mise run mutants       # mutation testing (needs submodules + C toolchain; run `mise install` once).
                       # Takes a selection: `--diff`, `--crate <name>` or `--shard i/n`; an
                       # unsharded whole-workspace run is refused. Every dial is
                       # derived from a memory budget — see docs/mutation-testing.md. Never call
                       # `cargo mutants` directly; the guards live in the mise task.
mise run fetch-av1-oracles # fetch the `update = none` aom/dav1d submodules (~440 MiB); needed
                       # before any task that builds the AV1/AVIF oracles (test, lint, coverage,
                       # mutants), since a recursive submodule update deliberately skips them
mise run test-dng-real # gamut-dng vs real camera DNGs (needs `mise run fetch-dng-samples`
                       # first: a ~228 MiB CC0 corpus submodule). Extended CI, master/manual
mise run check-cross <triple> # cross-compile check (wasm32/aarch64/musl); extended CI, master/manual
mise run check-msrv    # compile on documented MSRV (committed + fresh MSRV-aware lock); every PR
mise run check-commits # commit messages are Conventional Commits
```

Shipped crates are pure Rust, with one deliberate exception: `gamut-jxl`'s `encode` feature
statically builds the libjxl reference encoder (cmake + C++ toolchain) via `gamut-jxl-sys`
(`wasm32` gets decode-only JXL). Cross-check tests separately link reference codecs (libaom,
dav1d, libavif, libtiff) built from `third_party/` git submodules via dev-only oracle crates
in `tooling/`; libaom is the definitive AV1/AVIF oracle (see `references/av1/README.md`).
Running these needs submodules checked out (`git submodule update --init --recursive`) and
build tools on `PATH` (CMake/Ninja/Meson via mise; pkg-config is the one system package;
nasm is built from a vendored tarball). `aom` and `dav1d` are `update = none`, so that
recursive update skips them — a git consumer of any gamut crate would otherwise fetch ~440 MiB
of codecs Cargo never builds; `mise run fetch-av1-oracles` pulls them for the AV1/AVIF oracle
tests. No system-installed codec binaries are used.

These native builds are hermetic to exactly what they configure, **including the toolchain**:
build scripts normalize an ambient compiler cache (`CC="sccache gcc"`,
`CMAKE_*_COMPILER_LAUNCHER`, ccache shim dirs) into a bare compiler plus a launcher in
CMake's one defined position, via `tooling/build-env`: CMake configures go through
`build_env::configure`, and the other CMake, ninja and meson commands through the script's `run`,
which calls `build_env::sanitize`. So a native build failure is **not** explained by the
invoking shell's compiler settings — do not "fix" it by overriding `CC`/`CXX` per command.
`GAMUT_BUILD_KEEP_ENV=1` opts out (and confirms a suspected env interaction is real).

A build-script failure that is **not** a compile error — cargo reporting that it could not run
the build script itself — is usually a lost owner-execute bit under `target/debug/build/`, not a
code problem. The damaged mode is `-rw-rwx---`: the group keeps `x`, so `ls` output looks
unremarkable, but cargo runs as the owner and the owner class is what the kernel checks. Recover
with `chmod -R u+x target/debug/build/` and re-run. The cause is environmental and outside this
repo — nothing here sets file modes — so do not work around it by editing build scripts.

## Conventions

- All `pub` items need doc comments. Mark fallible/owning return types `#[must_use]` where
  dropping the value is likely a bug.
- No `unwrap()`/`expect()` in library code paths — return typed errors via `thiserror`.
- `unsafe` is **denied**, never *forbidden*, in the six hot-path crates (`gamut-png`,
  `gamut-deflate`, `gamut-dsp`, `gamut-color`, `gamut-cmm`, `gamut-jpeg`). `forbid` cannot be
  lifted at a site even with a written justification — it gives
  `error[E0453]: expect(unsafe_code) incompatible with previous forbid` — so it makes a measured
  win unarguable rather than merely discouraged. A site that has earned the exception carries
  `#[expect(unsafe_code, reason = "…")]` naming the win **and** the benchmark that shows it,
  plus a `// SAFETY:` comment per block. `expect` warns once the exception stops being needed,
  so a hatch left open after a refactor fails CI on its own. **A win nobody measured is not a
  reason** — land the bench first. Reach for it last: prefer a maintained crate that already
  encapsulates the `unsafe` (`crc32fast`, `wide`), and note that since Rust 1.87
  `#[target_feature]` on a *safe* `fn` makes most `core::arch` intrinsics safe to call — on
  aarch64 (NEON always on) and wasm32 (`+simd128` is build-time) hand-written SIMD needs no
  `unsafe` at all, and only x86 runtime dispatch does. Every other crate keeps
  `#![forbid(unsafe_code)]`: for the offset-driven parsers and the metadata crates, memory
  safety on hostile input is the product guarantee, not a means to speed. Separately,
  `gamut-codec-abi`, `gamut-ffi`, `gamut-jxl-sys` and `gamut-jxl`'s `ffi` are `extern "C"`
  surfaces that cannot exist without `unsafe`; it stays confined to one named module there (the
  `gamut-jxl` `ffi` / `gamut-codec-abi` `bridge` pattern) and is never widened for speed.
- Keep encoders allocation-conscious: prefer slices and `&[u8]` over owned buffers in hot
  paths, and document each format's space/time tradeoff.
- Stub crates stay region-free for the coverage gate: a placeholder `lib.rs` holds only
  module docs + declarations (traits/types without bodies), **no placeholder `fn` bodies**
  (a `todo!()`-bodied fn adds an uncovered region). `gamut-(cli|ffi|jxl-sys)` are excluded
  from coverage via `--ignore-filename-regex`.
- C portability: keep the public API mechanically portable to C while staying idiomatic
  Rust. Codec entry points go through the object-safe `EncodeImage`/`DecodeImage` pair over
  the sealed `Pixel` matrix (runtime tag: `gamut_core::PixelFormat`); configs are plain data —
  `Copy` structs, fieldless enums with an explicit `repr` and permanent append-only
  discriminants, or payloads reachable through accessors; new extension hooks follow the
  `gamut_heic::HevcCodestreamDecoder` shape (object-safe, borrowed bytes in, owned plain data
  out). The C ABI contract is `crates/gamut-ffi/DESIGN.md`; `gamut-ffi`'s feature table
  strictly mirrors `gamut`'s and `gamut-uniffi`'s is a subset of it (`mise run
  check-ffi-features`, enforced in CI).
- Exposing the codestream: a format crate that lets callers swap in a foreign or alternate
  codestream backend does so through **one** seam, `gamut-codec-abi`, never a bespoke one.
  Pattern: a **typed trait per format and direction**, named for the codestream it carries —
  `<Codec>CodestreamDecoder` / `<Codec>CodestreamEncoder` (`HevcCodestreamDecoder`,
  `Av1CodestreamEncoder`, `JpegCodestreamDecoder`, …; gamut-png's zlib seam is
  `ZlibInflater`/`ZlibDeflater`) in the `gamut_heic::HevcCodestreamDecoder` shape (object-safe,
  borrowed bytes in, owned plain data out) — plus a thin **codec-abi adapter**,
  `Abi<Codec>Decoder` / `Abi<Codec>Encoder` (`AbiHevcDecoder`, `AbiJpegEncoder`,
  `AbiZlibInflater`, `AbiAv1Encoder`), bridging that typed trait to the
  shared `Decoder`/`Encoder` twins and their `repr(C)` vtables, so a C/`-sys` backend and a
  pure-Rust one enter by the same door. The host holds its backends in a
  `gamut_codec_abi::Registry` (that crate's `std` feature), never a registry of its own, and its
  builder adds one with `with_backend(self, backend) -> Self` (gamut-png's accumulating
  `push_backend(&mut self, backend) -> &mut Self`); the C entry point is
  `gamut_<format>_<direction>_push_backend`. The registry tries backends in **push order**; a
  crate's own software implementation, when it ships one, is the implicit tail tried last
  (`Registry::run_or`). `supports()` returning `false` (C `Status::UNSUPPORTED`) is the **only**
  fall-through signal — a backend that accepts a job and *then* fails returns a terminal non-OK
  `Status`, which reaches the caller unchanged (`RegistryError::Backend`), so a
  partially-produced result is never silently masked by a retry; a backend lock a panic poisoned
  is an error, never recovered. `Send` is **not** a supertrait of `Decoder`/`Encoder` or of the
  typed traits, and `Registry` does not demand it: a host bounds `Send` at the point it inserts a
  backend — its registry holds `dyn <Trait> + Send` and `with_backend` takes
  `impl <Trait> + Send + 'static` — keeping single-threaded backends usable. Stub codecs
  `gamut-av2`/`gamut-vvc` adopt this convention when implemented.

## Issue triage and ordering

- Work moves **up** the dependency graph, never across it. When a defect or missing capability
  lives in shared logic, fix it in the crate that owns that logic first, and upgrade the dependents
  afterwards against the fixed API. Never hand-roll a local workaround in a dependent while the
  owner is unfixed: the workaround becomes a second copy the owner's fix will not reach. Take
  "lower" from `cargo metadata` (normal and build edges), not from the prose edge list above.
- This holds whether or not the owning crate is 1.0 or "stable". Every crate is versioned
  independently, so when a change genuinely improves the shared API, take the **breaking** SemVer
  bump and migrate the dependents. Preserving a worse contract is not a reason.
- Record the order on GitHub, not in prose. File the lower-crate issue and link it natively as
  *blocked by* on every dependent issue. Do not start an issue while any of its blockers is open.
  Every issue is a sub-issue of exactly one theme epic: attach it when you file it.
- A pull request writes `Closes #N` only for an issue it delivers in full, and `Part of #N`
  otherwise. A partial delivery files its remainder as a new issue and names that issue in a
  comment on the original, so the thread alone says what is left.
- A correction or supersession goes into the issue it corrects (an edit or a comment), and the
  correcting issue is closed. It never stays open beside the issue it corrects.

## Versioning

Each crate is versioned **independently** per SemVer — no shared workspace version, and
releases don't guarantee cross-crate version consistency. Each crate manifest sets its own
`name`, `version`, `description` (per-crate for crates.io discoverability, as the root manifest
notes) and `readme`, plus `links` where it drives a native build (`gamut-jxl-sys`); all other
metadata (`edition`, `rust-version`/MSRV, `authors`, `license`, `repository`, `homepage`,
`keywords`, `categories`) is workspace-owned via `*.workspace = true`. Version bumps, per-crate changelogs, and crates.io publishing are
automated by release-plz from conventional-commit history — write conventional commits
(enforced by convco via the `commit-msg` hook and CI) and don't hand-edit versions for
routine changes. `mise run versions` lists every crate's current version; `mise run bump
<crate> <level>` is a manual escape hatch.

Merging the release pull request is the only act that publishes. `.github/workflows/release.yml`
opens or refreshes that pull request once `master`'s head has passed CI, and publishes only on the
push that merges it; `tooling/release-gate/run.sh` answers both questions and `mise run
check-release-gate` tests it. Coverage, Extended and Mutants report on `master` and hold no release.
CI holds no full test run, so whoever merges the release pull request first checks that Coverage
passed on its head commit. Do not add another trigger that publishes.
The one exception is a crate crates.io has never seen, which Trusted Publishing cannot create: its
first version is published by hand.

Release ordering follows normal and build dependency edges; release-plz deliberately ignores
dev-only edges. A publishable crate must therefore not dev-depend on another distinct publishable
workspace crate unless it also has a normal/build dependency on that crate. Put cross-crate
interoperability tests at an integrating layer such as the `gamut` umbrella instead. `mise run
check-release-deps` enforces this before a version bump reaches the release workflow.

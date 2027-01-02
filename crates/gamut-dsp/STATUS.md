# gamut-dsp — shared DSP kernels status

**v1 stabilization: GitHub issue #192.** `gamut-dsp` is the workspace's shared signal-processing
kernel library: spec-exact transform kernels and quantization rounding, implemented once and
consumed by the codec crates (the dependency-edge list in [`AGENTS.md`](../../AGENTS.md) names
which). It is `#![deny(unsafe_code)]` (a hot-path crate: `deny`, not `forbid`, so a benchmarked win
may take a site exception; none does today).

**Keystone:** the split between *normative* and *chosen* math, under a namespace rule that keeps
every future standard additive. The `inverse_*` kernels are bit-exact transcriptions of the AV1
decoder processes — their behaviour is the spec's, frozen forever. The `forward_*` kernels are
encoder choices whose only contract is consistency with their paired inverse, so their internals
(basis tables, SIMD) may be rewritten freely under frozen signatures. And because the surface is
one module per spec family with nothing at the crate root — `av1`, `jpeg`, `math` and `upsample`
today — a
future `jxl`/`av2` module can never collide with an existing name.

## Public surface (frozen at v1)

| Item | Shape | Openness |
| ---- | ----- | -------- |
| `av1::inverse_dct` / `av1::forward_dct` | in-place 1-D kernels over `&mut [i64]`, `n ∈ 2..=6` (lengths 4–64); the inverse takes the §7.13.3 clamp range `r` | frozen; new kernels are additive |
| `av1::inverse_adst` / `av1::forward_adst` | same shape, `n ∈ 2..=4`; DST-VII at size 4, DST-IV at 8/16 (a spec quirk, documented) | frozen |
| `av1::inverse_identity` / `av1::forward_identity` | same shape, `n ∈ 2..=5`; pure per-element √2-step scaling | frozen |
| `av1::forward_wht4x4` / `av1::inverse_wht4x4` | complete 2-D 4×4 lossless block pair over by-value `[i32; 16]`; exact algebraic round-trip | frozen |
| `jpeg::forward_dct8x8` / `jpeg::inverse_dct8x8` | in-place 2-D 8×8 kernels over a raster-order `&mut [i32; 64]`; separable `f64` evaluation of the T.81 §A.3.3 ideal equations, rounded once | frozen, signature *and* output (see the decision below); fast fixed-point kernels are additive new functions |
| `jpeg::inverse_dct8x8_int` / `jpeg::inverse_dct8x8_int_dc` | the fast inverse beside the pair (issue #896): in-place 13-bit fixed-point LL&M over the same `&mut [i32; 64]`, bit-exact with libjpeg-turbo's `jpeg_idct_islow`, eight columns at a time in 32-bit lanes for a block that fits `i16` and in `i64` for any other (issue #169); `_dc` is the DC-only sparsity hint (`i32 → i32`, the value of every sample) | additive; output frozen as libjpeg's `jidctint.c` arithmetic |
| `math::round2` `math::round2_signed` `math::clip3` `math::round_div_nearest` | scalar integer ops: AV1 §4.7 rounding/clamp plus the AV1+VP8 forward-quantize rounding | frozen; new fns are additive |
| `math::clip_pixel8` `math::clip_pixel` | pixel-range saturation (`0..=255`; AV1 `Clip1` at 8/10/12/16 bits), moved from `gamut-color` (#1066); shared by gamut-av1, gamut-webp and gamut-color | frozen |
| `upsample::taps` `upsample::replicate` `upsample::libjpeg::{h2v1, h2v2, h1v2}` `upsample::libwebp::fancy_row` `upsample::libavif::bilinear_row` | row-at-a-time chroma upsampling kernels, each a rounding-exact port of a reference decoder (libjpeg-turbo `jdsample.c`, libwebp `upsampling.c`, libavif `reformat.c`), moved from `gamut-color` (#1066); oracle parity gated in gamut-jpeg / gamut-webp / gamut-avif | frozen, output included |

Adding modules or functions stays backward-compatible; removing or reshaping any of the above
would not.

## Settled design decisions (intentional, not gaps)

- **One module per spec family; nothing at the crate root.** Every item has exactly one canonical
  path (no root re-exports). The `av1` *module* is the §7.13.2 1-D kernel library; the `gamut-av1`
  *crate* is the codec that drives it — the 2-D row/column assembly, per-pass shifts, FLIPADST
  flips (§7.13.3), and quantizer tables all live there.
- **Total math with a panic contract, no `Result`s.** No input to any function here is
  data-dependent fallible; semantic preconditions on configuration parameters (`n`, `r`, `bits`,
  `den`) are release `assert!`s documented under `# Panics` — the same category as
  gamut-core's documented indexing panics, not error handling. Arithmetic-headroom limits are
  documented per function and guarded by Rust's debug overflow checks; `round2`, the hottest
  primitive (twice per butterfly), has no semantic precondition and deliberately gains no branch.
- **`n: u32` size exponents, not a size enum.** The three kernel families accept different ranges
  (`2..=6` / `2..=4` / `2..=5`), so a single enum cannot make misuse unrepresentable, and
  per-family enums would push fallible conversions into `gamut-av1`'s log2-arithmetic call sites
  (the `TX_*_LOG2` tables). The spec itself parameterizes these processes by log2 size.
- **`[i32; 16]` WHT vs `&mut [i64]` 1-D kernels.** The WHT is a complete lossless block transform
  whose exact-round-trip domain provably fits `i32`, and by-value arrays match how its consumers
  hold blocks; the 1-D kernels are in-place `i64` because the 2-D passes need intermediate
  headroom under the `r` clamp. Unifying would worsen both call sites for cosmetic symmetry.
- **Forward transforms are encoder choices.** AV1 specifies only the inverses; each forward
  promises consistency with its paired inverse (absolute scale is reconciled by the 2-D shifts),
  so forward internals are freely replaceable — `forward_adst` reads its basis from const tables
  that a test regenerates from the inverse's impulse responses (issue #1395).
- **Shared-vs-format-local boundary.** Kernels with a single consumer stay in their format crate
  by design: VP8 transforms in `gamut-webp` (RFC 6386 kernels differ from AV1's), PNG filters in
  `gamut-png`, the TIFF differencing predictor in `gamut-tiff`. `gamut-dsp` hosts math shared by
  ≥ 2 crates or normative families with multiple planned consumers; nobody should "helpfully"
  migrate the format-local kernels here.
- **`math` ops carry AV1 §4.7 names but serve every codec.** `Round2`/`Round2Signed`/`Clip3` are
  the operations other codec specs define equivalents of, and `round_div_nearest` is already
  shared by the AV1 and VP8 forward quantizers — that is why they live outside the `av1` module.
- **The `jpeg` pair is frozen at v1, output included.** Issue #192 froze the `av1`/`math`
  surface before the `jpeg` module landed; this entry extends the freeze to it (issue #545).
  `forward_dct8x8`/`inverse_dct8x8` are documented as the §A.3.3 ideal values rounded once (ties away from
  zero), and `gamut-jpeg`'s encoded coefficients and decoded samples follow from that exact
  output. A fixed-point fast kernel cannot reproduce it bit for bit, so it may not replace either
  body: fast kernels arrive as *new* functions beside the pair, which stays the reference. Only
  internals that keep every output identical may change under the frozen signatures; the const
  cosine table both transforms now read is one (issue #1395), regenerated by a test.

## Deferred / tracked follow-ups (all additive — none blocks v1)

- **Fast fixed-point `jpeg` forward DCT** — the inverse landed as `inverse_dct8x8_int` (issue #896)
  beside the reference pair, which keeps its exact output (see the settled decision above); a
  fast forward kernel for the encoder is not planned yet, and would land the same way.
- **`jxl` / `av2` modules** — kernels for the JPEG XL and AV2 codecs as those stub crates grow
  real surfaces (`av2` may re-export `av1` kernels where AVM inherits them).
- **SIMD variants** behind the frozen signatures, where the benches show a win.

## Throughput (#1395)

`cargo bench -p gamut-dsp --bench transforms -- 'jpeg|adst'`: fastest of 100 samples for one block or
one 1-D transform, on one quiet machine, so the ratios are the result. Lower is better.

| kernel | recomputed tables | const tables |
| ------ | ----------------: | -----------: |
| `jpeg::forward_dct8x8` | 630.8 ns | **292.5 ns** |
| `jpeg::inverse_dct8x8` | 560.8 ns | **312.8 ns** |
| `av1::forward_adst`, size 4 / 8 / 16 | 36.7 / 143.6 / 870.8 ns | **2.7 / 12.1 / 56.8 ns** |

- **JPEG reference pair:** the cosines come from a const table; 1.8 to 2.2 times faster.
- **Forward ADST:** the basis comes from const tables; 12 to 15 times faster.

Method and raw runs: [`experiments/1395/RESULTS.md`](../../experiments/1395/RESULTS.md).

`jpeg::inverse_dct8x8_int` has since gone from about 88 to 42 ns a block by doing eight columns at a time
(#169, same bench): [`experiments/169/RESULTS.md`](../../experiments/169/RESULTS.md).

## Validation

Backed by inline unit tests per kernel — independent naive float oracles (proportional, so the
transcription is pinned against DCT-III / DST-VII / DST-IV directly), exact golden snapshots in
*both* directions (a uniform scale or rounding regression cannot hide in the proportional
oracle), adversarial clamp-saturation probes proving the `r` range is wired through the
butterflies, ±2¹⁹/±4095 headroom probes under debug overflow checks; the `jpeg` pair is pinned
inline against a direct evaluation of the §A.3.3 double sum, plus DC, orientation and round-trip
probes; `inverse_dct8x8_int` is held to the full IEEE 1180-1990 accuracy procedure against `inverse_dct8x8`
(three input ranges × 10 000 blocks × both signs, all five bounds; T.83 is not vendored), plus
impulse, dense-block and DC-shortcut equality probes, equality of its 32-bit and `i64` paths up to the
ends of `i16`, and its bit-exactness with libjpeg-turbo
lands through `gamut-jpeg`'s oracle gate, which asserts exact equality on gray and 4:4:4 — plus
`tests/surface.rs`, which drives the 12 `av1`/`math` public functions through their
`gamut_dsp::module::item` paths only (the four `jpeg` functions are not yet in it), and the
compiled crate-root doctest.
Bit-exactness of the inverse kernels against dav1d/libaom lands transitively through the 2-D
pipeline's conformance suites in `gamut-av1`/`gamut-avif`. The divan bench harness
(`benches/transforms.rs`, issue #149) tracks DCT/ADST/WHT throughput — this crate is a real
computational hot path, unlike core. The full `mise run mutants --crate gamut-dsp` survey passes
with zero missed and one documented equivalence exclusion (`adst_output_permute` `|`→`^`,
`.cargo/mutants.toml`). Gates: `mise run test` / `lint` (`clippy -D warnings`, `missing_docs`
fatal) / `fmt-check` / `coverage` (≥ 80%).

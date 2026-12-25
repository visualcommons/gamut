# gamut-tonemap — tone-mapping primitives status

**v1 stabilization: GitHub issue #188.** Tone-mapping math primitives: the `ToneCurve` trait plus
nine built-in operators, implemented clean-slate from the primary sources transcribed in
[`references/tonemap`](../../references/tonemap/README.md), and the RGB-aware `ToneMapper` trait
with `CurveToneMapper`, which applies any curve to a whole pixel (#1236), and BT.2446 Method A,
`Bt2446a`, which implements it directly (#1255). `HdrToSdr` joins any of them to `gamut-color`'s
transfer functions as one encoded-signal conversion (#1360). Operators take
non-negative **linear-light** input and are pure `f32 -> f32` maps; the absolute reference luminances they
normalize against live in `gamut_core::luminance`. Runtime dependencies: `gamut-core`, and
`gamut-color` for the ST 2084 PQ pair the BT.2390 EETF round-trips through (#1254), the BT.1886
EOTF and exponent Method A encodes and decodes with (#1255), and the CICP code points and transfer
functions `HdrToSdr` linearizes and re-encodes with (#1360); `#![forbid(unsafe_code)]`.

**Keystone:** the **construction-time validity boundary**. Parameterized operators validate their
parameters — including the derived divisors/normalizers the hot loop actually uses (`white²`,
`partial(white)`, Drago's prefactor) — exactly once, at construction, so `map` stays branch-lean
and the numeric contract (never NaN, non-negative, monotone up to f32 rounding) holds for every
constructible operator across the full f32 input range.

## Public surface (frozen at v1)

| Item | Shape | Openness |
| ---- | ----- | -------- |
| `ToneCurve` | `map(&self, f32) -> f32` + provided `map_slice(&mut [f32])`; dyn-compatible | open trait; blanket impl covers every `Fn(f32) -> f32` |
| `Linear`, `Reinhard`, `Aces` | parameterless operators (zero-sized) | literal-constructible by design — never `#[non_exhaustive]` |
| `Clamp`, `Exposure`, `ReinhardExtended`, `Hable`, `Drago` | validated constructors returning `gamut_core::Result`; by-value accessors | private fields — adding fields is non-breaking |
| `Bt2390` (#1254) | `new(source_white, target_white)` + `with_source_black` / `with_target_black` (validated, `gamut_core::Result`), all in cd/m²; by-value accessors; `is_monotonic()`; `mapper(mode)` builds a `CurveToneMapper<Bt2390>` (`gamut_core::Result`) | private fields; `Debug + Clone + Copy + PartialEq` |
| `Bt2446a` (#1255) | `new(source_peak, target_peak)` (validated, `gamut_core::Result`), in cd/m²; by-value accessors; `ToneMapper` | private fields; `Debug + Clone + Copy + PartialEq`; no `Default` |
| `SDR_WHITE_NORMALIZED`, `DEFAULT_REINHARD_WHITE`, `DEFAULT_HABLE_WHITE`, `DEFAULT_DRAGO_BIAS` | `f32` constants | documented literals backing the `Default` impls |
| `ToneMapper` (#1236) | `map_rgb(&self, [f32; 3]) -> [f32; 3]` + provided `map_rgb_slice(&mut [[f32; 3]])`; dyn-compatible | open trait; no blanket impl, so forwarding impls stay possible |
| `CurveToneMapper<C: ToneCurve>` (#1236) | `new(curve, source_peak)` + `with_target_peak` / `with_desat` / `with_luma_weights` (validated, `gamut_core::Result`) and `with_mode`; accessors (`curve()` by reference, `mode` / `desat` / `source_peak` / `target_peak` / `luma_weights` by value) | private fields; `Debug + Clone + Copy + PartialEq` where `C` is |
| `ApplyMode` (#1236) | `PerChannel = 0`, `Luminance = 1`, `MaxRgb = 2` (default) | `#[non_exhaustive]`, `#[repr(u32)]`; discriminants permanent (C ABI, #1103), new variants append |
| `DEFAULT_DESAT` (#1236) | `f32` constant `2.0` | ffmpeg `tonemap`'s `desat` default |
| `ToneOperator` (#1103) | `Linear = 0`, `Clamp = 1`, `Exposure = 2`, `Reinhard = 3`, `ReinhardExtended = 4`, `Aces = 5`, `Hable = 6`, `Drago = 7`, `Bt2390 = 8` (#1308) | `#[non_exhaustive]`, `#[repr(u8)]`; discriminants permanent (C ABI), new operators append |
| `ToneParams` (#1103) | `new(operator, parameter, source_peak)` + infallible `with_bias` / `with_target_white` / `with_source_black` / `with_target_black` (#1308) / `with_target_peak` / `with_mode` / `with_desat` / `with_luma_weights`; by-value accessors; `curve()` / `mapper()` validate and build (`gamut_core::Result`) | private fields; `Debug + Clone + Copy + PartialEq` |
| `BuiltinCurve` (#1103) | one variant per built-in operator, holding it; `ToneCurve` by forwarding; `operator()` | `#[non_exhaustive]`; `Debug + Clone + Copy + PartialEq` |
| `HdrToSdr<M: ToneMapper>` (#1360) | `new(source, mapper)` + `with_target` / `with_reference_white` / `with_output_white` / `with_hlg_peak` (validated, `gamut_core::Result`); `convert_rgb` / `convert_rgb_slice` over encoded `f32` signal; accessors (`mapper()` by reference, `source` / `target` / `signal_peak` / `reference_white` / `output_white` by value) | private fields; `Debug + Clone + Copy` where `M` is |
| `TransferCharacteristics` (#1360) | `gamut_color`'s CICP enum, re-exported because `HdrToSdr`'s signatures name it | owned by `gamut-color`, a public dependency |

Every item is public only at the crate root (the modules are private), so each has exactly one
path in this crate. All operators are `Debug + Clone + Copy + PartialEq`. Adding
operators, trait impls, or provided trait methods stays backward-compatible; removing or reshaping
any of the above would not.

## Operators

| Operator | Source | Status |
|----------|--------|--------|
| `ToneCurve` trait + blanket `Fn(f32) -> f32` impl | — | ✅ |
| `Linear` — identity passthrough | — | ✅ |
| `Clamp` — hard clamp to `[0, max]` | — | ✅ |
| `Exposure` — linear pre-scale (gain or photographic stops) | photographic convention | ✅ |
| `Reinhard` — `L / (1 + L)` | Reinhard et al. 2002, Eq. 3 | ✅ |
| `ReinhardExtended` — white-point variant | Reinhard et al. 2002, Eq. 4 | ✅ |
| `Aces` — filmic approximation | Narkowicz 2016 (fit to ACES RRT+ODT) | ✅ |
| `Hable` — Uncharted 2 filmic | Hable 2010 | ✅ |
| `Drago` — adaptive logarithmic | Drago et al. 2003, Eq. 4 | ✅ |
| `Bt2390` — BT.2390 EETF: PQ-domain Hermite knee + tapered black lift, over cd/m²; `mapper()` for the R′G′B′ / YRGB / maxRGB options | Report ITU-R BT.2408-8 Annex 5 (formerly BT.2390 §5.4) | ✅ |
| `Bt2446a` — BT.2446 Method A: luma knee in a perceptually linear domain + colour-difference correction, a direct `ToneMapper` over cd/m² | Report ITU-R BT.2446-1 §4.1, Tables 2 and 3 | ✅ |
| `ToneMapper` trait + `CurveToneMapper` — per-channel / luminance / max-RGB application, peaks, desaturation | ffmpeg `vf_tonemap.c` `tonemap()` (max-RGB + desat); libplacebo (luminance) | ✅ |

## Settled design decisions (intentional, not gaps)

- **The blanket `Fn(f32) -> f32` impl trades away all forwarding impls.** Because `&F`, `&mut F`,
  `Box<F>`, and `Rc<F>` are themselves `Fn` whenever `F` is, coherence forecloses
  `impl ToneCurve for &T` (and `Box<T>`, `Rc<T>`, …) forever — in particular `Box<dyn ToneCurve>`
  will never implement `ToneCurve` itself. The blanket impl is its own escape hatch
  (`|x| boxed.map(x)`). Chosen deliberately: closures-as-curves is the ergonomic core of the API,
  every built-in is `Copy`, and `&dyn ToneCurve` works for dynamic dispatch.
- **f32 scalar math, Tier-1 correctness-only** (determinism note in
  `references/tonemap/README.md`). `gamut-color` keeps its own f64 encoder-exact
  `bt2020_pq_to_sdr`; the two implementations are proven to agree by a dev-dependency cross-check
  test rather than shared code, so tonemap never becomes a runtime dependency of the colour
  pipeline.
- **The BT.2390 EETF is a `ToneCurve` over cd/m², on `gamut-color`'s PQ pair (#1254, settled).**
  - **Shape.** The Report's EETF maps PQ values to PQ values; `Bt2390` wraps it in the ST 2084
    round trip, `EOTF ∘ EETF ∘ EOTF⁻¹`, so it takes linear light like every other curve. That
    composite is exactly what the Annex's YRGB and maxRGB options apply, and per channel it is the
    R′G′B′ option, so one scalar curve driven by `CurveToneMapper` covers the three options that
    need no colour-space change. `Bt2390::mapper` builds that mapper with desaturation off,
    BT.2020 luma and peaks `(LW, map(LW))`, whose normalization is exactly `1`. A bare
    `CurveToneMapper` with peaks `(LW, Lmax)` would rescale a lifted curve's white end onto
    `Lmax`, which the Report does not do.
  - **Units.** Absolute cd/m², because PQ is absolute and the Report states every parameter as a
    luminance: the curve needs no reference-white convention to be read correctly.
  - **PQ from `gamut-color`, not transcribed.** `pq_oetf`/`pq_eotf` are the workspace's ST 2084
    pair, in `f64`; the EETF runs in `f64` between them and narrows once. The crate's `f32`
    decision (#1102) is about the trait boundary, which this keeps; nothing in it calls for an
    `f32` PQ copy, and a second copy is what the no-duplication rule forbids. The cost is a
    `gamut-color` edge (and `gamut-dsp` through it) for every consumer of the crate.
  - **Ends and the knee's domain.** `E1` is clamped to `[0, 1]`, a target at least as bright as
    the source has no knee (Step 4 divides by `1 − KS`), and `E2` is clamped at `0` where a
    sub-zero knee (`maxLum < 1/3`) dips below the domain Step 3 states the lift on. Each is a value
    the Annex leaves open; the derivations are in `references/tonemap/README.md`.
  - **Monotonicity is conditional, as for `Drago`.** The lift's slope at black is `1 − 4b`, so
    the published curve decreases just above black once `minLum > 1/4`. `Bt2390::is_monotonic`
    states it; the constructors do not reject such a target, since the Report does not bound it.
  - **Selected as `ToneOperator::Bt2390` with its Report mapper (#1308).** `ToneParams` carries
    the four luminances: the curve parameter is the source white `LW`, and `target_white`
    (`Lmax`, default the SDR reference white, 100 cd/m²), `source_black` (`LB`) and `target_black`
    (`Lmin`, both default `0`) are fields of their own, used by no other operator. Its
    `ToneParams::mapper` is `Bt2390::mapper`'s in the record's mode — the record's peaks,
    desaturation and luma weights do not apply — because that is the EETF's one direct
    construction as a mapper: a peak pair other than `(LW, map(LW))` would rescale the curve,
    and the Report defines no desaturation. A caller who wants a `CurveToneMapper` with other
    settings around the EETF builds it from `ToneParams::curve` directly.
- **BT.2446 Method A is a direct `ToneMapper` over cd/m², on `gamut-color`'s BT.1886 pair (#1255,
  settled).**
  - **Shape.** Tables 2 and 3 of Report ITU-R BT.2446-1 §4.1 tone map the *luma* of the
    gamma-encoded pixel and then rescale its colour differences by `Y′SDR / (1.1·Y′)`, so the
    operator needs the whole pixel and is not a curve in a mode. Its `Y′C′bC′r` steps are internal
    to the method (the output is linear `R′G′B′` decoded again), which is why the crate's
    "no colour-space conversion" scope does not exclude it.
  - **Units.** Linear cd/m² in and out, like `Bt2390`: the input divided by `L_HDR` is the
    Report's normalized signal, and the output is `L_SDR` times the BT.1886 EOTF (zero black) of
    the SDR signal. Each normalized channel is clamped to `[0, 1]`; below-zero SDR signal is
    clamped by the EOTF; above-one SDR signal (saturated colours, which the colour correction
    pushes there) passes through, so the output may exceed `L_SDR`.
  - **`gamut-color` for the transfer function, local literals for the luma.** The `1/2.4`
    encoding and the decode are `gamut_color::transfer::{BT1886_GAMMA, bt1886_eotf}`. The luma
    weights `0.2627/0.6780/0.0593` and the `1.4746` divisor are Table 2's and Table 3's printed
    values, kept as the Report's literals: `gamut-color` exposes BT.2020's `Kr`/`Kb` only inside
    its integer code-value matrices, and `gamut_core`'s fixed-point `BT2020_LUMA_WEIGHTS` are
    within `2⁻¹⁶`, not equal, so either would move the result off the Report's formula. The
    `Y′C′bC′r → R′G′B′` step is evaluated as its exact inverse, `X′TMO = Y′TMO + f·(X′ − Y′)`,
    so no BT.2020 inverse matrix is needed at all (derivation in `references/tonemap/README.md`).
  - **Peaks in `(0, 10 000]` cd/m²**, both. The Report states the method at 1000 and 100, but
    its `ρ` formula takes any peak normalized by the PQ peak; a zero peak gives `log ρ = 0` to
    divide by. There is no `Default`: the constructor is the one place the derived `ρ` values are
    computed, and a `Default` built from it would need a panic path for an error it cannot reach
    (or a second derivation the mutation gate sees as an infinitely recursive twin).
- **One precision: `f32`, with no f64 twin of `ToneCurve` (#1102, settled).** The documented
  HDR-to-SDR pipeline runs through `gamut-color`'s `f64` transfer functions, and the caller narrows
  to `f32` at the `ToneCurve` boundary — documented on the trait and in the crate docs. Narrowing
  costs at most half an f32 ULP, below any display or 16-bit code step, while an `f64` signature
  would double the bandwidth of every `map_slice` and break the frozen v1 trait (and every closure
  curve) for precision no consumer can observe; the `ToneMapper` follow-up (#1236) keeps `f32`
  too. What the decision answers to is an oracle, not a round-trip: each built-in `map` is
  compared with an independent `f64` evaluation of its published formula, written without the f32
  overflow guards, within `8 · f32::EPSILON` relative error plus an absolute floor of four
  subnormal steps (`4 · 2⁻¹⁴⁹`), raised to `4 · f32::EPSILON` for Hable and Drago alone (their
  near-zero outputs have no relative digits left in f32: Hable's `partial` cancels and Drago's
  `ln(x + 1)` rounds `x + 1` to 1) — from 0 through subnormals, every decade, and a dense
  `[0, 16]` grid to `f32::MAX`, with `+∞` required exactly where the `f64` value exceeds f32. The
  bound is claimed at representative parameters, which for `ReinhardExtended` span its whole
  admitted white range (`≈ 1.08e-19` to `1.8e19`, #1253): degenerate ones the constructors still
  admit (a Hable white of `1e-30`) keep only the never-NaN contract. A caller who needs `f64` end to end evaluates the published formula directly, as
  `gamut-color` does.
- **Numeric contract over literal transcription at f32 extremes.** Every operator is NaN-free
  across the entire f32 input range: `Aces` evaluates at `min(x, 8)` inside its exact saturation
  region, `Hable` clamps its argument where the curve sits within one ULP of its asymptote (both
  branchless), `ReinhardExtended` evaluates Eq (4) as `t + x·(t/white²)` with `t = x/(1 + x)`,
  which is the association that saturates only when the exact value genuinely exceeds f32 rather
  than when an intermediate does (#471), and that does not underflow its `x²/white²` term ahead
  of the division that would restore it (#1253). Each deviation is derived and justified in
  `references/tonemap/README.md`; all published golden values are unchanged.
- **`Aces` names the Narkowicz fit.** The official colour-coupled ACES RRT+ODT — and the Hill
  fit — need 3×3 matrices and could never be a scalar `ToneCurve`, so there is no ambiguity to
  reserve the name against.
- **`Default` impls are the API; the root `DEFAULT_*`/`SDR_WHITE_NORMALIZED` constants hold the
  documented literals** (mirroring the `gamut_core::luminance` precedent). No `Default` for
  `Exposure` or `Drago` — there is no canonical exposure, and a scene maximum cannot be guessed.
- **An RGB-aware trait beside the frozen scalar one (#1236, settled).** `ToneCurve` keeps its
  scalar definition. Pixel-level operation is a second trait, `ToneMapper`, because desaturation,
  luminance- or max-RGB-driven application and peak-relative curves all need the pixel. The
  configured operator is a struct, `CurveToneMapper`, over any `ToneCurve`. Operators that are not
  a scalar curve in a mode implement the trait directly, as BT.2446 Method A (`Bt2446a`) does;
  BT.2390's EETF turned out to be one (`Bt2390::mapper`).
  - **Peaks.** They enter as one rule, `T(x) = target_peak · f(x) / f(source_peak)`. ffmpeg's
    `hable`, `reinhard`, `linear` and `clip` curves all have this form, so the source peak maps
    exactly onto the target peak for any curve. The constructor rejects a curve whose
    normalization is not a normal, positive `f32`.
  - **Defaults.** They are ffmpeg's: `MaxRgb`, `desat = 2`, target peak `1`. Desaturation runs
    before the mode in every mode, and its `1e-6` floors are kept as written.
  - **Luma weights.** They are `gamut_core`'s fixed-point ones: BT.709 by default, any triple
    summing to `LUMA_ONE` via `with_luma_weights`. This adds no dependency edge. The BT.709
    defaults are each within `2⁻¹⁷` of ffmpeg's decimals, which is the one intended difference;
    `gamut_core`'s other tables are within one unit, `2⁻¹⁶` (BT.2020's green carries the spare
    unit that makes the sum exact, `0.59` units off).
  - **Precision.** It stays `f32`. Luma and the gain are capped at `f32::MAX`, so a saturating
    curve cannot produce `∞/∞` or `0·∞`.
- **A plain-data operator selection (#1103, settled).** The operators stay separate types, and a
  runtime- or C-selected operator goes through a second, flat route to them: the fieldless
  `#[repr(u8)]` `ToneOperator` plus a `Copy` `ToneParams` record (one curve parameter whose
  meaning the selector fixes — `Clamp`'s max, `Exposure`'s gain, `ReinhardExtended`'s and
  `Hable`'s white, `Drago`'s `world_max`, `Bt2390`'s source white — Drago's bias, `Bt2390`'s
  three further luminances, and every `CurveToneMapper` setting).
  `ToneParams::mapper` builds a `CurveToneMapper<BuiltinCurve>` through the operators' own
  constructors and the mapper's own builders, so validation lives once and a selection maps
  bit-for-bit as the direct construction (tested per operator and mode).
  - **Setters store, the build validates.** Validating in each setter would restate every
    operator's and the mapper's rules; the one validation point is the build, which is also the
    shape a C caller has (fill a struct, call, read a status).
  - **One curve parameter plus named extras, not a per-operator `repr(C)` union or an `[f32; N]`
    array.** Six of the nine operators take a curve parameter — four exactly one, Drago a second
    and `Bt2390` three more — so a named `parameter`, `bias` and the EETF's `target_white` / `source_black` /
    `target_black` cover every operator with no slot whose meaning shifts twice. `Exposure` is
    selected by its linear gain; stops convert with `2^stops` on the caller's side.
  - **`#[repr(u8)]` where `ApplyMode` is `#[repr(u32)]`.** The selector is a byte-sized C tag;
    the discriminants are what is permanent, and both enums pin them by test. The FFI surface
    itself is `gamut-ffi`'s.
- **The HDR-to-SDR helper owns units, not transfer functions (#1360, settled).** `HdrToSdr`
  linearizes with `gamut-color`'s `pq_eotf` or `hlg_inverse_oetf`, runs a `ToneMapper`, and encodes
  with `standard_oetf_for` the target. What it adds is the two numbers that join the crates.
  - **Reference white, in cd/m², is the mapper's input `1.0`; output white is the mapper's output
    for SDR signal `1.0`.** They are separate because the operators differ: `CurveToneMapper` is
    documented relative to 100 cd/m² with a target peak of `1`, the defaults here, while `Bt2390`
    and `Bt2446a` are in cd/m² on both sides (`1` and the target peak). `gamut-color`'s
    `bt2020_pq_to_sdr` uses 203 instead, which `with_reference_white(203.0)` selects.
  - **The content peak stays the mapper's.** Every operator already takes one, in its own unit; a
    second copy here could disagree with it.
  - **It takes a `ToneMapper`, not a bare `ToneCurve`.** `CurveToneMapper` is the crate's one route
    from a curve to a pixel, and it is where the mode, peaks and desaturation are chosen.
  - **Sources are PQ and HLG only; targets are the SDR code points and `Linear`.** Every other pair
    is refused. `Linear` output is the seam for a caller who converts primaries before encoding.
  - **HLG is scene light.** `gamut-color` has the inverse OETF and no OOTF, so an HLG pixel is
    scaled to `hlg_peak` (default 1000 cd/m², BT.2100's nominal peak) without the system gamma.
  - **Signals are `f32`** like the mapper buffers (#1102), widened for the `f64` transfer functions.
    The input signal and the normalized output are clamped to `[0, 1]`, the domain those functions
    are defined on.
- **Composition stays a closure.** `|x| b.map(a.map(x))` composes curves today; a `then`
  combinator would be additive if ergonomics ever demand it.

## Deferred (all additive — none blocks v1)

| Item | Notes | Status |
|------|-------|--------|
| Curve-composition combinators | e.g. `curve.then(other)` as a provided trait method; today compose with a closure: `\|x\| b.map(a.map(x))`. | ☐ |
| Other filmic fits | The Narkowicz ACES fit ships; the Stephen Hill fit needs RRT/ODT matrices (colour-coupled), so it would be a new, non-scalar API. | ☐ |
| HLG display OOTF in `HdrToSdr` | BT.2100's system gamma belongs with the other transfer functions in `gamut-color`, which does not ship it; until then HLG reaches the mapper as scene light. | ☐ |
| ICtCp and Y′C′bC′r application of `Bt2390` | BT.2408 Annex 5's two remaining application options need a colour-space conversion, which the crate's scope excludes; `Bt2390::mapper` and its `ToneOperator::Bt2390` selection (#1308) cover the R′G′B′, YRGB and maxRGB options. Not planned. | ☐ |
| Plain-data selection of `Bt2446a` | `ToneParams::mapper` builds a `CurveToneMapper` over a curve, and Method A is not a curve, so a runtime or C route to it needs a mapper-level selector. Not planned until a consumer asks. | ☐ |

## Out of scope

`gamut-tonemap` is deliberately a tone-mapping *math* library — scalar curves, their application to a linear RGB pixel, and the `HdrToSdr` composition of the two with `gamut-color`'s transfer functions. The following are **not** provided here
— they belong to the surrounding pipeline (`gamut-color`, the codec crates):

- Colour-space conversion, gamut mapping, white-point adaptation.
- Transfer functions themselves (EOTF/OETF): `HdrToSdr` linearizes and re-encodes by calling
  `gamut-color`'s, and none is defined here.
- Pixel I/O and alpha handling: apply a curve, a `ToneMapper` or `HdrToSdr` to the RGB channels while
  preserving alpha in the caller.
- The full ACES RRT+ODT transform (colour-space-coupled).

## Validation

Inline unit tests: per-operator fixed points plus independent golden values transcribed from the
primary sources, monotonicity grids, constructor-rejection cases (including parameters whose
*derived* math degenerates), one adversarial f32-extremes sweep (never-NaN / non-negative at
`{0, 1e20, f32::MAX}` for all nine operators), the Reinhard ↔ `gamut-color` cross-check, and
one `*_tracks_f64_oracle` test per operator holding its `f32` `map` to an independent `f64`
evaluation of the published formula across the whole `f32` input range (bound above, under the
f32 decision). `ToneParams` is held, per operator and in every mode, to bit-identical curves and
mappers against the direct construction, with every setting off its default. `CurveToneMapper` has inline tests for every mode, builder and rejection. Its
max-RGB mode with desaturation is held by `tests/ffmpeg_desat_golden.rs` to an `f64`
transcription of ffmpeg's `tonemap()`. That sweep covers the hable, reinhard, linear and clip
curves, four peaks, four desat strengths and 11³ pixels, within 32 f32 ULPs of the output scale.
Five literal goldens were computed independently from the same formula. `Bt2390` is held to
golden values computed from BT.2408-8 Annex 5's Steps in `f64` outside the crate (no-lift,
lifted, and sub-zero-knee configurations), to an in-test `f64` transcription with its own ST 2084
pair across the `f32` input range, and its `mapper()` to `map` exactly in each mode. `Bt2446a` is
held to golden values computed from BT.2446-1 §4.1's Tables 2 and 3 in `f64` outside the crate
(greys, primaries and mixed colours at 1000 → 100 and 4000 → 200 cd/m²), to an in-test literal
`f64` transcription that solves BT.2020's `Y′C′bC′r` derivation per channel over a 10³-pixel grid
at five peak pairs, and its knee to the printed branch at each boundary value.

There is no external oracle for this crate's *shape* — the `f64` formula pins values, not the
laws a custom curve must keep — so the `ToneCurve` contract itself is the authority and
`src/invariants.rs` states it as executable laws — non-negative and never NaN, monotonic
non-decreasing, and `map_slice` as elementwise order-independent `map`. For `ToneMapper` the laws
are never-NaN/non-negative channels, `map_rgb_slice` as pixelwise `map_rgb`, one common gain (hue
kept) in the luminance and max-RGB modes, and a grey source peak mapping to the target peak.
`Bt2390` is driven through the curve laws (monotonicity wherever `is_monotonic` holds), the mapper
laws through `mapper()` in every mode, and its own law: unlifted, the source white lands on the
target white and everything above it on the same value. `Bt2446a` is driven through the mapper
laws (never NaN or negative, `map_rgb_slice` pixelwise) and two of its own: a grey stays grey,
bit for bit, and a grey at the source peak lands on the target peak with every brighter grey on
the same pixel. Those laws are driven by
pinned-seed `proptest` properties here and are the attachment point for the out-of-tree fuzz tier
(`test-support`); see `docs/testing.md`. The per-operator tests above pin *where* each curve goes,
the laws pin *what shape* it has everywhere.

**Drago's monotonicity is conditional (#439, resolved).** `Drago::map` transcribes Eq (4)
faithfully, and Eq (4) is not monotonic non-decreasing on `[0, world_max]` for every parameter
pair the constructors accept: the denominator `ln(2 + 8·(x/world_max)^k)` outgrows the numerator
`ln(x + 1)` over a band of `x`, so monotonicity needs `bias` to rise with `world_max`. The
transcription was checked first and cleared — the paper prints `log(0.5)` as the bias base in both
Eq (3) and Eq (4), and base `0.8` is strictly worse — so what was wrong was the blanket promise in
the docs. `Drago::is_monotonic` now states the condition as a predicate
(`world_max·10·ln 10 ≥ 8k(world_max+1)ln(world_max+1)`, `k = ln bias / ln 0.5`), and the
`invariants` properties drive it in both directions over the full accepted parameter range: that
the curve really is monotonic wherever the predicate says so, and that a decrease really is there
wherever it says not. At the default bias the ceiling is `world_max ≈ 2.1e5`, against the paper's
own worked example of 230 cd/m². Derivation and the measured table: `references/tonemap/README.md`.

`HdrToSdr` is held bit for bit by `tests/pipeline.rs` to the same pipeline composed by hand from the
public `gamut-color` and `gamut-tonemap` items, over 11³ signals for PQ and HLG, curve-based and
cd/m² mappers, and default and non-default units; its rejections and clamps are inline tests.

Divan benches cover `map_slice` throughput for every operator and `map_rgb_slice` for
`CurveToneMapper` in each mode (`cargo bench -p gamut-tonemap`).
Gates: `mise run test` / `lint` (`clippy -D warnings`, `missing_docs` fatal) / `fmt-check` /
`coverage` (≥ 80%) / `mise run mutants-crate gamut-tonemap`.

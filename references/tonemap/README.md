# Tone-mapping operators — source of truth (issue #188)

This directory records the authoritative definitions for every tone-mapping operator implemented by
`gamut-tonemap`, together with their primary-source citations. Each coefficient and formula baked
into the code is transcribed here so the literals can be audited against the source rather than
trusted by copy-paste. The built-in operators are implemented **clean-slate** from these published
definitions, not wrapped from a C library.

The reference white-luminance levels these operators normalize against (HDR 203 cd/m², SDR
100 cd/m², PQ peak 10 000 cd/m²) are defined once in `gamut_core::luminance` and documented under
`references/color/README.md` (ITU-R BT.2408, SMPTE ST 2084 / ITU-R BT.2100).

> Determinism note: `gamut-tonemap` evaluates these in **`f32`** scalar math (Tier-1, correctness
> only) using `std` `powf`/`ln`/`log10`. Golden values below are computed in higher precision; the
> crate's tests compare to them within a small `f32` tolerance.

---

## Vendored primary sources

Freely-published / openly-licensed primary sources are vendored alongside this README so the
literals can be audited offline.

| file | source |
|------|--------|
| `reinhard-2002-photographic-tone-reproduction.pdf` | Reinhard, Stark, Shirley, Ferwerda, "Photographic Tone Reproduction for Digital Images", SIGGRAPH 2002 — Univ. of Utah tech report UUCS-02-001 (freely published); DOI <https://doi.org/10.1145/566654.566575> |
| `drago-2003-adaptive-logarithmic-mapping.pdf` | Drago, Myszkowski, Annen, Chiba, "Adaptive Logarithmic Mapping For Displaying High Contrast Scenes", Eurographics 2003 / CGF 22(3) — © Eurographics; author copy via MPI Informatik (`resources.mpi-inf.mpg.de/tmo/logmap/`) |
| `aces-filmic-narkowicz.html` | Krzysztof Narkowicz, "ACES Filmic Tone Mapping Curve", 2016-01-06 — <https://knarkowicz.wordpress.com/2016/01/06/aces-filmic-tone-mapping-curve/> (author releases the code as **CC0 / MIT**) |
| `uncharted2-hable-filmicworlds.html` | John Hable, "Filmic Tonemapping Operators", filmicworlds.com, 2010-05-05 (GDC 2010 "Uncharted 2: HDR Lighting") — <http://filmicworlds.com/blog/filmic-tonemapping-operators/> |

Cross-referenced (not duplicated here): `references/color/itu-r-bt2408-8.pdf` (HDR Reference White
203 cd/m²) and the SMPTE ST 2084 PQ constants transcribed in `references/color/README.md`.

The official **ACES** system (the curve below only *approximates*) is the Academy Color Encoding
System, <https://github.com/ampas/aces-dev> — not vendored; the Narkowicz fit is the immediate
provenance of the coefficients.

---

## Reinhard — global photographic operators (2002)

Source: Reinhard et al. 2002, §3.1 "Initial luminance mapping" (verified 2026-06). Code:
`gamut_tonemap::{Reinhard, ReinhardExtended}`.

**Simple operator, Eq (3):**

```
L_d = L / (1 + L)
```

Maps `[0, ∞) → [0, 1)`. High luminances are scaled by ≈`1/L`, low luminances by ≈`1`; the
denominator is a graceful blend, guaranteeing all luminances land in a displayable range.

**Extended operator (allows high luminances to burn out), Eq (4):**

```
L_d = L · (1 + L / L_white²) / (1 + L)
```

`L_white` is "the smallest luminance that will be mapped to pure white" (`map(L_white) = 1`). Setting
`L_white` to the scene maximum `L_max` or higher avoids burn-out; as `L_white → ∞` the operator
reverts to Eq (3).

`gamut-tonemap` default `DEFAULT_REINHARD_WHITE = 2.03` = BT.2408 HDR Reference White (203 cd/m²) /
SDR diffuse white (100 cd/m²). Golden: `Reinhard.map(1)=0.5`, `map(3)=0.75`;
`ReinhardExtended{4}.map(4)=1.0`, `map(2)=0.75`.

**Evaluation note — factored form.** With `t = L / (1 + L)`, Eq (4) is evaluated as
`t + L · (t / L_white²)`, algebraically identical to the printed form:

```
L · (1 + L / L_white²) / (1 + L)  =  L/(1 + L) + L · L / ((1 + L) · L_white²)
                                  =  t + L · (t / L_white²)
```

Two overflows and one underflow are avoided, and they are different:

- The direct numerator `L · (1 + L / L_white²)` overflows for huge `L` even when the exact result
  fits (e.g. `L = f32::MAX`, `L_white = 2.03`: exact `≈ 8×10³⁷`). `t` is bounded by 1, which fixes
  that.
- The quotient `L / L_white²` overflows *on its own* for `L_white` near the bottom of the
  construction domain below, even where the whole expression fits comfortably. Dividing `t < 1`
  instead of `L` fixes that: `t / L_white²` is at most `1 / f32::MIN_POSITIVE ≈ 8.5×10³⁷`, finite
  for every admitted `L_white`, and the product with `L` then overflows only where the exact
  second term does. The largest admitted `L_white` that used to overflow was
  `1.7141993×10⁻¹⁹`, at `L = 10`, where the exact value is `≈ 3.09×10³⁸` — inside f32 with room
  to spare (#471).
- The intermediate association `t + (L·t) / L_white²` fixed that overflow but formed
  `L·t ≈ L²` first, which underflows to zero for `L` near `f32::MIN_POSITIVE` while
  `L² / L_white²` is still a visible share of the result at small `L_white`: at
  `L_white = 1.7141993×10⁻¹⁹`, `L = f32::MIN_POSITIVE`, it dropped 40% of the exact value
  (#1253). Dividing before multiplying keeps that term: `t / L_white²` is then of order
  `L / L_white²`, not below the subnormal range, and `L ·` it lands on the f32 grid like any
  other product.

What remains saturates to `+∞` only when the exact value genuinely exceeds f32 range, which the
`ToneCurve` contract permits, and the f32 result tracks an f64 evaluation of the printed form
within `8 · f32::EPSILON` relative error (plus four subnormal steps absolute) at every white the
oracle probes, from the smallest admitted (`≈ 1.0842022×10⁻¹⁹`) to `1.8×10¹⁹`. Every golden above is bit-identical under each form, and
`map(L_white)` lands on exactly `1.0` at the extreme white points (the first, #471-era order
returned `0.99999994` there).

**Construction domain.** `L_white²` (the divisor) must be a normal f32, i.e. `L_white` roughly
within `[1.1×10⁻¹⁹, 1.8×10¹⁹]`: a square that underflows to zero or subnormal makes the division
blow up at moderate `L`, and one that overflows to `∞` silently breaks the `map(L_white) = 1`
fixed point.

> Note: Reinhard's key-value pre-scale (Eq 1–2, `L = (a/L̄_w)·L_w`, an exposure/auto-exposure step)
> is **not** part of these operators — `gamut-tonemap` models it with the composable `Exposure`
> operator (below) so each curve stays a pure `f32 → f32` map.

---

## Exposure — pre-scaling

Source: standard photographic exposure convention (powers of two / "stops"; APEX system). Code:
`gamut_tonemap::Exposure`.

```
map(x) = x · gain          gain = 2^stops      (one stop doubles exposure)
```

A composable linear gain applied before a curve. Models Reinhard's key scaling, the ACES "×0.6"
input pre-exposure, and Hable's "×2.0" exposure bias as an explicit operator rather than a hidden
constant. Golden: `Exposure::new(2).map(3)=6`; `Exposure::from_stops(1).scale()=2`.

---

## ACES filmic — Narkowicz approximation (2016)

Source: Narkowicz 2016 (`aces-filmic-narkowicz.html`, verified 2026-06), license CC0/MIT. Code:
`gamut_tonemap::Aces`.

```
ACESFilm(x) = saturate( (x·(a·x + b)) / (x·(c·x + d) + e) )
a = 2.51   b = 0.03   c = 2.43   d = 0.59   e = 0.14
```

`saturate` clamps to `[0, 1]`. This is a **luminance-only rational fit** to `ODT(RRT(x))` sampled in
REC.709 / D65 (display gamma 2.4 removed); it is **not** the official ACES RRT+ODT transform (which
is colour-space-coupled — AP0/AP1 matrices, glow/red modifiers — and out of scope for a scalar
curve). The input is assumed pre-exposed (so `1 → ≈0.8`); apply `Exposure::new(0.6)` first to match
the original ACES curve. Golden: `map(0)=0`, `map(0.5)≈0.616307`, `map(1)≈0.803797`, `map(1e6)→1`
(saturates; the unclamped limit is `a/c ≈ 1.033`).

**Evaluation note — saturation clamp.** The unclamped rational is `≥ 1` exactly when
`numerator − denominator = (a−c)·x² + (b−d)·x − e = 0.08x² − 0.56x − 0.14 ≥ 0`, i.e. for
`x ≥ (0.56 + √(0.56² + 4·0.08·0.14)) / (2·0.08) ≈ 7.2417`. Under `saturate`, every such input maps
to exactly `1.0`, so the implementation evaluates the rational at `min(x, 8)` — branchless, keeping
the per-sample loop vectorizable — with ample margin: the unclamped value at `x = 8` is `≈ 1.0031`,
thousands of f32 ULPs above 1, so the saturate still lands on exactly `1.0`. Without the argument
clamp both quadratics overflow f32 for `x ≳ 2×10¹⁹`, yielding `inf/inf = NaN`.

---

## Hable / Uncharted 2 filmic (2010)

Source: Hable 2010 (`uncharted2-hable-filmicworlds.html`, verified 2026-06). Code:
`gamut_tonemap::Hable`.

```
partial(x) = ((x·(A·x + C·B) + D·E) / (x·(A·x + B) + D·F)) − E/F
A = 0.15 (shoulder strength)   B = 0.50 (linear strength)   C = 0.10 (linear angle)
D = 0.20 (toe strength)        E = 0.02 (toe numerator)     F = 0.30 (toe denominator)
W = 11.2 (linear white point)

map(x) = partial(x) / partial(W)
```

White-point normalized so `map(W) = 1` and `map(0) = 0`. The original presentation additionally
applied an exposure bias of 2.0 (`curr = partial(2·x)`) — modelled here by composing
`Exposure::new(2.0)` — and a final `pow(·, 1/2.2)` display re-encode, which belongs to the target
transfer function (`gamut-color`), not the tone curve. Default `W = DEFAULT_HABLE_WHITE = 11.2`.
Golden (`W = 11.2`): `map(0)=0`, `map(1)≈0.304300`, `map(4)≈0.713240`, `map(11.2)=1`.

**Evaluation note — argument clamp.** `partial` clamps its argument to `10¹⁸` before evaluating.
Expanding the rational, `partial(x) = (1 − E/F) − ((B − C·B)/A)/x + O(1/x²) ≈ 0.93̅ − 3/x`, so at
`x = 10¹⁸` the curve sits `3×10⁻¹⁸` below its horizontal asymptote — some ten orders of magnitude
inside one f32 ULP (`≈ 6×10⁻⁸` at `0.93`); `partial(10¹⁸)` and `partial(9×10¹⁸)` are bit-identical
in f32. Without the clamp the quadratics overflow to `inf/inf = NaN` for `x ≳ 1.5×10¹⁹`. Clamping
inside `partial` also covers the `partial(W)` normalizer for absurdly large white points.

> Hable later (2017, "Filmic Tonemapping with Piecewise Power Curves") proposed a different,
> piecewise operator; the curve above is the original 2010 Uncharted 2 operator.

---

## Drago — adaptive logarithmic mapping (2003)

Source: Drago et al. 2003, §3 (verified 2026-06). Code: `gamut_tonemap::Drago`.

Bias power function, Eq (3) (Perlin & Hoffert):

```
bias_b(t) = t^(log(b) / log(0.5))
```

Main tone-mapping function, Eq (4):

```
L_d = (L_dmax · 0.01) / log10(L_wmax + 1)  ·  log(L_w + 1) / log( 2 + ((L_w / L_wmax)^(log(b)/log(0.5))) · 8 )
```

- `L_w` — world (scene) luminance; `L_wmax` — maximum scene luminance (`world_max`).
- `L_dmax` — maximum display luminance; the paper uses **100 cd/m²** (CRT reference), so
  `L_dmax · 0.01 = 1` and `L_d` is display-relative in `[0, 1]`.
- `b` — bias, useful range **[0.5, 1.0]**, default **0.85** (`DEFAULT_DRAGO_BIAS`). For `b < 0.7` the
  output can exceed 1.0 (the display clamps to `L_dmax`); `map` is a faithful, clamp-free
  transcription of Eq (4).
- The numerator/denominator log base cancels (Eq 2, change of base), so `ln` is used; only the
  `log10(L_wmax + 1)` normalization is base-specific.

Fixed points: `map(0) = 0` and `map(L_wmax) = 1`. Golden (`L_wmax = 100`, `b = 0.85`):
`map(10) ≈ 0.630858`. Golden through `with_bias` (`L_wmax = 100`, `b = 0.5`, making the bias
exponent exactly 1): `map(10) = ln(11) / ln(2 + (10/100)·8) / log10(101) = ln(11) / ln(2.8) /
log10(101) ≈ 1.161946` (> 1 as expected for `b < 0.7`).

**Construction domain.** `world_max` must be large enough that `world_max + 1 > 1` in f32
(`world_max ≳ 6×10⁻⁸`); below that the `log10(L_wmax + 1)` normalizer collapses to zero and Eq (4)
degenerates (`map(0)` would evaluate `inf · 0 = NaN`). The bias exponent and the normalizing
prefactor are computed once at construction (identical expressions, identical f32 values — pure
hoisting). Inputs are meaningful on the paper's domain `[0, L_wmax]`; outside it the curve stays
finite and non-NaN but is no longer a faithful reading of the model.

**Monotonicity is conditional (#439).** Eq (4) is not monotonic non-decreasing on `[0, L_wmax]`
for every parameter pair, and this is a property of the published formula, not of the crate's
transcription — the base of the bias exponent is `log(0.5)` in both Eq (3) and Eq (4) as printed,
with no `log(0.8)` variant anywhere in §3, and substituting `0.8` makes matters strictly worse
(it breaks monotonicity even at `L_wmax = 100`, where base `0.5` is clean).

Differentiating Eq (4): with `w = 8·(L_w/L_wmax)^k` and `k = log(b)/log(0.5)`, the derivative is
non-negative at `L_w` exactly when

    L_w · (2 + w) · ln(2 + w)  ≥  (L_w + 1) · ln(L_w + 1) · k · w

The tightest point of that on the domain is the top, `L_w = L_wmax`, where `w = 8`, giving the
closed form `gamut_tonemap::Drago::is_monotonic` evaluates:

    L_wmax · 10 · ln(10)  ≥  8 · k · (L_wmax + 1) · ln(L_wmax + 1)

The endpoint being the binding point is a numerical result rather than an analytic one: the ratio
of the two sides is *not* monotone in `L_w` (its `(2+w)ln(2+w)/w` factor dips near `w ≈ 3.2` and
rises again by `w = 8`), and interior minima up to 7% below the endpoint do occur. What was
checked is the thing that matters — that no interior minimum crosses 1 before the endpoint does.
Binary-searching the flip point of the closed form against a 40 000-point sweep of the exact
condition puts the two within six significant figures for every bias from 0.5 to 0.99, and the
closed form never permits a `L_wmax` the sweep rejects.

The resulting ceilings, which the `Drago` rustdoc reproduces:

| `b` | monotonic for `L_wmax` up to |
|---|---|
| 0.50 | 13.6 |
| 0.70 | 262 |
| 0.80 | 7.63 × 10³ |
| 0.85 (default) | 2.14 × 10⁵ |
| 0.90 | 1.67 × 10⁸ |
| 0.95 | 7.79 × 10¹⁶ |

The paper's own worked example is `L_wmax = 230 cd/m²` (Figure 5), so the default configuration
has three orders of magnitude of headroom. Note also that the paper divides `L_w` and `L_wmax` by
the world adaptation luminance `L_wa` before Eq (4) (§3.1), which `gamut-tonemap` deliberately
defers to `Exposure` — an unnormalized `L_wmax` of 10⁶ is not a case the paper contemplates.

---

## ffmpeg `tonemap`: desaturation and max-RGB application

Source: FFmpeg `libavfilter/vf_tonemap.c`, function `tonemap()`, at commit
`b8c699bfbebd889d7795fb07bd7679b84ab366fb` (<https://github.com/FFmpeg/FFmpeg/blob/b8c699bfbebd889d7795fb07bd7679b84ab366fb/libavfilter/vf_tonemap.c>;
LGPL-2.1+, so not vendored — the formula is transcribed). Luma coefficients: `libavutil/csp.c`,
`[AVCOL_SPC_BT709] = { AVR(0.2126), AVR(0.7152), AVR(0.0722) }`. Code:
`gamut_tonemap::{CurveToneMapper, ApplyMode::MaxRgb}`; test:
`crates/gamut-tonemap/tests/ffmpeg_desat_golden.rs`.

Per pixel, on linear RGB normalized to reference white (`peak` is in units of 100 cd/m²,
`REFERENCE_WHITE` in `libavfilter/colorspace.h`):

```
if desat > 0:                                   // option "desat", default 2
    Y          = kr·r + kg·g + kb·b
    overbright = max(Y − desat, 1e-6) / max(Y, 1e-6)
    c          = c·(1 − overbright) + Y·overbright     for c in r, g, b   (MIX)
sig_orig = max(max(r, g, b), 1e-6)
sig      = curve(sig_orig)                      // see below
c        = c · sig / sig_orig                   for c in r, g, b
```

The curves (`param` as `init()` leaves it: unset → 1.0, except `reinhard`, whose user value `p`
becomes `(1 − p) / p`, and `gamma`/`mobius`, which default to 1.8/0.3):

| `tonemap=` | `curve(sig)` | as `CurveToneMapper` |
|---|---|---|
| `linear` | `sig · param / peak` | `Linear`, target peak `param` |
| `clip` | `clamp(sig · param, 0, 1)` | `min(param·x, 1)`; equal when `peak · param ≥ 1` |
| `hable` | `hable(sig) / hable(peak)` (Hable's `partial`, constants as above) | `Hable` (white cancels) |
| `reinhard` | `sig / (sig + param) · (peak + param) / peak` | `Reinhard` of `x / param` |
| `gamma`, `mobius` | not of the `f(sig) / f(peak)` form | — |

`CurveToneMapper` generalizes the normalization to `target_peak · f(x) / f(source_peak)` for any
scalar curve, and adds two driving signals ffmpeg does not have (per channel, and luma — the
latter as in libplacebo). It keeps both `1e-6` floors as written, including the consequence that a
pixel with `Y < 1e-6` desaturates fully (`overbright = 1e-6 / 1e-6 = 1`). Its luma weights are
`gamut_core`'s fixed-point ones (`W / 65536`; the BT.709 defaults each within `2⁻¹⁷` of the
decimal, the other tables within one unit, `2⁻¹⁶`, since BT.2020's green carries the spare unit
that makes the sum exact), the one intended departure from the source.

---

## BT.2390 EETF — PQ display mapping

Source: **Report ITU-R BT.2408-8, Annex 5, "Displaying PQ – calculating the EETF"** (pp. 66–67;
§3.1.1 introduces it), vendored at `references/color/itu-r-bt2408-8.pdf` (verified 2026-12). Code:
`gamut_tonemap::Bt2390`; issue #1254.

The curve is known as the BT.2390 EETF because Report ITU-R BT.2390 carried it, in §5.4 "Display
mapping", through revision 8 (2020). The current revision, **BT.2390-11 (03/2023)**, reduces §5.4
to a paragraph that sends the reader to Recommendation ITU-R BT.814 and Reports ITU-R BT.2408 and
BT.2446, and the Steps below are now printed in BT.2408. BT.2390 is therefore not vendored: the
text that defines the curve is BT.2408-8's, already in `references/color/`, and the formulas are
transcribed here with its step numbers. The curve is unchanged from BT.2390-8 §5.4.

`EOTF⁻¹` is the SMPTE ST 2084 / BT.2100 PQ inverse EOTF (luminance in cd/m² → PQ signal), whose
constants are in `references/color/README.md`. `LB`, `LW` are the mastering display's black and
white; `Lmin`, `Lmax` the target display's, "including ambient". Where the mastering display is
unknown, the Annex says to use `LB = 0`, `LW = 10 000`.

```
Step 1:  E1     = (E′ − EOTF⁻¹[LB]) / (EOTF⁻¹[LW] − EOTF⁻¹[LB])
         minLum = (EOTF⁻¹[Lmin] − EOTF⁻¹[LB]) / (EOTF⁻¹[LW] − EOTF⁻¹[LB])
         maxLum = (EOTF⁻¹[Lmax] − EOTF⁻¹[LB]) / (EOTF⁻¹[LW] − EOTF⁻¹[LB])
Step 2:  KS = 1.5·maxLum − 0.5
         b  = minLum
Step 3:  E2 = E1                  for E1 < KS
         E2 = P[E1]               for KS ≤ E1 ≤ 1
         E3 = E2 + b·(1 − E2)⁴    for 0 ≤ E2 ≤ 1
Step 4:  P[B] = (2T³ − 3T² + 1)·KS + (T³ − 2T² + T)·(1 − KS) + (−2T³ + 3T²)·maxLum
         T[A] = (A − KS) / (1 − KS)
Step 5:  E4 = E3·(EOTF⁻¹[LW] − EOTF⁻¹[LB]) + EOTF⁻¹[LB]
```

The Annex then lists where the EETF may be applied: ICtCp (`I`), Y′C′bC′r (`Y′`), **YRGB**
(`Y = 0.2627R + 0.6780G + 0.0593B`, `Y2 = EOTF(EETF(EOTF⁻¹(Y1)))`, RGB scaled by `Y2/Y1`),
**R′G′B′** (per PQ component) and **maxRGB** (`M = max(R, G, B)`, RGB scaled by `M2/M1`). Table A5.1:
only R′G′B′ and maxRGB stay inside the target colour volume. `Bt2390` is the scalar
`EOTF ∘ EETF ∘ EOTF⁻¹` over linear cd/m², and `Bt2390::mapper` drives it through
`CurveToneMapper` as the R′G′B′ (`PerChannel`), YRGB (`Luminance`, BT.2020 weights) and maxRGB
(`MaxRgb`) options, with desaturation off and peaks that make its normalization exactly 1. The
ICtCp and Y′C′bC′r options need a colour-space conversion and are not provided here.

**Domain choices the Annex leaves open.** These are the transcription's only departures from the
literal Steps, each where the Annex states no value:

- `E1` is clamped to `[0, 1]`, the interval Step 3 defines `E2` on: input above `LW` maps as `LW`
  does, input below `LB` as `LB` does.
- No knee when `maxLum ≥ 1` (a target at least as bright as the source). At `maxLum = 1` exactly,
  `KS = 1` and Step 4's `T = (1 − KS)/(1 − KS)` is `0/0` at `E1 = 1`; the spline's limit there is
  the identity, which is what Step 3's first branch already gives on `E1 < 1`.
- `E2` is clamped at `0` from below. For `maxLum < 1/3`, `KS < 0` and the spline dips below zero
  at `E1 = 0` (`P[0] ≈ −0.0024` for `LW = 10 000`, `Lmax = 10`); Step 3 states the lift only over
  `0 ≤ E2 ≤ 1`, and the EOTF of the resulting negative PQ value is undefined (NaN in `powf`).
- Steps 3–4 are evaluated as `E2 = E1 + ½(1 − maxLum)·T²·(T − 3)` with `T` floored at `0`.
  Expanding Step 4 with `KS = 1.5·maxLum − 0.5` (so `1 − KS = 1.5(1 − maxLum)`), the `T³`
  coefficient is `2KS + (1 − KS) − 2·maxLum = ½(1 − maxLum)`, the `T²` coefficient
  `−3KS − 2(1 − KS) + 3·maxLum = −1.5(1 − maxLum)`, and the rest is `KS + T(1 − KS) = E`:
  `P[E] = E + ½(1 − maxLum)·T²·(T − 3)`, which is `≤ E` on `T ∈ [0, 1]`. The correction and its
  slope vanish at `T = 0`, so flooring `T` there gives `E1` below the knee and `P[E1]` from it on
  — the printed piecewise function, without a comparison at the join (the crate's `f64` oracle
  test evaluates the printed polynomial and the branch literally).

**Monotonicity is conditional.** The knee is monotone for every `maxLum < 1`: in `E1` the
segment runs from `(KS, KS)` to `(1, maxLum)`, a secant slope of `(maxLum − KS)/(1 − KS) = 1/3`,
with end slopes `1` and `0` — Fritsch–Carlson `α = 3, β = 0`, the boundary of the monotone region
(and `P[E] − E` above has no interior zero). The lift has slope
`dE3/dE2 = 1 − 4b·(1 − E2)³`, smallest at `E2 = 0`, which every curve reaches; so the EETF is
monotonic exactly when `b = minLum ≤ 1/4` (`Bt2390::is_monotonic`). For `LB = 0`, `LW = 1000`
that is `Lmin ≲ 1.99 cd/m²`; over the full PQ range, `Lmin ≲ 5.15 cd/m²`. A negative `b`
(`Lmin < LB`, a black lowered rather than lifted) keeps the slope above 1.

**Precision.** The PQ pair is `gamut_color::transfer::{pq_oetf, pq_eotf}` (`f64`), and Steps 1–5
run in `f64` between them; the output is narrowed to `f32` once.

Golden values, computed from the Steps above in `f64` by a script independent of the crate (not
by its code), in cd/m²:

| `LB`, `LW` → `Lmin`, `Lmax` | `KS` | `b` | `map(x)` |
|---|---|---|---|
| 0, 1000 → 0, 100 | 0.513687 | 0 | `map(10) = 10`, `map(100) ≈ 69.4544030357`, `map(203) ≈ 88.2436405386`, `map(500) ≈ 98.9468713182`, `map(1000) = 100` |
| 0.005, 4000 → 0.1, 600 | 0.651359 | 0.0532515 | `map(0.005) = 0.1`, `map(0.1) ≈ 0.327189832804`, `map(1) ≈ 1.5759090991`, `map(10) ≈ 11.3482697424`, `map(203) ≈ 204.594175036`, `map(1000) ≈ 538.228891502`, `map(4000) ≈ 600.764591285` |
| 0, 10 000 → 0, 10 | −0.0504521 | 0 | `map(0) = 0`, `map(0.001) ≈ 3.20123324279e-4`, `map(1) ≈ 0.462406674474`, `map(100) ≈ 6.23460426449`, `map(10 000) = 10` |

The second row shows the lift reaching the white end: `map(LW)` exceeds `Lmax` by the
`b·(1 − maxLum)⁴` term.

---

## Cross-reference

- Luminance reference levels: `gamut_core::luminance`; provenance in `references/color/README.md`
  (ITU-R BT.2408 HDR Reference White; SMPTE ST 2084 PQ peak).
- The `Reinhard` operator is cross-checked at test time against `gamut-color`'s `bt2020_pq_to_sdr`
  (which applies the same `L/(1+L)` step) so the two crates' implementations are proven to agree.

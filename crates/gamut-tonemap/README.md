# gamut-tonemap

`gamut-tonemap` provides the mathematical primitives to tone map HDR signals into a target range,
with a small set of built-in tone curves and an extension trait so you can plug in your own.

## Goals

Part of the [gamut](../../README.md) workspace, this crate exists to provide tone-mapping math that is:

- **Memory-safe.** `#![forbid(unsafe_code)]`; pure `f32` math, no I/O.
- **Clean-slate and self-contained.** Built-in operators are implemented directly from their
  published definitions (Reinhard et al.; ACES/Narkowicz; Hable; Drago et al.; the BT.2390 EETF
  from Report ITU-R BT.2408-8 Annex 5; BT.2446 Method A from Report ITU-R BT.2446-1 §4.1),
  transcribed in
  [`references/tonemap`](../../references/tonemap/README.md), not wrapped from a C library.
- **Layered on shared crates.** Built on [`gamut-core`](../gamut-core) and on
  [`gamut-color`](../gamut-color)'s transfer functions, which are called and never restated here:
  the BT.2390 EETF uses the PQ pair, BT.2446 Method A the BT.1886 EOTF, and `HdrToSdr` the PQ and
  HLG linearization and the SDR re-encoding.

## Use cases

- **HDR-to-SDR conversion** before encoding to an SDR-only target, from PQ or HLG signal to SDR
  signal in one call.
- **Display adaptation** — mapping mastered content to a display's peak luminance.
- **Custom operators** — define a curve once, as a closure or a type, and reuse it across a pipeline.
- **Hue-preserving mapping** — drive a curve from a pixel's luminance or brightest channel, with
  ffmpeg `tonemap`-style desaturation, between the source's and the display's peaks.

## Integration with other gamut libraries

Tone curves operate on **non-negative linear-light** values. The end-to-end HDR→SDR path is:

1. Decode the encoded signal and linearize it. The source transfer function is identified by
   `gamut_color`'s `TransferCharacteristics` (e.g. `Pq`, `Hlg`).
2. Apply a `ToneCurve` from this crate to the linear values.
3. Re-encode through the target SDR transfer function (e.g. `Srgb`).

`HdrToSdr` runs all three steps. The transfer functions of steps 1 and 3 live in
[`gamut-color`](../gamut-color), and curves and mappers know only step 2. Keeping that boundary means
a curve is just `f32 -> f32` and reusable outside any colour pipeline.
Where a scalar curve per channel would shift hue, step 2 is a `ToneMapper` over the whole pixel
instead.

Colour-space conversion, gamut mapping and white-point adaptation are not part of any step: the
output keeps the source's primaries.

## Usage

The whole conversion, from encoded HDR to encoded SDR:

```rust
use gamut_color::cicp::TransferCharacteristics;
use gamut_core::luminance::BT2020_LUMA_WEIGHTS;
use gamut_tonemap::{ApplyMode, Bt2390, CurveToneMapper, Hable, HdrToSdr};

// The mapper's 1.0 is 100 cd/m² by default, so a 1000 cd/m² master peaks at 10.
let hable = CurveToneMapper::new(Hable::default(), 10.0)?.with_luma_weights(BT2020_LUMA_WEIGHTS)?;
let to_srgb = HdrToSdr::new(TransferCharacteristics::Pq, hable)?;
let mut pixels = [[0.6_f32, 0.5, 0.4], [0.75, 0.75, 0.75]];
to_srgb.convert_rgb_slice(&mut pixels);
assert!(pixels.iter().flatten().all(|c| (0.0..=1.0).contains(c)));

// An operator over cd/m² says so: 1.0 in is 1 cd/m², and 100 cd/m² out is SDR white.
let eetf = Bt2390::new(1000.0, 100.0)?.mapper(ApplyMode::MaxRgb)?;
let absolute = HdrToSdr::new(TransferCharacteristics::Pq, eetf)?
    .with_reference_white(1.0)?
    .with_output_white(100.0)?;
let sdr = absolute.convert_rgb([0.6, 0.5, 0.4]);
assert!(sdr[0] > sdr[1] && sdr[1] > sdr[2]);
# Ok::<(), gamut_core::Error>(())
```

An HLG source is linearized to scene light at a chosen peak (`with_hlg_peak`, 1000 cd/m² by
default); BT.2100's display OOTF is not applied. The parts are usable on their own:

```rust
use gamut_tonemap::{Aces, ReinhardExtended, ToneCurve};

// Built-in operator with a white point (the linear value that maps to display white).
let curve = ReinhardExtended::new(4.0)?;
let display = curve.map(2.5);

// Filmic operators are parameterless:
let filmic = Aces.map(2.5);

// Any closure is also a curve, applied in place over a slice.
let gamma = |x: f32| x.powf(1.0 / 2.2);
let mut linear = [0.2_f32, 0.8, 3.0];
gamma.map_slice(&mut linear);
# Ok::<(), gamut_core::Error>(())
```

RGB-aware mapping applies any curve to whole pixels. The defaults are ffmpeg `tonemap`'s:
max-RGB application with `desat = 2`, mapping the source peak onto `1.0`.

```rust
use gamut_core::luminance::BT2020_LUMA_WEIGHTS;
use gamut_tonemap::{ApplyMode, CurveToneMapper, Hable, ToneMapper};

// A 1000-nit BT.2020 master (linear, 1.0 = 100 cd/m²) into SDR, driven by luminance.
let mapper = CurveToneMapper::new(Hable::default(), 10.0)?
    .with_luma_weights(BT2020_LUMA_WEIGHTS)?
    .with_mode(ApplyMode::Luminance);
let sdr = mapper.map_rgb([4.0, 2.0, 0.5]);
assert!(sdr.iter().all(|c| (0.0..=1.0).contains(c)));
# Ok::<(), gamut_core::Error>(())
```

The BT.2390 EETF — the reference PQ display mapping — works in absolute cd/m², between the
mastering display's black and white and the target display's:

```rust
use gamut_tonemap::{ApplyMode, Bt2390, ToneCurve, ToneMapper};

// A 1000 cd/m² master onto a 100 cd/m² display with a 0.1 cd/m² black.
let eetf = Bt2390::new(1000.0, 100.0)?.with_target_black(0.1)?;
assert!(eetf.is_monotonic());
// The lift raises the white end slightly: about 100.69 cd/m².
assert!((eetf.map(1000.0) - 100.69).abs() < 0.01);

// The Report's maxRGB option over a linear BT.2020 pixel in cd/m².
let display = eetf.mapper(ApplyMode::MaxRgb)?.map_rgb([800.0, 400.0, 50.0]);
assert!(display.iter().all(|c| (0.0..=100.69).contains(c)));
# Ok::<(), gamut_core::Error>(())
```

BT.2446 Method A is a `ToneMapper` in its own right: it tone maps the gamma-encoded luma and
corrects the colour differences, from linear BT.2020 cd/m² to linear SDR cd/m²:

```rust
use gamut_tonemap::{Bt2446a, ToneMapper};

// The Report's own case: a 1000 cd/m² master onto a 100 cd/m² SDR display.
let method_a = Bt2446a::new(1000.0, 100.0)?;
let grey = method_a.map_rgb([1000.0; 3]);
assert!(grey.iter().all(|c| (c - 100.0).abs() < 1e-3));
let sdr = method_a.map_rgb([500.0, 200.0, 50.0]);
assert!(sdr[0] > sdr[1] && sdr[1] > sdr[2]);
# Ok::<(), gamut_core::Error>(())
```

A runtime-selected operator, e.g. from a config file or across a C boundary, is a plain-data
`ToneOperator` plus a `Copy` `ToneParams` record, built into the same mapper:

```rust
use gamut_tonemap::{ToneMapper, ToneOperator, ToneParams};

let mapper = ToneParams::new(ToneOperator::Drago, 100.0, 10.0) // Drago, world_max = 100
    .with_bias(0.7)
    .mapper()?;
let sdr = mapper.map_rgb([4.0, 2.0, 0.5]);
assert!(sdr.iter().all(|c| c.is_finite()));
# Ok::<(), gamut_core::Error>(())
```

## Status

The `ToneCurve` trait (with a blanket impl for any `Fn(f32) -> f32`) and nine built-in operators —
`Linear`, `Clamp`, `Exposure`, `Reinhard`, `ReinhardExtended`, `Aces`, `Hable`, `Drago`, and the
BT.2390 EETF `Bt2390` (#1254) — plus their parameter-default constants; the RGB-aware `ToneMapper` trait with `CurveToneMapper`,
`ApplyMode` and `DEFAULT_DESAT` (#1236), and BT.2446 Method A, `Bt2446a`, as a direct
`ToneMapper` (#1255); and the plain-data `ToneOperator` selector with
`ToneParams` and `BuiltinCurve` (#1103), which selects every curve above, `Bt2390` included
(#1308); and `HdrToSdr`, the linearize, map and re-encode conversion over any `ToneMapper` (#1360).
Every item is at the crate root, its one public path.
Each is implemented clean-slate from the primary source documented in
[`references/tonemap`](../../references/tonemap/README.md); `CurveToneMapper`'s desaturation and
max-RGB application transcribe ffmpeg's `tonemap` filter and are held to it by a golden test.
Reachable through the umbrella crate's `tonemap` feature. The v1 surface is **frozen** (issue
#188), and the later additions extend it without changing it; see [STATUS.md](STATUS.md)
for the surface table and settled design decisions.

## Deferred

Not implemented: curve-composition combinators, other filmic fits, and the HLG display OOTF. See [STATUS.md](STATUS.md).

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).

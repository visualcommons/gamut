# jpegli — distance quality control and quantization tables

jpegli is the libjpeg-API JPEG encoder/decoder of the libjxl project. It has no specification of
its own; its source is the reference for every jpegli behaviour `gamut-jpeg` reproduces.

`gamut-jpeg`'s opt-in distance control (`JpegliConfig`, taken by
`JpegEncoder::with_jpegli`, issues #1243 and #1355) transcribes jpegli's quantization-table
construction from these files. The tables are a free encoder choice under T.81 (Annex K's tables
are only examples). This directory records where the constants come from.

## Source and pin

- **libjxl v0.11.2**, the last release that ships jpegli in-tree (0.12 moved it to the separate
  `google/jpegli` repository). It is the same tree `tooling/jpegli-oracle` compiles, from the
  `jpegxl-src` **0.11.4** crates.io package (`libjxl/` inside the package). Upstream:
  `https://github.com/libjxl/libjxl/tree/v0.11.2/lib/jpegli`.
- **Licence:** BSD-3-Clause, `LICENSE` here (libjxl's own, verbatim; SHA-256
  `8405932022a556380c2d8c272eff154a923feb197233f348ce5f7334fb0a5ede`).

| File | What it holds | SHA-256 |
| --- | --- | --- |
| `quant.cc` (vendored verbatim, 768 lines) | `kBaseQuantMatrixXYB`, `kBaseQuantMatrixYCbCr`, `kBaseQuantMatrixStd`, `kGlobalScaleXYB`, `kGlobalScaleYCbCr`, `k420GlobalScale`, `k420Rescale`, `kExponent`, `kDist0`, `DistanceToScale`, `DistanceToLinearQuality`, `SetQuantMatrices` | `7165b08fdeb1798eaadb2681d652ecdeecc4ef182e06144905a40a33c47f808d` |
| `adaptive_quantization.cc` (vendored verbatim, 563 lines) | `ComputeAdaptiveQuantField` and its kernels: `ComputePreErosion`, `FuzzyErosion`, `PerBlockModulations` (`ComputeMask`, `HfModulation`, `GammaModulation`), `RatioOfDerivativesOfCubicRootToSimpleGamma`, `MaskingSqrt`, `FastLog2f`, `FastPow2f` | `2fc85fa689678f5634f223dcff198768678d0047418f4b7936169ab983a1423d` |
| `dct-inl.h` (vendored verbatim, 260 lines) | the `float` DCT (`TransformFromPixels`, `WcMultipliers`), `QuantizeBlock`, `ComputeCoefficientBlock` | `b9248db660fbafcd4fa403a124e1edef247e3ac763c0333ceeb1641e0c3afedc` |
| `color_transform.cc` (vendored verbatim, 547 lines) | `ExtRGBToYCbCr`, the `float` RGB → YCbCr conversion | `55d70a97a83db4f5e9b0ffbbf9b3bdc298c6dfd9f1a63f29c0718d2745cf0ee1` |
| `downsample.cc` (vendored verbatim, 357 lines) | `Downsample2x1`, `Downsample1x2`, `Downsample2x2` | `0cb291d462b7edb29f636bb37e6fc483422095e6c3b4c4d7e878ae54bb071968` |
| `encode_streaming.cc` (vendored verbatim, 259 lines) | `ProcessiMCURow`: the per-block `aq_strength` lookup into the quant field | `548f9154889187963a9056ead8adb1cf2611d52959500143293862f74b3e6534` |
| `lib/jpegli/encode.cc` (not vendored; excerpts below) | `jpegli_set_distance`, `jpegli_quality_to_distance`, `jpegli_use_standard_quant_tables`, `jpegli_set_cicp_transfer_function`, the component-to-table assignment in `jpegli_set_colorspace`, and the defaults `force_baseline = true`, `cicp_transfer_function = 2` | `1d53b6b1a49e63ce0dccb57035ccf4e4b4dc895887f0aa8e11453368b7df88fb` (1274 lines) |

## The parts of `encode.cc` gamut-jpeg relies on

The quality-to-distance mapping, verbatim:

```cpp
float jpegli_quality_to_distance(int quality) {
  return (quality >= 100  ? 0.01f
          : quality >= 30 ? 0.1f + (100 - quality) * 0.09f
                          : 53.0f / 3000.0f * quality * quality -
                                23.0f / 20.0f * quality + 25.0f);
}
```

The distance setter, verbatim. Its one difference from `jpegli_set_quality` is
`add_two_chroma_tables = true`, which gives Cr a third table (destination 2) built from the third
YCbCr base matrix. `cjpegli` (`lib/extras/enc/jpegli.cc`, `EncodeJpeg`) always calls it with
`force_baseline = TRUE`, both for `--distance` and for `-q` after mapping the quality through
`jpegli_quality_to_distance`:

```cpp
void jpegli_set_distance(j_compress_ptr cinfo, float distance,
                         boolean force_baseline) {
  CheckState(cinfo, jpegli::kEncStart);
  cinfo->master->force_baseline = FROM_JXL_BOOL(force_baseline);
  float distances[NUM_QUANT_TBLS] = {distance, distance, distance};
  jpegli::SetQuantMatrices(cinfo, distances, /*add_two_chroma_tables=*/true);
}
```

The component-to-table assignment (`jpegli_set_colorspace`): every component starts on table 0.
YCbCr puts Cb and Cr on table 1, and `SetQuantMatrices` then moves Cr to table 2. XYB (`JCS_RGB`
under `jpegli_set_xyb_mode`) puts X on 0, Y on 1 and B on 2. A grayscale frame is not YCbCr, so
`SetQuantMatrices` takes its third branch: the Annex K luminance table (`kBaseQuantMatrixStd`)
scaled by `0.01 · DistanceToLinearQuality(distance)`.

The two setters behind `JpegliConfig::with_standard_tables` and `JpegliConfig::with_input_transfer`
(issue #1252), verbatim. Both must run before `jpegli_set_defaults`, as `EncodeJpeg` calls them
(`jpegli_use_standard_quant_tables` only outside XYB mode, for `--std_quant`):

```cpp
void jpegli_set_cicp_transfer_function(j_compress_ptr cinfo, int code) {
  CheckState(cinfo, jpegli::kEncStart);
  cinfo->master->cicp_transfer_function = code;
}

void jpegli_use_standard_quant_tables(j_compress_ptr cinfo) {
  CheckState(cinfo, jpegli::kEncStart);
  cinfo->master->use_std_tables = true;
}
```

`SetQuantMatrices` reads both in its YCbCr branch, which `use_std_tables` skips: the frame then
takes the third branch, grayscale's, over both `kBaseQuantMatrixStd` tables (Annex K luminance
and chrominance), and `jpegli_set_colorspace` leaves Cb and Cr on table 1. Otherwise
`kGlobalScaleYCbCr` is multiplied by `.4f` when `cicp_transfer_function` is 16 (PQ,
`kTransferFunctionPQ`) or `.5f` when it is 18 (HLG, `kTransferFunctionHLG`), before the 4:2:0
factor.

## How gamut-jpeg reproduces the arithmetic

`SetQuantMatrices` computes in `float` (IEEE binary32). Each entry is
`max(1, min(round(scale · base[k]), 255))`. For YCbCr and XYB,
`scale = global_scale · DistanceToScale(distance, k)`, times `k420Rescale[k]` for both chroma
tables of a 4:2:0 frame. A 4:2:0 YCbCr frame also multiplies `global_scale` by `k420GlobalScale`.
`DistanceToScale` evaluates `std::pow(kDist0, 1.0 - exp)` in `double` and narrows it to `float`,
and `std::pow(distance, exp)` in `float`. The literals without an `f` suffix
(`kBaseQuantMatrixYCbCr`, `k420Rescale`, `k420GlobalScale`) are `double` constants narrowed to
`float`. `gamut-jpeg` writes them as `f64` and narrows them the same way, so no literal is rounded
differently.

`tooling/jpegli-oracle` checks the result: the tables `jpegli_set_distance` stores in the
compressor equal the DQT `gamut-jpeg` writes, for every colour mode and sampling layout over a
sweep of distances.

## Adaptive quantization (issue #1307)

`JpegliConfig::with_adaptive_quantization` reproduces the coefficients jpegli codes with
`use_adaptive_quantization` (on by default in `cjpegli`). The parts of `encode.cc` that pipeline
relies on, beyond the files vendored above:

- `ReadUint8Row` (`input.cc`) stores each 8-bit sample as its `float` value, `0..=255`.
- `PadInputBuffer` repeats the last column out to whole iMCUs plus one, sets column −1 to
  column 0, and repeats the last row down to whole iMCUs; `ComputeAdaptiveQuantField` copies row
  0 to row −1 and the last padded row below it. Every border is therefore edge replication.
- `InitQuantizer` (`quant.cc`, vendored) sets `quant_mul = 8.0f / Q` and, with adaptive
  quantization, the zero-bias tables: `0.5f` offset and multiplier for every AC coefficient of a
  frame that is not YCbCr, and for YCbCr `kZeroBiasOffsetYCbCrAC[c]` with the multiplier
  `mix0 · kZeroBiasMulYCbCrLQ + mix1 · kZeroBiasMulYCbCrHQ` at the distance
  `QuantValsToDistance` infers from the written tables. Every DC offset and multiplier is `0`, so
  `ComputeCoefficientBlock`'s DC threshold never fires.
- `jpegli_set_defaults` disables adaptive quantization for a subsampled luma channel; gamut's
  frames always sample luma at the largest factors, so it always applies.

Highway evaluates the kernels in eight-lane `float` vectors (`HWY_CAPPED(float, 8)`). `MulAdd` is
a fused multiply-add and `Round` rounds half to even; `SumOfLanes` on a 256-bit target
(`hwy/ops/generic_ops-inl.h`, `ReduceAcrossBlocks` then `ReduceWithinBlocks`) adds lane `i` to
lane `i + 4` and then reduces each four as `(l0 + l3) + (l1 + l2)`. `gamut-jpeg` evaluates each
lane as scalar code in exactly that order.

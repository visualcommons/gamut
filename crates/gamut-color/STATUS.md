# gamut-color — color primitives implementation status

The shared color layer of the [gamut](../../README.md) codec campaign: CICP (H.273 /
ISO/IEC 23091-2) code points, coded-plane metadata (AV1 §5.5.2/§6.4.2), 8-bit (`Planar8`) and
10/12-bit (`Planar16`) coded planes, monochrome included, the BT.601 YCbCr 4:2:0 conversion
(RFC 6386 §9.2 / libwebp), and the Tier-1 `f64` colour science
documented in [`references/color`](../../references/color/README.md). Released as **v1**
(issue #179).

**Keystone (done):** the **derivation-vs-literal `M1` verification** plus the **encoder-exact
transfer set** — every per-gamut OKLab `M1` table is re-derived from CIE chromaticities via
Lindbloom's RGB→XYZ construction and Bradford adaptation and must match the hand-transcribed
literals to `1e-7` (`derived_matrices_match_literals`), so no colour constant is trusted as a
copy-paste; and the transfer layer exposes both the encoder-exact curves (Adobe `x^2.2`,
ProPhoto `x^1.8`, BT.2020 PQ→Reinhard@203) and the standard curves, pinned to differ.

**Oracle:** published external values — Bruce Lindbloom's sRGB→XYZ (D65) and Bradford
D65→D50 matrices; Ottosson's published OKLab `M1`/`M2` constants; an independent BT.2100
forward-OETF inversion of `pq_eotf`; chromahash golden vectors (`unit-color.json`,
`unit-softgamutclamp.json`, MIT OR Apache-2.0); libwebp's integer-exact `VP8RGBToY/U/V`
anchors plus the JFIF/BT.601 full-range anchors; and for the `lab` module the Sharma, Wu &
Dalal (2005) 34-pair CIEDE2000 golden set (`references/color/ciede2000-testdata.txt`, asserted
to 1e-4 in both argument orders). The `lab` module is also compared with lcms2 through the dev-only
`tooling/lcms2-oracle` FFI crate (`tests/oracle_lab.rs`): CIEDE2000 (weighted too), ΔE\*ab and
XYZ↔Lab at the D50 white to 1e-12, and the PCSXYZ and 16-bit PCSLAB v4/v2 codecs exactly, except
that encoder inputs within 2⁻¹⁵ below a rounding boundary are skipped, where lcms2's fast floor can
round differently. The 8-bit Lab codec has no lcms2 counterpart, and LCh and xyY are not compared.
Determinism is **Tier-1** (correctness only, `std` `f64`): golden-vector agreement is
tolerance-level, not bit-for-bit.

## Phases

| Phase | Scope | Status |
| ----- | ----- | ------ |
| P1 | Scaffold + CICP/format tables: H.273 code-point enums, `BitDepth`, `ChromaSubsampling` | ✅ |
| P2 | `Planar8` identity (`mc = 0`, GBR) 4:4:4 buffers for the AV1/AVIF path | ✅ |
| P3 | BT.601 YCbCr 4:2:0 (then `Yuv420`, now `Planar8` at `Cs420`) with libwebp-exact limited-range integer math (WebP/VP8) | ✅ |
| P4 | Colour science: `transfer`, `oklab`, `matrix` (Bradford), `gamut_map`, `profile` | ✅ |
| P5 | **Keystone** — `M1` derivation cross-check + encoder-exact vs standard curves | ✅ |
| P6 | Tone-map dedupe with `gamut-tonemap`; luminance levels sourced from `gamut_core::luminance` | ✅ |
| v1 | Issue #179 — API finalization (`non_exhaustive` policy, profile surface, code-point inverses), overflow-safe constructors, AV1 §6.4.2 monochrome fix, oracle-only minimal test set | ✅ |
| P7 | `xyb` (issue #334): the JPEG XL opsin space — frozen libjxl 0.12.0 constants (absorbance matrix + bias + normative inverse, transcribed in `references/color/README.md` with `references/jxl/opsin_params.h` vendored), `linear_srgb_to_xyb`/`xyb_to_linear_srgb`, and the scaled-XYB byte encoding (`scale_xyb`/`unscale_xyb`, third stored channel `B − Y`) for `gamut-jpeg`'s XYB colour mode. Tier-1 f64 like the rest of the colour science | ✅ |
| P8 | Issue #321 — CIELab colorimetry (`lab`): XYZ↔Lab (exact ε = 216/24389, κ = 24389/27), LCh, xyY, ICC PCS encodings (PCSXYZ u1Fixed15, 16-bit PCSLAB v4/v2, 8-bit Lab; lcms2 `cmspcs.c`-exact rounding/clamping), ΔE\*ab + CIEDE2000; `linalg` promoted public for gamut-cmm (#323/#327) | ✅ |
| P9 | Issue #349 — `cct`: correlated colour temperature of a CIE 1931 chromaticity by Robertson's method (Wyszecki & Stiles isotemperature table, interpolated in mired). The definition raw formats build on: DNG 1.7.1 weights a camera's colour calibrations by inverse CCT, so `gamut-dng` needs it to read `AsShotWhiteXY`. Tier-1 f64 like the rest of the colour science | ✅ |
| P10 | Issue #1016 — `upsample`: reference-exact chroma upsampling for the decoders. `ChromaUpsampling` (`#[repr(u8)]`, `Nearest = 0`, `Interpolated = 1` default, append-only), the shared 2:1 row-tap geometry, and one kernel family per reference decoder with its rounding ported exactly: `libjpeg` (libjpeg-turbo `jdsample.c` h2v1/h1v2/h2v2 fancy upsampling), `libwebp` (libwebp's fancy upsampler), `libavif` (libavif's built-in bilinear, returned in sixteenths), plus `YcbcrMatrix::to_rgb_sixteenths` to convert unrounded interpolated chroma. `Yuv420::to_rgb8` takes the `ChromaUpsampling` explicitly (breaking). Oracle parity is gated in the consuming crates: gamut-jpeg (libjpeg-turbo), gamut-webp (libwebp), gamut-avif (libavif) | ✅ |
| P11 | Issue #1066 — one vocabulary (breaking): `ColorPrimaries` (American spelling throughout); `Chromaticities` struct and `primaries::RgbGamut` (`#[repr(u8)]`, was `oklab::Gamut`); `ChromaSubsampling::factors` replaces `subsampling()` and `Cs440` is added; `Planar8`/`Planar16` constructors take `Dimensions` (so zero sides are rejected), `plane`/`plane_dimensions` return `Option` and `planes()` returns all three; `Yuv420` folds into `Planar8::from_rgb8_bt601` / `to_rgb8_bt601` at `Cs420`; `bt601_rgb_to_ycbcr` / `bt601_ycbcr_to_rgb` and `RgbToYcbcr::convert` renames; the tone-mapping `eotf_for`/`oetf_for` removed in favour of `standard_eotf_for`/`standard_oetf_for`; the upsampling kernels and `clip_pixel8`/`clip_pixel` moved to `gamut-dsp` (`ChromaUpsampling` stays, in `format`) | ✅ |
| P12 | Issue #1128 — `Planar8`/`Planar16` hold their size as a `Dimensions` (every constructor already takes one, directly or through an `ImageRef`) and expose it through an infallible `dimensions()`, so a consumer such as gamut-webp never re-validates a size the buffer already proved non-zero | ✅ |
| P13 | Issue #1246 — `cct::daylight_xy`: the CIE daylight locus (CIE 15:2004's cubic in `1/T` over 4000–25 000 K, and `y(x)`), the inverse direction of `cct_from_xy` for daylight whites. Little-CMS's `cmsWhitePointFromTemp`, which `gamut-cmm`'s incomplete-adaptation absolute intent needs to turn a mixed temperature back into a white | ✅ |
| P14 | Issue #1017 — `ChromaDownsampling` (`#[repr(u8)]`, `Box = 0` default, `Sharp = 1`, append-only), taken by `Planar8::from_rgb8_bt601` (breaking: a third argument, mirroring `to_rgb8_bt601`'s `ChromaUpsampling`). `Sharp` is a port of libwebp 1.5.0's `sharpyuv` for 8-bit RGB to 8-bit 4:2:0 with its sRGB gamma tables, byte-equal to `WebPPictureSharpARGBToYUVA` in gamut-webp's oracle suite | ✅ |
| P15 | Issue #1361 — `Planar8::from_rgba8_matrix_subsampled` / `Planar16::from_rgba16_matrix_subsampled`: the RGB constructors' 4:2:0 / 4:2:2 box filter over a four-sample stride (one shared `subsample_chroma`), so gamut-avif's RGBA paths honour its chroma setting | ✅ |
| P16 | Issue #1506 — `oklab_to_linear_rgb`: OKLab to linear RGB in any `RgbGamut`, over constant `M1_INV_*` matrices (`RgbGamut::m1_inv_matrix`), each exactly the inverse of its `M1` except sRGB's, which stays Ottosson's published one; plus `adobe_rgb_oetf` (`x^(1/2.2)`) and `prophoto_rgb_oetf` (`x^(1/1.8)`), the inverses of the encoder-exact curves. The **standard** Adobe RGB and ROMM curves have no named inverse yet | ✅ |

## API policies frozen at v1

- **One identifier spelling.** Every identifier uses American spelling (`ColorPrimaries`,
  `ColorRange`), whatever its source spec spells it; H.273's `ColourPrimaries` survives only as
  a `doc(alias)` (issue #1066).
- **Growth-bound enums are `#[non_exhaustive]`** (CICP code points, `BitDepth`,
  `ChromaSubsampling`, `RgbGamut`, `SourceTransfer`); `ColorRange` is deliberately exhaustive (a
  spec-complete single bit). New variants and `from_code_point` `None`→`Some` promotions are
  minor releases.
- **`gamut_core::Error` is the error surface** — the crate's only fallible paths are
  buffer-shape validation, exactly `InvalidInput`-shaped; no crate-local error enum.
- **Range is a conversion property, not buffer state**: a `Planar8` does not store the
  `ColorRange` used to fill it; callers carry the flag end to end (it is header metadata).
- **`oklab_to_linear_srgb` is `oklab_to_linear_rgb` for sRGB** — it stays as the name for the
  gamut-membership test target and the encode target; other gamuts go through
  `oklab_to_linear_rgb` (issue #1506).

## Throughput (#1395)

`cargo bench -p gamut-color --bench color -- 'matrix|yuv'`: fastest of 100 samples for 256×256 pixels,
on one quiet machine, so the ratios are the result. Lower is better.

| conversion | pixel by pixel | now |
| ---------- | -------------: | --: |
| `Rgb8` / `Rgba8` to 8-bit planes | 189.2 / 175.8 µs | **117.1 / 103.9 µs** |
| `Rgb16` / `Rgba16` to 10-bit planes | 205.6 / 205.8 µs | **109.3 / 110.1 µs** |
| `Rgb16` / `Rgba16` to 12-bit planes | 205.7 / 205.7 µs | **181.7 / 180.2 µs** |
| BT.601 4:2:0 to `Rgb8` | 130.4 µs | **117.6 µs** |

- **Forward matrixing:** one scalar pass over fixed-size pixels, in 32 bits up to 10-bit depth.
  Splitting pixels into channel arrays for the vectorizer is slower.
- **BT.601 inverse:** libwebp's clip without its branch. 16-bit lanes gain nothing once the RGB is
  interleaved again.

Method, raw runs and the rejected variants:
[`experiments/1395/RESULTS.md`](../../experiments/1395/RESULTS.md).

## Intentionally deferred (additive)

- **16-bit is modeled, not an AV1 depth** — 10/12-bit planes ship (`Planar16`, coded end to end by
  gamut-avif), but `BitDepth::Sixteen` (issue #260) is not an AV1 depth: AV1 tops out at 12 and
  never produces it. It exists for the 16-bit
  interleaved still-image pipelines (PNG/TIFF/JXL/DNG) that consume this vocabulary.
  `gamut_dsp::math::clip_pixel` accepts it; no gamut encode path emits it. Depths outside the fixed 8/10/12/16 set (RAW's
  14-bit, TIFF's `1..=16`) are deliberately **not** enum variants — those formats carry a
  free-form integer depth (`gamut-dng`'s `bits_per_sample`, validated `1..=16`), a domain an enum
  cannot model.
- **`MatrixCoefficients::YCgCo`** — modeled, with neither direction yet: it is a lifting transform,
  not a `Kr`/`Kb` matrix. `Identity` is deliberately *not* a `YcbcrMatrix` either —
  it is a GBR plane permutation the caller performs, not an affine transform — and `Unspecified` is
  a policy choice belonging to the format layer.
- **Public row / SIMD YCbCr ↔ RGB** — `YcbcrMatrix::to_rgb` and `RgbToYcbcr::convert` are scalar and
  `#[inline]`; a subsampling-aware row API is additive if profiling asks for it. The `Planar8` and
  `Planar16` constructors already matrix a run of pixels at a time through a crate-private kernel
  ([issue #1395](#throughput-1395)).
- **HLG display OOTF** — the HLG transfer (H.273 code point 18) is implemented scene-referred, as
  `hlg_oetf` / `hlg_inverse_oetf` (issue #555); the BT.2100 HLG *EOTF*, which adds a system gamma
  set by the display's peak luminance, is not modelled. The BT.709-family curve (H.273 code
  points 1, 6, 14 and 15 — `Bt709`, `Bt601`, `Bt2020_10`, `Bt2020_12`, one curve per Table 3)
  is implemented as `bt709_eotf` / `bt709_oetf`. The display reading H.273 §8.2 NOTE 1 names
  for them, the Rec. ITU-R BT.1886 EOTF, is `bt1886_eotf` at reference
  black zero only (`V^2.4`, issue #586); `standard_eotf_for` keeps the inverse OETF, and BT.1886's
  non-zero-black form (`Lb > 0`) is not modelled.
- **Sharp-YUV beyond the WebP configuration** — `ChromaDownsampling::Sharp` covers what
  `cwebp -sharp_yuv` runs: 8-bit RGB to 8-bit BT.601 4:2:0 through libwebp's sRGB gamma tables.
  libsharpyuv's other transfer functions, matrices and 10/12-bit input and output (what an AVIF
  encoder would want for `Planar16`) are additive.
- **Bit-reproducible math substrate** — chromahash's `cbrt_halley`/portable-pow tier is
  deliberately not ported (Tier-1 policy, issue #37).
- **ΔE94 and ΔE-CMC** — deliberately out of scope (issue #321): CIEDE2000 supersedes both for
  the workspace's conformance-metric and gamut-statistics use cases; either can be added to
  `lab` later without reshaping the module.

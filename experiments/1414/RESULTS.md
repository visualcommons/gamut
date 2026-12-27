# Experiment #1414: gamut-jpeg's quality gap to jpegli and mozjpeg

**Question.** At equal score, how many more bytes does gamut-jpeg spend than the better of jpegli and
mozjpeg? The target, from #19, is a mean BD-rate of at most +2% on SSIMULACRA 2 and on Butteraugli
separately.

**Verdict: not within 2%. No configuration meets the target on both metrics, and the defaults are far
from it.** On 21 held-out photographs:

- **The defaults cost +30.2% on SSIMULACRA 2 and +27.1% on Butteraugli** at 4:2:0.
- **The closest configuration is jpegli's tables with the trellis and mozjpeg's scan script.** At 4:2:0
  it is within the target on SSIMULACRA 2 (+1.4%) and misses it on Butteraugli (+3.3%). At
  4:4:4 it misses both (+4.9% and +3.9%).
- **jpegli is the better reference everywhere.** Against mozjpeg alone, that configuration is within
  the target on both metrics and in both layouts.
- **Entropy coding alone costs about 4% at 4:2:0.** With adaptive quantization gamut-jpeg scores the same
  as jpegli at every quality and still spends 3.8–4.0% more bytes ([below](#what-could-close-the-gap)).

Nothing in the encoder changed, and this record files no work.

## Gaps

Mean BD-rate against the better reference, in percent of bytes. Positive means gamut-jpeg spends more;
**bold** is within the target. `raw/gaps.csv` adds the median and range over the images, and the gap to
the other encoder.

**Each option alone**, everything else at its default:

| configuration | 4:2:0 SSIMULACRA 2 | 4:2:0 Butteraugli | 4:4:4 SSIMULACRA 2 | 4:4:4 Butteraugli |
| --- | ---: | ---: | ---: | ---: |
| none: Annex K tables, baseline | +30.2% | +27.1% | +33.6% | +38.5% |
| `Process::Optimized` | +21.7% | +18.8% | +20.4% | +25.8% |
| `Progressive(Libjpeg)` | +21.3% | +18.2% | +21.5% | +26.3% |
| `Progressive(Mozjpeg)` | +20.1% | +17.0% | +17.9% | +22.9% |
| `RdOptimization::Trellis` | +24.4% | +20.7% | +27.0% | +28.9% |
| `RdOptimization::TrellisAdaptive` | +26.4% | +22.8% | +29.6% | +31.8% |
| `with_jpegli` | +14.0% | +19.7% | +25.6% | +26.5% |
| `with_jpegli`, adaptive quantization | +13.0% | +12.3% | +22.4% | +18.8% |
| `with_jpegli`, standard tables | +30.2% | +27.0% | +33.6% | +38.4% |
| `with_jpegli`, standard tables, adaptive quantization | +28.2% | +24.9% | +29.1% | +32.9% |
| `JpegColorMode::Xyb` | — | — | +52.8% | +62.6% |

**Combinations**, all with `Process::Progressive(ProgressiveScript::Mozjpeg)`, the smallest process:

| configuration | 4:2:0 SSIMULACRA 2 | 4:2:0 Butteraugli | 4:4:4 SSIMULACRA 2 | 4:4:4 Butteraugli |
| --- | ---: | ---: | ---: | ---: |
| `Trellis` | +15.6% | +11.9% | +12.4% | +14.7% |
| `TrellisAdaptive` | +17.1% | +13.6% | +14.6% | +17.2% |
| `with_jpegli` | +5.4% | +11.1% | +10.0% | +11.9% |
| `with_jpegli`, adaptive quantization | +4.0% | +3.8% | +5.8% | +3.3% |
| `with_jpegli`, standard tables, adaptive quantization | +18.0% | +14.8% | +12.7% | +17.0% |
| `with_jpegli`, `Trellis` | **+1.4%** | +3.3% | +4.9% | +3.9% |
| `with_jpegli`, `TrellisAdaptive` | **+1.9%** | +4.8% | +6.0% | +5.5% |
| mozjpeg's tables | +11.0% | +12.3% | +21.9% | +34.2% |
| mozjpeg's tables, `Trellis` | +6.2% | +5.7% | +14.9% | +23.6% |
| mozjpeg's tables, `TrellisAdaptive` | +8.1% | +8.0% | +17.6% | +26.8% |
| `Xyb`, `with_jpegli` | — | — | +7.6% | +13.6% |
| `Xyb`, `with_jpegli`, `TrellisAdaptive` | — | — | +3.5% | +6.8% |

"mozjpeg's tables" are the ones `cjpeg` writes, passed through `with_quant_tables`; gamut-jpeg does not
ship them.

**XYB with only B subsampled**, jpegli's default XYB sampling. mozjpeg has no such mode, so the reference
is `cjpegli --xyb`:

| configuration | SSIMULACRA 2 | Butteraugli |
| --- | ---: | ---: |
| `JpegColorMode::Xyb` | +43.8% | +55.9% |
| `Xyb`, `with_jpegli`, mozjpeg script | +7.8% | +13.2% |
| `Xyb`, `with_jpegli`, `TrellisAdaptive`, mozjpeg script | +3.7% | +6.8% |

The means hide a wide spread. For the closest configuration at 4:2:0 the images run from −5.9% to
+14.1% on SSIMULACRA 2 (median +1.7%) and from −5.8% to +13.5% on Butteraugli (median +2.0%).

**The closest configuration against each encoder's best:**

| gamut-jpeg against | 4:2:0 SSIMULACRA 2 | 4:2:0 Butteraugli | 4:4:4 SSIMULACRA 2 | 4:4:4 Butteraugli |
| --- | ---: | ---: | ---: | ---: |
| mozjpeg | −0.2% | +0.0% | −4.7% | −9.6% |
| jpegli | +1.4% | +3.3% | +4.9% | +3.9% |

## Method

`mise run fetch-mozjpeg`, then `mise run experiment 1414`. The arm is `tooling/jpeg-gap`; the run took
14 minutes on 12 images at once. A second run reproduced all four CSV files byte for byte.

- **Settings first.** Every configuration and the quality ladder are in `tooling/jpeg-gap/src/settings.rs`,
  committed before a held-out image was coded. No option was dropped after seeing a result.
- **Corpus.** Experiment #1216's: 45 tuning images (CID22) and 21 held-out images (GB82), pinned by
  hash. The arm refuses an image that is not opaque 8-bit sRGB, and all 66 pass. An embedded profile
  passes if it moves no colour of a 17-level grid by more than one code value.
- **References.** `cjpegli` (libjxl v0.11.2) with its own tables, with `--std_quant`, and with `--xyb`.
  `cjpeg` (mozjpeg v4.1.5) at each of its four `-tune-*` settings. All other options are the tools'
  defaults.
- **Choosing the reference.** The tuning set alone chose each encoder's best configuration, and the
  better encoder, per layout and metric (`raw/references.csv`).
- **Same chroma for all.** Encoders are compared only within one layout: 4:2:0, 4:4:4, or XYB with B
  halved. A test reads the sampling factors out of every configuration's stream.
- **Points.** Sixteen qualities from 20 to 95, on each encoder's own scale. Size is the whole file.
- **Scores.** SSIMULACRA 2 through `tooling/perceptual-oracle`. Butteraugli from `iqa` 1.2.1: libjxl's,
  pooled with a 3-norm, for an 80-nit display. libjpeg decodes every YCbCr stream, and gamut-jpeg's
  decoder must agree sample for sample. `JpegDecoder::decode_srgb` shows every XYB stream.
- **BD-rate** is `rd_harness::bd_rate`: the mean difference in log size over the scores both curves
  reach, per image, then averaged. The Butteraugli score is minus the distance.

**The references chosen on the tuning set:**

| layout | metric | jpegli's best | mozjpeg's best | mozjpeg against jpegli |
| --- | --- | --- | --- | ---: |
| 4:2:0 | SSIMULACRA 2 | default | `-tune-hvs-psnr` (default) | +2.1% |
| 4:2:0 | Butteraugli | default | `-tune-hvs-psnr` (default) | +5.2% |
| 4:4:4 | SSIMULACRA 2 | `--xyb` | `-tune-hvs-psnr` (default) | +15.2% |
| 4:4:4 | Butteraugli | default | `-tune-psnr` | +21.3% |

At 4:4:4 `--xyb` beats jpegli's default by 3.3% on SSIMULACRA 2 and ties it on Butteraugli (0.2% apart).
The +15.2% is derived from the two means against jpegli's default; the others are measured directly.

## What could close the gap

Measured here:

- **Scan script and Huffman tables.** `with_jpegli` with adaptive quantization scores identically to
  `cjpegli` at all 672 points of the two YCbCr layouts, so only the coding of the coefficients differs.
  gamut-jpeg's files are 5.5% larger at quality 20 and 1.0% larger at 95 at 4:2:0, about 0.6 to 1.0 kB
  a file. jpegli codes 13 or 15 scans and shares Huffman tables between them; gamut-jpeg codes 9 with a
  table of its own for each. #30 measured jpegli's script without that sharing and it lost on small
  images. mozjpeg instead searches for its scans.
- **Tables.** jpegli's save 15 points on SSIMULACRA 2 and 6 on Butteraugli at 4:2:0 over Annex K. mozjpeg's
  help less on SSIMULACRA 2 at 4:2:0 and lose to Annex K at 4:4:4. Annex K is why the defaults are far off,
  and the default bytes are frozen.
- **Trellis.** It saves 4 points on SSIMULACRA 2 and 8 on Butteraugli over jpegli's tables alone at 4:2:0.
  `TrellisAdaptive` is worse than `Trellis` on both metrics in both YCbCr layouts.

Not measured:

- The trellis configuration with jpegli's entropy coding. If it saved the same share there as with
  adaptive quantization, both 4:2:0 gaps would be at or below zero.
- Trellis and adaptive quantization together, and adaptive quantization in XYB. gamut-jpeg refuses both.

## Limits

- 8-bit sRGB photographs of at most 576 pixels a side. Headers and Huffman tables weigh more in files
  this small, so the entropy-coding gap should shrink on larger ones.
- Butteraugli's mean runs over distance, which gives low qualities more weight than a log scale would.
- jpegli picks its SIMD code by CPU, so its bytes could differ slightly on another machine. `run.json`
  names this one.
- CVVDP is not scored: it needs `iqa` 2.0, which is not published. The corpus and settings are pinned, so
  the same encodes can be scored later.
- `with_input_transfer` is left out: it only affects PQ and HLG input.

# Meridian: design

What Meridian will be, what will be tried, and what each trial has to show. [`STATUS.md`](STATUS.md) says how
far it has come.

Section numbers are those of *The JPEG XL Image Coding System* ([arXiv:2506.05987][paper]). A claim enters
this design only from the standard, the reference source, a published paper, or an experiment recorded in
[`experiments/`](../../experiments). Blog posts and project READMEs are leads to test. The sources, and how
each was checked, are in [`references/jxl`](../../references/jxl/README.md).

[paper]: https://arxiv.org/abs/2506.05987

## Goal

The fewest bytes at equal perceptual quality, for photographs from cameras, against libjxl 0.13.0 at effort
7, in up to ten times its CPU time on one core. Whether that much time is practical is decided at the end, on
evidence.

## Where it plugs in

`MeridianEncoder` implements `gamut_jxl::JxlCodestreamEncoder` and is added with `JxlEncoder::with_backend`.
It uses what already exists once:

| Part | From |
| --- | --- |
| Container, level, Exif, XMP | `gamut-jxl`, around any backend's codestream (#1405) |
| Pixel format, size and colour of the request | `JxlEncodeRequest` (#1438) |
| Image header, table of contents, Modular sub-streams | `gamut_jxl::codestream` (#1439) |
| Bit writer, clustering, rANS | `gamut_bitstream::jxl` (#1439) |

It is written from the format's description, with libjxl as the reference, and is not a port of another
encoder. Code derived from libjxl keeps its BSD notice and cites the file and the tag.

## Pipeline

1. **Linear light, then XYB.** From the source's own primaries and curve.
2. **Inverse Gaborish.** A sharpening that the decoder's 3 × 3 blur undoes, which hides block edges (7.2.1).
3. **Adaptive quantisation.** A weight for each block (6.3.3, 6.4.5).
4. **Transform choice.** A segmentation into blocks that do not cross a 256 × 256 group (6.1, 6.3.2).
5. **Chroma from luma.** Two multipliers for each 64 × 64 area (6.3.1, 6.4.6).
6. **Quantisation** of the high-frequency coefficients, with the format's default tables (6.4.1).
7. **LF image.** The 1:8 image, as a Modular sub-stream (6.2). The high-frequency metadata is another (6.3).
8. **HF tokens.** A count of non-zero coefficients for each block and then the coefficients, in contexts from
   the block, the position and what is left (6.4.3, 6.4.4).
9. **ANS**, over clustered contexts.

The decoder's edge-preserving filter (7.2.2) is steered by the weights of step 3 and a sharpness map.

## Stages

| Stage | Content | Done when |
| --- | --- | --- |
| M1 | DCT8x8, flat quantisation, default contexts | Every stream decodes in libjxl and in jxl-rs |
| M2 | Gaborish, edge-preserving filter, adaptive quantisation, chroma from luma, transforms to 32x32, coefficient orders | BD-rate within 10% of libjxl effort 7, on the tuning set |
| M3 | Rate-distortion search | Beats effort 7, on the tuning set |
| M4 | Perceptual feedback on the quantisation field | It passes on metrics it was **not** driven by |
| M5 | Speed, then the practicality review | Gate 2 |

libjxl's effort 7 already has all of M2 as well as error diffusion and patches; effort 8 adds iterations on
Butteraugli ([effort levels][effort]). M2 was expected only to catch up. It passed effort 7 by SSIMULACRA 2 and
ColorVideoVDP, and is behind by Butteraugli (experiments 1461 and 1462). M3 is 10.7 to 10.9% smaller
by SSIMULACRA 2 and about level by Butteraugli (experiments 1472 and 1474).

[effort]: https://github.com/libjxl/libjxl/blob/v0.13.0/doc/encode_effort.md

## Experiments

One change each, in this order. The bar and the arms are written in the experiment's `record.pkl` before the
run. Each is a hypothesis; a rejected one is archived like the others. Sizes are by the primary metric.

| # | Stage | Question | Compared with | Result |
| --- | --- | --- | --- | --- |
| 1 | M2 | Does Gaborish, with its inverse, lower the rate at distances this low? | Off | No: 8.0% larger (1450), and 4.9% with the rest of M2 (1461) |
| 2 | M2 | Does the edge-preserving filter, and at how many iterations (0 to 3)? | Off | 3 passes, 2.3% smaller (1451) |
| 3 | M2 | Which masking model sets the adaptive quantisation weights best? | Flat weights | None: flat is best (1452) |
| 4 | M2 | Is a chroma-from-luma multiplier fitted by least squares good enough? | Off, and exhaustive search | No: search, 2.2% smaller, against 1.7% (1453) |
| 5 | M2 | What do 16x16 and 32x32 transforms save on photographs at high quality? | 8x8 only | 7.2% to 16x16, 7.9% to 32x32 (1454) |
| 6 | M2 | Do signalled coefficient orders pay for themselves? | The default order | Yes: 1.0% smaller (1455) |
| 7 | M3 | Is it better to choose coefficients at the real entropy coder's prices? | Plain rounding | Yes: 2.1% smaller (1463) |
| 8 | M3 | Is a merge search over blocks, at the same prices, better than a heuristic? | M2's choice | Yes, a little: 0.4% smaller, for 1.7 times the time (1464) |
| 9 | M3 | What does choosing the block context map and the clusters together save? | The default map | Nothing: 0.0 to 0.4% larger (1465) |
| 10 | M3 | Do 64x64 and the small 8 × 8 transforms (DCT4x4, DCT4x8, AFV) earn their search time? | Without each | No: 0.1% smaller, within the noise, for 1.25 to 1.6 times the time (1466) |
| 12 | M3 | Is another balance of the LF image, X and B better? | libjxl's | An LF image 1.4 times finer: 2.7% smaller (1468) |
| 13 | M3 | Does the weighted predictor suit the LF image better? | The clamped gradient | Yes: 0.7% smaller (1470) |
| 11 | M4 | Does feedback from one metric improve the metrics that did not drive it? | M3 | No: 1.4% smaller by Butteraugli, which drives it, and nothing by the others (1473) |
| 14 | M5 | Does each technique still earn its place? | Without each | All but the edge-preserving filter (1475) |
| 15 | M5 | Does the finished encoder pass on held-out photographs? | libjxl effort 7 | Not by Butteraugli, by the other two everywhere (1477) |

## How it is measured

- **Primary:** BD-rate by SSIMULACRA 2 over distances 0.5, 0.75, 1, 1.4 and 2. Per image, then the mean, with a
  paired bootstrap 95% interval.
- **Guards:** Butteraugli 3-norm and ColorVideoVDP, each no worse than +1%. One metric alone could mislead:
  libjxl is itself tuned towards Butteraugli. ColorVideoVDP gets a display model that matches the colour
  space.
- **Fair comparison:** the same source samples, the same decoder (libjxl, 16-bit output in the source's colour
  space), the size of the bare codestream, one thread. Always at equal score, never at equal distance.
- **Opponents:** libjxl effort 7 is the bar. Efforts 5 and 9, and a pinned release of `jixel`, are context.
- **Images:** the raws of `experiments/1440/corpus.tsv`, developed once. Full resolution and 2048 px are
  reported separately and never averaged.
- **Sets:** every choice is made on the tuning set. The held-out set is used once per stage, and each use is
  logged.
- **Compute:** three images are timed first and the CPU-hours projected. A sweep above 100 CPU-hours needs the
  maintainer's agreement.

**Success:** on the held-out raws the whole primary interval is below 0% in **each** colour space, the guards
hold, and the time is within ten times libjxl's. This may not be reachable.

## Testing, once there is code

Unit tests beside the code; every stream decoded by libjxl and jxl-rs; a fuzz target, `jxl_meridian_encode`,
under which any image decodes in both and stays within a distortion bound; mutation testing. The file must
not depend on the number of threads.

## Gates

1. **Before any encoder code:** the maintainer reviews this design and approves the corpus images.
2. **After M5:** bytes saved against CPU time, for each technique and stage. The maintainer decides which costs
   are worth keeping, and whether to go on to web quality.

# Experiment #1368: VP8L plans without the predictor, and a cost-model LZ77 parse

**Result: gamut's lossless screenshots are now 6 to 12% smaller than `cwebp`'s at efforts 1 to 6, where
they were 23 to 35% larger.** The target was at most 3% larger. Photographs shrink by up to 0.6% more.
An encode takes 1.1 to 1.4 times as long, and about twice the memory.

## Against cwebp 1.5.0

Total bytes, gamut over cwebp, on the 24 Kodak photographs and the ten gb82-sc screenshots. "Before"
is experiment #1367's record; the [method](../1210/RESULTS.md) is unchanged. "Range" is the smallest
and largest per-image ratio after. libwebp's `dwebp` decoded every file, and every lossless one
matched its input. Data: `raw/summary.csv`, `raw/ratios.csv`, `raw/measurements.csv`.

| level | photographs: before | after | range | screenshots: before | after | range |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `m0` | 0.986 | 0.985 | 0.94–1.01 | 0.697 | 0.597 | 0.22–1.23 |
| `m1` | 0.993 | 0.990 | 0.97–1.01 | 1.353 | 0.936 | 0.75–1.02 |
| `m2` | 0.996 | 0.993 | 0.96–1.01 | 1.352 | 0.936 | 0.75–1.02 |
| `m3` | 1.001 | 0.998 | 0.97–1.02 | 1.350 | 0.934 | 0.75–1.01 |
| `m4` | 0.996 | 0.990 | 0.96–1.01 | 1.303 | 0.897 | 0.72–0.97 |
| `m5` | 1.004 | 0.998 | 0.96–1.02 | 1.268 | 0.883 | 0.67–0.98 |
| `m6` | 1.002 | 0.997 | 0.96–1.02 | 1.227 | 0.877 | 0.67–0.97 |
| `z9` | 1.007 | 1.002 | 0.96–1.03 | 1.357 | 0.976 | 0.96–1.02 |
| `nl80` | 1.154 | 1.147 | 1.06–1.27 | 1.243 | 0.789 | 0.56–0.96 |
| `nl60` | 1.056 | 1.025 | 0.91–1.16 | 1.142 | 0.683 | 0.36–0.95 |
| `nl40` | 0.882 | 0.822 | 0.67–0.98 | 0.997 | 0.575 | 0.26–0.95 |
| `nl20` | 0.681 | 0.585 | 0.41–0.82 | 0.876 | 0.477 | 0.19–0.95 |

- **No screenshot is more than 2% larger than cwebp's from `m1` up.** `terminal` was 98% larger at `m4`
  and is now 6% smaller.
- **Photographs** gain mostly from the cost-model parse. Of the 408 files in both sets, 22 grew, by at
  most 0.14%; all are photographs.
- **Near-lossless** shrinks too, as it uses the same coder. Its PSNR did not move (#1369).

## What each part gives

Total bytes and CPU seconds of a whole process, for one plan beside the rung-0 one. Blocks are always
clustered, with the default colour cache (`raw/candidates.csv`).

**The match finder.** With the predictor and no cost-model parse, the clustered plan takes 2,261,902
bytes on the screenshots. With the old finder it took 2,767,796 (experiment #1367, same plan), so the
new one saves 18%. Three things differ: a flat run is keyed by its colour and remaining length, the
hash covers every bit of a pixel where it used to see little but alpha and red, and the greedy parse
takes no copy under five pixels.

**No predictor, and the cost-model parse.** Chains of 32 candidates.

| cost-model passes | screenshots, predicted | time | screenshots, unpredicted | time | photographs, predicted | time |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 2,261,902 | 12.4 | 2,179,460 | 7.4 | 11,458,748 | 6.2 |
| 1 | 2,142,212 | 14.6 | 2,105,082 | 9.7 | 11,430,270 | 7.5 |
| 2 | 2,126,376 | 17.2 | 2,023,886 | 12.2 | 11,421,006 | 8.7 |
| 3 | 2,121,222 | 19.5 | 2,010,242 | 14.7 | 11,416,258 | 9.7 |
| 6 | 2,117,244 | 27.0 | 2,003,724 | 21.9 | 11,405,016 | 13.4 |

- **The cost-model parse pays.** One pass takes 3 to 5% off a screenshot for less time than another
  plan would. Three take 6 to 8%; beyond that the gain is under half a percent.
- **Predicted and unpredicted plans complement each other.** Alone, each takes over 2.0 million bytes on
  the screenshots; together at `m1` they take 1.9 million. Of the photographs, only `kodim02` is
  smaller unpredicted than under the rung-0 plan.
- **Longer chains matter little now.** 128 candidates save under 0.3% over 32 with three passes.
- **On `windows95`**, the one image a palette can code, a clustered palette plan falls from 13,692 bytes
  without the parse to 11,182 with it. cwebp takes 11,762 at `m4`.

The rungs race the plans that add most beside the others: predictor blocks of 4 and 16 pixels and none
at rungs 1 and 2, then 64-pixel blocks, other colour caches and three passes from rung 4.

## Time and memory

CPU seconds before (`master@be235f92`) and after, with each image coded by both in turn on the same
loaded machine, one sample. These were taken by hand; `run.sh` does not repeat them.

| effort | 0 | 1 | 2 | 3 | 4 | 5 | 6 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| every third Kodak image, before | 1.14 | 4.27 | 8.20 | 13.84 | 22.84 | 32.07 | 40.08 |
| after | 1.05 | 5.65 | 9.57 | 15.29 | 26.18 | 37.27 | 43.23 |
| ratio | 0.92 | 1.32 | 1.17 | 1.10 | 1.15 | 1.16 | 1.08 |
| screenshots, before | 4.16 | 15.34 | 44.25 | 81.75 | 132.01 | 185.41 | 256.90 |
| after | 4.27 | 21.92 | 54.48 | 92.96 | 152.77 | 232.85 | 305.97 |
| ratio | 1.03 | 1.43 | 1.23 | 1.14 | 1.16 | 1.26 | 1.19 |

Finding the longest copy at every pixel, and choosing among them by cost, holds both in memory while a
plan is coded: `imac_dark` (5.6 megapixels) peaks at 228 MB at the default effort, where it took 124 MB.
Each further thread adds as much again as one plan takes.

## Reproducing

`mise run experiment 1368` regenerates everything but the time table and the memory figures. It runs
experiment #1210 on the tree as checked out, then the candidates (`candidates.patch`,
`candidates.py`).

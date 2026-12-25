# Experiment #1367: clustering VP8L block histograms by cost

**Result: gamut's lossless photographs are now as small as `cwebp`'s: 0.7% smaller to 0.4% larger at
efforts 1 to 6, where they were 3 to 5% larger.** The target was 3%. Clustering takes about 3.7% off a plan's file,
and leaving out the colour transform beside it another 2.0%. An encode takes 1.3 to 1.4 times as long.

## Against cwebp 1.5.0

Total bytes, gamut over cwebp, on the 24 Kodak photographs and the ten gb82-sc screenshots. "Before"
is experiment #1210's record; its [method](../1210/RESULTS.md) is unchanged. "Range" is the smallest
and largest per-image ratio after. libwebp's `dwebp` decoded every file, and every lossless one
matched its input. Data: `raw/summary.csv`, `raw/ratios.csv`, `raw/measurements.csv`.

| level | photographs: before | after | range | screenshots: before | after | range |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `m0` | 0.986 | 0.986 | 0.95–1.01 | 0.697 | 0.697 | 0.23–1.41 |
| `m1` | 1.030 | 0.993 | 0.98–1.01 | 1.438 | 1.353 | 1.14–2.19 |
| `m2` | 1.041 | 0.996 | 0.97–1.01 | 1.434 | 1.352 | 1.14–2.15 |
| `m3` | 1.049 | 1.001 | 0.98–1.02 | 1.434 | 1.350 | 1.14–2.15 |
| `m4` | 1.044 | 0.996 | 0.98–1.01 | 1.426 | 1.303 | 1.14–1.98 |
| `m5` | 1.051 | 1.004 | 0.99–1.02 | 1.400 | 1.268 | 1.07–1.93 |
| `m6` | 1.048 | 1.002 | 0.98–1.02 | 1.312 | 1.227 | 0.95–1.75 |
| `z9` | 1.053 | 1.007 | 0.98–1.04 | 1.451 | 1.357 | 1.13–1.86 |
| `nl80` | 1.277 | 1.154 | 1.08–1.28 | 1.407 | 1.243 | 0.90–1.81 |
| `nl60` | 1.189 | 1.056 | 0.96–1.19 | 1.293 | 1.142 | 0.62–1.77 |
| `nl40` | 0.954 | 0.882 | 0.75–1.03 | 1.131 | 0.997 | 0.47–1.64 |
| `nl20` | 0.722 | 0.681 | 0.53–0.89 | 0.965 | 0.876 | 0.34–1.64 |

- **Screenshots** are still 23 to 36% larger from `m1` up. What they lack is a candidate without the
  predictor and an LZ77 search that gets past flat runs (#1368).
- **Near-lossless** shrinks too, as it uses the same coder. Its PSNR moves on
  one image only: `gmessages` at strength 80, where the exact file used to be the smaller (#1369).

## What each part gives

One plan at a time, beside the rung-0 plan (`raw/candidates.csv`). Total bytes, with the greedy
32-step parse, 16-pixel predictor blocks and the default colour cache:

| colour transform | grouping | photographs | screenshots |
| --- | --- | ---: | ---: |
| yes | one group | 12,106,030 | 3,250,810 |
| yes | green-symbol signature | 12,132,856 | 3,258,546 |
| yes | clustered | 11,695,032 | 3,075,504 |
| no | one group | 11,900,874 | 2,959,702 |
| no | green-symbol signature | 11,902,020 | 2,941,912 |
| no | clustered | 11,464,644 | 2,767,796 |

- **The signature gains nothing on photographs.** One group is as small or smaller.
- **The colour transform costs bytes on both sets.** Its coefficients minimise the residuals'
  magnitude, not their entropy. The clustered plans leave it out.
- **Around the clustered plan**, a colour cache of twice the default size saves 0.5% on photographs, and
  coarser predictor blocks with longer LZ77 chains up to 8% on screenshots. No one plan is best
  on both, so the rungs race several.

## Bins and rounds

The clustering starts from at most `BINS_PER_CHANNEL³` clusters and refines them `ROUNDS` times
(`raw/tuning.csv`, on the last plan of the table above).

| bins | rounds | photographs | screenshots |
| ---: | ---: | ---: | ---: |
| 4 | 2 | 11,482,738 | 2,775,620 |
| 5 | 2 | 11,469,592 | 2,771,082 |
| 6 | 1 | 11,478,302 | 2,770,028 |
| **6** | **2** | 11,464,644 | 2,767,796 |
| 6 | 4 | 11,455,936 | 2,764,262 |

Six bins are the most that keep every group id in one byte of the entropy image. Two more rounds save
0.08% for 5% more time, so two it is.

## Time

CPU seconds for every third Kodak image, one thread, one sample, before (`master@47057223`) and after,
run in turn on the same loaded machine. These were taken by hand; `run.sh` does not repeat them.

| effort | 0 | 1 | 2 | 3 | 4 | 5 | 6 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| before | 0.83 | 2.16 | 3.62 | 6.88 | 11.26 | 15.47 | 21.22 |
| after | 0.75 | 3.04 | 5.19 | 9.19 | 14.79 | 21.56 | 28.91 |
| ratio | 0.90 | 1.41 | 1.43 | 1.34 | 1.31 | 1.39 | 1.36 |

Effort 0 runs the same plan in both, so its 0.90 is the noise.

## Reproducing

`mise run experiment 1367` regenerates everything but the time table. It runs experiment #1210 on the
tree as checked out, then the candidates (`candidates.patch`) and the tuning.

# Experiment #1210: lossless and near-lossless WebP against cwebp

**Result: gamut's lossless files are 4.4% larger than `cwebp`'s on photographs and 43% larger on
screenshots at the default effort.** The photographs lose to one libwebp tool, histogram clustering
(#1367). The screenshots lose mostly to two limits of gamut's own search (#1368). Near-lossless
is 28% larger on photographs at strength 80, at no better a PSNR (#1369).

## Method

`mise run experiment 1210` runs the commands below on each image and level, one thread each, and then
`ablation.sh`. `raw/measurements.csv` has every size and time, `raw/ratios.csv` every per-image ratio,
and `run.json` the provenance, with the hash of each patch.

| setting | gamut | cwebp 1.5.0 |
| --- | --- | --- |
| `m0` to `m6` | `gamut convert in out.webp --webp-effort N` | `cwebp -lossless -m N -exact in -o out.webp` |
| `z9` | `gamut convert in out.webp --webp-lossless-preset 9` | `cwebp -lossless -z 9 -exact in -o out.webp` |
| `nl80` to `nl20` | `gamut convert in out.webp --webp-near-lossless N` | `cwebp -near_lossless N in -o out.webp` |

- **Corpus.** `corpus.tsv` pins each file by URL and SHA-256: the 24 Kodak photographs, and the ten
  CC0 screenshots of [gb82-sc](https://github.com/imazen/codec-corpus). `windows95` has 14 colours;
  the others have 1,132 to 90,088, so it is the only one that a palette can code.
- **cwebp** is built from the source that libwebp-sys2 0.2.0 bundles.
- **`-exact`** matches gamut's lossless default, which keeps the colour under transparent pixels. The
  near-lossless settings leave it out, because under it cwebp codes a predicted image exactly.
- **Checking.** libwebp's `dwebp` decodes every file. Every lossless one matched its input.
- **Time** is the CPU time of one whole process on a shared machine, one sample. Read it as a ratio.
- **The encoder was patched.** At the commit `run.json` names, gamut panicked on seven of the ten
  screenshots (issue #1365), so this run applied `window.patch`, a bound on the LZ77 distance. The
  encoder now has that bound, and the patch is gone.

## Lossless

Total bytes and CPU time, gamut over cwebp. "Range" is the smallest and largest per-image ratio.

| level | photographs: bytes | range | time | screenshots: bytes | range | time |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `m0` | 0.986 | 0.95–1.01 | 3.5× | 0.697 | 0.23–1.41 | 7.2× |
| `m1` | 1.030 | 1.01–1.06 | 3.4× | 1.438 | 1.19–2.36 | 4.7× |
| `m2` | 1.041 | 1.02–1.08 | 4.8× | 1.434 | 1.19–2.31 | 9.3× |
| `m3` | 1.049 | 1.02–1.09 | 6.5× | 1.434 | 1.19–2.31 | 16.7× |
| `m4` | 1.044 | 1.02–1.09 | 10.3× | 1.426 | 1.18–2.31 | 24.1× |
| `m5` | 1.051 | 1.02–1.09 | 8.7× | 1.400 | 1.12–2.31 | 23.8× |
| `m6` | 1.048 | 1.01–1.09 | 12.7× | 1.312 | 0.95–1.75 | 37.0× |
| `z9` | 1.053 | 1.01–1.11 | 1.0× | 1.451 | 1.16–1.86 | 10.5× |

- **Photographs.** gamut is more than 3% larger at every level but `m0`. Its size falls by 2.7% from
  `m0` to `m6`, cwebp's by 8.6%.
- **Screenshots.** gamut is 31% to 45% larger at every level but `m0`, and up to 2.4 times as large on
  `terminal`. At `m0`, cwebp skips most of its search, and gamut is smaller on seven of the ten.
- **Time.** gamut takes 3 to 37 times cwebp's CPU time at `m0` to `m6`. At `z9` on photographs the two
  take equally long.

## Which tools the gap comes from

`ablation.sh` measures this at `-m 4`, the default effort of both.

**In cwebp** (`ablation.patch`), it replaces one tool at a time by what gamut does. The figures say
how much larger that makes cwebp's total (`raw/ablation.csv`).

| tool replaced | photographs | screenshots |
| --- | ---: | ---: |
| histogram clustering, by one prefix-code group | +4.2% | +7.0% |
| cost-model LZ77 parse (`TraceBackwards`), by the greedy one | +0.1% | +8.6% |
| least-entropy predictors, by least residual magnitude | +0.3% | +3.5% |
| all three | +4.6% | +15.9% |

Clustering accounts for the photographs. All three together leave most of the screenshot gap open.

**In gamut** (`plans.patch`), it adds candidates to the search (`raw/candidates.csv`).

| gamut / cwebp, bytes | default | + no predictor | + no predictor, deep |
| --- | ---: | ---: | ---: |
| photographs, total | 1.044 | 1.044 | |
| screenshots, total | 1.426 | 1.289 | |
| `graph` | 1.641 | 1.216 | 1.046 |
| `gui` | 1.252 | 1.239 | 1.092 |
| `terminal` | 2.313 | 1.471 | 1.120 |
| `windows95` | 1.636 | 1.278 | 1.155 |

- **No candidate without the predictor below effort 6.** Interface screenshots are flat areas and
  repeated glyphs, and predicting them destroys repeats the LZ77 stage would find. cwebp estimates the
  entropy with and without prediction and picks one.
- **The match finder drowns in runs.** Every position inside a flat run hashes to the same bucket, so
  the 32 to 64 steps of a chain end inside the nearest run. cwebp hashes a run by its colour and
  remaining length (`VP8LHashChainFill`). The `deep` rows, with chains 64 times as long, show what the
  chain limit hides; they are too slow to ship.

## Near-lossless

PSNR is the mean over the images an encoder changed, in brackets where that is not all of them. It
covers the colour of visible pixels.

| set | strength | bytes, gamut / cwebp | gamut PSNR | cwebp PSNR | largest error, gamut / cwebp |
| --- | ---: | ---: | ---: | ---: | ---: |
| photographs | 80 | 1.277 | 51.3 dB | 51.5 dB | 1 / 1 |
| photographs | 60 | 1.189 | 46.5 dB | 47.4 dB | 2 / 2 |
| photographs | 40 | 0.954 | 40.8 dB | 43.1 dB | 4 / 4 |
| photographs | 20 | 0.722 | 35.0 dB | 39.2 dB | 8 / 8 |
| screenshots | 80 | 1.407 | 54.8 dB (8 of 10) | 63.2 dB (9 of 10) | 1 / 1 |
| screenshots | 60 | 1.293 | 49.7 dB (9 of 10) | 59.0 dB (9 of 10) | 2 / 2 |
| screenshots | 40 | 1.131 | 43.0 dB (9 of 10) | 53.6 dB (9 of 10) | 4 / 4 |
| screenshots | 20 | 0.965 | 36.1 dB (9 of 10) | 47.8 dB (9 of 10) | 8 / 8 |

- **gamut needs more bytes for less.** At strengths 80 and 60 its files are larger and its PSNR is
  lower, on both sets. At 40 and 20 on photographs the files are smaller, but the PSNR is 2 to 4 dB
  lower.
- **cwebp quantizes the predictor's residual**, and less in smooth areas. gamut rounds the source
  before prediction, so a prediction that averages neighbours falls off the grid.
- **Alpha.** gamut keeps it exact. cwebp changed it on `gui`, the one image with transparency.
- **`windows95`** is coded with a palette, which cwebp leaves exact. gamut encodes it both ways, and
  the exact one is smaller.

## Superseded run

An earlier run passed `-exact` to the near-lossless settings too. cwebp then returned every photograph
bit-exactly at every strength, so its near-lossless rows compared gamut with lossless files. The
lossless rows were the same as here.

# Experiment #1369: quantizing the predictor's residual for near-lossless WebP

**Result: at strengths 80 and 60 gamut's near-lossless photographs are now 2% and 4% smaller than
`cwebp`'s, where they were 15% and 2% larger.** The PSNR is the same at 80 and 0.3 dB lower at 60. The
target was at most 3% larger at no more than 0.5 dB below cwebp's.

## Against cwebp 1.5.0

Total bytes, gamut over cwebp, on the 24 Kodak photographs and the ten gb82-sc screenshots. "Before" is
[experiment #1368](../1368/RESULTS.md)'s record; the method is [experiment #1210](../1210/RESULTS.md)'s.
PSNR is the mean over the images an encoder changed: all 24 photographs, and nine of the screenshots,
as both leave `windows95` exact. The largest error is the same for both encoders: 1, 2, 4 and 8.
libwebp's `dwebp` decoded every file.

| set | strength | bytes: before | after | range | PSNR: before | after | cwebp |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| photographs | 80 | 1.147 | 0.980 | 0.96–1.00 | 51.3 dB | 51.5 dB | 51.5 dB |
| photographs | 60 | 1.025 | 0.956 | 0.93–0.98 | 46.5 dB | 47.1 dB | 47.4 dB |
| photographs | 40 | 0.822 | 0.794 | 0.67–0.94 | 40.8 dB | 41.2 dB | 43.1 dB |
| photographs | 20 | 0.585 | 0.577 | 0.41–0.80 | 35.0 dB | 35.1 dB | 39.2 dB |
| screenshots | 80 | 0.789 | 0.784 | 0.56–0.96 | 54.5 dB | 55.4 dB | 63.2 dB |
| screenshots | 60 | 0.683 | 0.690 | 0.36–0.95 | 49.7 dB | 49.7 dB | 59.0 dB |
| screenshots | 40 | 0.575 | 0.575 | 0.26–0.95 | 43.0 dB | 43.0 dB | 53.6 dB |
| screenshots | 20 | 0.477 | 0.477 | 0.19–0.95 | 36.1 dB | 36.1 dB | 47.8 dB |

- **Some files grew.** Of the 136, 16 are larger than before, by at most 9% (`kodim07` at 40). Most of
  them gained PSNR, up to 1.9 dB. Three did not: `kodim16` at 40 (5% larger), `imac_dark` at 60 (3%)
  and `kodim11` at 20 (1%). An image that repeats after rounding was sometimes smaller predicted from
  its rounded copy, which is no longer tried.
- **Screenshots hardly change**, because they are mostly coded without the predictor. Their PSNR stays 8
  to 12 dB under cwebp's, for files 22 to 52% smaller. cwebp leaves their smooth areas exact.
- **Alpha.** gamut keeps it exact. cwebp changed it on `gui`, the one image with transparency.

## Where to quantize

Total bytes and mean PSNR of each rule, in `raw/summary.csv`. Every rule rounds a residual to a
multiple of `2^bits` (2, 4, 8 and 16 at the four strengths), and differs in where the step is smaller:

- `uniform`: nowhere.
- `flat`: a pixel within 2 of its four neighbours stays exact.
- `gamut`, the shipped rule: `flat`, and at strength 60 a pixel within 3 takes a step of 2.
- `three`: the same at every strength.
- `contrast`: libwebp's, which also halves the step until it is under the largest difference.
- `contrast-all`: `contrast`, applied to the rounded image of the plans without a predictor too. The
  others round that uniformly.

| photographs | 80 | 60 | 40 | 20 |
| --- | ---: | ---: | ---: | ---: |
| cwebp | 8,549,062 at 51.5 | 7,123,980 at 47.4 | 6,517,896 at 43.1 | 6,359,172 at 39.2 |
| `gamut` | 8,379,706 at 51.5 | 6,809,102 at 47.1 | 5,175,138 at 41.2 | 3,666,838 at 35.1 |
| `uniform` | 8,012,696 at 51.1 | 6,035,082 at 46.4 | 4,615,136 at 40.8 | 3,297,434 at 35.1 |
| `flat` | 8,379,706 at 51.5 | 6,465,788 at 46.8 | 5,175,138 at 41.2 | 3,666,838 at 35.1 |
| `three` | 8,379,706 at 51.5 | 6,809,102 at 47.1 | 5,487,742 at 41.1 | 3,728,536 at 35.0 |
| `contrast` | 8,379,706 at 51.5 | 7,011,198 at 47.4 | 5,763,782 at 41.1 | 3,746,996 at 35.0 |
| `contrast-all` | 8,379,706 at 51.5 | 7,011,198 at 47.4 | 6,485,300 at 43.1 | 6,368,136 at 39.2 |

- **`gamut` was chosen** as the smallest that stays within 0.5 dB of cwebp at 80 and 60. `uniform` and
  `flat` miss it at 60, by 0.5 and 0.2 dB. `three` and `contrast` pass, and are larger at 40 and 20 for
  no PSNR.
- **Uniform rounding without a predictor.** `contrast-all` matches cwebp's PSNR at 40 and 20, and its
  size. But its photographs at 20 are 23% larger than the shipped rule's at 40, and 2 dB further from
  the source. Its screenshots at 20 are 14% larger than the shipped rule's at 60, and 2 dB further.
- **The rules were compared on the corpus they are scored on**, so the shipped rule's margin over the
  others is not a held-out figure.
- **Not recorded:** choosing each block's predictor by the quantized residual. In a trial on six
  photographs under `contrast`, it made files up to 0.4% larger.

## Time

An encode takes 1.04 to 1.05 times the CPU time it did before (`master@6d5a932a`), at each of the four
strengths: about 33 seconds against 31.5 in all for every third Kodak photograph. Each image was coded
by both in turn, one sample, on a loaded machine. `run.sh` does not repeat this.

## Reproducing

`mise run experiment 1369` regenerates everything but the time figures.

# Experiment #1284: rate–distortion mode decision for the VP8 encoder

**Result: at default settings the encoder needs 9.9% less rate than before at equal SSIMULACRA 2
(mean BD-rate over the 24 Kodak images), and every image improves. It is 4.4% ahead of libwebp's
`method = 4`, where it was 6.1% behind.** By PSNR it is 0.4% behind libwebp.

"Before" is `crates/gamut-webp/src` at `before_sha` in `run.json`: lowest-SAD modes with a fixed
`B_PRED` penalty and a dead-zone quantizer. "After" is the port of libwebp's `PickBestIntra16`,
`PickBestIntra4` and `PickBestUV` at effort 4 and up, with `TrellisQuantizeBlock` on luma at effort 6.
Both have the per-segment loop-filter levels of #1205, so the difference is the search alone.

## Method

`run.sh` encodes each image at qualities 10, 20, … 90 with every other setting at its default, for
gamut before and after and for libwebp 1.5.0 (`cwebp`'s library, through `libwebp-sys2`) at
`method` 4 and 6. Every file, gamut's included, is decoded by libwebp and scored against the
source. BD-rate is the average rate difference at equal score over the range both curves cover;
negative means the second encoder is smaller. `m4` and `m6` are gamut's effort or libwebp's method.

## Per image

BD-rate in percent. SS2 is SSIMULACRA 2.

| image | before → after, m4, SS2 | before → after, m4, PSNR | libwebp → before, m4, SS2 | libwebp → after, m4, SS2 | libwebp → after, m4, PSNR | libwebp → after, m6, SS2 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| kodim01 | −7.2 | −10.8 | +7.3 | −0.4 | +0.1 | −0.1 |
| kodim02 | −10.1 | −15.5 | +1.8 | −8.1 | −0.4 | −8.7 |
| kodim03 | −12.7 | −19.5 | +8.7 | −4.8 | +0.4 | −4.6 |
| kodim04 | −12.1 | −18.6 | +5.6 | −6.8 | +0.4 | −7.7 |
| kodim05 | −6.6 | −10.0 | +6.2 | −0.9 | +0.3 | −0.6 |
| kodim06 | −9.1 | −12.4 | +4.8 | −4.6 | +0.2 | −4.4 |
| kodim07 | −9.0 | −14.0 | +7.3 | −2.6 | +2.3 | −2.7 |
| kodim08 | −7.6 | −9.4 | +6.2 | −1.9 | 0.0 | −1.1 |
| kodim09 | −11.6 | −16.7 | +9.6 | −3.3 | +1.2 | −4.8 |
| kodim10 | −12.8 | −18.5 | +8.2 | −5.7 | +0.8 | −5.9 |
| kodim11 | −10.7 | −13.9 | +6.7 | −4.5 | +0.6 | −6.0 |
| kodim12 | −14.6 | −19.5 | +5.0 | −9.7 | −0.9 | −9.1 |
| kodim13 | −5.9 | −9.3 | +6.6 | +0.3 | +0.2 | +0.7 |
| kodim14 | −8.3 | −11.6 | +4.2 | −4.8 | +1.0 | −5.2 |
| kodim15 | −10.4 | −17.7 | +3.8 | −6.5 | 0.0 | −6.5 |
| kodim16 | −11.7 | −16.4 | +2.8 | −8.8 | −0.5 | −8.8 |
| kodim17 | −11.3 | −18.9 | +6.7 | −5.2 | +1.7 | −5.5 |
| kodim18 | −7.8 | −12.8 | +5.1 | −3.4 | +0.3 | −3.7 |
| kodim19 | −9.3 | −16.0 | +6.5 | −3.5 | +0.3 | −3.7 |
| kodim20 | −9.2 | −13.9 | +5.8 | −3.5 | +0.8 | −3.4 |
| kodim21 | −7.7 | −12.4 | +5.8 | −2.6 | +0.5 | −3.3 |
| kodim22 | −10.1 | −14.9 | +7.2 | −4.1 | +0.5 | −5.0 |
| kodim23 | −14.0 | −21.9 | +9.8 | −5.1 | +0.6 | −5.5 |
| kodim24 | −8.2 | −12.3 | +3.7 | −4.8 | +0.1 | −5.6 |
| **mean** | −9.9 | −14.9 | +6.1 | −4.4 | +0.4 | −4.6 |

No image gets worse on SSIMULACRA 2, so none needs explaining. The smallest gains are on finely
textured images (kodim13, kodim05, kodim01) and the largest on smooth ones (kodim12, kodim23,
kodim10).

## Against libwebp

Only kodim13 needs more rate than libwebp at `method = 4` (+0.3%). Why gamut comes out ahead on
SSIMULACRA 2 while level on PSNR was not isolated.

The first recording of this experiment, before #1205, had gamut 2.9% behind libwebp and 7.2%
ahead of its own previous decision. Its loop filter then ran at half the quantizer index for the
whole frame.

## Same quality setting, different score

The search trades distortion for rate, so a quality setting no longer buys the score it did. Mean
SSIMULACRA 2 and bits per pixel over the 24 images:

| quality | before, m4 | after, m4 | after, m6 | libwebp, m4 |
| ---: | ---: | ---: | ---: | ---: |
| 10 | 31.3 at 0.40 | 22.6 at 0.30 | 22.1 at 0.28 | 20.7 at 0.30 |
| 30 | 49.5 at 0.61 | 46.3 at 0.51 | 46.4 at 0.48 | 44.2 at 0.51 |
| 50 | 60.6 at 0.81 | 59.2 at 0.72 | 59.2 at 0.67 | 57.3 at 0.72 |
| 70 | 68.4 at 1.03 | 67.7 at 0.93 | 67.7 at 0.88 | 66.2 at 0.93 |
| 80 | 74.5 at 1.31 | 74.6 at 1.22 | 74.6 at 1.16 | 73.9 at 1.22 |
| 90 | 83.6 at 2.14 | 84.0 at 2.01 | 83.9 at 1.93 | 83.8 at 2.01 |

libwebp's `method = 4` makes the same trade.

## Effort 6

Trellis quantization makes effort 6 need 6.2% less rate than effort 4 at equal SSIMULACRA 2. Before
this change the two rungs coded lossy images identically.

## Cost

Mean time for one 768×512 encode, eight running at once on a shared machine, so read these as
ratios only: 35 ms before and 83 ms after at effort 4; 129 ms at effort 6; libwebp 29 ms at
`method = 4` and 62 ms at `method = 6`.

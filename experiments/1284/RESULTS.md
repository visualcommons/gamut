# Experiment #1284: rate–distortion mode decision for the VP8 encoder

**Result: at default settings the encoder needs 7.2% less rate than before at equal SSIMULACRA 2
(mean BD-rate over the 24 Kodak images), and every image improves. It is still 2.9% behind libwebp's
`method = 4`, where it was 11.2% behind.** By PSNR it is level with libwebp (−0.1%).

"Before" is `crates/gamut-webp/src` at `before_sha` in `run.json`: lowest-SAD modes with a fixed
`B_PRED` penalty and a dead-zone quantizer. "After" is the port of libwebp's `PickBestIntra16`,
`PickBestIntra4` and `PickBestUV` at effort 4 and up, with `TrellisQuantizeBlock` on luma at effort 6.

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
| kodim01 | −5.0 | −9.8 | +12.4 | +6.8 | +0.9 | +7.4 |
| kodim02 | −7.5 | −13.9 | +10.1 | +1.7 | +0.5 | +1.2 |
| kodim03 | −10.9 | −18.2 | +12.7 | +0.4 | −0.5 | +0.6 |
| kodim04 | −9.1 | −17.1 | +11.1 | +0.6 | −0.2 | +0.1 |
| kodim05 | −4.3 | −9.1 | +10.1 | +5.3 | −0.4 | +6.2 |
| kodim06 | −5.1 | −11.3 | +12.1 | +6.1 | +0.2 | +6.6 |
| kodim07 | −7.0 | −13.0 | +8.9 | +1.2 | −0.4 | +1.5 |
| kodim08 | −5.0 | −8.6 | +13.0 | +7.4 | +0.4 | +9.0 |
| kodim09 | −9.4 | −15.2 | +12.8 | +1.7 | −0.2 | +0.5 |
| kodim10 | −10.2 | −16.9 | +12.1 | +0.4 | −0.7 | +0.6 |
| kodim11 | −7.0 | −12.6 | +15.2 | +6.8 | +1.0 | +5.5 |
| kodim12 | −11.9 | −17.6 | +12.8 | −0.5 | −0.7 | +1.0 |
| kodim13 | −3.8 | −8.6 | +11.9 | +7.6 | +0.8 | +8.8 |
| kodim14 | −4.5 | −10.3 | +9.0 | +3.5 | +0.6 | +3.5 |
| kodim15 | −8.0 | −16.5 | +10.2 | +1.0 | −0.2 | +1.3 |
| kodim16 | −8.1 | −14.6 | +12.2 | +3.3 | −0.2 | +3.3 |
| kodim17 | −8.3 | −17.7 | +8.6 | −0.5 | −0.7 | −0.5 |
| kodim18 | −4.5 | −11.8 | +10.3 | +5.0 | −0.1 | +5.3 |
| kodim19 | −6.7 | −15.0 | +10.4 | +2.2 | −0.5 | +2.3 |
| kodim20 | −7.1 | −13.0 | +10.2 | +2.1 | +0.1 | +2.2 |
| kodim21 | −5.4 | −11.5 | +9.4 | +3.1 | +0.2 | +2.7 |
| kodim22 | −6.3 | −13.5 | +12.6 | +4.4 | +0.1 | +3.6 |
| kodim23 | −11.6 | −21.1 | +11.5 | −1.5 | −2.5 | −1.7 |
| kodim24 | −5.4 | −11.3 | +8.3 | +2.6 | +0.3 | +2.1 |
| **mean** | −7.2 | −13.7 | +11.2 | +2.9 | −0.1 | +3.0 |

No image gets worse on SSIMULACRA 2, so none needs explaining. The smallest gains are on finely
textured images (kodim13, kodim05, kodim14) and the largest on smooth ones (kodim12, kodim23,
kodim03).

## The remaining gap to libwebp

The likely cause is the loop filter. gamut sets its level to half the quantizer index for the whole
frame; libwebp derives a stronger level per segment from the AC step (`SetupFilterStrength`). A
throwaway build of the "after" tree with one frame-wide level computed close to libwebp's way, at its
default strength of 60, moved the mean against `libwebp-m4` from +2.9% to −0.5% on SSIMULACRA 2, and
against `libwebp-m6` from +3.0% to −0.5%. That build is not committed and `run.sh` does not
reproduce it. Filter strength is issue #1205.

## Effort 6

Trellis quantization makes effort 6 need 5.9% less rate than effort 4 at equal SSIMULACRA 2. Before
this change the two rungs coded lossy images identically.

## Cost

Mean time for one 768×512 encode, eight running at once on a shared machine, so read these as
ratios only: 56 ms before and 154 ms after at effort 4; 187 ms at effort 6; libwebp 42 ms at
`method = 4` and 93 ms at `method = 6`.

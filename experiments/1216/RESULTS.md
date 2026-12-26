# Experiment #1216: perceptual rate–distortion baseline on photographs

**Result: this is gamut-avif's own curve at `13fcb5fa`, with nothing in the encoder changed.** On 21
held-out photographs at 4:2:0 and the default effort, it scores SSIMULACRA 2 62.5 at 0.535 bpp and 81.0
at 1.146 bpp. Against `Balanced`, `Fastest` needs 10.0% more bits for the same score, `Fast` 2.1% more
and `Thorough` 2.8% fewer. Every claim here is for **8-bit SDR** content only, because the metric takes
8-bit sRGB only.

## Method

`mise run experiment 1216` fetches the corpus, codes it and writes `raw/` and `run.json`. The run took
about 9 CPU hours, an hour and a half on seven cores.

- **Points.** Each image is coded at 4:2:0 (the default) and 4:4:4, at qualities 25, 35, 45, 55, 70 and
  88, and otherwise at `AvifEncoder::lossy`'s defaults: BT.709 YCbCr, 8-bit, one tile, one thread. The
  held-out set is coded at all four efforts, the tuning set at `Balanced`.
- **Score.** libavif with dav1d decodes each file, with its default chroma upsampling. SSIMULACRA 2 and
  PSNR over all RGB samples compare the result with the source. Size is the whole AVIF file.
- **BD-rate** is `rd_harness::bd_rate`: the mean difference in log size at equal score, over the scores
  both curves reach. It is taken per image, then averaged. Quality numbers are never matched.
- **Time** is the CPU time of the coding thread, one sample per point. See [Encode time](#encode-time).

## Corpus

`corpus.tsv` pins every file by URL and SHA-256. `mise run fetch-avif-corpus` downloads about 27 MB into
`target/`; nothing is vendored. Each licence was read at its source before the first download.

| set | images | source | licence, as the source states it |
| --- | --- | --- | --- |
| tuning | 45 of 49, 512×512 | [CID22](https://cloudinary.com/labs/cid22) validation set, reference images | "Creative Commons Attribution-ShareAlike 4.0 International License", on the page and in the archive's `LICENSE` |
| held-out | 21 of 25, 576×576 | [GB82](https://github.com/gianni-rosato/gb82-image-set) at `502f9f94` | "All images are CC0", with the CC0 1.0 text in `LICENSE` |

- **Kodak is not used.** Its [distribution page](https://r0k.us/graphics/kodak/) says "It is my
  understanding they have been released by the Eastman Kodak Company for unrestricted usage", and names
  no licence.
- **Left out before any measurement.** From CID22: a collage (`21169144185_3f7977cb5a_o`), two drawings
  (`adriankierman-report-page`, `ularapi_Semarang_City_Logo`), and `844297`, the same photograph as
  `3316926_opo25u`. From GB82: four game renders (`house`, `mc1`, `mc2`, `mc3`).
- **The sets share no source and no image**, judged by eye on contact sheets of both.
- **Colour.** Every profile the CID22 files embed is sRGB, so the arm ignores it. The rest have none.

## Curves

Means over the images at `Balanced`; `raw/curves.csv` has every effort. Time is CPU seconds per
megapixel.

**Held-out** (21 images):

| quality | 4:2:0 bpp | SSIMULACRA 2 | PSNR dB | s/MP | 4:4:4 bpp | SSIMULACRA 2 | PSNR dB | s/MP |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 25 | 0.208 | 26.7 | 31.2 | 54 | 0.224 | 30.2 | 31.8 | 80 |
| 35 | 0.349 | 48.0 | 33.4 | 56 | 0.379 | 51.5 | 34.1 | 82 |
| 45 | 0.535 | 62.5 | 35.3 | 57 | 0.590 | 65.8 | 36.2 | 83 |
| 55 | 0.770 | 72.7 | 37.2 | 58 | 0.873 | 75.5 | 38.4 | 85 |
| 70 | 1.146 | 81.0 | 39.3 | 59 | 1.352 | 83.4 | 41.0 | 87 |
| 88 | 2.008 | 88.0 | 42.0 | 61 | 2.531 | 90.3 | 45.0 | 91 |

**Tuning** (45 images):

| quality | 4:2:0 bpp | SSIMULACRA 2 | PSNR dB | s/MP | 4:4:4 bpp | SSIMULACRA 2 | PSNR dB | s/MP |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 25 | 0.249 | 32.8 | 29.8 | 51 | 0.281 | 37.2 | 30.7 | 76 |
| 35 | 0.394 | 51.9 | 32.0 | 52 | 0.451 | 56.0 | 33.2 | 78 |
| 45 | 0.580 | 65.0 | 33.9 | 53 | 0.676 | 68.8 | 35.6 | 79 |
| 55 | 0.812 | 74.1 | 35.6 | 54 | 0.973 | 77.6 | 37.9 | 81 |
| 70 | 1.179 | 81.3 | 37.4 | 56 | 1.469 | 84.8 | 40.8 | 83 |
| 88 | 1.996 | 86.7 | 39.2 | 58 | 2.633 | 90.7 | 44.9 | 87 |

## Efforts

BD-rate against `Balanced` on the held-out set, mean and per-image range (`raw/efforts.csv`). Negative
means fewer bits.

| effort | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | ---: | ---: | ---: | ---: |
| `Fastest` | +10.0% (+3.5 to +20.6) | +15.7% (+6.9 to +40.8) | +10.9% (+3.8 to +26.8) | +14.8% (+7.0 to +37.8) |
| `Fast` | +2.1% (−0.6 to +5.9) | +3.1% (+1.2 to +7.5) | +1.6% (−0.8 to +3.3) | +2.7% (+1.1 to +5.3) |
| `Thorough` | −2.8% (−10.7 to +0.4) | −2.3% (−9.9 to +0.2) | −2.3% (−8.9 to +0.3) | −2.0% (−8.6 to +0.2) |

The two metrics rank the efforts alike. `Thorough` loses to `Balanced` by up to 0.4% in 6 of the 42
pairs of image and chroma format.

## 4:4:4 against 4:2:0

At `Balanced`, 4:4:4 needs 0.9% more bits than 4:2:0 for the same SSIMULACRA 2 on the held-out set, and
1.2% more on the tuning set. The mean hides the spread: from −17% (`guitar`, a saturated red) to +23%
(`haze`). By PSNR, 4:4:4 needs 10% and 17% fewer bits, because RGB PSNR charges 4:2:0 for all of the
chroma detail it drops. So the two metrics disagree about the chroma format, and a PSNR BD-rate across
formats is no sign of a defect. `raw/chroma.csv` has the other efforts.

## Encode time

**The times in the tables are too high, most of all for `Thorough`.** They were taken with seven encodes
running at once, which share the last-level cache. `raw/serial.csv` codes three held-out images again,
one at a time, at 4:2:0 and quality 45. Every size and score repeated exactly; the time did not:

| effort | serial s/MP | serial, relative to `Balanced` | seven at once, over serial |
| --- | ---: | ---: | ---: |
| `Fastest` | 14 | 0.27× | 1.06–1.19 |
| `Fast` | 37 | 0.70× | 0.99–1.16 |
| `Balanced` | 53 | 1.00× | 1.01–1.21 |
| `Thorough` | 87 | 1.64× | 1.27–1.37 |

The host is a virtual machine, so another guest can also slow it. Compare times only between encoders
timed in turn, serially, in one session; never against this table.

## Measuring an experiment against this

The arm, `crates/gamut-avif/examples/experiment_1216.rs`, does the comparison. Build it once from the
base commit and once with the change, then:

```bash
corpus=target/experiments/1216/corpus
./arm-base measure --set tuning --dir $corpus/tuning --effort Balanced --jobs 7 >base.csv
./arm-test measure --set tuning --dir $corpus/tuning --effort Balanced --jobs 7 >test.csv
./arm-test compare base.csv test.csv       # BD-rate per image, then mean, median, min and max
```

Choose on `tuning`, then run `held-out` once. `raw/rd.csv` stands in for `base.csv` while the encoder's
output is unchanged from the commit above. `--chroma`, `--effort` and `--quality` narrow a run.

## Limits

- 8-bit SDR only. Nothing here speaks for 10-bit, 12-bit, PQ or HLG.
- SSIMULACRA 2 is the only perceptual metric in the repository. A large PSNR loss beside a gain in it is
  a reason to look at the images.
- The images are at most 576 pixels a side, so they say nothing about tiling or very large photographs.
- No libaom curve was taken. The pinned libaom (`03087864`) does have `AOM_TUNE_IQ`
  (`aom/aomcx.h`), so a `--tune=iq` reference is possible.

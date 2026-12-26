# Experiment #1216: a rate–distortion baseline for AVIF on real photographs

**Every number here is 8-bit SDR.** The SSIMULACRA 2 port scores 8-bit sRGB only, so nothing below
says anything about 10-bit, 12-bit, PQ or HLG output.

**Encode time is not recorded yet.** It needs a quiet machine; `run.sh time` adds `raw/times.csv` and
`time.json`.

## Corpus

The [CID22](https://cloudinary.com/labs/cid22) validation set's 49 pristine 512×512 images. The
publisher's page and the `LICENSE` file in the archive both give CC BY-SA 4.0. `mise run fetch-cid22`
downloads them against a pinned SHA-256; no image is committed. Kodak is not used, because its terms
are only quoted informally.

[`corpus.tsv`](corpus.tsv) lists every file with its SHA-256 and its set. Four of the 49 are left out:

- a collage, a report page and a logo, which are not photographs;
- `3316926_opo25u.png`, which is the same photograph as `844297.png`. Kept, it could have put one
  picture in both sets.

The other 45 alternate between the sets in SHA-256 order: 23 for tuning, 22 held out. The split was
committed before the first recorded measurement. A probe run before that, to choose the quality
ladder, used three tuning images and one held-out image (`1420710.png`).

**Choose on the tuning set. Score the held-out set once, for the final design.**

## Method

`run.sh quality` encodes each image with every `Effort` preset at 4:2:0 (the lossy default) and at
4:4:4, at qualities 30, 45, 60, 75, 87 and 93, everything else at its default. It covers all 22
held-out images and the first 12 tuning images. libavif decodes every file, with its default
bilinear chroma upsampling, and the result is scored in sRGB against the source. A score therefore
includes the RGB to YCbCr conversion and the chroma subsampling. `bytes` is the whole file.

BD-rate is `rd_harness::bd_rate`: the mean rate difference at equal score, over the scores both
curves cover. Negative is smaller. Rates at a fixed score are geometric means over the images, and
are never extrapolated.

`run.sh time` times one encode at a time, on one thread, on three images of each set, and refuses to
start on a loaded machine.

## Results

BD-rate in percent against `Balanced` 4:2:0, the lossy default. SS2 is SSIMULACRA 2.

| configuration | held-out, SS2 | held-out, PSNR | tuning, SS2 | tuning, PSNR |
| --- | ---: | ---: | ---: | ---: |
| `Fastest` 4:2:0 | +11.5 | +16.6 | +11.4 | +15.5 |
| `Fast` 4:2:0 | +1.5 | +2.6 | +2.0 | +2.9 |
| `Balanced` 4:2:0 | 0.0 | 0.0 | 0.0 | 0.0 |
| `Thorough` 4:2:0 | −4.4 | −4.0 | −3.6 | −3.3 |
| `Fastest` 4:4:4 | +15.8 | −3.2 | +14.7 | −9.7 |
| `Fast` 4:4:4 | +3.0 | −18.6 | +1.0 | −23.6 |
| `Balanced` 4:4:4 | +2.0 | −20.6 | −0.7 | −25.6 |
| `Thorough` 4:4:4 | −2.4 | −24.0 | −4.6 | −28.3 |

Bits per pixel at equal SSIMULACRA 2, on the held-out set:

| configuration | 60 | 70 | 80 | 85 |
| --- | ---: | ---: | ---: | ---: |
| `Fastest` 4:2:0 | 0.462 | 0.652 | 0.961 | 1.375 |
| `Fast` 4:2:0 | 0.419 | 0.592 | 0.875 | 1.259 |
| `Balanced` 4:2:0 | 0.413 | 0.582 | 0.862 | 1.240 |
| `Thorough` 4:2:0 | 0.390 | 0.555 | 0.833 | 1.208 |
| `Fastest` 4:4:4 | 0.479 | 0.674 | 1.068 | 1.480 |
| `Fast` 4:4:4 | 0.427 | 0.598 | 0.949 | 1.325 |
| `Balanced` 4:4:4 | 0.423 | 0.591 | 0.937 | 1.311 |
| `Thorough` 4:4:4 | 0.400 | 0.565 | 0.910 | 1.277 |

Every 4:4:4 cell is over all 22 images. At 4:2:0 one image never reaches 80, so those cells at 80 and
85 are over 21 and are not like for like with 4:4:4. [`raw/matched.csv`](raw/matched.csv)
counts the images behind every rate, [`raw/presets.csv`](raw/presets.csv) has the per-image BD-rates
and [`raw/measurements.csv`](raw/measurements.csv) every point.

- **`Thorough` needs 4.4% less rate than `Balanced`, `Fast` 1.5% more, `Fastest` 11.5% more.** The
  tuning set orders the presets the same way.
- **4:4:4 and 4:2:0 are close on SSIMULACRA 2 and far apart on PSNR.** `Balanced` 4:4:4 is 2.0% worse
  by one and 20.6% better by the other. Single images go either way, from −12.6% to +9.3% on the
  held-out set by SSIMULACRA 2, so this is not a reason to change the default.
- **4:2:0 has a ceiling.** Its mean SSIMULACRA 2 at quality 93 is 88.9, against 92.3 at 4:4:4.

## Measuring a change against this

`quality` numbers mean nothing across encoders or across tunings, so compare curves, never equal
settings:

1. Build `experiment_1216` with the change and run `measure` over the tuning images recorded here.
2. `experiment_1216 bdrate experiments/1216/raw/measurements.csv NEW.csv` compares each preset and
   chroma format with itself here. Read both metrics: a large PSNR loss beside an SSIMULACRA 2 gain
   is something to investigate, since tuning to one metric can find its blind spots.
3. Repeat on the held-out images once, for the design that won.

These files are deterministic, so they hold until the encoder's lossy output changes on `master`.
After that, run `run.sh quality` again before comparing.

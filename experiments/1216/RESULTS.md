# Experiment #1216: a rate–distortion baseline for AVIF on real photographs

**Every number here is 8-bit SDR.** The SSIMULACRA 2 port scores 8-bit sRGB only, so nothing below
says anything about 10-bit, 12-bit, PQ or HLG output.

**The results are not recorded yet.** `raw/`, `quality.json` and `time.json` appear with them.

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
